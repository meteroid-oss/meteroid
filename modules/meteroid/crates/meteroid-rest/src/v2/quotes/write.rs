//! A quote created or replaced whole, every code of the request resolved as a subscription's
//! creation resolves it, its lines priced by the store as the dashboard's are; sent, cancelled
//! and duplicated on the store calls the dashboard's API makes.
use super::model::{
    AcceptQuote, CancelQuote, CreateQuote, DuplicateQuote, Quote, QuoteStatus, SendQuote,
    SentQuote, SigningLink, SigningRole,
};
use super::render;
use crate::AppState;
use crate::auth::DelegatedCredentials;
use crate::v2::extract::{Body, Path, read_body};
use crate::v2::idempotency::committed_write;
use crate::v2::ids;
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::subscriptions::create::{
    PurchaseAsked, Terms, check_terms, phases_in, resolve_purchase,
};
use crate::v2::subscriptions::resolve::{not_found_at, published_version};
use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerId, ProductId, QuoteId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_app::features::{
    CPQ_NOT_IN_PLAN, FeatureCode, QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN, ensure_change_allowed, gates,
    minimum_commitments_open,
};
use meteroid_domain::enums::QuoteStatusEnum;
use meteroid_domain::plan_minimums::CreateMinimumScope;
use meteroid_domain::plan_options::PlanOptionRef;
use meteroid_domain::quotes::{
    QuoteCountersigner, QuoteCouponNew, QuoteNew, QuoteSchedule, QuoteSection, RecipientDetails,
};
use meteroid_domain::subscription_phases::QuoteTerm;
use meteroid_domain::{CreateSubscriptionAddOns, CreateSubscriptionComponents};
use meteroid_store::repositories::QuotesInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::quote_signing::{QuoteAcceptanceNew, QuoteSigningInterface};
use meteroid_store::services::quote_lines::{QuoteLines, QuoteLinesAsked, changes_quotes_full};

const PHASES_NOT_IN_PLAN: &str = "Quote phases are not available for your plan";
const TERMS_NOT_IN_PLAN: &str = "Contract terms are not available for your plan";

/// A quote prepared like the dashboard's, nothing written.
struct Prepared {
    quote: QuoteNew,
    lines: QuoteLines,
    coupons: Vec<QuoteCouponNew>,
    minimum: Option<(i64, CreateMinimumScope)>,
    schedule: QuoteSchedule,
}

impl Prepared {
    fn schedules(&self) -> bool {
        !self.schedule.phases.is_empty() || self.schedule.term.is_some()
    }
}

fn owner(actor: &Actor) -> Option<common_domain::ids::UserId> {
    match actor {
        Actor::User { id } => Some(*id),
        _ => None,
    }
}

async fn gate_open(state: &AppState, auth: &AuthorizedAsTenant, code: FeatureCode) -> bool {
    state
        .feature_resolver
        .resolve_tenant(auth.organization_id, auth.tenant_id)
        .await
        .is_enabled(code)
}

async fn gated(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    code: FeatureCode,
    changes: bool,
    refusal: &'static str,
) -> Result<(), Problem> {
    ensure_change_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
        code,
        changes,
        refusal,
    )
    .await
    .map_err(Problem::gated)
}

fn text(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn signer(name: &str, email: &str, at: &str) -> Result<(), Problem> {
    crate::v2::bounds::name(name, &format!("{at}/name"))?;
    let email = email.trim();
    if email.len() > 255 || !email.contains('@') {
        return Err(Problem::field(
            format!("{at}/email"),
            "invalid",
            "Not an email address",
        ));
    }
    Ok(())
}

/// Everything `body` names, resolved and checked at its pointer, as quote `quote_id`.
async fn prepare(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    quote_id: QuoteId,
    body: &CreateQuote,
    number: String,
) -> Result<Prepared, Problem> {
    let tenant_id = auth.tenant_id;
    check_terms(Terms {
        billing_day_anchor: body.billing_day_anchor,
        net_terms: body.invoicing.net_terms,
    })?;
    gated(
        state,
        auth,
        gates::MULTIPLE_PHASES,
        body.phases
            .as_ref()
            .is_some_and(|phases| !phases.is_empty()),
        PHASES_NOT_IN_PLAN,
    )
    .await?;
    gated(
        state,
        auth,
        gates::CONTRACT_TERMS,
        body.term.is_some(),
        TERMS_NOT_IN_PLAN,
    )
    .await?;
    if body.term.is_some() && body.end_date.is_some() {
        return Err(Problem::field(
            "/end_date",
            "invalid",
            "A quote with a term has no end date: the term ends it",
        ));
    }

    let customer = ids::customer(state, tenant_id, &body.customer)
        .await
        .map_err(not_found_at(
            "/customer".to_owned(),
            "customer",
            &body.customer,
        ))?;
    let plan_id = ids::plan_id(state, tenant_id, &body.plan)
        .await
        .map_err(not_found_at("/plan".to_owned(), "plan", &body.plan))?;
    let fp = published_version(state, tenant_id, plan_id, body.version, "").await?;
    let currency = fp.version.currency.trim().to_ascii_uppercase();
    if let Some(sent) = body.currency.as_deref()
        && !sent.trim().eq_ignore_ascii_case(&currency)
    {
        return Err(Problem::field(
            "/currency",
            "invalid",
            format!("A quote is in its plan's currency, {currency}"),
        ));
    }
    // In the plan's currency, which must be the customer's when it has one (the store refuses).
    let in_plan_currency = meteroid_domain::Customer {
        currency: Some(currency.clone()),
        ..customer.clone()
    };
    let purchase = resolve_purchase(
        state,
        auth,
        &in_plan_currency,
        PurchaseAsked {
            plan: &body.plan,
            version: body.version,
            option: body.option.as_deref(),
            currency: None,
            quantities: &body.quantities,
            levels: &body.levels,
            charges: &body.charges,
            add_ons: &body.add_ons,
            coupons: &body.coupons,
            // A quote redeems nothing: its subscription does, on conversion.
            redeemed: meteroid_store::services::CodeUse::Preview,
        },
    )
    .await?;
    if !purchase.currency.eq_ignore_ascii_case(&currency) {
        return Err(Problem::field(
            "/option",
            "invalid",
            format!("The option does not sell the plan's currency, {currency}"),
        ));
    }

    let phases = match body.phases.as_deref() {
        Some(asked) => phases_in(state, tenant_id, asked, &purchase).await?,
        None => vec![],
    };
    let term = body.term.as_ref().map(|term| QuoteTerm {
        term_months: term.term_months,
        auto_renew: term.auto_renew,
        renewal_months: term.renewal_months.unwrap_or(term.term_months),
        notice_days: term.notice_days,
        uplift_percent: term.uplift_percent,
        cancellation: Default::default(),
    });

    let minimum = match &body.minimum {
        None => None,
        Some(minimum) => {
            if minimum.amount < 0 {
                return Err(Problem::field(
                    "/minimum/amount",
                    "invalid",
                    "A minimum is 0 or more",
                ));
            }
            let scope = match &minimum.products {
                None => CreateMinimumScope::AllComponents,
                Some(products) => {
                    let mut product_ids: Vec<ProductId> = Vec::with_capacity(products.len());
                    for (index, product) in products.iter().enumerate() {
                        product_ids.push(
                            ids::product_id(state, tenant_id, product).await.map_err(
                                not_found_at(
                                    format!("/minimum/products/{index}"),
                                    "product",
                                    product,
                                ),
                            )?,
                        );
                    }
                    CreateMinimumScope::Products {
                        product_ids,
                        extra_product_names: vec![],
                    }
                }
            };
            Some((minimum.amount, scope))
        }
    };

    let (trial_days, trial_plan_id) = match &body.trial {
        None => (None, None),
        Some(trial) => {
            crate::v2::bounds::trial_days(trial.days, "/trial/days")?;
            let plan = match trial.features_of.as_deref() {
                Some(plan) => Some(
                    crate::v2::trials::plan_in(state, tenant_id, plan, "/trial/features_of")
                        .await?,
                ),
                None => None,
            };
            (Some(trial.days), plan)
        }
    };
    let trial_days = trial_days.filter(|days| *days > 0);

    for (index, recipient) in body.signers.recipients.iter().enumerate() {
        signer(
            &recipient.name,
            &recipient.email,
            &format!("/signers/recipients/{index}"),
        )?;
    }
    for (index, countersigner) in body.signers.countersigners.iter().enumerate() {
        signer(
            &countersigner.name,
            &countersigner.email,
            &format!("/signers/countersigners/{index}"),
        )?;
    }
    for (index, section) in body.sections.iter().enumerate() {
        crate::v2::bounds::name(&section.title, &format!("/sections/{index}/title"))?;
    }
    let hubspot_deal_id = text(&body.hubspot_deal_id);
    if let Some(deal) = &hubspot_deal_id
        && !deal.chars().all(|c| c.is_ascii_digit())
    {
        return Err(Problem::field(
            "/hubspot_deal_id",
            "invalid",
            "A HubSpot deal id is digits",
        ));
    }

    let lines = state
        .services
        .resolve_quote_lines(
            tenant_id,
            quote_id,
            QuoteLinesAsked {
                plan_version_id: fp.version.id,
                currency: currency.clone(),
                option: purchase
                    .option
                    .as_ref()
                    .map(|option| PlanOptionRef::Id(option.id)),
                components: Some(purchase.components.clone().unwrap_or(
                    CreateSubscriptionComponents {
                        parameterized_components: vec![],
                        overridden_components: vec![],
                        extra_components: vec![],
                        remove_components: vec![],
                    },
                )),
                add_ons: Some(CreateSubscriptionAddOns {
                    add_ons: purchase.add_ons.clone(),
                }),
                net_terms: body
                    .invoicing
                    .net_terms
                    .map(|days| i32::try_from(days).unwrap_or(i32::MAX)),
            },
        )
        .await?;

    let offer = match crate::v2::offers::offer_request(state, auth, body.offer.as_ref(), "").await?
    {
        meteroid_domain::offers::OfferRequest::None => None,
        meteroid_domain::offers::OfferRequest::Offer(id) => {
            Some(meteroid_domain::quotes::QuoteOfferAsk::Offer(id))
        }
        _ => Some(meteroid_domain::quotes::QuoteOfferAsk::Plan),
    };
    let actions = body.customer_actions.unwrap_or_default();
    let quote = QuoteNew {
        offer,
        id: quote_id,
        status: QuoteStatusEnum::Draft,
        tenant_id,
        customer_id: customer.id,
        plan_version_id: fp.version.id,
        currency,
        quote_number: text(&body.number).unwrap_or(number),
        trial_duration_days: trial_days.map(|days| i32::try_from(days).unwrap_or(i32::MAX)),
        // A trial is free (R-153).
        trial_free: trial_days.map(|_| true),
        trial_plan_id: trial_plan_id.filter(|_| trial_days.is_some()),
        trial_end_action: Default::default(),
        billing_start_date: body.start_date,
        billing_end_date: body.end_date,
        billing_day_anchor: body.billing_day_anchor.map(i32::from),
        activation_condition: body.activation.into(),
        valid_until: None,
        expires_at: body.expires_at.map(Into::into),
        internal_notes: text(&body.internal_notes),
        cover_image: None,
        overview: text(&body.overview),
        terms_and_services: text(&body.terms),
        net_terms: lines.net_terms,
        attachments: vec![],
        pdf_document_id: None,
        sharing_key: Some(uuid::Uuid::new_v4().to_string()),
        recipients: body
            .signers
            .recipients
            .iter()
            .map(|r| RecipientDetails {
                name: r.name.trim().to_owned(),
                email: r.email.trim().to_owned(),
            })
            .collect(),
        auto_advance_invoices: body.invoicing.auto_finalize.unwrap_or(true),
        charge_automatically: body.invoicing.charge_automatically.unwrap_or(true),
        invoice_memo: text(&body.invoicing.memo),
        invoice_threshold: None,
        create_subscription_on_acceptance: body.create_subscription_on_acceptance,
        payment_methods_config: None,
        custom_properties: body
            .custom_properties
            .clone()
            .unwrap_or(serde_json::Value::Null),
        resource_id: None,
        entitlements: vec![],
        owner_id: owner(&auth.as_actor()),
        template_id: None,
        display_options: Default::default(),
        sections: body
            .sections
            .iter()
            .map(|section| QuoteSection {
                title: section.title.trim().to_owned(),
                body: section.body.clone(),
                placement: section.placement.into(),
            })
            .collect(),
        signature_level: body.signers.level.into(),
        consent_text: None,
        countersigners: body
            .signers
            .countersigners
            .iter()
            .map(|c| QuoteCountersigner {
                name: c.name.trim().to_owned(),
                email: c.email.trim().to_owned(),
                title: text(&c.title),
                automatic: c.automatic,
            })
            .collect(),
        hubspot_deal_id,
        max_discount_percent: None,
        allow_questions: actions.questions,
        allow_change_requests: actions.change_requests,
        allow_decline: actions.decline,
        plan_option: lines.plan_option.clone(),
    };
    let coupons = purchase
        .coupons
        .iter()
        .map(|coupon_id| QuoteCouponNew {
            quote_id,
            coupon_id: *coupon_id,
        })
        .collect();
    Ok(Prepared {
        quote,
        lines,
        coupons,
        minimum,
        schedule: QuoteSchedule { phases, term },
    })
}

/// The `cpq` and minimum gates on a prepared quote; `stored` the quote replaced.
async fn gates_on(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    prepared: &Prepared,
    stored: Option<&meteroid_domain::quotes::DetailedQuote>,
) -> Result<(), Problem> {
    gated(
        state,
        auth,
        gates::CPQ,
        changes_quotes_full(
            &prepared.quote,
            &prepared.lines.components,
            &prepared.lines.add_ons,
            stored,
        ),
        CPQ_NOT_IN_PLAN,
    )
    .await?;
    let stored_signers = stored.map_or(0, |stored| stored.quote.recipients.len());
    gated(
        state,
        auth,
        gates::CPQ,
        prepared.quote.recipients.len() > stored_signers.max(1),
        QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN,
    )
    .await?;
    if let Some((amount, scope)) = &prepared.minimum
        && !minimum_commitments_open(
            state.feature_resolver.as_ref(),
            auth.organization_id,
            auth.tenant_id,
        )
        .await
    {
        // A replaced quote may keep the minimum it has.
        let kept = stored
            .and_then(|stored| stored.minimum.as_ref())
            .is_some_and(|minimum| {
                minimum.amount_subunit == *amount && minimum.create_scope().same_as(scope)
            });
        if !kept {
            return Err(Problem::feature_not_available(
                "Minimum commitments are not in your plan",
            ));
        }
    }
    Ok(())
}

/// What follows a committed write, best-effort.
async fn after_write(state: &AppState, tenant_id: TenantId, quote_id: QuoteId) {
    if let Err(error) = state.services.after_quote_write(tenant_id, quote_id).await {
        log::warn!("quote {quote_id} written, not refreshed: {error:?}");
    }
}

/// The quote read whole, else as lists read it.
async fn read_back(
    state: &AppState,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> Result<Quote, Problem> {
    match render::quote(state, tenant_id, quote_id).await {
        Ok(quote) => Ok(quote),
        Err(problem) => {
            log::warn!("quote {quote_id} written, not read back whole: {problem:?}");
            render::summary(state, tenant_id, quote_id).await
        }
    }
}

fn editable(status: QuoteStatusEnum, what: &str) -> Result<(), Problem> {
    match status {
        QuoteStatusEnum::Draft | QuoteStatusEnum::Pending => Ok(()),
        other => Err(Problem::conflict(
            ProblemCode::Conflict,
            format!(
                "Only a draft or a pending quote is {what}: this one is {}",
                status_name(other)
            ),
        )),
    }
}

fn status_name(status: QuoteStatusEnum) -> String {
    serde_json::to_value(QuoteStatus::from(status))
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// An optional JSON body: blank reads as `T::default()`.
fn optional<T: serde::de::DeserializeOwned + Default>(body: &[u8]) -> Result<T, Problem> {
    if body.iter().all(u8::is_ascii_whitespace) {
        Ok(T::default())
    } else {
        read_body(body)
    }
}

/// Create a quote
///
/// A draft quote for the customer (its id or its external id) on a published version of a plan
/// (by code or id), named as `POST /subscriptions` names a purchase: its option, seat counts,
/// levels, price overrides, own charges, add-ons and coupons, and its price schedule (`phases`)
/// and contract `term` (Enterprise). A quote is in its plan's currency.
#[utoipa::path(
    post,
    tag = "Quotes",
    path = "/api/v2/quotes",
    request_body(content = CreateQuote, example = json!(crate::v2::examples::request("create_quote"))),
    responses(
        (status = 201, description = "Created, as a draft", body = Quote),
        (status = 403, description = "A schedule (phases or a term), advanced quoting (countersigners, verified signatures, several recipients, restricted actions, a CRM deal) or minimum commitments not in the plan (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "The customer is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused, at its pointer", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Body(body): Body<CreateQuote>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let quote_id = QuoteId::new();
    let prepared = prepare(&state, &auth, quote_id, &body, String::new()).await?;
    gates_on(&state, &auth, &prepared, None).await?;
    let schedules = prepared.schedules();
    let created = state
        .store
        .insert_quote_with_details(
            prepared.quote,
            prepared.lines.components,
            prepared.lines.add_ons,
            prepared.coupons,
            prepared.lines.pending_addon_materializations,
            prepared.minimum,
            schedules.then_some(prepared.schedule),
            auth.as_actor(),
        )
        .await?;
    let id = created.id;
    after_write(&state, tenant_id, id).await;
    let warnings = created.warnings;
    let read = read_back(&state, tenant_id, id)
        .await
        .map(|quote| Quote { warnings, ..quote });
    Ok(committed_write(
        StatusCode::CREATED,
        read,
        || serde_json::json!({"id": id.to_string()}),
    ))
}

/// Replace a quote
///
/// A draft, or a pending quote nobody signed, written whole again as on create: what the body
/// leaves out is cleared. Its number is kept unless one is sent. A pending quote is checked as
/// when it was sent, and with advanced quoting records a revision.
#[utoipa::path(
    put,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}",
    params(("id" = String, Path, description = "Quote id")),
    request_body(content = CreateQuote, example = json!(crate::v2::examples::request("update_quote"))),
    responses(
        (status = 200, description = "Replaced", body = Quote),
        (status = 403, description = "A gated value introduced (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The quote is neither a draft nor pending, or someone signed it (`conflict`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused, at its pointer", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Body(body): Body<CreateQuote>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    let stored = state
        .store
        .get_detailed_quote_by_id(tenant_id, quote_id)
        .await?;
    editable(stored.quote.status, "replaced")?;
    let mut prepared = prepare(
        &state,
        &auth,
        quote_id,
        &body,
        stored.quote.quote_number.clone(),
    )
    .await?;
    prepared.quote.owner_id = stored.quote.owner_id;
    // The API sets no cancellation policy: a term written again keeps the stored one.
    if let (Some(term), Some(stored_term)) = (prepared.schedule.term.as_mut(), stored.term.as_ref())
    {
        term.cancellation = stored_term.cancellation;
    }
    gates_on(&state, &auth, &prepared, Some(&stored)).await?;
    let revisions = gate_open(&state, &auth, gates::CPQ).await;
    let actor = auth.as_actor();
    let replaced = state
        .store
        .replace_quote(
            prepared.quote,
            prepared.lines.components,
            prepared.lines.add_ons,
            prepared.coupons,
            prepared.lines.pending_addon_materializations,
            prepared.minimum,
            Some(prepared.schedule),
            actor.clone(),
            revisions,
            None,
        )
        .await?;
    // A revision held for approval is recorded when it is published.
    if revisions
        && replaced.status == QuoteStatusEnum::Pending
        && let Err(error) = state
            .services
            .after_quote_publish(tenant_id, quote_id, true, &actor)
            .await
    {
        log::warn!("quote {quote_id} replaced, its revision not recorded: {error:?}");
    }
    after_write(&state, tenant_id, quote_id).await;
    let warnings = replaced.warnings;
    let read = read_back(&state, tenant_id, quote_id)
        .await
        .map(|quote| Quote { warnings, ..quote });
    Ok(committed_write(
        StatusCode::OK,
        read,
        || serde_json::json!({"id": quote_id.to_string()}),
    ))
}

/// Send a quote
///
/// Publishes a draft (checked as it will convert, and approved when an approval rule asks it)
/// and emails each recipient and manual countersigner their signing link, or only `recipient`.
/// Answers the quote and the signing link of each signer emailed.
#[utoipa::path(
    post,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}/send",
    params(("id" = String, Path, description = "Quote id")),
    request_body(content = SendQuote, content_type = "application/json", example = json!(crate::v2::examples::request("send_quote"))),
    responses(
        (status = 200, description = "Sent", body = SentQuote),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The quote is neither a draft nor pending, or it needs an approval (`conflict`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The recipient is none of the quote's signers, or the quote would not convert as it is", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn send_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    delegated: Option<Extension<DelegatedCredentials>>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, Problem> {
    let input: SendQuote = optional(&body)?;
    let tenant_id = auth.tenant_id;
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    let quote = state.store.get_quote_by_id(tenant_id, quote_id).await?;
    editable(quote.status, "sent")?;
    let signers: Vec<(String, String, SigningRole)> = quote
        .recipients
        .iter()
        .map(|r| (r.email.clone(), r.name.clone(), SigningRole::Recipient))
        .chain(
            quote
                .countersigners
                .iter()
                .filter(|c| !c.automatic)
                .map(|c| (c.email.clone(), c.name.clone(), SigningRole::Countersigner)),
        )
        .collect();
    let recipient = match text(&input.recipient) {
        None => None,
        Some(asked) => Some(
            signers
                .iter()
                .find(|(email, _, _)| email.trim().eq_ignore_ascii_case(&asked))
                .map(|(email, _, _)| email.clone())
                .ok_or_else(|| {
                    Problem::field(
                        "/recipient",
                        "not_found",
                        format!("{asked} is none of the quote's signers"),
                    )
                })?,
        ),
    };
    if let Some(rules) = state
        .services
        .quote_unapproved_rules(tenant_id, quote_id)
        .await?
    {
        return Err(Problem::conflict(
            ProblemCode::Conflict,
            format!("This quote needs an approval before it is sent ({rules})"),
        ));
    }
    state
        .services
        .check_quote_volume_agreement(tenant_id, quote_id)
        .await?;
    let actor = auth.as_actor();
    state
        .store
        .send_quote(
            actor.clone(),
            quote_id,
            tenant_id,
            recipient.clone(),
            text(&input.message),
        )
        .await?;
    let revisions = gate_open(&state, &auth, gates::CPQ).await;
    if let Err(error) = state
        .services
        .after_quote_publish(tenant_id, quote_id, revisions, &actor)
        .await
    {
        log::warn!("quote {quote_id} sent, not refreshed: {error:?}");
    }
    let mut signing_links = Vec::new();
    for (email, name, role) in signers {
        if recipient.as_ref().is_some_and(|only| *only != email) {
            continue;
        }
        match state
            .store
            .quote_portal_token(tenant_id, quote_id, email.clone(), delegated.is_some())
            .await
        {
            Ok(token) => signing_links.push(SigningLink {
                url: format!(
                    "{}/portal/quote?token={token}",
                    state.portal_url.trim_end_matches('/')
                ),
                email,
                name,
                role,
            }),
            Err(error) => log::warn!("quote {quote_id} sent, no link for a signer: {error:?}"),
        }
    }
    let read = read_back(&state, tenant_id, quote_id)
        .await
        .map(|quote| SentQuote {
            quote,
            signing_links,
        });
    Ok(committed_write(
        StatusCode::OK,
        read,
        || serde_json::json!({"id": quote_id.to_string()}),
    ))
}

/// Accept a quote
///
/// Records that a pending quote was accepted for the customer outside the portal (signed on
/// paper, in another signing tool): a signature in the name of `name`, the signatures still
/// missing (other recipients, countersigners) no longer awaited. Who recorded it is kept with the
/// quote's evidence. A quote created with `create_subscription_on_acceptance` then converts on
/// its own; another converts with `POST /api/v2/quotes/{id}/convert`.
#[utoipa::path(
    post,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}/accept",
    params(("id" = String, Path, description = "Quote id")),
    request_body(content = AcceptQuote, content_type = "application/json", example = json!(crate::v2::examples::request("accept_quote"))),
    responses(
        (status = 200, description = "Accepted", body = Quote),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The quote is not pending (a draft is sent first) or it has expired (`conflict`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused, or a coupon it gives can no longer be redeemed", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn accept_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Body(input): Body<AcceptQuote>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    signer(&input.name, &input.email, "")?;
    let note = text(&input.note);
    if note
        .as_ref()
        .is_some_and(|note| note.chars().count() > 4096)
    {
        return Err(Problem::field(
            "/note",
            "invalid",
            "4,096 characters at most",
        ));
    }
    let quote = state.store.get_quote_by_id(tenant_id, quote_id).await?;
    if quote.status != QuoteStatusEnum::Pending {
        return Err(Problem::conflict(
            ProblemCode::Conflict,
            format!(
                "Only a pending quote is accepted: this one is {}",
                status_name(quote.status)
            ),
        ));
    }
    state
        .store
        .record_quote_acceptance(
            tenant_id,
            QuoteAcceptanceNew {
                quote_id,
                name: input.name.trim().to_owned(),
                email: input.email.trim().to_owned(),
                title: text(&input.title),
                note,
                actor: auth.as_actor(),
            },
        )
        .await?;
    if let Err(error) = state
        .services
        .refresh_quote_contract_value(tenant_id, quote_id)
        .await
    {
        log::warn!("quote {quote_id} accepted, not revalued: {error:?}");
    }
    if let Err(error) = state.store.sync_quote_to_hubspot(tenant_id, quote_id).await {
        log::warn!("quote {quote_id} accepted, its deal not synced: {error:?}");
    }
    let read = read_back(&state, tenant_id, quote_id).await;
    Ok(committed_write(
        StatusCode::OK,
        read,
        || serde_json::json!({"id": quote_id.to_string()}),
    ))
}

/// Convert a quote
///
/// Creates the subscription an accepted quote sells, as it was accepted; the quote then names it
/// in `subscription`. A quote converts once: one created with `create_subscription_on_acceptance`
/// converts on its own on acceptance.
#[utoipa::path(
    post,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}/convert",
    params(("id" = String, Path, description = "Quote id")),
    responses(
        (status = 200, description = "Converted: the quote, naming its subscription", body = Quote),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The quote is not accepted, or it has converted already (`conflict`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The subscription cannot be created as the quote sells it: `detail` says why, kept on the quote as its `conversion_error`", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn convert_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    let quote = state.store.get_quote_by_id(tenant_id, quote_id).await?;
    if quote.status != QuoteStatusEnum::Accepted {
        return Err(Problem::conflict(
            ProblemCode::Conflict,
            format!(
                "Only an accepted quote converts: this one is {}",
                status_name(quote.status)
            ),
        ));
    }
    if quote.converted_to_subscription_id.is_some() {
        return Err(Problem::conflict(
            ProblemCode::Conflict,
            "The quote has converted already: its subscription is on it",
        ));
    }
    state
        .services
        .convert_quote_to_subscription(auth.as_actor(), tenant_id, quote_id)
        .await?;
    let read = read_back(&state, tenant_id, quote_id).await;
    Ok(committed_write(
        StatusCode::OK,
        read,
        || serde_json::json!({"id": quote_id.to_string()}),
    ))
}

/// Cancel a quote
///
/// A draft or pending quote withdrawn: it can no longer be signed. The reason is sent with its
/// `quote.cancelled` event.
#[utoipa::path(
    post,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}/cancel",
    params(("id" = String, Path, description = "Quote id")),
    request_body(content = CancelQuote, content_type = "application/json", example = json!(crate::v2::examples::request("cancel_quote"))),
    responses(
        (status = 200, description = "Cancelled", body = Quote),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The quote is neither a draft nor pending (`conflict`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn cancel_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, Problem> {
    let input: CancelQuote = optional(&body)?;
    let tenant_id = auth.tenant_id;
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    let quote = state.store.get_quote_by_id(tenant_id, quote_id).await?;
    editable(quote.status, "cancelled")?;
    state
        .store
        .cancel_quote(auth.as_actor(), quote_id, tenant_id, text(&input.reason))
        .await?;
    if let Err(error) = state.store.sync_quote_to_hubspot(tenant_id, quote_id).await {
        log::warn!("quote {quote_id} cancelled, its deal not synced: {error:?}");
    }
    let read = read_back(&state, tenant_id, quote_id).await;
    Ok(committed_write(
        StatusCode::OK,
        read,
        || serde_json::json!({"id": quote_id.to_string()}),
    ))
}

/// Duplicate a quote
///
/// A new draft selling what the quote sells, and how (its lines, schedule, term, signers and
/// texts), without its number, signatures, sending or conversion; for another `customer` when
/// one is named, its recipients then left out.
#[utoipa::path(
    post,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}/duplicate",
    params(("id" = String, Path, description = "Quote id")),
    request_body(content = DuplicateQuote, content_type = "application/json", example = json!(crate::v2::examples::request("duplicate_quote"))),
    responses(
        (status = 201, description = "The new draft", body = Quote),
        (status = 403, description = "The quote has a schedule (phases or a term), not in the plan (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The customer is not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn duplicate_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, Problem> {
    let input: DuplicateQuote = optional(&body)?;
    let tenant_id = auth.tenant_id;
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    let customer_id: Option<CustomerId> = match input.customer.as_deref() {
        Some(raw) => Some(
            ids::customer(&state, tenant_id, raw)
                .await
                .map_err(not_found_at("/customer".to_owned(), "customer", raw))?
                .id,
        ),
        None => None,
    };
    let source = state
        .store
        .get_detailed_quote_by_id(tenant_id, quote_id)
        .await?;
    let actor = auth.as_actor();
    let copy = source.copy_as(QuoteId::new(), customer_id, owner(&actor));
    meteroid_app::features::ensure_schedule_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
        Some(&copy.schedule),
    )
    .await
    .map_err(Problem::gated)?;
    let created = state
        .store
        .insert_quote_with_details(
            copy.quote,
            copy.components,
            copy.add_ons,
            copy.coupons,
            vec![],
            copy.minimum,
            Some(copy.schedule),
            actor,
        )
        .await?;
    let id = created.id;
    after_write(&state, tenant_id, id).await;
    let read = read_back(&state, tenant_id, id).await;
    Ok(committed_write(
        StatusCode::CREATED,
        read,
        || serde_json::json!({"id": id.to_string()}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_body_reads_as_the_default() {
        let read: SendQuote = optional(b"  ").unwrap();
        assert_eq!(read.recipient, None);
        let read: CancelQuote = optional(br#"{"reason": "lost"}"#).unwrap();
        assert_eq!(read.reason.as_deref(), Some("lost"));
        assert!(optional::<CancelQuote>(br#"{"why": "lost"}"#).is_err());
    }

    #[test]
    fn only_a_draft_or_a_pending_quote_changes() {
        assert!(editable(QuoteStatusEnum::Draft, "sent").is_ok());
        assert!(editable(QuoteStatusEnum::Pending, "sent").is_ok());
        let refused = editable(QuoteStatusEnum::Accepted, "cancelled").unwrap_err();
        assert_eq!(refused.status, 409);
        assert_eq!(
            refused.detail.as_deref(),
            Some("Only a draft or a pending quote is cancelled: this one is accepted")
        );
    }
}
