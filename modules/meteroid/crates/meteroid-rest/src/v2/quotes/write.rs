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
use crate::v2::offers::OFFERS_NOT_IN_PLAN;
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::subscriptions::create::{
    PurchaseAsked, Terms, check_terms, phases_in, resolve_purchase,
};
use crate::v2::subscriptions::model::AddOnBought;
use crate::v2::subscriptions::resolve::{not_found_at, published_version};
use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerId, ProductId, QuoteId, TenantId, VolumeAgreementId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_app::features::{
    CPQ_NOT_IN_PLAN, FeatureCode, QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN,
    QUOTE_PURCHASE_ORDERS_NOT_IN_PLAN, ensure_change_allowed, ensure_phase_minimums_allowed, gates,
    minimum_commitments_open,
};
use meteroid_domain::constants::Currencies;
use meteroid_domain::enums::QuoteStatusEnum;
use meteroid_domain::plan_minimums::CreateMinimumScope;
use meteroid_domain::plan_options::PlanOptionRef;
use meteroid_domain::quote_document::{discount_fee, takes_discount};
use meteroid_domain::quotes::{
    DetailedQuote, QuoteAddOnNew, QuoteContractParts, QuoteCountersigner, QuoteCouponNew, QuoteNew,
    QuoteOfferAsk, QuotePriceComponentNew, QuoteSchedule, QuoteSection, QuoteTrialEnd,
    RecipientDetails,
};
use meteroid_domain::subscription_phases::{PhaseTerms, same_milestones};
use meteroid_domain::{CreateSubscriptionAddOns, CreateSubscriptionComponents, SubscriptionFee};
use meteroid_store::repositories::QuotesInterface;
use meteroid_store::repositories::bank_accounts::BankAccountsInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::quote_signing::{QuoteAcceptanceNew, QuoteSigningInterface};
use meteroid_store::services::quote_lines::{QuoteLines, QuoteLinesAsked, changes_quotes_full};

const PHASES_NOT_IN_PLAN: &str = "Quote phases are not available for your plan";
const TERMS_NOT_IN_PLAN: &str = "Contract terms are not available for your plan";
const FULL_TERMS_NOT_IN_PLAN: &str =
    "Lock-ins and early-termination fees are not available for your plan";

/// A quote prepared like the dashboard's, nothing written.
struct Prepared {
    quote: QuoteNew,
    lines: QuoteLines,
    coupons: Vec<QuoteCouponNew>,
    minimum: Option<(i64, CreateMinimumScope)>,
    schedule: QuoteSchedule,
    contract: QuoteContractParts,
    purchase_order: Option<String>,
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

/// Everything `body` names, resolved and checked at its pointer, as quote `quote_id`; `stored`
/// the quote it replaces.
async fn prepare(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    quote_id: QuoteId,
    body: &CreateQuote,
    number: String,
    stored: Option<&DetailedQuote>,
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
            add_ons: body.add_ons.iter().map(AddOnBought::asked).collect(),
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
    let term = match &body.term {
        Some(term) => Some(term.to_domain("/term")?),
        None => None,
    };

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
            if let Some(sent) = minimum.currency.as_deref()
                && !sent.trim().eq_ignore_ascii_case(&currency)
            {
                return Err(Problem::field(
                    "/minimum/currency",
                    "invalid",
                    format!("A quote's minimum is in its currency, {currency}"),
                ));
            }
            let scope = match &minimum.products {
                None => CreateMinimumScope::AllComponents,
                Some(products) => {
                    // A product its conversion makes is named as the line making it reads.
                    let making: Vec<&str> = stored
                        .map(|stored| {
                            stored
                                .components
                                .iter()
                                .filter(|line| makes_its_product(line))
                                .map(|line| line.name.as_str())
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut product_ids: Vec<ProductId> = Vec::with_capacity(products.len());
                    let mut extra_product_names = Vec::new();
                    for (index, product) in products.iter().enumerate() {
                        match ids::product_id(state, tenant_id, product).await {
                            Ok(id) => product_ids.push(id),
                            Err(_) if making.contains(&product.as_str()) => {
                                extra_product_names.push(product.clone());
                            }
                            Err(problem) => {
                                return Err(not_found_at(
                                    format!("/minimum/products/{index}"),
                                    "product",
                                    product,
                                )(problem));
                            }
                        }
                    }
                    CreateMinimumScope::Products {
                        product_ids,
                        extra_product_names,
                    }
                }
            };
            Some((minimum.amount, scope))
        }
    };

    let (trial_days, trial_plan_id, trial_end) = match &body.trial {
        None => (None, None, QuoteTrialEnd::Convert),
        Some(trial) => {
            crate::v2::bounds::trial_days(trial.days, "/trial/days")?;
            let plan = match trial.features_of.as_deref() {
                Some(plan) => Some(
                    crate::v2::trials::plan_in(state, tenant_id, plan, "/trial/features_of")
                        .await?,
                ),
                None => None,
            };
            (Some(trial.days), plan, QuoteTrialEnd::from(&trial.at_end))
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

    let asked =
        crate::v2::offers::offer_request(state, auth, body.offer.as_ref(), "/offer").await?;
    let offer = match asked {
        meteroid_domain::offers::OfferRequest::None => None,
        meteroid_domain::offers::OfferRequest::Offer(id) => {
            Some(meteroid_domain::quotes::QuoteOfferAsk::Offer(id))
        }
        _ => Some(meteroid_domain::quotes::QuoteOfferAsk::Plan),
    };
    let actions = body.customer_actions.unwrap_or_default();
    let payment_methods: Option<meteroid_domain::PaymentMethodsConfig> =
        body.payment_methods.clone().flatten().map(Into::into);
    state
        .store
        .check_transfer_account(tenant_id, payment_methods.as_ref(), &currency)
        .await?;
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
        trial_end_action: if trial_days.is_some() {
            trial_end
        } else {
            QuoteTrialEnd::Convert
        },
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
        create_subscription_on_acceptance: body.create_subscription_on_acceptance,
        payment_methods_config: payment_methods,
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
    let purchase_order = text(&body.invoicing.purchase_order);
    let mut contract = contract_in(body, stored.is_some())?;
    // Written with the quote: on a replace as the body states it, on a create when it gives one.
    contract.purchase_order = if stored.is_some() {
        Some(purchase_order.clone())
    } else {
        purchase_order.clone().map(Some)
    };
    Ok(Prepared {
        quote,
        lines,
        coupons,
        minimum,
        schedule: QuoteSchedule { phases, term },
        contract,
        purchase_order,
    })
}

/// A line whose product its conversion makes: not the plan's, its product not made yet.
fn makes_its_product(line: &meteroid_domain::quotes::QuotePriceComponent) -> bool {
    line.price_component_id.is_none() && line.product_id.is_none()
}

/// The payment schedule and volume agreement `body` states: on a replace, both as written (none
/// when left out); on a create, nothing written when it states none.
fn contract_in(body: &CreateQuote, replaces: bool) -> Result<QuoteContractParts, Problem> {
    crate::v2::bounds::count(
        body.payment_schedule.len(),
        crate::v2::bounds::MAX_CHARGES,
        "/payment_schedule",
        "milestones",
    )?;
    let milestones = body
        .payment_schedule
        .iter()
        .enumerate()
        .map(|(index, milestone)| milestone.to_domain(&format!("/payment_schedule/{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let agreement = match text(&body.volume_agreement) {
        None => None,
        Some(raw) => Some(ids::parse_id::<VolumeAgreementId>(&raw).ok_or_else(|| {
            Problem::field(
                "/volume_agreement",
                "not_found",
                format!("volume agreement {raw} not found: name it by its id (`vag_…`)"),
            )
        })?),
    };
    Ok(if replaces {
        QuoteContractParts {
            milestones: Some(milestones),
            volume_agreement: Some(agreement),
            purchase_order: None,
        }
    } else {
        QuoteContractParts {
            milestones: (!milestones.is_empty()).then_some(milestones),
            volume_agreement: agreement.map(Some),
            purchase_order: None,
        }
    })
}

/// What a new or replaced quote is gated on, prepared or copied from another.
struct Gated<'a> {
    quote: &'a QuoteNew,
    components: &'a [QuotePriceComponentNew],
    add_ons: &'a [QuoteAddOnNew],
    minimum: Option<&'a (i64, CreateMinimumScope)>,
    schedule: &'a QuoteSchedule,
    /// None: none asked, as a copy asks none.
    contract: Option<&'a QuoteContractParts>,
    purchase_order: Option<&'a String>,
}

impl Prepared {
    fn gated(&self) -> Gated<'_> {
        Gated {
            quote: &self.quote,
            components: &self.lines.components,
            add_ons: &self.lines.add_ons,
            minimum: self.minimum.as_ref(),
            schedule: &self.schedule,
            contract: Some(&self.contract),
            purchase_order: self.purchase_order.as_ref(),
        }
    }
}

/// The `cpq` and minimum gates on a quote; `stored` the quote replaced.
async fn gates_on(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    asked: Gated<'_>,
    stored: Option<&meteroid_domain::quotes::DetailedQuote>,
) -> Result<(), Problem> {
    gated(
        state,
        auth,
        gates::CPQ,
        changes_quotes_full(asked.quote, asked.components, asked.add_ons, stored),
        CPQ_NOT_IN_PLAN,
    )
    .await?;
    // A replaced quote may keep the lock-in or fee it has.
    let full_terms = asked.schedule.term.as_ref().is_some_and(|term| {
        !term.cancellation.is_anytime()
            && stored
                .and_then(|stored| stored.term.as_ref())
                .is_none_or(|kept| kept.cancellation != term.cancellation)
    });
    gated(
        state,
        auth,
        gates::CONTRACT_TERMS_FULL,
        full_terms,
        FULL_TERMS_NOT_IN_PLAN,
    )
    .await?;
    // Keeping or clearing the stored schedule, agreement or order number stays open.
    let milestones_changed = asked
        .contract
        .and_then(|contract| contract.milestones.as_ref())
        .is_some_and(|milestones| {
            !milestones.is_empty()
                && stored.is_none_or(|stored| !same_milestones(milestones, &stored.milestones))
        });
    gated(
        state,
        auth,
        gates::CONTRACT_TERMS_FULL,
        milestones_changed,
        "Payment schedules are not available for your plan",
    )
    .await?;
    let agreement_changed = asked
        .contract
        .and_then(|contract| contract.volume_agreement)
        .is_some_and(|agreement| {
            agreement.is_some()
                && agreement
                    != stored.and_then(|stored| stored.volume_agreement.as_ref().map(|a| a.id))
        });
    gated(
        state,
        auth,
        gates::VOLUME_AGREEMENTS,
        agreement_changed,
        "Volume agreements are not available for your plan",
    )
    .await?;
    let purchase_order_changed = asked.purchase_order.is_some()
        && asked.purchase_order != stored.and_then(|stored| stored.quote.purchase_order.as_ref());
    gated(
        state,
        auth,
        gates::CPQ,
        purchase_order_changed,
        QUOTE_PURCHASE_ORDERS_NOT_IN_PLAN,
    )
    .await?;
    let stored_signers = stored.map_or(0, |stored| stored.quote.recipients.len());
    gated(
        state,
        auth,
        gates::CPQ,
        asked.quote.recipients.len() > stored_signers.max(1),
        QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN,
    )
    .await?;
    if let Some((amount, scope)) = asked.minimum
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
    let kept: Vec<&PhaseTerms> = stored
        .map(|stored| stored.phases.iter().map(|phase| &phase.terms).collect())
        .unwrap_or_default();
    ensure_phase_minimums_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
        &asked
            .schedule
            .phases
            .iter()
            .map(|phase| &phase.terms)
            .collect::<Vec<_>>(),
        &kept,
    )
    .await
    .map_err(Problem::gated)
}

/// What v2 does not write, kept from the quote `stored` replaced: the dashboard's presentation
/// and settings, the payment methods unless `payment_methods_sent`, the resource while the
/// customer stays, and the details of the lines still quoted.
fn keep_unexpressed(prepared: &mut Prepared, stored: &DetailedQuote, payment_methods_sent: bool) {
    let kept = &stored.quote;
    let quote = &mut prepared.quote;
    quote.valid_until = kept.valid_until;
    quote.cover_image = kept.cover_image;
    quote.attachments = kept.attachments.clone();
    quote.template_id = kept.template_id;
    quote.display_options = kept.display_options.clone();
    quote.consent_text = kept.consent_text.clone();
    if !payment_methods_sent {
        quote.payment_methods_config = kept.payment_methods_config.clone();
    }
    if quote.customer_id == kept.customer_id {
        quote.resource_id = kept.resource_id;
    }
    let precision = u32::from(Currencies::resolve_currency_precision(&quote.currency).unwrap_or(2));
    keep_line_details(&mut prepared.lines, stored, precision);
    // v2 names no product a conversion makes: those lines stay as stored.
    prepared.lines.components.extend(
        stored
            .components
            .iter()
            .filter(|line| makes_its_product(line))
            .map(|line| QuotePriceComponentNew {
                name: line.name.clone(),
                quote_id: line.quote_id,
                price_component_id: None,
                product_id: None,
                period: line.period,
                fee: line.fee.clone(),
                is_override: line.is_override,
                price_id: line.price_id,
                example_usage_quantity: line.example_usage_quantity,
                description: line.description.clone(),
                sort_order: line.sort_order,
                discount_percent: line.discount_percent,
                list_fee: line.list_fee.clone(),
            }),
    );
}

/// Each line matching a stored one (its plan charge, else its name; an add-on by its add-on)
/// keeps its description, order and usage example, and its discount when it is still priced at
/// the list price discounted: a price the request changes is billed as asked.
fn keep_line_details(lines: &mut QuoteLines, stored: &DetailedQuote, precision: u32) {
    let mut matched = vec![false; stored.components.len()];
    for line in &mut lines.components {
        let Some(index) = (0..stored.components.len()).find(|&i| {
            let kept = &stored.components[i];
            !matched[i]
                && match (kept.price_component_id, line.price_component_id) {
                    (Some(kept), Some(asked)) => kept == asked,
                    (None, None) => kept.product_id.is_some() && kept.name == line.name,
                    _ => false,
                }
        }) else {
            continue;
        };
        matched[index] = true;
        let kept = &stored.components[index];
        line.description = kept.description.clone();
        line.sort_order = kept.sort_order;
        line.example_usage_quantity = line.example_usage_quantity.or(kept.example_usage_quantity);
        if let (Some(percent), Some(list)) = (kept.discount_percent, kept.list_fee.as_ref())
            && takes_discount(&line.fee)
            && same_fee(&line.fee, list)
        {
            line.list_fee = Some(line.fee.clone());
            line.fee = discount_fee(&line.fee, percent, precision);
            line.discount_percent = Some(percent);
            line.price_id = None;
            line.is_override = true;
        }
    }
    let mut matched = vec![false; stored.add_ons.len()];
    for (position, line) in lines.add_ons.iter_mut().enumerate() {
        let Some(index) = (0..stored.add_ons.len())
            .find(|&i| !matched[i] && stored.add_ons[i].add_on_id == line.add_on_id)
        else {
            continue;
        };
        matched[index] = true;
        let kept = &stored.add_ons[index];
        line.description = kept.description.clone();
        line.sort_order = kept.sort_order;
        if let (Some(percent), Some(list)) = (kept.discount_percent, kept.list_fee.as_ref())
            && takes_discount(&line.fee)
            && same_fee(&line.fee, list)
        {
            line.list_fee = Some(line.fee.clone());
            line.fee = discount_fee(&line.fee, percent, precision);
            line.discount_percent = Some(percent);
            line.price_id = None;
            lines
                .pending_addon_materializations
                .retain(|pending| pending.component_index != position);
        }
    }
}

/// Whether two fees bill alike, their amounts compared as numbers (`49` is `49.00`).
fn same_fee(a: &SubscriptionFee, b: &SubscriptionFee) -> bool {
    fn amounts(value: serde_json::Value) -> serde_json::Value {
        use serde_json::Value;
        match value {
            Value::String(text) => match text.parse::<rust_decimal::Decimal>() {
                Ok(amount) => Value::String(amount.normalize().to_string()),
                Err(_) => Value::String(text),
            },
            Value::Number(number) => match number.to_string().parse::<rust_decimal::Decimal>() {
                Ok(amount) => Value::String(amount.normalize().to_string()),
                Err(_) => Value::Number(number),
            },
            Value::Array(items) => Value::Array(items.into_iter().map(amounts).collect()),
            Value::Object(fields) => Value::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key, amounts(value)))
                    .collect(),
            ),
            other => other,
        }
    }
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => amounts(a) == amounts(b),
        _ => false,
    }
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

fn status_name(status: QuoteStatusEnum) -> String {
    serde_json::to_value(QuoteStatus::from(status))
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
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
        (status = 403, description = "A schedule (phases or a term, a lock-in or an early-termination fee, a payment schedule), a volume agreement, advanced quoting (countersigners, verified signatures, several recipients, restricted actions, a CRM deal, a purchase order) or minimum commitments not in the plan (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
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
    let prepared = prepare(&state, &auth, quote_id, &body, String::new(), None).await?;
    gates_on(&state, &auth, prepared.gated(), None).await?;
    let schedules = prepared.schedules();
    let created = state
        .store
        .insert_quote_with_contract(
            prepared.quote,
            prepared.lines.components,
            prepared.lines.add_ons,
            prepared.coupons,
            prepared.lines.pending_addon_materializations,
            prepared.minimum,
            schedules.then_some(prepared.schedule),
            prepared.contract,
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
/// leaves out is cleared, but `payment_methods` (kept unless sent, `null` clears them). Its number
/// is kept unless one is sent. What the API does not write is kept: the document's presentation
/// set in the dashboard (template, cover, attachments, display options, consent text), the
/// descriptions, order, discounts and usage examples of the charges still quoted, the charges
/// whose product its conversion makes, the invoice threshold and the resource. A pending quote is
/// checked as when it was sent (its payment schedule and volume agreement as sent), and with
/// advanced quoting records a revision.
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
        Some(&stored),
    )
    .await?;
    prepared.quote.owner_id = stored.quote.owner_id;
    keep_unexpressed(&mut prepared, &stored, body.payment_methods.is_some());
    gates_on(&state, &auth, prepared.gated(), Some(&stored)).await?;
    let revisions = gate_open(&state, &auth, gates::CPQ).await;
    let actor = auth.as_actor();
    let replaced = state
        .store
        .replace_quote_with_contract(
            prepared.quote,
            prepared.lines.components,
            prepared.lines.add_ons,
            prepared.coupons,
            prepared.lines.pending_addon_materializations,
            prepared.minimum,
            Some(prepared.schedule),
            prepared.contract,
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
        (status = 403, description = "The quote holds content not in the plan, as creating it would refuse (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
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
    gated(
        &state,
        &auth,
        gates::OFFERS,
        matches!(copy.quote.offer, Some(QuoteOfferAsk::Offer(_))),
        OFFERS_NOT_IN_PLAN,
    )
    .await?;
    gates_on(
        &state,
        &auth,
        Gated {
            quote: &copy.quote,
            components: &copy.components,
            add_ons: &copy.add_ons,
            minimum: copy.minimum.as_ref(),
            schedule: &copy.schedule,
            contract: None,
            purchase_order: None,
        },
        None,
    )
    .await?;
    meteroid_app::features::ensure_schedule_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
        Some(&copy.schedule),
        &[],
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
    fn line_fees_compare_as_amounts() {
        let rate = |rate: &str| SubscriptionFee::Rate {
            rate: rate.parse().unwrap(),
        };
        assert!(same_fee(&rate("49"), &rate("49.00")));
        assert!(!same_fee(&rate("49"), &rate("44.10")));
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
