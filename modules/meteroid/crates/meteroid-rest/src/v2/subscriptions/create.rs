//! `POST /api/v2/subscriptions`: a subscription created on the store's create path, every code
//! of the request resolved first — the customer, the plan version, its option and currency, the
//! seat counts, levels, price overrides, own charges, add-ons and coupons. A checkout session
//! resolves its purchase the same way (`resolve_purchase`).
use super::changes::require_key;
use super::model::{
    Activation, AddOnBought, AddOnOverride, AddOnPurchase, CreateCharges, CreatePhase,
    CreateSubscription, Subscription, SubscriptionMinimumInput, SubscriptionPortalInput,
    TrialInput,
};
use super::render;
use super::resolve::{
    cells, count, counts, not_found_at, option_named, override_price, own_charge, plan_charge,
    plan_stored, published_version, repath, sale, seats, within_seat_bounds,
};
use crate::AppState;
use crate::v2::bounds;
use crate::v2::customers::resources::stored_resource_id;
use crate::v2::entitlements::model::{EntitlementInput, granted_feature, spec_of};
use crate::v2::extract::Body;
use crate::v2::idempotency::committed;
use crate::v2::ids;
use crate::v2::phase_terms::{ChargeScope, PlanCharges, TermsAsked, plan_in, terms_in};
use crate::v2::problem::{FieldError, Problem, ProblemCode, store_message};
use axum::Extension;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use common_domain::ids::{AddOnId, CouponId, ManagedQuantityId, ProductId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::{HeaderMap, StatusCode};
use meteroid_app::features::{
    PORTAL_SELF_SERVICE_NOT_IN_PLAN, ensure_change_allowed, ensure_credit_pricing_allowed,
    ensure_phase_minimums_allowed, gates, minimum_commitments_open,
};
use meteroid_domain::entitlement_fold::Tier;
use meteroid_domain::entitlements::EntitlementSpec;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::OfferRefusal;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_minimums::CreateMinimumScope;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::portal_policy::PortalAssignment;
use meteroid_domain::price_cells::OptionPricing;
use meteroid_domain::price_components::{PriceEntry, ProductRef};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::subscription_add_ons::{
    CreateSubscriptionAddOn, CreateSubscriptionAddOns, SubscriptionAddOnCustomization,
    SubscriptionAddOnParameterization,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_domain::trials::{TrialLength, TrialRequest};
use meteroid_domain::usage_levels::settle_levels;
use meteroid_domain::{
    ComponentOverride, ComponentParameterization, ComponentParameters,
    CreateSubscription as DomainCreate, CreateSubscriptionComponents, CreateSubscriptionCoupon,
    CreateSubscriptionCoupons, CreationTerm, Customer, ExtraComponent, FullPlan, SubscriptionNew,
};
use meteroid_store::repositories::ResourcesInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::{
    CatalogCodesInterface, ManagedQuantitiesInterface, PortalPoliciesInterface,
};
use meteroid_store::services::{CodeAsk, CodeContext, CodeUse};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The integrator's id, checked free and unlike an id.
async fn external_id(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    asked: Option<&str>,
) -> Result<Option<String>, Problem> {
    let Some(asked) = asked else {
        return Ok(None);
    };
    let asked = asked.trim();
    if asked.is_empty() || asked.len() > 255 {
        return Err(Problem::field(
            "/external_id",
            "invalid",
            "An external id is 1 to 255 bytes",
        ));
    }
    ids::check_subscription_external_id(&state.store, auth.tenant_id, asked).await?;
    match state
        .store
        .find_subscription_id_by_external_id(auth.tenant_id, asked)
        .await
    {
        Ok(_) => Err(taken(asked)),
        Err(error) if matches!(error.current_context(), StoreError::ValueNotFound(_)) => {
            Ok(Some(asked.to_owned()))
        }
        Err(error) => Err(error.into()),
    }
}

/// A subscription's own rows (the subscription tier), each checked at `pointer/<i>`; two rows of
/// one feature, level and condition are refused.
pub(crate) async fn override_specs(
    state: &AppState,
    tenant_id: TenantId,
    inputs: &[EntitlementInput],
    pointer: &str,
) -> Result<Vec<EntitlementSpec>, Problem> {
    bounds::count(
        inputs.len(),
        bounds::MAX_ENTITLEMENTS,
        pointer,
        "entitlements",
    )?;
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let types = state.store.list_resource_types(tenant_id, true).await?;
    let mut keys = HashSet::new();
    let mut specs = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let at = format!("{pointer}/{index}");
        let feature =
            granted_feature(state, tenant_id, &input.feature, &format!("{at}/feature")).await?;
        let spec = spec_of(input, &feature, &types, Tier::Subscription, false, &at)?;
        let key = (
            spec.feature_id,
            format!("{:?}", spec.level),
            spec.condition
                .as_ref()
                .map(|condition| serde_json::to_string(&condition.0).unwrap_or_default()),
        );
        if !keys.insert(key) {
            return Err(Problem::field(
                format!("{at}/feature"),
                "duplicate",
                "Another row has the same feature, level and condition",
            ));
        }
        specs.push(spec);
    }
    Ok(specs)
}

fn taken(external_id: &str) -> Problem {
    let mut problem = Problem::conflict(
        ProblemCode::CodeTaken,
        format!("Another subscription has the external id '{external_id}'"),
    );
    problem.errors.push(FieldError {
        path: "/external_id".to_owned(),
        code: "duplicate".to_owned(),
        message: format!("Another subscription has the external id '{external_id}'"),
    });
    problem
}

/// Create a subscription
///
/// Puts a customer on a plan. It is sold in the customer's currency when the plan sells it, else
/// in the plan's; a `currency` sent must match. A refused offer or coupon answers its code
/// (`already_redeemed`, `not_redeemable`, `not_eligible`, `not_applicable`…) at `/offer` or
/// `/coupons/<i>`. A retry with the same `Idempotency-Key` never creates a second subscription.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/v2/subscriptions",
    request_body(content = CreateSubscription, example = json!(crate::v2::examples::request("create_subscription"))),
    responses(
        (status = 201, description = "Created; with `activation: on_checkout`, its `checkout_session`", body = Subscription, example = json!(crate::v2::examples::response("create_subscription"))),
        (status = 403, description = "Phases, a contract term (a lock-in or an early-termination fee), a minimum of its own, or a `portal`, are not included in your plan (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "The customer is not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The external id is taken (`code_taken`), or the plan version is not published (`plan_not_published`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused (a portal policy not found at `/portal/policy_id`), or an offer or coupon at `/offer` or `/coupons/<i>` (`not_found`, `already_redeemed`, `already_applied`, `not_redeemable`, `not_eligible`, `not_applicable`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_subscription(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(body): Body<CreateSubscription>,
) -> Result<Response, Problem> {
    require_key(&headers, "A subscription")?;
    let tenant_id = auth.tenant_id;
    check_terms(Terms {
        billing_day_anchor: body.billing_day_anchor,
        net_terms: body.invoicing.net_terms,
    })?;
    let today = common_clock::now().date_naive();
    let start_date = body.start_date.unwrap_or(today);
    let backdate_days = state
        .feature_resolver
        .resolve_tenant(auth.organization_id, tenant_id)
        .await
        .subscription_backdate_days();
    meteroid_domain::subscription_start::check_start(
        start_date,
        None,
        body.skip_past_invoices,
        today,
        backdate_days,
    )
    .map_err(|message| Problem::field("/start_date", "invalid", message))?;
    let offer =
        crate::v2::offers::offer_request(&state, &auth, body.offer.as_ref(), "/offer").await?;
    // `[]` asks no phases, which needs no feature.
    if body
        .phases
        .as_ref()
        .is_some_and(|phases| !phases.is_empty())
    {
        phases_allowed(&state, &auth).await?;
    }
    let term = match &body.term {
        None => CreationTerm::Plan,
        Some(None) => CreationTerm::None,
        Some(Some(term)) => {
            let term = term.to_domain("/term")?;
            terms_allowed(&state, &auth, &term).await?;
            CreationTerm::Own(term)
        }
    };
    let (minimum_override, drop_minimum) = minimum_in(&state, &auth, body.minimum.as_ref()).await?;
    let portal = portal_assignment(&state, &auth, body.portal.as_ref()).await?;
    let trial = trial_request(&state, &auth, body.trial.as_ref(), start_date, "/trial").await?;
    let external_id = external_id(&state, &auth, body.external_id.as_deref()).await?;
    let customer = ids::customer(&state, tenant_id, &body.customer)
        .await
        .map_err(not_found_at(
            "/customer".to_owned(),
            "customer",
            &body.customer,
        ))?;
    let resource_id = match &body.resource {
        Some(name) => {
            Some(stored_resource_id(&state, tenant_id, customer.id, name, "/resource").await?)
        }
        None => None,
    };
    let entitlements = override_specs(
        &state,
        tenant_id,
        &body.entitlement_overrides,
        "/entitlement_overrides",
    )
    .await?;
    let purchase = resolve_purchase(
        &state,
        &auth,
        &customer,
        PurchaseAsked {
            plan: &body.plan,
            version: body.version,
            option: body.option.as_deref(),
            currency: body.currency.as_deref(),
            quantities: &body.quantities,
            levels: &body.levels,
            charges: &body.charges,
            add_ons: body.add_ons.iter().map(AddOnBought::asked).collect(),
            coupons: &body.coupons,
            redeemed: CodeUse::Create,
            bills_beside: minimum_override.is_some()
                || body
                    .phases
                    .as_deref()
                    .is_some_and(|phases| !phases.is_empty()),
        },
    )
    .await?;
    let phases = match body.phases.as_deref() {
        Some(asked) => Some(phases_in(&state, tenant_id, asked, &purchase).await?),
        None => None,
    };
    ensure_phase_minimums_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        tenant_id,
        &phases
            .iter()
            .flatten()
            .map(|phase| &phase.terms)
            .collect::<Vec<_>>(),
        &[],
    )
    .await
    .map_err(Problem::gated)?;
    let invoicing = body.invoicing;
    let coupon_codes = purchase.coupon_codes.clone();
    let create = DomainCreate {
        portal,
        // Resolved and checked here: the store sells the currency `purchase` names.
        currency: Some(purchase.currency.clone()),
        subscription: SubscriptionNew {
            customer_id: customer.id,
            plan_version_id: purchase.fp.version.id,
            net_terms: invoicing.net_terms,
            invoice_memo: invoicing.memo,
            start_date,
            end_date: body.end_date,
            billing_start_date: None,
            activation_condition: body.activation.into(),
            offer,
            trial,
            billing_day_anchor: body.billing_day_anchor,
            payment_methods_config: body.payment_methods.map(Into::into),
            auto_advance_invoices: invoicing.auto_finalize.unwrap_or(true),
            charge_automatically: invoicing.charge_automatically.unwrap_or(true),
            purchase_order: invoicing.purchase_order,
            backdate_invoices: false,
            skip_checkout_session: false,
            skip_past_invoices: body.skip_past_invoices,
            custom_properties: body.custom_properties.unwrap_or(serde_json::Value::Null),
            // Checked under the customer's lock: the customer's own, live, unsold over the term.
            resource_id,
            // Written with the row: a create racing another on it fails whole.
            external_id: external_id.clone(),
        },
        // Named explicitly, so the store sells the option and currency checked here.
        option: purchase
            .option
            .as_ref()
            .map(|option| PlanOptionRef::Id(option.id)),
        price_components: purchase.components,
        add_ons: (!purchase.add_ons.is_empty()).then_some(CreateSubscriptionAddOns {
            add_ons: purchase.add_ons,
        }),
        coupons: (!purchase.coupons.is_empty()).then(|| CreateSubscriptionCoupons {
            coupons: purchase
                .coupons
                .into_iter()
                .map(|coupon_id| CreateSubscriptionCoupon { coupon_id })
                .collect(),
        }),
        // Written in the subscription's own transaction.
        entitlements,
        minimum_override,
        drop_minimum,
        phases,
        term,
    };

    let created = match state
        .services
        .insert_subscription(auth.as_actor(), create, tenant_id)
        .await
    {
        Ok(created) => created,
        Err(error) => {
            if let Some(problem) = offer_refusal(&error, &coupon_codes) {
                return Err(problem);
            }
            if let Some(problem) = crate::v2::trials::trial_refusal(&error, "/trial") {
                return Err(problem);
            }
            return Err(insert_refused(&state, &auth, external_id.as_deref(), error).await);
        }
    };
    if let Err(error) = state
        .services
        .mark_sold_via(tenant_id, &[created.id], "API")
        .await
    {
        log::warn!(
            "subscription {} sold via the API not recorded: {error:?}",
            created.id
        );
    }
    // Written: a retry replays this answer, never a second subscription, whatever is read back.
    // Whole, else as lists read it, else by its id alone.
    let id = created.id;
    let warnings = created.warnings;
    let metrics_not_attributed: Vec<String> = created
        .metrics_not_attributed
        .into_iter()
        .map(|m| m.catalog_code)
        .collect();
    let checkout_session = if body.activation == Activation::OnCheckout {
        crate::v2::checkout_sessions::subscription_checkout(&state, tenant_id, id)
            .await
            .inspect_err(|problem| {
                log::warn!("Subscription {id}'s checkout session is not read back: {problem:?}")
            })
            .ok()
            .flatten()
    } else {
        None
    };
    let mut read = render::subscription(&state, tenant_id, id).await;
    for delay in READ_BACK_RETRIES {
        let Err(problem) = &read else { break };
        log::warn!("Subscription {id} was created but is not read back yet: {problem:?}");
        tokio::time::sleep(delay).await;
        read = render::subscription(&state, tenant_id, id).await;
    }
    let read = read.map(|subscription| Subscription {
        warnings,
        metrics_not_attributed,
        checkout_session,
        ..subscription
    });
    Ok(match read {
        Ok(subscription) => {
            committed((StatusCode::CREATED, axum::Json(subscription)).into_response())
        }
        Err(problem) => {
            log::error!("Subscription {id} was created but is not read back: {problem:?}");
            committed(Problem::written_not_read_back(Some(id.to_string())).into_response())
        }
    })
}

/// The pauses before reading a subscription just created again, when it is not read back.
const READ_BACK_RETRIES: [std::time::Duration; 2] = [
    std::time::Duration::from_millis(100),
    std::time::Duration::from_millis(500),
];

/// The trial asked at `pointer` for a subscription billed from `billing_start`, as the store
/// resolves it (R-153): the chosen offer's when left out, none, or one of its own terms.
pub(crate) async fn trial_request(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    input: Option<&TrialInput>,
    billing_start: chrono::NaiveDate,
    pointer: &str,
) -> Result<TrialRequest, Problem> {
    let tenant_id = auth.tenant_id;
    let trial = match input {
        None => return Ok(TrialRequest::Default),
        Some(TrialInput::None(_)) => return Ok(TrialRequest::None),
        Some(TrialInput::Custom(trial)) => trial,
    };
    let length = match (trial.days, trial.end_date) {
        (Some(days), None) => {
            bounds::trial_days(days, &format!("{pointer}/days"))?;
            TrialLength::Days(days)
        }
        (None, Some(end_date)) => {
            crate::v2::trials::check_until(
                end_date,
                billing_start,
                &format!("{pointer}/end_date"),
            )?;
            TrialLength::Until(end_date)
        }
        _ => {
            return Err(Problem::field(
                pointer.to_owned(),
                "invalid",
                "A trial of its own lasts `days` or ends on an `end_date`, one of them",
            ));
        }
    };
    let trial_plan = match trial.entitlements_from.as_deref() {
        None => None,
        Some(plan) => Some(Some(
            crate::v2::trials::plan_in(
                state,
                tenant_id,
                plan,
                &format!("{pointer}/entitlements_from"),
            )
            .await?,
        )),
    };
    let at_end = match &trial.at_end {
        Some(at_end) => Some(
            crate::v2::trials::at_end_in(state, tenant_id, at_end, &format!("{pointer}/at_end"))
                .await?,
        ),
        None => None,
    };
    let without_card = match &trial.missing_payment_method {
        Some(missing) => Some(
            crate::v2::trials::missing_payment_method_in(
                state,
                tenant_id,
                missing,
                &format!("{pointer}/missing_payment_method"),
            )
            .await?,
        ),
        None => None,
    };
    Ok(TrialRequest::Custom {
        length,
        free: None,
        trial_plan,
        at_end,
        without_card,
    })
}

/// An offer or a code the store refused when writing (R-181), at its field: the coupon its
/// message names, else `/offer`. Each coupon was checked at its pointer before.
pub(crate) fn offer_refusal(
    error: &error_stack::Report<StoreError>,
    coupon_codes: &[String],
) -> Option<Problem> {
    let refusal = OfferRefusal::of(error)?;
    let message = store_message(error.current_context());
    let pointer = coupon_codes
        .iter()
        .position(|code| names_code(&message, code))
        .map_or_else(|| "/offer".to_owned(), |index| format!("/coupons/{index}"));
    Some(Problem::refused(refusal, message, &pointer))
}

/// Whether `message` names `code` as a word of its own.
fn names_code(message: &str, code: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    !code.is_empty()
        && message.match_indices(code).any(|(at, _)| {
            let before = message[..at].chars().next_back();
            let after = message[at + code.len()..].chars().next();
            !before.is_some_and(part) && !after.is_some_and(part)
        })
}

/// The terms a new subscription is sold on beside its purchase, as `POST /subscriptions` and
/// `POST /checkout-sessions` send them.
pub(crate) struct Terms {
    pub billing_day_anchor: Option<u16>,
    pub net_terms: Option<u32>,
}

/// Refuses terms out of their bounds, each at its pointer: a billing day of 1 to 31, net terms of
/// 0 to 365 days.
pub(crate) fn check_terms(terms: Terms) -> Result<(), Problem> {
    if let Some(day) = terms.billing_day_anchor {
        bounds::billing_day_anchor(day, "/billing_day_anchor")?;
    }
    if let Some(days) = terms.net_terms {
        bounds::net_terms(days, "/invoicing/net_terms")?;
    }
    Ok(())
}

/// What a purchase of a plan names, as `POST /subscriptions` and `POST /checkout-sessions` send
/// it.
pub(crate) struct PurchaseAsked<'a> {
    pub plan: &'a str,
    pub version: Option<i32>,
    pub option: Option<&'a str>,
    pub currency: Option<&'a str>,
    pub quantities: &'a BTreeMap<String, String>,
    pub levels: &'a BTreeMap<String, String>,
    pub charges: &'a CreateCharges,
    pub add_ons: Vec<AddOnAsked<'a>>,
    pub coupons: &'a [String],
    /// How its coupons are checked: as a creation redeems them, or a checkout before payment.
    pub redeemed: CodeUse<'static>,
    /// It bills beside the plan's charges: a minimum or phases of its own.
    pub bills_beside: bool,
}

/// An add-on a purchase names: at its catalog price, or at its own when `price_override`.
pub(crate) struct AddOnAsked<'a> {
    pub add_on: &'a str,
    pub quantity: u32,
    pub price_override: Option<&'a AddOnOverride>,
}

impl AddOnBought {
    pub(crate) fn asked(&self) -> AddOnAsked<'_> {
        AddOnAsked {
            add_on: &self.add_on,
            quantity: self.quantity,
            price_override: self.price_override.as_ref(),
        }
    }
}

impl AddOnPurchase {
    pub(crate) fn asked(&self) -> AddOnAsked<'_> {
        AddOnAsked {
            add_on: &self.add_on,
            quantity: self.quantity,
            price_override: None,
        }
    }
}

/// A purchase resolved before anything is written: the published version bought, the option
/// it is sold in (its currency checked), how its charges differ from the plan's (none when they do not),
/// its add-ons and coupons.
pub(crate) struct Purchase {
    pub fp: FullPlan,
    pub option: Option<PlanOption>,
    pub currency: String,
    pub components: Option<CreateSubscriptionComponents>,
    pub add_ons: Vec<CreateSubscriptionAddOn>,
    pub coupons: Vec<CouponId>,
    /// The code of each coupon, in `coupons`' order.
    pub coupon_codes: Vec<String>,
}

/// Every code a purchase names, resolved for `customer` and checked at its JSON pointer: the
/// plan version, its option and currency, the seat counts, levels, price overrides, own charges,
/// add-ons and coupons.
pub(crate) async fn resolve_purchase(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    customer: &Customer,
    asked: PurchaseAsked<'_>,
) -> Result<Purchase, Problem> {
    let tenant_id = auth.tenant_id;
    bounds::count(
        asked.add_ons.len(),
        bounds::MAX_ADD_ONS,
        "/add_ons",
        "add-ons",
    )?;
    bounds::count(
        asked.coupons.len(),
        bounds::MAX_COUPONS,
        "/coupons",
        "coupons",
    )?;
    bounds::count(
        asked.charges.overrides.len(),
        bounds::MAX_CHARGES,
        "/charges/override",
        "overrides",
    )?;
    bounds::count(
        asked.charges.add.len(),
        bounds::MAX_CHARGES,
        "/charges/add",
        "charges",
    )?;
    bounds::count(
        asked.charges.remove.len(),
        bounds::MAX_CHARGES,
        "/charges/remove",
        "charges",
    )?;
    let plan_id = ids::plan_id(state, tenant_id, asked.plan)
        .await
        .map_err(not_found_at("/plan".to_owned(), "plan", asked.plan))?;
    let fp = published_version(state, tenant_id, plan_id, asked.version, "").await?;

    let named = match asked.option {
        Some(alias) => Some(option_named(&fp, alias, "/option")?),
        None => None,
    };
    let free = crate::v2::subscriptions::resolve::bills_nothing(&fp);
    let sent = asked
        .currency
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty());
    // The customer's currency, the only one sold to them; a customer without one buys in the one
    // sent, which a plan billing something needs (ADR-0028: one billing nothing fixes none).
    if let (Some(held), Some(sent)) = (customer.currency.as_deref(), sent.as_deref())
        && !held.trim().eq_ignore_ascii_case(sent)
    {
        return Err(Problem::field(
            "/currency",
            "invalid",
            format!(
                "The customer is billed in {held}: a subscription of theirs is sold in {held}, not {sent}"
            ),
        ));
    }
    if customer.currency.is_none() && !free {
        let Some(sent) = sent.as_deref() else {
            return Err(Problem::field(
                "/currency",
                "required",
                "The customer has no currency yet: send the one this subscription is sold in",
            ));
        };
        let sold = std::iter::once(fp.version.currency.clone())
            .chain(meteroid_domain::price_cells::currencies(
                &fp.price_components,
            ))
            .any(|c| c.trim().eq_ignore_ascii_case(sent));
        if !sold {
            return Err(Problem::field(
                "/currency",
                "invalid",
                format!("The plan is not sold in {sent}"),
            ));
        }
    }
    let chosen = customer.currency.clone().or_else(|| sent.clone());
    let tenant_currency = match chosen {
        None if free => {
            Some(crate::v2::subscriptions::resolve::reporting_currency(state, tenant_id).await?)
        }
        _ => None,
    };
    let (currency, option) = sale(
        chosen.as_deref(),
        &fp,
        named,
        free.then(|| crate::v2::subscriptions::resolve::FreeSale {
            tenant_currency: tenant_currency.as_deref().unwrap_or_default(),
            adds_charge: !asked.add_ons.is_empty()
                || !asked.charges.overrides.is_empty()
                || !asked.charges.add.is_empty()
                || asked.bills_beside,
        }),
    );
    let cells = cells(&fp, option.as_ref(), &currency);

    let mut components = CreateSubscriptionComponents {
        parameterized_components: Vec::new(),
        overridden_components: Vec::new(),
        extra_components: Vec::new(),
        remove_components: Vec::new(),
    };

    for (index, raw) in asked.charges.remove.iter().enumerate() {
        let component = plan_charge(&fp, &cells, raw, &format!("/charges/remove/{index}"))?;
        components.remove_components.push(component.id);
    }

    // Add-ons first: a seat count may be theirs.
    let mut add_ons = Vec::with_capacity(asked.add_ons.len());
    for (index, purchase) in asked.add_ons.iter().enumerate() {
        let path = format!("/add_ons/{index}");
        if purchase.quantity == 0 {
            return Err(Problem::field(
                format!("{path}/quantity"),
                "invalid",
                "An add-on is held once at least",
            ));
        }
        let quantity = i32::try_from(purchase.quantity).map_err(|_| {
            Problem::field(
                format!("{path}/quantity"),
                "invalid",
                format!("An add-on is held {} times at most", i32::MAX),
            )
        })?;
        let add_on_id = ids::add_on_id(state, tenant_id, purchase.add_on)
            .await
            .map_err(not_found_at(
                format!("{path}/add_on"),
                "add-on",
                purchase.add_on,
            ))?;
        let add_on = state
            .store
            .get_add_on_by_id(tenant_id, add_on_id)
            .await
            .map_err(|error| Problem::at(format!("{path}/add_on"), error))?;
        add_ons.push((add_on, quantity, purchase.price_override, path));
    }

    let mut seat_counts: HashMap<ManagedQuantityId, u32> = HashMap::new();
    for (code, raw) in asked.quantities {
        let path = format!("/quantities/{code}");
        let count = seats(raw, &path)?;
        let quantity = ids::quantity(state, tenant_id, code)
            .await
            .map_err(not_found_at(path.clone(), "managed quantity", code))?;
        let plan_seats: Vec<_> = cells
            .iter()
            .filter(|component| counts(component.fee_structure.as_ref(), &quantity))
            .filter(|component| !components.remove_components.contains(&component.id))
            .collect();
        let add_on_seats = add_ons
            .iter()
            .any(|(add_on, ..)| counts(add_on.fee_structure.as_ref(), &quantity));
        if plan_seats.is_empty() && !add_on_seats {
            return Err(Problem::field(
                path,
                "not_found",
                format!("No seat charge of the plan or of its add-ons counts {code}"),
            ));
        }
        within_seat_bounds(plan_seats.iter().copied(), count, &path)?;
        for component in plan_seats {
            components
                .parameterized_components
                .push(ComponentParameterization {
                    component_id: component.id,
                    parameters: ComponentParameters {
                        initial_slot_count: Some(count),
                        billing_period: None,
                        committed_capacity: None,
                    },
                });
        }
        seat_counts.insert(quantity.id, count);
    }

    for (code, raw) in asked.levels {
        let path = format!("/levels/{code}");
        let included = count(raw, &path)?;
        let component = plan_charge(&fp, &cells, code, &path)?;
        if meteroid_domain::usage_levels::levels(component).is_empty() {
            return Err(Problem::field(
                path,
                "not_found",
                format!("The charge of {code} is not sold in levels"),
            ));
        }
        components
            .parameterized_components
            .push(ComponentParameterization {
                component_id: component.id,
                parameters: ComponentParameters {
                    initial_slot_count: None,
                    billing_period: None,
                    committed_capacity: Some(included),
                },
            });
    }

    for (index, wanted) in asked.charges.overrides.iter().enumerate() {
        let path = format!("/charges/override/{index}");
        let component = plan_charge(&fp, &cells, &wanted.charge, &format!("{path}/charge"))?;
        let stored = plan_stored(component, &path)?;
        // The cadence the cell bills on, unless the override names one.
        let cadence = wanted.cadence.unwrap_or_else(|| {
            option
                .as_ref()
                .and_then(|option| {
                    OptionPricing::new(option.id, &currency)
                        .prices(component)
                        .first()
                        .map(|price| price.cadence)
                })
                .or_else(|| component.prices.first().map(|price| price.cadence))
                .unwrap_or(BillingPeriodEnum::Monthly)
                .into()
        });
        let price = override_price(
            state,
            tenant_id,
            &stored,
            &wanted.price,
            cadence,
            &currency,
            &path,
        )
        .await?;
        components.overridden_components.push(ComponentOverride {
            component_id: component.id,
            name: wanted
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(&component.name)
                .to_owned(),
            price_entry: PriceEntry::New(price),
        });
    }

    for (index, charge) in asked.charges.add.iter().enumerate() {
        let path = format!("/charges/add/{index}");
        let (name, product_id, structure, price) =
            own_charge(state, tenant_id, charge, &currency, &path).await?;
        components.extra_components.push(ExtraComponent {
            name,
            product_ref: ProductRef::Existing(product_id),
            price_entry: PriceEntry::New(price),
            fee_structure: Some(structure),
        });
    }

    // Each usage-levels charge on the level asked, checked against its cell, else its lowest.
    settle_levels(&cells, &mut components)
        .map_err(|error| Problem::field("/levels", "invalid", store_message(&error)))?;

    let introduces_credit = components.extra_components.iter().any(|extra| {
        extra
            .fee_structure
            .as_ref()
            .is_some_and(FeeStructure::is_credit)
    });
    ensure_credit_pricing_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
        introduces_credit,
    )
    .await
    .map_err(Problem::gated)?;

    let add_on_ids: Vec<AddOnId> = add_ons.iter().map(|(add_on, ..)| add_on.id).collect();
    let mut coupons: Vec<CouponId> = Vec::with_capacity(asked.coupons.len());
    let mut coupon_codes: Vec<String> = Vec::with_capacity(asked.coupons.len());
    for (index, raw) in asked.coupons.iter().enumerate() {
        let at = format!("/coupons/{index}");
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(Problem::field(
                at,
                "required",
                "A coupon is named by its id or its code",
            ));
        }
        let ask = match ids::parse_id::<CouponId>(raw) {
            Some(id) => CodeAsk::Id(id),
            None => CodeAsk::Code(raw),
        };
        let checked = state
            .services
            .check_coupon_code(
                tenant_id,
                ask,
                CodeContext {
                    tenant_id,
                    customer: Some(customer.id),
                    plan: Some((fp.plan.id, fp.version.id)),
                    add_on_ids: &add_on_ids,
                    currency: Some(currency.as_str()),
                    at: common_clock::now(),
                    use_: asked.redeemed,
                },
            )
            .await
            .map_err(|error| Problem::at(at.clone(), error))?;
        match checked {
            Ok(checked) if coupons.contains(&checked.coupon.id) => {
                return Err(Problem::field(
                    at,
                    "duplicate",
                    format!("Coupon {} is named twice", checked.coupon.code),
                ));
            }
            Ok(checked) => {
                coupons.push(checked.coupon.id);
                coupon_codes.push(checked.coupon.code);
            }
            Err(refused) => return Err(Problem::refused(refused.refusal, refused.message, &at)),
        }
    }

    let period = bought_period(&cells);
    let mut bought = Vec::with_capacity(add_ons.len());
    for (add_on, quantity, price_override, path) in add_ons {
        let seats = match &add_on.fee_structure {
            Some(FeeStructure::Slot {
                quantity_id: Some(quantity_id),
                ..
            }) => seat_counts.get(quantity_id).copied(),
            _ => None,
        };
        let seated = |count: u32| SubscriptionAddOnParameterization {
            initial_slot_count: Some(count),
            billing_period: None,
            committed_capacity: None,
        };
        let customization = match (price_override, seats) {
            (Some(wanted), seats) => SubscriptionAddOnCustomization::PriceOverride {
                name: wanted
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                price_entry: PriceEntry::New(
                    add_on_override_price(
                        state, tenant_id, &add_on, wanted, &currency, period, &path,
                    )
                    .await?,
                ),
                parameters: seats.map(seated),
            },
            (None, Some(count)) => SubscriptionAddOnCustomization::Parameterization(seated(count)),
            (None, None) => SubscriptionAddOnCustomization::None,
        };
        bought.push(CreateSubscriptionAddOn {
            add_on_id: add_on.id,
            customization,
            quantity,
        });
    }
    let add_ons = bought;

    let changes_components = !(components.parameterized_components.is_empty()
        && components.overridden_components.is_empty()
        && components.extra_components.is_empty()
        && components.remove_components.is_empty());

    Ok(Purchase {
        fp,
        option,
        currency,
        components: changes_components.then_some(components),
        add_ons,
        coupons,
        coupon_codes,
    })
}

/// The price `wanted` of an add-on bought (billed as it bills, in `currency`), at `path`: on the
/// cadence asked, else its catalog price's in that currency on the subscription's `period`, else
/// its first in that currency.
async fn add_on_override_price(
    state: &AppState,
    tenant_id: TenantId,
    add_on: &meteroid_domain::add_ons::AddOn,
    wanted: &AddOnOverride,
    currency: &str,
    period: BillingPeriodEnum,
    path: &str,
) -> Result<meteroid_domain::price_components::PriceInput, Problem> {
    let stored = crate::v2::add_ons::stored(add_on);
    let in_currency =
        |price: &&crate::v2::charges::StoredPrice| price.currency.eq_ignore_ascii_case(currency);
    let cadence = wanted.cadence.unwrap_or_else(|| {
        stored
            .prices
            .iter()
            .filter(in_currency)
            .find(|price| price.cadence == period)
            .or_else(|| stored.prices.iter().find(in_currency))
            .map(|price| price.cadence)
            .unwrap_or(period)
            .into()
    });
    let at = format!("{path}/override");
    override_price(
        state,
        tenant_id,
        &stored,
        &wanted.price,
        cadence,
        currency,
        &at,
    )
    .await
    .map_err(|problem| repath(problem, &format!("{at}/charge"), &format!("{path}/add_on")))
}

/// The cadence a subscription buying `cells` bills on, as the store sets it at creation: the
/// shortest of its recurring fees', monthly when none recurs.
pub(crate) fn bought_period(cells: &[meteroid_domain::PriceComponent]) -> BillingPeriodEnum {
    cells
        .iter()
        .flat_map(|component| component.prices.iter())
        .filter(|price| {
            !matches!(
                price.pricing,
                Pricing::OneTime { .. } | Pricing::Credit { once: true, .. }
            )
        })
        .map(|price| price.cadence)
        .min()
        .unwrap_or(BillingPeriodEnum::Monthly)
}

/// The portal choice a creation sends, its policy checked to be the tenant's; it needs the
/// portal self-service feature.
async fn portal_assignment(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    input: Option<&SubscriptionPortalInput>,
) -> Result<Option<PortalAssignment>, Problem> {
    let Some(input) = input else {
        return Ok(None);
    };
    ensure_change_allowed(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
        gates::PORTAL_SELF_SERVICE,
        true,
        PORTAL_SELF_SERVICE_NOT_IN_PLAN,
    )
    .await
    .map_err(Problem::gated)?;
    let assignment = input.assignment();
    state
        .store
        .check_portal_assignment(auth.tenant_id, &assignment)
        .await
        .map_err(|error| {
            let not_found = matches!(error.current_context(), StoreError::ValueNotFound(_));
            match assignment.policy_id {
                Some(policy_id) if not_found => Problem::field(
                    "/portal/policy_id",
                    "not_found",
                    format!("portal policy {policy_id} not found"),
                ),
                _ => Problem::from(error),
            }
        })?;
    Ok(Some(assignment))
}

/// A creation's own phases need the `multiple_phases` feature.
async fn phases_allowed(state: &AppState, auth: &AuthorizedAsTenant) -> Result<(), Problem> {
    if state
        .feature_resolver
        .resolve_tenant(auth.organization_id, auth.tenant_id)
        .await
        .is_enabled(gates::MULTIPLE_PHASES)
    {
        Ok(())
    } else {
        Err(Problem::feature_not_available(PHASES_NOT_IN_PLAN))
    }
}

/// A creation's own term needs contract terms; a lock-in or an early-termination fee, full
/// contract terms.
async fn terms_allowed(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    term: &meteroid_domain::subscription_phases::QuoteTerm,
) -> Result<(), Problem> {
    let resolved = state
        .feature_resolver
        .resolve_tenant(auth.organization_id, auth.tenant_id)
        .await;
    if !resolved.is_enabled(gates::CONTRACT_TERMS) {
        return Err(Problem::feature_not_available(
            "Contract terms are not available for your plan",
        ));
    }
    if !term.cancellation.is_anytime() && !resolved.is_enabled(gates::ENFORCED_TERMS) {
        return Err(Problem::feature_not_available(
            "Lock-ins and early-termination fees are not available for your plan",
        ));
    }
    Ok(())
}

/// The minimum a creation asks: the plan's (`None, false`), none (`None, true`), or its own,
/// which needs minimum commitments.
async fn minimum_in(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    asked: Option<&SubscriptionMinimumInput>,
) -> Result<(Option<(i64, CreateMinimumScope)>, bool), Problem> {
    let custom = match asked {
        None | Some(SubscriptionMinimumInput::Plan(_)) => return Ok((None, false)),
        Some(SubscriptionMinimumInput::None(_)) => return Ok((None, true)),
        Some(SubscriptionMinimumInput::Custom(custom)) => custom,
    };
    if !minimum_commitments_open(
        state.feature_resolver.as_ref(),
        auth.organization_id,
        auth.tenant_id,
    )
    .await
    {
        return Err(Problem::feature_not_available(
            "Minimum commitments are not in your plan",
        ));
    }
    if custom.amount < 0 {
        return Err(Problem::field(
            "/minimum/amount",
            "invalid",
            "A minimum is 0 or more",
        ));
    }
    let scope = match &custom.products {
        None => CreateMinimumScope::AllComponents,
        Some(products) => {
            let mut product_ids: Vec<ProductId> = Vec::with_capacity(products.len());
            for (index, product) in products.iter().enumerate() {
                product_ids.push(
                    ids::product_id(state, auth.tenant_id, product)
                        .await
                        .map_err(not_found_at(
                            format!("/minimum/products/{index}"),
                            "product",
                            product,
                        ))?,
                );
            }
            CreateMinimumScope::Products {
                product_ids,
                extra_product_names: vec![],
            }
        }
    };
    Ok((Some((custom.amount, scope)), false))
}

/// The phases a creation states at `/phases`, in place of its plan version's. Plan charges are
/// the version's bought, or of the plan the phase or an earlier one switches to.
pub(crate) async fn phases_in(
    state: &AppState,
    tenant_id: TenantId,
    asked: &[CreatePhase],
    purchase: &Purchase,
) -> Result<Vec<PlanPhaseTemplate>, Problem> {
    let quantities = state.store.list_managed_quantities(tenant_id).await?;
    let currency = purchase.currency.as_str();
    let bought = PlanCharges {
        fp: purchase.fp.clone(),
        cells: cells(&purchase.fp, purchase.option.as_ref(), currency),
    };
    // In offset order: a switch names the plan charges of the phases after it.
    let mut order: Vec<usize> = (0..asked.len()).collect();
    order.sort_by_key(|&index| asked[index].offset_months);
    let mut switched: Option<PlanCharges> = None;
    let mut phases = Vec::with_capacity(asked.len());
    for index in order {
        let phase = &asked[index];
        let at = format!("/phases/{index}");
        let plan = match &phase.plan {
            Some(plan) => {
                let (switch, charges) =
                    plan_in(state, tenant_id, plan, currency, &format!("{at}/plan")).await?;
                switched = Some(charges);
                Some(switch)
            }
            None => None,
        };
        let charges = switched.as_ref().unwrap_or(&bought);
        let scope = ChargeScope {
            currency,
            period: bought_period(&charges.cells),
            subscription: None,
            plan: Some(charges),
        };
        let mut terms = terms_in(
            state,
            tenant_id,
            &quantities,
            TermsAsked {
                charges: &phase.charges,
                add_ons: &phase.add_ons,
                promotions: &phase.promotions,
                min_seats: &phase.min_seats,
                minimum: &phase.minimum,
            },
            &scope,
            &at,
        )
        .await?;
        terms.plan = plan;
        phases.push(PlanPhaseTemplate {
            offset_months: phase.offset_months,
            label: phase
                .label
                .as_deref()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned),
            terms,
        });
    }
    Ok(phases)
}

pub(crate) const PHASES_NOT_IN_PLAN: &str = "Your plan does not include subscription phases";

/// Why the insert failed: a duplicate is the external id taken by a create racing this one when
/// another subscription now holds it, else the store's error.
async fn insert_refused(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    external_id: Option<&str>,
    error: error_stack::Report<StoreError>,
) -> Problem {
    if let Some(external_id) = external_id
        && matches!(error.current_context(), StoreError::DuplicateValue { .. })
        && state
            .store
            .find_subscription_id_by_external_id(auth.tenant_id, external_id)
            .await
            .is_ok()
    {
        return taken(external_id);
    }
    Problem::resource_or(None, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_names_the_coupon_its_message_names_as_a_word() {
        assert!(names_code(
            "Coupon WINTER has reached its redemption limit",
            "WINTER"
        ));
        assert!(names_code("unknown coupon codes: WINTER", "WINTER"));
        assert!(!names_code(
            "Coupon WINTER20 has reached its limit",
            "WINTER"
        ));
        assert!(!names_code(
            "the customer has already had this offer (Launch)",
            "LAUNCH"
        ));
        assert!(!names_code("anything", ""));
    }

    fn charge(prices: Vec<(BillingPeriodEnum, Pricing)>) -> meteroid_domain::PriceComponent {
        use common_domain::ids::{BaseId, PriceComponentId, PriceId, ProductId};
        meteroid_domain::PriceComponent {
            id: PriceComponentId::new(),
            name: "charge".to_owned(),
            product_id: None,
            fee_structure: None,
            prices: prices
                .into_iter()
                .map(|(cadence, pricing)| meteroid_domain::prices::Price {
                    id: PriceId::new(),
                    product_id: ProductId::new(),
                    cadence,
                    currency: "EUR".to_owned(),
                    pricing,
                    tenant_id: TenantId::new(),
                    created_at: chrono::NaiveDateTime::default(),
                    archived_at: None,
                    catalog: false,
                    credit_unit: None,
                })
                .collect(),
            option_prices: vec![],
            legacy_pricing: None,
        }
    }

    /// An annual option's subscription bills annually: what its phases' add-ons are priced on.
    #[test]
    fn a_subscription_bills_on_its_shortest_recurring_cadence() {
        let rate = |rate: i64| Pricing::Rate {
            rate: rust_decimal::Decimal::from(rate),
        };
        let setup = Pricing::OneTime {
            unit_price: rust_decimal::Decimal::from(100),
            quantity: 1,
            model: None,
        };
        let annual = charge(vec![(BillingPeriodEnum::Annual, rate(1990))]);
        let one_time = charge(vec![(BillingPeriodEnum::Monthly, setup)]);
        assert_eq!(
            bought_period(&[annual.clone(), one_time.clone()]),
            BillingPeriodEnum::Annual
        );
        let quarterly = charge(vec![(BillingPeriodEnum::Quarterly, rate(300))]);
        assert_eq!(
            bought_period(&[annual, quarterly]),
            BillingPeriodEnum::Quarterly
        );
        assert_eq!(bought_period(&[one_time]), BillingPeriodEnum::Monthly);
        assert_eq!(bought_period(&[]), BillingPeriodEnum::Monthly);
    }
}
