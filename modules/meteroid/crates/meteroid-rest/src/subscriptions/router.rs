use super::AppState;
use axum::Json;
use common_domain::timezone_history::TimezoneHistory;
use meteroid_rest_common::extract::{ApiJson, ApiPath, ApiValid};
use std::str::FromStr;

use axum::{extract::State, response::IntoResponse};

use crate::subscriptions::mapping::{
    domain_to_rest, domain_to_rest_details, pending_events_to_rest, rest_to_domain_create_request,
    rest_to_domain_update_request, scheduled_cancellation_date, with_warnings,
};
use crate::subscriptions::model::{
    Subscription, SubscriptionCreateRequest, SubscriptionDetails, SubscriptionListResponse,
    SubscriptionRequest, SubscriptionUpdateRequest, SubscriptionUpdateResponse,
};
use crate::subscriptions::usage_filter;
use axum::Extension;
use common_domain::ids::{AliasOr, BaseId, CustomerId, SubscriptionId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_app::errors::RestApiError;
use meteroid_rest_common::QueryParams;
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_rest_common::model::{PaginationExt, validate_order_by};
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::subscriptions::{
    CancellationEffectiveAt, SubscriptionInterfaceAuto,
};
use meteroid_store::repositories::{CustomersInterface, PlansInterface, SubscriptionInterface};

/// List subscriptions
///
/// List subscriptions with optional filtering by customer or plan.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/v1/subscriptions",
    params(
        SubscriptionRequest
    ),
    responses(
        (status = 200, description = "List of subscriptions", body = SubscriptionListResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn list_subscriptions(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    ApiValid(QueryParams(request)): ApiValid<QueryParams<SubscriptionRequest>>,
    State(app_state): State<AppState>,
) -> Result<impl IntoResponse, RestApiError> {
    let status_filter = request
        .statuses
        .map(|statuses| statuses.into_iter().filter_map(|s| s.held()).collect());

    let customer_id = match request.customer_id {
        None => None,
        Some(c) => match c {
            // An id naming no customer filters to none, as it always has.
            AliasOr::Id(id) => Some(
                app_state
                    .store
                    .find_customer_by_id_or_alias(AliasOr::Id(id), authorized_state.tenant_id)
                    .await
                    .map_or(id, |customer| customer.id),
            ),
            AliasOr::Alias(alias) => app_state
                .store
                .find_customer_by_alias(alias.clone(), authorized_state.tenant_id)
                .await
                .map_err(|e| {
                    log::warn!(
                        "list_subscriptions: failed to resolve customer alias '{alias}' for tenant {}: {e}",
                        authorized_state.tenant_id.as_uuid()
                    );
                    RestApiError::from(e)
                })
                .map(|c| Some(c.id))?,
        },
    };

    let order_by = validate_order_by(
        &request.order_by,
        &[
            "customer_name",
            "plan_name",
            "mrr_cents",
            "billing_start_date",
            "end_date",
            "status",
            "created_at",
        ],
        "created_at.desc",
    )
    .map_err(RestApiError::InvalidInput)?;

    let res = app_state
        .store
        .list_subscriptions(
            authorized_state.tenant_id,
            customer_id,
            request.plan_id,
            status_filter,
            None,
            vec![],
            Some(order_by),
            request.pagination.into(),
        )
        .await
        .map_err(|e| {
            log::error!("Error handling list_subscriptions: {e}");
            RestApiError::from(e)
        })?;

    let resource_ids: Vec<_> = res.items.iter().filter_map(|s| s.resource_id).collect();
    let filters =
        usage_filter::filters_of(&app_state.store, authorized_state.tenant_id, &resource_ids)
            .await?;
    let subscriptions: Vec<Subscription> = res
        .items
        .into_iter()
        .map(|s| {
            let timezone_history = s.timezone_history.clone();
            domain_to_rest(s).map(|s| usage_filter::with_filter(s, &filters, &timezone_history))
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Json(SubscriptionListResponse {
        data: subscriptions,
        pagination_meta: request
            .pagination
            .into_response(res.total_pages, res.total_results),
    }))
}

/// Get subscription details
///
/// Retrieve detailed information about a subscription including price components and schedules.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/v1/subscriptions/{subscription_id}",
    params(
        ("subscription_id" = SubscriptionId, Path, description = "Subscription ID")
    ),
    responses(
        (status = 200, description = "Details of subscription", body = SubscriptionDetails),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Subscription not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn subscription_details(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(subscription_id): ApiPath<SubscriptionId>,
) -> Result<impl IntoResponse, RestApiError> {
    let res = app_state
        .store
        .get_subscription_details(authorized_state.tenant_id, subscription_id)
        .await
        .map_err(|e| {
            log::error!(
                "subscription_details: failed to fetch subscription {subscription_id}: {e}"
            );
            RestApiError::from(e)
        })?;
    let timezone_history = res.subscription.timezone_history.clone();
    let res = details_to_rest(&app_state, res).await?;
    let res = details_with_filter(&app_state, &authorized_state, res, &timezone_history).await?;
    let warnings = app_state
        .store
        .get_subscription_warnings(authorized_state.tenant_id, subscription_id)
        .await
        .map_err(RestApiError::from)?;

    Ok(Json(with_warnings(res, warnings)))
}

/// Get subscription summary
///
/// Retrieve a subscription without its components, add-ons, coupons and entitlements: the same
/// shape as list items, for callers that only need status and billing dates.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/v1/subscriptions/{subscription_id}/summary",
    params(
        ("subscription_id" = SubscriptionId, Path, description = "Subscription ID")
    ),
    responses(
        (status = 200, description = "Subscription summary", body = Subscription),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Subscription not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn subscription_summary(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(subscription_id): ApiPath<SubscriptionId>,
) -> Result<impl IntoResponse, RestApiError> {
    let res = app_state
        .store
        .get_subscription(authorized_state.tenant_id, subscription_id)
        .await
        .map_err(|e| {
            log::error!(
                "subscription_summary: failed to fetch subscription {subscription_id}: {e}"
            );
            RestApiError::from(e)
        })?;
    let timezone_history = res.timezone_history.clone();
    let res = subscription_with_filter(
        &app_state,
        &authorized_state,
        domain_to_rest(res)?,
        &timezone_history,
    )
    .await?;

    Ok(Json(res))
}

/// Create subscription
///
/// Create a new subscription for a customer with a specific plan.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/v1/subscriptions",
    request_body(content = SubscriptionCreateRequest, content_type = "application/json"),
    responses(
        (status = 201, description = "Subscription successfully created", body = SubscriptionDetails),
        (status = 400, description = "Bad request", body = RestErrorResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn create_subscription(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiValid(ApiJson(payload)): ApiValid<ApiJson<SubscriptionCreateRequest>>,
) -> Result<impl IntoResponse, RestApiError> {
    let id_or_alias: AliasOr<CustomerId> = AliasOr::from_str(payload.customer_id_or_alias.as_str())
        .map_err(|_| RestApiError::InvalidInput("invalid customer_id format".to_string()))?;

    let customer = app_state
        .store
        .find_customer_by_id_or_alias(id_or_alias.clone(), authorized_state.tenant_id)
        .await
        .map_err(|e| {
            log::warn!(
                "create_subscription: failed to resolve customer '{id_or_alias}' for tenant {}: {e}",
                authorized_state.tenant_id.as_uuid()
            );
            RestApiError::from(e)
        })?;
    let resolved_customer_id = customer.id;

    let resolved_coupon_ids = match payload.coupon_codes.as_ref() {
        Some(codes) if !codes.is_empty() => Some(
            app_state
                .store
                .resolve_coupon_codes(authorized_state.tenant_id, codes)
                .await
                .map_err(RestApiError::from)?,
        ),
        _ => None,
    };

    let resolved_plan_version = app_state
        .store
        .resolve_published_version_id(payload.plan_id, payload.version, authorized_state.tenant_id)
        .await
        .map_err(|e| {
            log::error!(
                "create_subscription: failed to resolve published version for plan {} (version {:?}): {e}",
                payload.plan_id,
                payload.version
            );
            RestApiError::from(e)
        })?;

    let usage_filter = payload.usage_filter.clone();
    let asked_resource_id = payload.resource_id;
    let mut create = rest_to_domain_create_request(
        resolved_plan_version,
        resolved_customer_id,
        resolved_coupon_ids,
        asked_resource_id,
        payload,
    )?;
    meteroid_app::features::check_subscription_starts(
        app_state.feature_resolver.as_ref(),
        authorized_state.organization_id,
        authorized_state.tenant_id,
        [meteroid_app::features::StartToCheck {
            subscription: &create.subscription,
            timezone_history: customer.timezone_history,
        }],
    )
    .await
    .map_err(RestApiError::InvalidInput)?;
    app_state
        .credit_policy
        .ensure_credit_pricing(
            authorized_state.organization_id,
            authorized_state.tenant_id,
            create.price_components.as_ref().is_some_and(|components| {
                components
                    .extra_components
                    .iter()
                    .any(|e| e.product_ref.creates_credit_product())
            }),
        )
        .await?;
    if let Some(filter) = usage_filter.as_ref() {
        create.subscription.resource_id = Some(
            usage_filter::create_filter_resource(
                &app_state.services,
                &app_state.store,
                authorized_state.tenant_id,
                &create,
                filter,
                asked_resource_id,
            )
            .await?,
        );
    }

    let created = app_state
        .services
        .insert_subscription(authorized_state.as_actor(), create, authorized_state.tenant_id)
        .await
        .map_err(|e| {
            log::error!(
                "create_subscription: failed to insert subscription for customer {resolved_customer_id}: {e}"
            );
            RestApiError::from(e)
        })?;
    if let Err(error) = app_state
        .services
        .mark_sold_via(authorized_state.tenant_id, &[created.id], "API")
        .await
    {
        log::warn!(
            "subscription {} sold via the API not recorded: {error:?}",
            created.id
        );
    }

    let res = app_state
        .store
        .get_subscription_details(authorized_state.tenant_id, created.id)
        .await
        .map_err(|e| {
            log::error!(
                "create_subscription: failed to fetch created subscription {}: {e}",
                created.id
            );
            RestApiError::from(e)
        })?;
    let timezone_history = res.subscription.timezone_history.clone();
    let res = details_to_rest(&app_state, res).await?;
    let res = details_with_filter(&app_state, &authorized_state, res, &timezone_history).await?;
    let res = SubscriptionDetails {
        warnings: created.warnings,
        metrics_not_attributed: created
            .metrics_not_attributed
            .into_iter()
            .map(|m| m.code)
            .collect(),
        ..res
    };

    Ok((StatusCode::CREATED, Json(res)))
}

/// Cancel subscription
///
/// Cancel a subscription either immediately or at the end of the billing period.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/v1/subscriptions/{subscription_id}/cancel",
    params(
        ("subscription_id" = SubscriptionId, Path, description = "Subscription ID", example = "sub_123"),
    ),
    request_body = super::model::CancelSubscriptionRequest,
    responses(
        (status = 200, description = "Subscription canceled", body = super::model::CancelSubscriptionResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Subscription not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn cancel_subscription(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(subscription_id): ApiPath<SubscriptionId>,
    ApiValid(ApiJson(request)): ApiValid<ApiJson<super::model::CancelSubscriptionRequest>>,
) -> Result<impl IntoResponse, RestApiError> {
    let subscription = app_state
        .services
        .cancel_subscription(
            authorized_state.as_actor(),
            subscription_id,
            authorized_state.tenant_id,
            request.reason.clone(),
            request
                .effective_date
                .map(CancellationEffectiveAt::Date)
                .unwrap_or(CancellationEffectiveAt::EndOfBillingPeriod),
        )
        .await
        .map_err(|e| {
            log::error!(
                "cancel_subscription: failed to cancel subscription {subscription_id}: {e}"
            );
            RestApiError::from(e)
        })?;

    // The cancellation is committed: failing to read it back must not fail the request.
    let pending_events = app_state
        .store
        .get_subscription_details(authorized_state.tenant_id, subscription_id)
        .await
        .map(|details| pending_events_to_rest(details.pending_events))
        .unwrap_or_else(|e| {
            log::error!(
                "cancel_subscription: failed to read pending events of {subscription_id}: {e}"
            );
            Vec::new()
        });
    let scheduled_cancellation_date = scheduled_cancellation_date(&pending_events);

    let timezone_history = subscription.timezone_history.clone();
    let subscription = subscription_with_filter(
        &app_state,
        &authorized_state,
        domain_to_rest(subscription)?,
        &timezone_history,
    )
    .await?;
    Ok(Json(super::model::CancelSubscriptionResponse {
        subscription,
        pending_events,
        scheduled_cancellation_date,
    }))
}

/// Update subscription
///
/// Update subscription settings like payment configuration, billing options, etc.
#[utoipa::path(
    patch,
    tag = "Subscriptions",
    path = "/api/v1/subscriptions/{subscription_id}",
    params(
        ("subscription_id" = SubscriptionId, Path, description = "Subscription ID"),
    ),
    request_body = SubscriptionUpdateRequest,
    responses(
        (status = 200, description = "Subscription updated", body = SubscriptionUpdateResponse),
        (status = 400, description = "Bad request", body = RestErrorResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Subscription not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn update_subscription(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(subscription_id): ApiPath<SubscriptionId>,
    ApiValid(ApiJson(request)): ApiValid<ApiJson<SubscriptionUpdateRequest>>,
) -> Result<impl IntoResponse, RestApiError> {
    let request = match request.usage_filter.clone() {
        None => request,
        Some(filter) => {
            let current = app_state
                .store
                .get_subscription(authorized_state.tenant_id, subscription_id)
                .await
                .map_err(RestApiError::from)?;
            let resource_id = usage_filter::update_resource(
                &app_state.store,
                authorized_state.tenant_id,
                &current,
                filter.as_ref(),
                request.resource_id,
            )
            .await?;
            SubscriptionUpdateRequest {
                resource_id,
                usage_filter: None,
                ..request
            }
        }
    };
    let patch = rest_to_domain_update_request(subscription_id, request)?;

    app_state
        .store
        .patch_subscription(
            authorized_state.tenant_id,
            patch,
            authorized_state.as_actor(),
        )
        .await
        .map_err(|e| {
            log::error!("update_subscription: failed to patch subscription {subscription_id}: {e}");
            RestApiError::from(e)
        })?;

    let details = app_state
        .store
        .get_subscription_details(authorized_state.tenant_id, subscription_id)
        .await
        .map_err(|e| {
            log::error!(
                "update_subscription: failed to fetch updated subscription {subscription_id}: {e}"
            );
            RestApiError::from(e)
        })?;
    let timezone_history = details.subscription.timezone_history.clone();
    let details = details_to_rest(&app_state, details).await?;
    let details =
        details_with_filter(&app_state, &authorized_state, details, &timezone_history).await?;
    let warnings = app_state
        .store
        .get_subscription_warnings(authorized_state.tenant_id, subscription_id)
        .await
        .map_err(RestApiError::from)?;

    Ok(Json(SubscriptionUpdateResponse {
        subscription: with_warnings(details, warnings),
    }))
}

/// The subscription as the API answers it, with its hosted checkout when it awaits one.
async fn details_to_rest(
    app_state: &AppState,
    details: meteroid_domain::SubscriptionDetails,
) -> Result<SubscriptionDetails, RestApiError> {
    let checkout_url = app_state
        .store
        .pending_checkout_url(&details.subscription)
        .await
        .map_err(RestApiError::from)?;
    domain_to_rest_details(details, checkout_url)
}

async fn subscription_with_filter(
    app_state: &AppState,
    authorized_state: &AuthorizedAsTenant,
    subscription: Subscription,
    timezone_history: &TimezoneHistory,
) -> Result<Subscription, RestApiError> {
    let resource_ids: Vec<_> = subscription.resource_id.into_iter().collect();
    let filters =
        usage_filter::filters_of(&app_state.store, authorized_state.tenant_id, &resource_ids)
            .await?;
    Ok(usage_filter::with_filter(
        subscription,
        &filters,
        timezone_history,
    ))
}

async fn details_with_filter(
    app_state: &AppState,
    authorized_state: &AuthorizedAsTenant,
    details: SubscriptionDetails,
    timezone_history: &TimezoneHistory,
) -> Result<SubscriptionDetails, RestApiError> {
    let resource_ids: Vec<_> = details.resource_id.into_iter().collect();
    let filters =
        usage_filter::filters_of(&app_state.store, authorized_state.tenant_id, &resource_ids)
            .await?;
    Ok(usage_filter::details_with_filter(
        details,
        &filters,
        timezone_history,
    ))
}
