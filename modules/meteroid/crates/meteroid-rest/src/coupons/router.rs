use super::AppState;
use axum::Json;
use meteroid_rest_common::extract::{ApiJson, ApiPath, ApiValid};

use axum::Extension;
use axum::extract::State;
use axum::response::IntoResponse;
use common_domain::ids::CouponId;
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_store::domain::coupons::{
    CouponNew, CouponOptions, CouponPatch, CouponShape, CouponStatusPatch,
};
use meteroid_store::repositories::coupons::CouponInterface;

use crate::coupons::mapping;
use crate::coupons::model::*;
use meteroid_app::errors::RestApiError;
use meteroid_rest_common::QueryParams;
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_rest_common::model::{PaginationExt, validate_order_by};

/// A coupon API v1 knows (its own discount); a code giving an offer reads as not found, refused
/// before anything is written.
async fn v1_coupon(
    app_state: &AppState,
    tenant_id: common_domain::ids::TenantId,
    coupon_id: CouponId,
) -> Result<(), RestApiError> {
    let coupon = app_state
        .store
        .get_listed_coupon(tenant_id, coupon_id)
        .await
        .map_err(RestApiError::from)?;
    match coupon.shape() {
        CouponShape::Offer => Err(RestApiError::NotFound),
        CouponShape::Discount | CouponShape::GrantDefinition => Ok(()),
    }
}

// ── List coupons ──────────────────────────────────────────────

/// List coupons
#[utoipa::path(
    get,
    tag = "Coupons",
    path = "/api/v1/coupons",
    params(CouponListRequest),
    responses(
        (status = 200, description = "List of coupons", body = CouponListResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn list_coupons(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    ApiValid(QueryParams(request)): ApiValid<QueryParams<CouponListRequest>>,
    State(app_state): State<AppState>,
) -> Result<impl IntoResponse, RestApiError> {
    let filter = match request.filter {
        Some(CouponFilterEnum::All) | None => meteroid_store::domain::coupons::CouponFilter::ALL,
        Some(CouponFilterEnum::Active) => meteroid_store::domain::coupons::CouponFilter::ACTIVE,
        Some(CouponFilterEnum::Inactive) => meteroid_store::domain::coupons::CouponFilter::INACTIVE,
        Some(CouponFilterEnum::Archived) => meteroid_store::domain::coupons::CouponFilter::ARCHIVED,
    };

    let order_by = validate_order_by(
        &request.order_by,
        &["code", "created_at", "expires_at"],
        "created_at.desc",
    )
    .map_err(RestApiError::InvalidInput)?;

    let res = app_state
        .store
        .list_coupons(
            authorized_state.tenant_id,
            request.pagination.into(),
            request.search.clone(),
            filter,
            Some(order_by),
            None,
            false,
        )
        .await
        .map_err(|e| {
            log::error!("Error handling list_coupons: {e}");
            RestApiError::StoreError
        })?;

    let data: Vec<Coupon> = res
        .items
        .into_iter()
        .filter_map(mapping::coupon_to_rest)
        .collect();

    Ok(Json(CouponListResponse {
        data,
        pagination_meta: request
            .pagination
            .into_response(res.total_pages, res.total_results),
    }))
}

// ── Get coupon ────────────────────────────────────────────────

/// Get coupon details
#[utoipa::path(
    get,
    tag = "Coupons",
    path = "/api/v1/coupons/{coupon_id}",
    params(("coupon_id" = CouponId, Path, description = "Coupon ID")),
    responses(
        (status = 200, description = "Coupon details", body = Coupon),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Coupon not found", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn get_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    ApiPath(coupon_id): ApiPath<CouponId>,
    State(app_state): State<AppState>,
) -> Result<impl IntoResponse, RestApiError> {
    let coupon = app_state
        .store
        .get_listed_coupon(authorized_state.tenant_id, coupon_id)
        .await
        .map_err(|e| {
            log::error!("Error fetching coupon: {e}");
            RestApiError::from(e)
        })?;

    Ok(Json(
        mapping::coupon_to_rest(coupon).ok_or(RestApiError::NotFound)?,
    ))
}

// ── Create coupon ─────────────────────────────────────────────

/// Create a coupon
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v1/coupons",
    request_body(content = CreateCouponRequest, content_type = "application/json"),
    responses(
        (status = 201, description = "Coupon created", body = Coupon),
        (status = 400, description = "Bad request", body = RestErrorResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn create_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiValid(ApiJson(payload)): ApiValid<ApiJson<CreateCouponRequest>>,
) -> Result<impl IntoResponse, RestApiError> {
    let discount = mapping::rest_discount_to_domain(&payload.discount)?;

    let coupon = app_state
        .store
        .create_coupon_with_terms(
            authorized_state.as_actor(),
            CouponNew {
                code: payload.code,
                description: payload.description.unwrap_or_default(),
                tenant_id: authorized_state.tenant_id,
                terms: discount.into(),
                expires_at: payload.expires_at.map(Into::into),
                redemption_limit: payload.redemption_limit,
                recurring_value: payload.recurring_value,
                reusable: payload.reusable,
                plan_ids: payload.plan_ids,
            },
            CouponOptions {
                duration_months: payload.duration_months,
                ..Default::default()
            },
        )
        .await
        .map_err(|e| {
            log::error!("Error creating coupon: {e}");
            RestApiError::from(e)
        })?;

    Ok((
        StatusCode::CREATED,
        Json(mapping::coupon_to_rest(coupon).ok_or(RestApiError::NotFound)?),
    ))
}

// ── Update coupon ─────────────────────────────────────────────

/// Update a coupon
#[utoipa::path(
    patch,
    tag = "Coupons",
    path = "/api/v1/coupons/{coupon_id}",
    params(("coupon_id" = CouponId, Path, description = "Coupon ID")),
    request_body(content = UpdateCouponRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Coupon updated", body = Coupon),
        (status = 400, description = "Bad request", body = RestErrorResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Coupon not found", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn update_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(coupon_id): ApiPath<CouponId>,
    ApiValid(ApiJson(payload)): ApiValid<ApiJson<UpdateCouponRequest>>,
) -> Result<impl IntoResponse, RestApiError> {
    let discount = payload
        .discount
        .as_ref()
        .map(mapping::rest_discount_to_domain)
        .transpose()?;
    let duration_months = match (payload.clear_duration_months, payload.duration_months) {
        (true, Some(_)) => {
            return Err(RestApiError::InvalidInput(
                "a coupon lasts forever or a number of months, not both".to_owned(),
            ));
        }
        (true, None) => Some(None),
        (false, months) => months.map(Some),
    };
    v1_coupon(&app_state, authorized_state.tenant_id, coupon_id).await?;

    let coupon = app_state
        .store
        .update_coupon(
            authorized_state.as_actor(),
            CouponPatch {
                id: coupon_id,
                tenant_id: authorized_state.tenant_id,
                description: payload.description,
                discount,
                plan_ids: payload.plan_ids,
                add_on_ids: None,
                eligibility: None,
                valid_from: None,
                expires_at: None,
                fixed_amounts: None,
                duration_months,
                offer_id: None,
            },
        )
        .await
        .map_err(|e| {
            log::error!("Error updating coupon: {e}");
            RestApiError::from(e)
        })?;

    Ok(Json(
        mapping::coupon_to_rest(coupon).ok_or(RestApiError::NotFound)?,
    ))
}

// ── Archive coupon ────────────────────────────────────────────

/// Archive a coupon
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v1/coupons/{coupon_id}/archive",
    params(("coupon_id" = CouponId, Path, description = "Coupon ID")),
    responses(
        (status = 204, description = "Coupon archived"),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Coupon not found", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn archive_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(coupon_id): ApiPath<CouponId>,
) -> Result<impl IntoResponse, RestApiError> {
    v1_coupon(&app_state, authorized_state.tenant_id, coupon_id).await?;
    app_state
        .store
        .update_coupon_status(
            authorized_state.as_actor(),
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: authorized_state.tenant_id,
                archived_at: Some(Some(common_clock::now().naive_utc())),
                disabled: None,
            },
        )
        .await
        .map_err(|e| {
            log::error!("Error archiving coupon: {e}");
            RestApiError::from(e)
        })
        .map(|_| StatusCode::NO_CONTENT)
}

/// Unarchive a coupon
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v1/coupons/{coupon_id}/unarchive",
    params(("coupon_id" = CouponId, Path, description = "Coupon ID")),
    responses(
        (status = 204, description = "Coupon unarchived"),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Coupon not found", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn unarchive_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(coupon_id): ApiPath<CouponId>,
) -> Result<impl IntoResponse, RestApiError> {
    v1_coupon(&app_state, authorized_state.tenant_id, coupon_id).await?;
    app_state
        .store
        .update_coupon_status(
            authorized_state.as_actor(),
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: authorized_state.tenant_id,
                archived_at: Some(None),
                disabled: None,
            },
        )
        .await
        .map_err(|e| {
            log::error!("Error unarchiving coupon: {e}");
            RestApiError::from(e)
        })
        .map(|_| StatusCode::NO_CONTENT)
}

// ── Disable coupon ────────────────────────────────────────────

/// Disable a coupon
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v1/coupons/{coupon_id}/disable",
    params(("coupon_id" = CouponId, Path, description = "Coupon ID")),
    responses(
        (status = 204, description = "Coupon disabled"),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Coupon not found", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn disable_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(coupon_id): ApiPath<CouponId>,
) -> Result<impl IntoResponse, RestApiError> {
    v1_coupon(&app_state, authorized_state.tenant_id, coupon_id).await?;
    app_state
        .store
        .update_coupon_status(
            authorized_state.as_actor(),
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: authorized_state.tenant_id,
                archived_at: None,
                disabled: Some(true),
            },
        )
        .await
        .map_err(|e| {
            log::error!("Error disabling coupon: {e}");
            RestApiError::from(e)
        })
        .map(|_| StatusCode::NO_CONTENT)
}

// ── Enable coupon ─────────────────────────────────────────────

/// Enable a coupon
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v1/coupons/{coupon_id}/enable",
    params(("coupon_id" = CouponId, Path, description = "Coupon ID")),
    responses(
        (status = 204, description = "Coupon enabled"),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 404, description = "Coupon not found", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn enable_coupon(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(coupon_id): ApiPath<CouponId>,
) -> Result<impl IntoResponse, RestApiError> {
    v1_coupon(&app_state, authorized_state.tenant_id, coupon_id).await?;
    app_state
        .store
        .update_coupon_status(
            authorized_state.as_actor(),
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: authorized_state.tenant_id,
                archived_at: None,
                disabled: Some(false),
            },
        )
        .await
        .map_err(|e| {
            log::error!("Error enabling coupon: {e}");
            RestApiError::from(e)
        })
        .map(|_| StatusCode::NO_CONTENT)
}
