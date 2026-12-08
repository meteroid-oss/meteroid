//! A customer's self-service plan change: to a self-serve plan of their pricing page, or another
//! option of their own plan, as the portal offers it (`meteroid_app::portal::plan_change`).
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::v2::extract::{Body, Path};
use crate::v2::ids;
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::refs::PlanRef;
use crate::v2::subscriptions::model::{ChargeOrigin, Direction, SubscriptionCharge};
use crate::v2::subscriptions::render::{self, ChargeSource};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use chrono::NaiveDate;
use common_domain::ids::{PlanVersionId, PriceComponentId, ProductId, ScheduledEventId};
use meteroid_app::errors::RestApiError;
use meteroid_app::portal::plan_change::{
    PlanChangeError, PlanChangeOutcome, PlanChangePreviewed, PlanChangeRequest, PlanChanges,
    SelfServiceRefusal,
};
use meteroid_domain::SubscriptionDetails;
use meteroid_domain::prices::Pricing;
use meteroid_domain::subscription_changes::ProrationSummary;
use meteroid_store::repositories::PlansInterface;
use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;
use meteroid_store::repositories::products::ProductInterface;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use utoipa::ToSchema;

/// A move to another plan of the pricing page, or another option of the plan held.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = PlanChange)]
#[serde(deny_unknown_fields)]
pub struct PlanChangeInput {
    /// The plan moved to, by code or id, as a pricing page's card names it (`plan.code`,
    /// `plan.id`); the plan held to switch its option.
    pub plan: String,
    /// The option's alias. Left out: the subscription's own when the plan sells it, else the
    /// first offered.
    #[serde(default)]
    pub option: Option<String>,
    /// The units included on the new plan's usage-levels charges, by product code: one of the
    /// `levels[].choices` the preview lists; the level held (else the lowest) when left out.
    #[serde(default)]
    pub levels: BTreeMap<String, u64>,
}

/// What a charge becomes with the change.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChargeChangeType {
    Added,
    Changed,
    Removed,
}

/// A charge the change adds, reprices or removes.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ChargeChange {
    #[serde(rename = "type")]
    pub kind: ChargeChangeType,
    pub name: String,
    /// As the subscription bills it now; absent on an added charge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<SubscriptionCharge>,
    /// As it bills after the change; absent on a removed charge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<SubscriptionCharge>,
}

/// What paying for the change settles now. Minor units.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PlanChangeDueNow {
    pub subtotal: i64,
    pub discount: i64,
    pub tax: i64,
    pub total: i64,
    /// Credit from the customer's balance applied to it.
    pub applied_credits: i64,
    pub amount_due: i64,
}

/// The change's proration over the rest of the period. Minor units.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PlanChangeProration {
    /// Credited back for the old plan's unused time (zero or negative).
    pub credits_total: i64,
    /// Charged for the new plan's remaining time.
    pub charges_total: i64,
    /// `charges_total` plus `credits_total`.
    pub net_amount: i64,
    /// Usage-billed charges the change adds, prorated, billed on the next renewal.
    pub arrears_charge: i64,
    pub days_remaining: u32,
    pub days_in_period: u32,
    /// Absent when not priced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_now: Option<PlanChangeDueNow>,
}

impl From<&ProrationSummary> for PlanChangeProration {
    fn from(summary: &ProrationSummary) -> Self {
        Self {
            credits_total: summary.credits_total_cents,
            charges_total: summary.charges_total_cents,
            net_amount: summary.net_amount_cents,
            arrears_charge: summary.arrears_charge_cents,
            days_remaining: summary.days_remaining,
            days_in_period: summary.days_in_period,
            due_now: summary.due_now.map(|due| PlanChangeDueNow {
                subtotal: due.subtotal_cents,
                discount: due.discount_cents,
                tax: due.tax_cents,
                total: due.total_cents,
                applied_credits: due.applied_credits_cents,
                amount_due: due.amount_due_cents,
            }),
        }
    }
}

/// A usage-levels charge of the new plan, on the level the change lands on.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PlanChangeLevel {
    /// The product's code: the key of `levels` in the request.
    pub product: String,
    pub name: String,
    /// The units included at the level the change lands on.
    pub included: u64,
    /// The levels to choose from, by units included, fewest first.
    pub choices: Vec<u64>,
}

/// What a plan change would do, nothing written.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PlanChangePreview {
    /// The plan and option moved to.
    pub plan: PlanRef,
    pub plan_name: String,
    /// The day it would take effect.
    pub effective_date: NaiveDate,
    pub direction: Direction,
    /// True when it would apply at once (an upgrade, prorated); otherwise it is scheduled for the
    /// period's end.
    pub applies_now: bool,
    /// ISO 4217.
    pub currency: String,
    pub charges: Vec<ChargeChange>,
    /// Present when it applies at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proration: Option<PlanChangeProration>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub levels: Vec<PlanChangeLevel>,
}

/// Where a confirmed plan change stands: `completed` in force; `scheduled` for `effective_date`
/// (revocable by the merchant until then); `checkout_required` made once the customer pays at
/// `checkout_url`.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanChangeStatus {
    Completed,
    Scheduled,
    CheckoutRequired,
}

/// A plan change confirmed.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PlanChangeResult {
    pub status: PlanChangeStatus,
    pub direction: Direction,
    /// The day it took or takes effect.
    pub effective_date: NaiveDate,
    /// The change waiting for its date, when `scheduled`.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "common_domain::ids::string_serde_opt::serialize"
    )]
    #[schema(value_type = Option<String>)]
    pub scheduled_change: Option<ScheduledEventId>,
    /// The hosted checkout to send the customer to, when `checkout_required`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout_url: Option<String>,
    /// True when it was invoiced on a draft the merchant finalizes, not yet payable.
    pub invoice_pending: bool,
}

fn plan_changes(state: &AppState) -> PlanChanges<'_> {
    PlanChanges {
        store: &state.store,
        services: &state.services,
        entitlements: state.feature_resolver.as_ref(),
        policies: &state.portal_policies,
    }
}

fn problem(error: PlanChangeError, subscription: &str) -> Problem {
    let conflict =
        |error: &PlanChangeError| Problem::conflict(ProblemCode::Conflict, error.to_string());
    match error {
        PlanChangeError::NotYours => Problem::not_found(format!("subscription {subscription}")),
        PlanChangeError::NotInPlan => Problem::feature_not_available(error.to_string()),
        PlanChangeError::Refused(SelfServiceRefusal::PendingChange) => {
            Problem::conflict(ProblemCode::SubscriptionChangePending, error.to_string())
        }
        PlanChangeError::OptionNotAvailable => {
            Problem::field("/option", "invalid", error.to_string())
        }
        PlanChangeError::Refused(_)
        | PlanChangeError::Ineligible(_)
        | PlanChangeError::PlanNotOffered
        | PlanChangeError::PlanNotAvailable
        | PlanChangeError::CurrentPlan
        | PlanChangeError::PolicyRefused(_) => conflict(&error),
        PlanChangeError::Store(report) => Problem::from(report),
        PlanChangeError::Status(status) => Problem::from(RestApiError::from(status)),
    }
}

/// The request in the domain's terms: the plan's version the listing offers, the levels by the
/// target's components. The subscription is checked to be the customer's first.
async fn request(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    raw_id: &str,
    body: PlanChangeInput,
) -> Result<PlanChangeRequest, Problem> {
    let subscription_id = ids::plain_id(raw_id, "subscription")?;
    let details = plan_changes(state)
        .subscription(auth.tenant_id, auth.customer_id, subscription_id)
        .await
        .map_err(|error| problem(error, raw_id))?;
    let unknown_plan = || {
        Problem::field(
            "/plan",
            "not_found",
            format!("No plan {} is offered", body.plan.trim()),
        )
    };
    let plan_id = ids::plan_id(state, auth.tenant_id, &body.plan)
        .await
        .map_err(|_| unknown_plan())?;
    let plan_version_id = if plan_id == details.subscription.plan_id {
        details.subscription.plan_version_id
    } else {
        state
            .store
            .get_plan(
                plan_id,
                auth.tenant_id,
                meteroid_domain::PlanVersionFilter::Active,
            )
            .await
            .map_err(|_| unknown_plan())?
            .version
            .ok_or_else(unknown_plan)?
            .id
    };
    let levels = level_choices(state, auth, plan_version_id, &body.levels).await?;
    Ok(PlanChangeRequest {
        subscription_id,
        plan_version_id,
        option: body.option,
        levels,
    })
}

/// The levels asked by product code, as the target version's usage-levels components.
async fn level_choices(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    plan_version_id: PlanVersionId,
    asked: &BTreeMap<String, u64>,
) -> Result<Vec<(PriceComponentId, u64)>, Problem> {
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let components = state
        .store
        .list_price_components(plan_version_id, auth.tenant_id)
        .await?;
    let codes = product_codes(state, auth, components.iter().filter_map(|c| c.product_id)).await?;
    asked
        .iter()
        .map(|(product, included)| {
            let leveled: Vec<_> = components
                .iter()
                .filter(|c| {
                    c.product_id
                        .and_then(|id| codes.get(&id))
                        .is_some_and(|code| code == product)
                        && c.prices
                            .iter()
                            .any(|p| matches!(p.pricing, Pricing::Capacity { .. }))
                })
                .collect();
            match leveled.as_slice() {
                [component] => Ok((component.id, *included)),
                _ => Err(Problem::field(
                    format!("/levels/{product}"),
                    "not_found",
                    format!("The plan has no usage levels of the product {product}"),
                )),
            }
        })
        .collect()
}

async fn product_codes(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    ids: impl Iterator<Item = ProductId>,
) -> Result<HashMap<ProductId, String>, Problem> {
    let mut ids: Vec<ProductId> = ids.collect();
    ids.sort_by_key(|id| id.to_string());
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(state
        .store
        .find_products_by_ids(&ids, auth.tenant_id)
        .await?
        .into_iter()
        .map(|product| (product.id, product.code))
        .collect())
}

/// The charges the change adds, reprices and removes, as v2 renders a subscription's.
async fn charge_changes(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    previewed: &PlanChangePreviewed,
) -> Result<Vec<ChargeChange>, Problem> {
    let details: &SubscriptionDetails = &previewed.details;
    let preview = &previewed.result.preview;
    let currency = &previewed.result.currency;
    let period = details.subscription.period;
    let source = |name: &str, product_id, fee, fee_period, plan_charge| ChargeSource {
        id: None,
        plan_charge,
        origin: ChargeOrigin::Plan,
        add_on: None,
        stored: render::fee_charge(name, product_id, fee, fee_period, period, currency),
        without_product: false,
    };
    // Each change with the indexes of its charges in `sources`.
    let mut changes: Vec<(ChargeChangeType, String, Option<usize>, Option<usize>)> = Vec::new();
    let mut sources: Vec<ChargeSource> = Vec::new();
    for matched in &preview.matched {
        sources.push(source(
            &matched.current_name,
            matched.product_id,
            &matched.current_fee,
            matched.current_period,
            None,
        ));
        sources.push(source(
            &matched.new_name,
            matched.product_id,
            &matched.new_fee,
            matched.new_period,
            matched.price_component_id,
        ));
        changes.push((
            ChargeChangeType::Changed,
            matched.new_name.clone(),
            Some(sources.len() - 2),
            Some(sources.len() - 1),
        ));
    }
    for added in &preview.added {
        let product_id = added
            .price_component_id
            .and_then(|id| previewed.cells().iter().find(|c| c.id == id))
            .and_then(|component| component.product_id);
        if let Some(product_id) = product_id {
            sources.push(source(
                &added.name,
                product_id,
                &added.fee,
                added.period,
                added.price_component_id,
            ));
            changes.push((
                ChargeChangeType::Added,
                added.name.clone(),
                None,
                Some(sources.len() - 1),
            ));
        }
    }
    for removed in &preview.removed {
        let product_id = details
            .price_components
            .iter()
            .find(|c| c.name == removed.name)
            .and_then(|c| c.product_id);
        if let Some(product_id) = product_id {
            sources.push(source(
                &removed.name,
                product_id,
                &removed.current_fee,
                removed.current_period,
                None,
            ));
            changes.push((
                ChargeChangeType::Removed,
                removed.name.clone(),
                Some(sources.len() - 1),
                None,
            ));
        }
    }
    let rendered = render::render_charges(state, auth.tenant_id, &sources, &HashMap::new()).await?;
    let charge = |index: Option<usize>| index.and_then(|i| rendered.get(i).cloned());
    Ok(changes
        .into_iter()
        .map(|(kind, name, current, new)| ChargeChange {
            kind,
            name,
            current: charge(current),
            new: charge(new),
        })
        .collect())
}

async fn levels(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    previewed: &PlanChangePreviewed,
) -> Result<Vec<PlanChangeLevel>, Problem> {
    let picks = previewed.picks();
    let codes = product_codes(
        state,
        auth,
        picks.iter().filter_map(|pick| pick.component.product_id),
    )
    .await?;
    Ok(picks
        .iter()
        .filter_map(|pick| {
            let product = codes.get(&pick.component.product_id?)?.clone();
            Some(PlanChangeLevel {
                product,
                name: pick.component.name.clone(),
                included: pick.included,
                choices: pick
                    .levels
                    .iter()
                    .filter_map(|price| match price.pricing {
                        Pricing::Capacity { included, .. } => Some(included),
                        _ => None,
                    })
                    .collect(),
            })
        })
        .collect())
}

/// Preview a plan change
///
/// What moving to another self-serve plan of the pricing page (or another option of the plan
/// held) would bill and when, nothing written: an upgrade applies at once, prorated; any other
/// change at the period's end. Reads with the `read` scope.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/client/v2/subscriptions/{id}/plan-change/preview",
    operation_id = "preview_plan_change",
    params(("id" = String, Path, description = "Subscription id")),
    request_body = PlanChangeInput,
    responses(
        (status = 200, description = "What the change would do", body = PlanChangePreview),
        (status = 404, description = "Not one of the customer's subscriptions", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The customer may not make this change themselves: the subscription is not active, another change is pending (`subscription_change_pending`), its plan or the target is not on self-serve offer, or its portal policy refuses it", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "No such plan, option or level", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn preview_plan_change(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Body(body): Body<PlanChangeInput>,
) -> Result<Json<PlanChangePreview>, Problem> {
    let asked = request(&state, &auth, &id, body).await?;
    let previewed = plan_changes(&state)
        .preview(auth.tenant_id, auth.customer_id, asked)
        .await
        .map_err(|error| problem(error, &id))?;
    let charges = charge_changes(&state, &auth, &previewed).await?;
    let levels = levels(&state, &auth, &previewed).await?;
    let result = &previewed.result;
    Ok(Json(PlanChangePreview {
        plan: PlanRef {
            id: previewed.plan.id,
            code: previewed.plan.code.clone(),
            version: None,
            option: previewed.option_alias.clone(),
        },
        plan_name: previewed.plan.name.clone(),
        effective_date: result.preview.effective_date,
        direction: result.change_direction.into(),
        applies_now: previewed.applies_now(),
        currency: result.currency.clone(),
        charges,
        proration: result.proration.as_ref().map(Into::into),
        levels,
    }))
}

/// Change the plan
///
/// Moves the subscription to another self-serve plan of the pricing page, or another option of
/// the plan held, as the preview reads it. An upgrade the customer pays online answers
/// `checkout_required` with the hosted `checkout_url`, the change made once paid; another
/// upgrade applies at once and is invoiced; any other change is `scheduled` for the period's
/// end. Requires the `manage` scope.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/client/v2/subscriptions/{id}/plan-change",
    operation_id = "change_plan",
    params(("id" = String, Path, description = "Subscription id")),
    request_body = PlanChangeInput,
    responses(
        (status = 200, description = "Made, scheduled, or waiting for its checkout", body = PlanChangeResult),
        (status = 403, description = "The token lacks the `manage` scope, or the merchant's plan does not include self-service (`feature_not_available`)", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Not one of the customer's subscriptions", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The customer may not make this change themselves: the subscription is not active, another change is pending (`subscription_change_pending`), its plan or the target is not on self-serve offer, or its portal policy refuses it", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "No such plan, option or level", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn change_plan(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Body(body): Body<PlanChangeInput>,
) -> Result<Json<PlanChangeResult>, Problem> {
    let asked = request(&state, &auth, &id, body).await?;
    let confirmed = plan_changes(&state)
        .confirm(auth.tenant_id, auth.customer_id, asked, false)
        .await
        .map_err(|error| problem(error, &id))?;
    let mut result = PlanChangeResult {
        status: PlanChangeStatus::Completed,
        direction: confirmed.direction.into(),
        effective_date: confirmed.effective_date,
        scheduled_change: None,
        checkout_url: None,
        invoice_pending: false,
    };
    match confirmed.outcome {
        PlanChangeOutcome::Completed {
            invoice_pending, ..
        } => result.invoice_pending = invoice_pending,
        PlanChangeOutcome::Scheduled { scheduled_event_id } => {
            result.status = PlanChangeStatus::Scheduled;
            result.scheduled_change = Some(scheduled_event_id);
        }
        PlanChangeOutcome::CheckoutRequired { checkout_token, .. } => {
            result.status = PlanChangeStatus::CheckoutRequired;
            result.checkout_url = Some(format!(
                "{}/checkout?token={checkout_token}",
                state.portal_url.trim_end_matches('/')
            ));
        }
    }
    Ok(Json(result))
}
