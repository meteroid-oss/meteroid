use super::model::{
    CustomerUsageQuery, GroupedUsage, MetricUsage, SubscriptionUsageQuery, UnattributedMetricUsage,
    UnattributedUsageQuery, UnattributedUsageResponse, UsageResponse, UsageSummaryQuery,
    projected_totals, sum_costs,
};
use crate::AppState;
use crate::rate_limit::rate_limit_usage_costs;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use chrono::NaiveDate;
use common_domain::ids::{
    AliasOr, BillableMetricId, CustomerId, OrganizationId, SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_app::errors::RestApiError;
use meteroid_domain::usage_costs::MetricProjection;
use meteroid_domain::{BillableMetric, Period, UsagePeriod, unattributed_default_range};
use meteroid_rest_common::QueryParams;
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_rest_common::extract::{ApiPath, ApiValid};
use meteroid_store::repositories::CustomersInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use rust_decimal::Decimal;

/// Get customer usage
///
/// Retrieve aggregated usage data for a customer over a specified period.
#[utoipa::path(
    get,
    tag = "Usage",
    path = "/api/v1/usage/customer/{customer_id}",
    params(
        ("customer_id" = String, Path, description = "Customer ID or alias"),
        CustomerUsageQuery,
    ),
    responses(
        (status = 200, description = "Customer usage data", body = UsageResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Customer not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn get_customer_usage(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiValid(ApiPath(customer_id_or_alias)): ApiValid<ApiPath<AliasOr<CustomerId>>>,
    ApiValid(QueryParams(query)): ApiValid<QueryParams<CustomerUsageQuery>>,
) -> Result<impl IntoResponse, RestApiError> {
    bounded(query.start_date, query.end_date)?;
    rate_limit_usage_costs(&app_state, &authorized_state).await?;
    let customer = app_state
        .store
        .find_customer_by_id_or_alias(customer_id_or_alias, authorized_state.tenant_id)
        .await
        .map_err(|e| {
            log::error!("Error resolving customer: {e}");
            RestApiError::from(e)
        })?;

    let metrics = load_metrics(&app_state, authorized_state.tenant_id, query.metric_id).await?;

    let period = UsagePeriod::of(
        &customer.timezone_history,
        &Period {
            start: query.start_date,
            end: query.end_date,
        },
    );

    let usage = fetch_usage_for_metrics(
        &app_state,
        &authorized_state.tenant_id,
        Some(&customer.id),
        &metrics,
        period,
    )
    .await?;

    Ok(Json(UsageResponse {
        period_start: query.start_date,
        period_end: query.end_date,
        usage,
        computed_at: None,
        totals: None,
        projected_totals: None,
        unpriced: false,
    }))
}

/// Get unattributed usage
///
/// Retrieve a customer's usage that no subscription bills. A subscription for a resource bills
/// the events attributed to its resource, and a subscription for the customer the rest; while
/// only subscriptions for resources price a metric, the events attributed to none of their
/// resources are kept and reported here instead of being billed.
#[utoipa::path(
    get,
    tag = "Usage",
    path = "/api/v1/usage/customer/{customer_id}/unattributed",
    params(
        ("customer_id" = String, Path, description = "Customer ID or alias"),
        UnattributedUsageQuery,
    ),
    responses(
        (status = 200, description = "Unattributed usage", body = UnattributedUsageResponse),
        (status = 400, description = "Bad request", body = RestErrorResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Customer not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn get_unattributed_usage(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiValid(ApiPath(customer_id_or_alias)): ApiValid<ApiPath<AliasOr<CustomerId>>>,
    ApiValid(QueryParams(query)): ApiValid<QueryParams<UnattributedUsageQuery>>,
) -> Result<impl IntoResponse, RestApiError> {
    let customer = app_state
        .store
        .find_customer_by_id_or_alias(customer_id_or_alias, authorized_state.tenant_id)
        .await
        .map_err(RestApiError::from)?;
    let timezone_history = customer.timezone_history.clone();
    let (default_start, default_end) =
        unattributed_default_range(timezone_history.day_of(common_clock::now()));
    let period_start = query.start_date.unwrap_or(default_start);
    let period_end = query.end_date.unwrap_or(default_end);
    bounded(period_start, period_end)?;
    rate_limit_usage_costs(&app_state, &authorized_state).await?;

    let usage = app_state
        .services
        .unattributed_usage(
            authorized_state.tenant_id,
            customer.id,
            timezone_history.start_of(period_start).naive_utc(),
            timezone_history.start_of(period_end).naive_utc(),
        )
        .await
        .map_err(RestApiError::from)?;

    Ok(Json(UnattributedUsageResponse {
        period_start,
        period_end,
        usage: usage
            .into_iter()
            .map(|usage| UnattributedMetricUsage {
                metric_id: usage.metric.id,
                metric_name: usage.metric.name,
                metric_code: usage.metric.code,
                from: ApiDateTime::utc(usage.from),
                until: ApiDateTime::utc(usage.until),
                total_value: usage.quantity,
            })
            .collect(),
    }))
}

/// Get subscription usage
///
/// Retrieve aggregated usage data for a subscription's usage-based components.
/// If start_date/end_date are omitted, defaults to the current billing period, and the response
/// then carries the running total (beta): what each metric's usage adds so far to the next invoice,
/// and what they add up to, before discounts and credits. That reading is shared for up to 30
/// seconds (see `computed_at`). Counts towards the usage reads' rate limit.
#[utoipa::path(
    get,
    tag = "Usage",
    path = "/api/v1/usage/subscription/{subscription_id}",
    params(
        ("subscription_id" = SubscriptionId, Path, description = "Subscription ID"),
        SubscriptionUsageQuery,
    ),
    responses(
        (status = 200, description = "Subscription usage data", body = UsageResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Subscription not found", body = RestErrorResponse),
        (status = 429, description = "Too many usage reads", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn get_subscription_usage(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(subscription_id): ApiPath<SubscriptionId>,
    ApiValid(QueryParams(query)): ApiValid<QueryParams<SubscriptionUsageQuery>>,
) -> Result<impl IntoResponse, RestApiError> {
    rate_limit_usage_costs(&app_state, &authorized_state).await?;
    let tenant_id = authorized_state.tenant_id;
    if query.start_date.is_none() && query.end_date.is_none() {
        let current = app_state
            .subscription_usage
            .try_get_with(
                (tenant_id, subscription_id),
                current_period_usage(
                    &app_state,
                    authorized_state.organization_id,
                    tenant_id,
                    subscription_id,
                ),
            )
            .await
            .map_err(|e| (*e).clone())?;
        if current.unpriced {
            app_state
                .subscription_usage
                .invalidate(&(tenant_id, subscription_id))
                .await;
        }
        return Ok(Json(current.only_metric(query.metric_id)));
    }

    let details = app_state
        .store
        .get_subscription_details(authorized_state.tenant_id, subscription_id)
        .await
        .map_err(|e| {
            log::error!("Error fetching subscription details for usage: {e}");
            RestApiError::from(e)
        })?;

    let timezone_history = details.subscription.timezone_history.clone();
    let period_start = query
        .start_date
        .unwrap_or(details.subscription.current_period_start);
    let period_end = query.end_date.unwrap_or_else(|| {
        details.subscription.current_period_end.unwrap_or_else(|| {
            timezone_history.day_of(common_clock::now()) + chrono::Duration::days(1)
        })
    });
    bounded(period_start, period_end)?;

    // Filter subscription metrics by optional metric_id
    let metrics: Vec<BillableMetric> = match query.metric_id {
        Some(mid) => details
            .metrics
            .into_iter()
            .filter(|m| m.id == mid)
            .collect(),
        None => details.metrics,
    };

    let period = UsagePeriod::of(
        &timezone_history,
        &Period {
            start: period_start,
            end: period_end,
        },
    );

    let usage = fetch_usage_for_metrics(
        &app_state,
        &authorized_state.tenant_id,
        Some(&details.subscription.customer_id),
        &metrics,
        period,
    )
    .await?;

    Ok(Json(UsageResponse {
        period_start,
        period_end,
        usage,
        computed_at: None,
        totals: None,
        projected_totals: None,
        unpriced: false,
    }))
}

/// Get usage summary
///
/// Retrieve aggregated usage data across all customers for the tenant.
#[utoipa::path(
    get,
    tag = "Usage",
    path = "/api/v1/usage/summary",
    params(
        UsageSummaryQuery,
    ),
    responses(
        (status = 200, description = "Usage summary", body = UsageResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn get_usage_summary(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiValid(QueryParams(query)): ApiValid<QueryParams<UsageSummaryQuery>>,
) -> Result<impl IntoResponse, RestApiError> {
    bounded(query.start_date, query.end_date)?;
    rate_limit_usage_costs(&app_state, &authorized_state).await?;
    let metrics = load_metrics(&app_state, authorized_state.tenant_id, query.metric_id).await?;

    // Across customers: UTC days.
    let period = UsagePeriod::of(
        &common_domain::timezone_history::TimezoneHistory::UTC,
        &Period {
            start: query.start_date,
            end: query.end_date,
        },
    );

    let usage = fetch_usage_for_metrics(
        &app_state,
        &authorized_state.tenant_id,
        None,
        &metrics,
        period,
    )
    .await?;

    Ok(Json(UsageResponse {
        period_start: query.start_date,
        period_end: query.end_date,
        usage,
        computed_at: None,
        totals: None,
        projected_totals: None,
        unpriced: false,
    }))
}

/// The longest range a usage read covers, as API v2 bounds it.
const MAX_RANGE_DAYS: i64 = 366;

fn bounded(start: NaiveDate, end: NaiveDate) -> Result<(), RestApiError> {
    if end < start {
        return Err(RestApiError::InvalidInput(
            "end_date must not be before start_date".to_string(),
        ));
    }
    if (end - start).num_days() > MAX_RANGE_DAYS {
        return Err(RestApiError::InvalidInput(format!(
            "A usage read covers {MAX_RANGE_DAYS} days at most"
        )));
    }
    Ok(())
}

async fn load_metrics(
    app_state: &AppState,
    tenant_id: common_domain::ids::TenantId,
    metric_id: Option<BillableMetricId>,
) -> Result<Vec<BillableMetric>, RestApiError> {
    match metric_id {
        Some(id) => {
            let metric = app_state
                .store
                .find_billable_metric_by_id(id, tenant_id)
                .await
                .map_err(|e| {
                    log::error!("Error loading metric {id}: {e}");
                    RestApiError::from(e)
                })?;
            Ok(vec![metric])
        }
        None => app_state
            .store
            .list_active_billable_metrics(tenant_id)
            .await
            .map_err(|e| {
                log::error!("Error listing metrics: {e}");
                RestApiError::from(e)
            }),
    }
}

/// Each metric's usage over `period`, the customer's or the tenant's; API v2 reads it too.
pub(crate) async fn fetch_usage_for_metrics(
    app_state: &AppState,
    tenant_id: &common_domain::ids::TenantId,
    customer_id: Option<&CustomerId>,
    metrics: &[BillableMetric],
    period: UsagePeriod,
) -> Result<Vec<MetricUsage>, RestApiError> {
    let mut usage_items = Vec::with_capacity(metrics.len());

    for metric in metrics {
        let usage_data = app_state
            .services
            .usage_clients()
            .fetch_usage_summary(tenant_id, customer_id, metric, period.clone())
            .await
            .map_err(|e| {
                log::error!("Error fetching usage for metric {}: {e}", metric.id);
                RestApiError::from(e)
            })?;

        let total_value = usage_data
            .data
            .iter()
            .fold(Decimal::ZERO, |acc, g| acc + g.value);

        let grouped_usage = usage_data
            .data
            .into_iter()
            .map(|g| GroupedUsage {
                value: g.value,
                dimensions: g.dimensions,
            })
            .collect();

        usage_items.push(MetricUsage {
            metric_id: metric.id,
            metric_name: metric.name.clone(),
            metric_code: metric.code.clone(),
            total_value,
            grouped_usage,
            costs: None,
            projected_value: None,
            projected_costs: None,
        });
    }

    Ok(usage_items)
}

/// The subscription's usage over its current period with its running costs; API v2 reads it
/// too, through the same cache.
pub(crate) async fn current_period_usage(
    app_state: &AppState,
    organization_id: OrganizationId,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> Result<std::sync::Arc<UsageResponse>, RestApiError> {
    let details = app_state
        .store
        .get_subscription_details(tenant_id, subscription_id)
        .await
        .map_err(RestApiError::from)?;
    let timezone_history = details.subscription.timezone_history.clone();
    let days = Period {
        start: details.subscription.current_period_start,
        end: details.subscription.current_period_end.unwrap_or_else(|| {
            timezone_history.day_of(common_clock::now()) + chrono::Duration::days(1)
        }),
    };
    let period = UsagePeriod::of(&timezone_history, &days);

    // Usage is still served when pricing it fails; the reading then carries no costs.
    let running = app_state
        .usage_costs
        .running_total(&app_state.services, organization_id, &details)
        .await
        .inspect_err(|e| {
            log::warn!("Running total of subscription {subscription_id} not computed: {e:?}")
        });
    let unpriced = running.is_err();
    let running = running.ok().flatten();

    // Metrics a plan change removed are still billed by the next invoice, so listed too.
    let mut metrics = details.metrics.clone();
    for priced in running.iter().flat_map(|running| &running.metrics) {
        if !metrics.iter().any(|metric| metric.id == priced.metric.id) {
            metrics.push(priced.metric.clone());
        }
    }
    let mut usage = fetch_usage_for_metrics(
        app_state,
        &tenant_id,
        Some(&details.subscription.customer_id),
        &metrics,
        period,
    )
    .await?;

    let Some(running) = running else {
        return Ok(std::sync::Arc::new(UsageResponse {
            period_start: days.start,
            period_end: days.end,
            usage,
            computed_at: None,
            totals: None,
            projected_totals: None,
            unpriced,
        }));
    };
    for metric in &mut usage {
        let priced = running
            .metrics
            .iter()
            .find(|priced| priced.metric.id == metric.metric_id);
        metric.costs = Some(
            priced
                .map(|priced| priced.costs.iter().cloned().map(Into::into).collect())
                .unwrap_or_default(),
        );
        // A metric no window prices bills nothing: it stays as it is.
        let projected = match priced {
            Some(priced) => priced.projected.clone(),
            None => Some(MetricProjection {
                quantity: None,
                costs: Vec::new(),
            }),
        };
        if let Some(projected) = projected {
            metric.projected_value = Some(projected.quantity.unwrap_or(metric.total_value));
            metric.projected_costs = Some(projected.costs.into_iter().map(Into::into).collect());
        }
    }
    let totals = sum_costs(
        usage
            .iter()
            .flat_map(|metric| metric.costs.iter().flatten()),
    );
    let projected_totals = projected_totals(&usage);
    Ok(std::sync::Arc::new(UsageResponse {
        period_start: days.start,
        period_end: days.end,
        usage,
        computed_at: Some(ApiDateTime::utc(running.computed_at)),
        totals: Some(totals),
        projected_totals,
        unpriced: false,
    }))
}
