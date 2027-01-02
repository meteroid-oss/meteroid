//! Usage (ADR-0013 §14): what a customer or a subscription used over a period by metric, a
//! customer's usage no subscription bills, and the tenant's usage summary — each on the store
//! service v1 reads it with (`fetch_usage_summary` through v1's `fetch_usage_for_metrics`, the
//! current period through v1's cache, `unattributed_usage`).
//!
//! Under the resource it is about: `/customers/{id_or_external_id}/usage…`,
//! `/subscriptions/{id_or_external_id}/usage…`, and `/usage/summary` for the tenant. Metrics are
//! named by code, quantities are decimal strings, costs are integers in minor units next to
//! their currency or credit unit.
use crate::AppState;
use crate::usage::model::UsageResponse;
use crate::usage::model::{UsageCost as V1Cost, UsageCostUnit};
use crate::usage::router::{current_period_usage, fetch_usage_for_metrics};
use crate::v2::documents::filter_not_found;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::problem::Problem;
use crate::v2::refs::{CreditUnitRef, MetricRef, ReferenceIds, Refs, SubscriptionRef};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime};
use common_domain::ids::{CreditUnitId, OrganizationId, SubscriptionId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_domain::constants::Currencies;
use meteroid_domain::{BillableMetric, UsagePeriod, unattributed_default_range};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::SubscriptionInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::credit_units::CreditUnitsInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

/// The longest range a plain usage read covers (a customer's, a subscription's, the tenant's,
/// the unattributed): a year and a day, as the unattributed read was bounded already.
const MAX_USAGE_RANGE_DAYS: i64 = 366;

// ── Model ───────────────────────────────────────────────────────────

/// An amount in minor units of its currency, or of its credit unit for usage priced in credit.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct UsageAmount {
    /// In minor units of `currency`, or of `credit_unit`.
    pub amount: i64,
    /// ISO 4217, for an amount in money; absent beside `credit_unit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// The credit unit; what credit leaves uncovered is invoiced in money, not counted here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_unit: Option<CreditUnitRef>,
}

/// The usage of one group of a metric's dimensions.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct UsageGroup {
    /// The value of each dimension the metric groups by, by dimension.
    pub dimensions: BTreeMap<String, String>,
    /// The group's usage, aggregated as the metric aggregates.
    #[schema(value_type = String, format = "decimal")]
    pub quantity: Decimal,
}

/// One metric's usage over the report's range.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct MetricUsage {
    /// The metric.
    pub metric: MetricRef,
    /// The metric's name.
    pub name: String,
    /// The usage, aggregated as the metric aggregates.
    #[schema(value_type = String, format = "decimal")]
    pub quantity: Decimal,
    /// The usage by the values of the metric's dimensions.
    pub groups: Vec<UsageGroup>,
    /// Beta, on a subscription's current period only: what the usage adds so far to its next
    /// invoice, before discounts and credits; empty while it bills nothing (a free trial).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub costs: Option<Vec<UsageAmount>>,
    /// Beta, on a subscription's current period only: `quantity` at its pace so far, at the
    /// period's end. Sums and counts grow linearly; max, latest, mean and unique counts stay as
    /// they are. Absent until an hour and 5% of every usage window have elapsed.
    #[schema(value_type = Option<String>, format = "decimal")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_quantity: Option<Decimal>,
    /// Beta: what `costs` would reach at that pace, each usage window priced whole as its invoice
    /// prices it (tiers and volumes included). Usage priced in credit counts its credits: the
    /// money billed once the wallet runs out is not projected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_costs: Option<Vec<UsageAmount>>,
}

/// Usage by metric over `[from, to)`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
#[schema(as = UsageReport)]
pub struct Usage {
    /// The start, inclusive.
    pub from: ApiDateTime,
    /// The end, exclusive.
    pub to: ApiDateTime,
    /// The usage of each metric.
    pub metrics: Vec<MetricUsage>,
    /// On a subscription's current period only: when the reading, quantities included, was
    /// computed; it is shared for up to 30 seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computed_at: Option<ApiDateTime>,
    /// Beta: the metrics' costs added up, per currency or credit unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totals: Option<Vec<UsageAmount>>,
    /// Beta: the metrics' projected costs added up; absent unless every metric has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_totals: Option<Vec<UsageAmount>>,
}

/// A stretch of a metric's usage no subscription bills.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct UnattributedMetricUsage {
    /// The metric.
    pub metric: MetricRef,
    /// The metric's name.
    pub name: String,
    /// The stretch's start, inclusive.
    pub from: ApiDateTime,
    /// The stretch's end, exclusive.
    pub to: ApiDateTime,
    /// The usage no subscription bills, aggregated as the metric aggregates.
    #[schema(value_type = String, format = "decimal")]
    pub quantity: Decimal,
    /// The subscriptions for a resource pricing the metric then, none of whose resources the
    /// usage is attributed to.
    pub subscriptions: Vec<SubscriptionRef>,
}

/// A customer's usage over `[from, to)` that no subscription bills.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct UnattributedUsage {
    /// The start, inclusive.
    pub from: ApiDateTime,
    /// The end, exclusive.
    pub to: ApiDateTime,
    /// The stretches of usage no subscription bills, by metric.
    pub metrics: Vec<UnattributedMetricUsage>,
}

// ── Queries ─────────────────────────────────────────────────────────

#[derive(Deserialize, IntoParams, Debug, Clone)]
#[into_params(parameter_in = Query)]
pub struct UsageQuery {
    /// The start, inclusive: a date (midnight UTC) or an RFC 3339 date-time.
    pub from: String,
    /// The end, exclusive: a date or an RFC 3339 date-time, at most 366 days after `from`.
    pub to: String,
    /// Only this metric, by code (or id).
    pub metric: Option<String>,
}

#[derive(Deserialize, IntoParams, Debug, Clone)]
#[into_params(parameter_in = Query)]
pub struct SubscriptionUsageQuery {
    /// The start, inclusive: a date or an RFC 3339 date-time; the current period's start when
    /// left out.
    pub from: Option<String>,
    /// The end, exclusive, at most 366 days after `from`; the current period's end when left
    /// out.
    pub to: Option<String>,
    /// Only this metric, by code (or id).
    pub metric: Option<String>,
}

#[derive(Deserialize, IntoParams, Debug, Clone)]
#[into_params(parameter_in = Query)]
pub struct UnattributedQuery {
    /// The start, inclusive; the first day of the current month (UTC) when left out.
    pub from: Option<String>,
    /// The end, exclusive, at most 366 days after `from`; the first day of the next month when
    /// left out.
    pub to: Option<String>,
}

// ── Reading ─────────────────────────────────────────────────────────

/// A moment a query names: a date is its midnight UTC.
pub fn moment(raw: &str, parameter: &str) -> Result<NaiveDateTime, Problem> {
    let raw = raw.trim();
    if let Ok(date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return Ok(TimezoneHistory::UTC.start_of(date).naive_utc());
    }
    DateTime::parse_from_rfc3339(raw)
        .map(|at| at.naive_utc())
        .map_err(|_| {
            Problem::field(
                parameter,
                "invalid",
                "A date (2026-12-01) or an RFC 3339 date-time (2026-12-01T00:00:00Z)",
            )
        })
}

/// `[from, to)`, `to` after `from`.
pub fn range(from: &str, to: &str) -> Result<(NaiveDateTime, NaiveDateTime), Problem> {
    let (from, to) = (moment(from, "from")?, moment(to, "to")?);
    if to <= from {
        return Err(Problem::field("to", "invalid", "`to` is after `from`"));
    }
    Ok((from, to))
}

/// Refuses at `to` a range `to` does not end after `from`, or longer than `days`.
pub fn bounded(from: NaiveDateTime, to: NaiveDateTime, days: i64) -> Result<(), Problem> {
    if to <= from {
        return Err(Problem::field("to", "invalid", "`to` is after `from`"));
    }
    if to - from > Duration::days(days) {
        return Err(Problem::field(
            "to",
            "invalid",
            format!("The range is {days} days at most"),
        ));
    }
    Ok(())
}

/// A range a plain usage read covers: 366 days at most.
fn usage_range(from: &str, to: &str) -> Result<(NaiveDateTime, NaiveDateTime), Problem> {
    let (from, to) = range(from, to)?;
    bounded(from, to, MAX_USAGE_RANGE_DAYS)?;
    Ok((from, to))
}

/// The metric a `metric` parameter names, refused at it when none.
async fn named_metric(
    state: &AppState,
    tenant_id: TenantId,
    raw: &str,
) -> Result<BillableMetric, Problem> {
    ids::metric(&state.store, tenant_id, raw)
        .await
        .map_err(filter_not_found("metric", raw))
}

/// The minor-unit exponents of the currencies and credit units a response names.
pub struct Denominations<'a> {
    store: &'a meteroid_store::Store,
    tenant_id: TenantId,
    credit_units: HashMap<String, (u8, CreditUnitId)>,
}

impl<'a> Denominations<'a> {
    pub fn new(store: &'a meteroid_store::Store, tenant_id: TenantId) -> Self {
        Denominations {
            store,
            tenant_id,
            credit_units: HashMap::new(),
        }
    }

    /// `amount`, in the major unit of `code`, as an integer of its minor units.
    pub async fn minor(
        &mut self,
        amount: Decimal,
        code: &str,
        credit_unit: bool,
    ) -> Result<UsageAmount, Problem> {
        let (precision, unit) = if credit_unit {
            let (precision, id) = match self.credit_units.get(code) {
                Some(found) => *found,
                None => {
                    let unit = self
                        .store
                        .find_credit_unit_by_code(self.tenant_id, code)
                        .await?;
                    self.credit_units
                        .insert(code.to_owned(), (unit.precision, unit.id));
                    (unit.precision, unit.id)
                }
            };
            (
                precision,
                Some(CreditUnitRef {
                    id,
                    code: code.to_owned(),
                }),
            )
        } else {
            (
                Currencies::resolve_currency_precision(code).unwrap_or(2),
                None,
            )
        };
        let scaled = amount * Decimal::from(10_i64.pow(u32::from(precision)));
        Ok(UsageAmount {
            amount: scaled
                .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
                .to_i64()
                .ok_or_else(Problem::internal)?,
            currency: (!credit_unit).then(|| code.to_owned()),
            credit_unit: unit,
        })
    }

    async fn of_v1(&mut self, cost: &V1Cost) -> Result<UsageAmount, Problem> {
        self.minor(
            cost.amount,
            &cost.currency,
            cost.unit == UsageCostUnit::CreditUnit,
        )
        .await
    }

    async fn all(&mut self, costs: &[V1Cost]) -> Result<Vec<UsageAmount>, Problem> {
        let mut out = Vec::with_capacity(costs.len());
        for cost in costs {
            out.push(self.of_v1(cost).await?);
        }
        Ok(out)
    }
}

fn instant(timezone_history: &TimezoneHistory, date: NaiveDate) -> ApiDateTime {
    ApiDateTime::utc(timezone_history.start_of(date))
}

/// v1's reading as v2 renders it, over `[from, to)`.
async fn render(
    state: &AppState,
    tenant_id: TenantId,
    reading: &UsageResponse,
    from: ApiDateTime,
    to: ApiDateTime,
) -> Result<Usage, Problem> {
    let mut denominations = Denominations::new(&state.store, tenant_id);
    let ids = ReferenceIds {
        metrics: reading
            .usage
            .iter()
            .map(|metric| metric.metric_id)
            .collect(),
        ..ReferenceIds::default()
    };
    let refs = Refs::load(&state.store, tenant_id, &ids).await?;
    let mut metrics = Vec::with_capacity(reading.usage.len());
    for metric in &reading.usage {
        let costs = match &metric.costs {
            Some(costs) => Some(denominations.all(costs).await?),
            None => None,
        };
        let projected_costs = match &metric.projected_costs {
            Some(costs) => Some(denominations.all(costs).await?),
            None => None,
        };
        metrics.push(MetricUsage {
            metric: refs.metric(metric.metric_id),
            name: metric.metric_name.clone(),
            quantity: metric.total_value.normalize(),
            groups: metric
                .grouped_usage
                .iter()
                .map(|group| UsageGroup {
                    dimensions: group
                        .dimensions
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                    quantity: group.value.normalize(),
                })
                .collect(),
            costs,
            projected_quantity: metric
                .projected_value
                .map(|value| value.round_dp(4).normalize()),
            projected_costs,
        });
    }
    let totals = match &reading.totals {
        Some(totals) => Some(denominations.all(totals).await?),
        None => None,
    };
    let projected_totals = match &reading.projected_totals {
        Some(totals) => Some(denominations.all(totals).await?),
        None => None,
    };
    Ok(Usage {
        from,
        to,
        metrics,
        computed_at: reading.computed_at,
        totals,
        projected_totals,
    })
}

/// Each of `metrics`' usage over `[from, to)`, the customer's or (without one) the tenant's.
async fn usage_over(
    state: &AppState,
    tenant_id: TenantId,
    customer_id: Option<common_domain::ids::CustomerId>,
    metrics: &[BillableMetric],
    timezone_history: &TimezoneHistory,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<Usage, Problem> {
    let usage = fetch_usage_for_metrics(
        state,
        &tenant_id,
        customer_id.as_ref(),
        metrics,
        UsagePeriod {
            start: from,
            end: to,
        },
    )
    .await?;
    let reading = UsageResponse {
        period_start: timezone_history.day_of(from.and_utc()),
        period_end: timezone_history.day_of(to.and_utc()),
        usage,
        computed_at: None,
        totals: None,
        projected_totals: None,
        unpriced: false,
    };
    render(
        state,
        tenant_id,
        &reading,
        ApiDateTime::utc(from),
        ApiDateTime::utc(to),
    )
    .await
}

/// The metrics a tenant-wide or customer read covers: the one named, else the live ones.
async fn metrics_read(
    state: &AppState,
    tenant_id: TenantId,
    metric: Option<&str>,
) -> Result<Vec<BillableMetric>, Problem> {
    match metric {
        Some(raw) => Ok(vec![named_metric(state, tenant_id, raw).await?]),
        None => Ok(state.store.list_active_billable_metrics(tenant_id).await?),
    }
}

// ── Customers ───────────────────────────────────────────────────────

/// Get a customer's usage
///
/// Its usage of each live metric (or of `metric`) over `[from, to)`, across its subscriptions,
/// split by the metric's dimensions; 366 days at most. Counts towards the usage reads' rate limit.
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/usage",
    params(
        ("id_or_external_id" = String, Path, description = "Customer id, or its external id"),
        UsageQuery,
    ),
    responses(
        (status = 200, description = "The customer's usage by metric", body = Usage),
        (status = 404, description = "The customer is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A parameter is refused: an unknown metric, a range ending before it starts or longer than 366 days…", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many usage reads", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_customer_usage(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Usage>, Problem> {
    crate::rate_limit::rate_limit_usage_costs(&state, &auth).await?;
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let (from, to) = usage_range(&query.from, &query.to)?;
    let metrics = metrics_read(&state, auth.tenant_id, query.metric.as_deref()).await?;
    Ok(Json(
        usage_over(
            &state,
            auth.tenant_id,
            Some(customer.id),
            &metrics,
            &TimezoneHistory::UTC,
            from,
            to,
        )
        .await?,
    ))
}

/// Get a customer's unattributed usage
///
/// Its usage no subscription bills: while only subscriptions for resources price a metric (none
/// for the customer itself), the events attributed to none of their resources.
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/usage/unattributed",
    params(
        ("id_or_external_id" = String, Path, description = "Customer id, or its external id"),
        UnattributedQuery,
    ),
    responses(
        (status = 200, description = "The usage no subscription bills", body = UnattributedUsage),
        (status = 404, description = "The customer is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A parameter is refused", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many usage reads", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_unattributed_usage(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    Query(query): Query<UnattributedQuery>,
) -> Result<Json<UnattributedUsage>, Problem> {
    crate::rate_limit::rate_limit_usage_costs(&state, &auth).await?;
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    // Unattributed usage belongs to no subscription, so its default month is UTC's.
    let utc = &TimezoneHistory::UTC;
    let (default_from, default_to) = unattributed_default_range(utc.day_of(common_clock::now()));
    let from = match query.from.as_deref() {
        Some(raw) => moment(raw, "from")?,
        None => utc.start_of(default_from).naive_utc(),
    };
    let to = match query.to.as_deref() {
        Some(raw) => moment(raw, "to")?,
        None => utc.start_of(default_to).naive_utc(),
    };
    bounded(from, to, MAX_USAGE_RANGE_DAYS)?;
    let usage = state
        .services
        .unattributed_usage(auth.tenant_id, customer.id, from, to)
        .await
        .map_err(|error| Problem::at("to", error))?;
    let ids = ReferenceIds {
        subscriptions: usage
            .iter()
            .flat_map(|usage| usage.subscription_ids.iter().copied())
            .collect(),
        ..ReferenceIds::default()
    };
    let refs = Refs::load(&state.store, auth.tenant_id, &ids).await?;
    Ok(Json(UnattributedUsage {
        from: ApiDateTime::utc(from),
        to: ApiDateTime::utc(to),
        metrics: usage
            .into_iter()
            .map(|usage| UnattributedMetricUsage {
                metric: MetricRef {
                    id: usage.metric.id,
                    code: usage.metric.catalog_code,
                },
                name: usage.metric.name,
                from: ApiDateTime::utc(usage.from),
                to: ApiDateTime::utc(usage.until),
                quantity: usage.quantity.normalize(),
                subscriptions: usage
                    .subscription_ids
                    .into_iter()
                    .map(|id| refs.subscription(id))
                    .collect(),
            })
            .collect(),
    }))
}

// ── Subscriptions ───────────────────────────────────────────────────

/// Get a subscription's usage
///
/// Usage of each metric it bills over `[from, to)`, the current period by default. For the
/// current period it also carries, in beta, the costs so far and where the period is heading
/// (`projected_quantity`, `projected_costs`, `projected_totals`). That reading, quantities
/// included, is shared for up to 30 seconds (`computed_at`); sending events drops it, but
/// metering takes a few seconds to count them. To poll for events just sent, pass `from` and
/// `to`: a range is read afresh each time. Counts towards the usage reads' rate limit.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/v2/subscriptions/{id_or_external_id}/usage",
    params(
        ("id_or_external_id" = String, Path, description = "Subscription id or external id"),
        SubscriptionUsageQuery,
    ),
    responses(
        (status = 200, description = "The subscription's usage by metric", body = Usage),
        (status = 404, description = "The subscription is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A parameter is refused", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many usage reads", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_subscription_usage(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    Query(query): Query<SubscriptionUsageQuery>,
) -> Result<Json<Usage>, Problem> {
    crate::rate_limit::rate_limit_usage_costs(&state, &auth).await?;
    let subscription_id = ids::subscription_id(&state, auth.tenant_id, &id_or_external_id).await?;
    Ok(Json(
        subscription_usage(
            &state,
            auth.organization_id,
            auth.tenant_id,
            subscription_id,
            &query,
        )
        .await?,
    ))
}

/// A subscription's usage by metric, as `get_subscription_usage` reads it; the caller counts the
/// read towards the usage rate limit.
pub(crate) async fn subscription_usage(
    state: &AppState,
    organization_id: OrganizationId,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    query: &SubscriptionUsageQuery,
) -> Result<Usage, Problem> {
    let metric = match query.metric.as_deref() {
        Some(raw) => Some(named_metric(state, tenant_id, raw).await?.id),
        None => None,
    };

    if query.from.is_none() && query.to.is_none() {
        let current = state
            .subscription_usage
            .try_get_with(
                (tenant_id, subscription_id),
                current_period_usage(state, organization_id, tenant_id, subscription_id),
            )
            .await
            .map_err(|error| Problem::from((*error).clone()))?;
        if current.unpriced {
            state
                .subscription_usage
                .invalidate(&(tenant_id, subscription_id))
                .await;
        }
        let reading = current.only_metric(metric);
        let timezone_history = state
            .store
            .get_subscription(tenant_id, subscription_id)
            .await?
            .timezone_history;
        let (from, to) = (
            instant(&timezone_history, reading.period_start),
            instant(&timezone_history, reading.period_end),
        );
        return render(state, tenant_id, &reading, from, to).await;
    }

    let details = state
        .store
        .get_subscription_details(tenant_id, subscription_id)
        .await?;
    let timezone_history = details.subscription.timezone_history.clone();
    let from = match query.from.as_deref() {
        Some(raw) => moment(raw, "from")?,
        None => timezone_history
            .start_of(details.subscription.current_period_start)
            .naive_utc(),
    };
    let to = match query.to.as_deref() {
        Some(raw) => moment(raw, "to")?,
        None => timezone_history
            .start_of(details.subscription.current_period_end.unwrap_or_else(|| {
                timezone_history.day_of(common_clock::now()) + chrono::Duration::days(1)
            }))
            .naive_utc(),
    };
    bounded(from, to, MAX_USAGE_RANGE_DAYS)?;
    let metrics: Vec<BillableMetric> = details
        .metrics
        .into_iter()
        .filter(|billed| metric.is_none_or(|id| billed.id == id))
        .collect();
    usage_over(
        state,
        tenant_id,
        Some(details.subscription.customer_id),
        &metrics,
        &timezone_history,
        from,
        to,
    )
    .await
}

// ── Tenant ──────────────────────────────────────────────────────────

/// Get the usage summary
///
/// The tenant's usage of each live metric (or of `metric`) over `[from, to)`, all customers
/// together; 366 days at most. Counts towards the usage reads' rate limit.
#[utoipa::path(
    get,
    tag = "Usage",
    path = "/api/v2/usage/summary",
    params(UsageQuery),
    responses(
        (status = 200, description = "The tenant's usage by metric", body = Usage),
        (status = 422, description = "A parameter is refused: a range longer than 366 days…", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many usage reads", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_usage_summary(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Usage>, Problem> {
    crate::rate_limit::rate_limit_usage_costs(&state, &auth).await?;
    let (from, to) = usage_range(&query.from, &query.to)?;
    let metrics = metrics_read(&state, auth.tenant_id, query.metric.as_deref()).await?;
    Ok(Json(
        usage_over(
            &state,
            auth.tenant_id,
            None,
            &metrics,
            &TimezoneHistory::UTC,
            from,
            to,
        )
        .await?,
    ))
}

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(get_customer_usage))
        .routes(routes!(get_unattributed_usage))
        .routes(routes!(get_subscription_usage))
        .routes(routes!(get_usage_summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_a_date_or_a_date_time() {
        assert_eq!(
            moment("2026-12-01", "from").unwrap(),
            TimezoneHistory::UTC
                .start_of(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap())
                .naive_utc()
        );
        assert_eq!(
            moment("2026-12-01T10:00:00+01:00", "from").unwrap(),
            (TimezoneHistory::UTC.start_of(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap())
                + Duration::hours(9))
            .naive_utc()
        );
        assert_eq!(
            moment("yesterday", "from").unwrap_err().errors[0].path,
            "from"
        );
        assert_eq!(
            range("2026-12-02", "2026-12-01").unwrap_err().errors[0].path,
            "to"
        );
        assert!(usage_range("2026-01-01", "2027-01-01").is_ok());
        assert_eq!(
            usage_range("2025-01-01", "2027-01-01").unwrap_err().errors[0].path,
            "to"
        );
    }
}
