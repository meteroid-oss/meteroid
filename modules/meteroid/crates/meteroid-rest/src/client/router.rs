//! The customer's own routes, read with its token: who it is and what it is subscribed to; what
//! it may use is `client::entitlements`. Each reads what v2 reads, rendered by v2, and answers
//! as v2.3.3 did, its errors included (`legacy_errors`).
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::client::mapping;
use crate::client::model::{ClientCustomer, ClientSubscriptionListResponse};
use crate::v2::problem::Problem;
use crate::v2::subscriptions::render;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_store::domain::enums::SubscriptionStatusEnum;
use meteroid_store::repositories::SubscriptionPagesInterface;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::repositories::subscription_pages::SubscriptionPageFilter;

/// Terminal subscriptions (cancelled, completed, aborted) are left out.
const CURRENT_SUBSCRIPTION_STATUSES: [SubscriptionStatusEnum; 4] = [
    SubscriptionStatusEnum::PendingActivation,
    SubscriptionStatusEnum::TrialActive,
    SubscriptionStatusEnum::Active,
    SubscriptionStatusEnum::TrialExpired,
];

/// v2.3.3 listed the newest 100.
const MAX_SUBSCRIPTIONS: usize = 100;

/// Get the customer
///
/// The customer the token was minted for.
#[utoipa::path(
    get,
    tag = "Customer",
    path = "/api/client/v1/customer",
    responses(
        (status = 200, description = "Customer", body = ClientCustomer),
        (status = 401, description = "Missing, invalid or expired token (`TOKEN_EXPIRED`)", body = RestErrorResponse),
        (status = 403, description = "The token does not grant read access", body = RestErrorResponse),
        (status = 404, description = "Customer not found", body = RestErrorResponse),
        (status = 429, description = "Too many requests", body = RestErrorResponse),
    ),
    security(("customer_token" = []))
)]
pub async fn get_customer(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(app_state): State<AppState>,
) -> Result<Json<ClientCustomer>, Problem> {
    let customer = app_state
        .store
        .find_customer_by_id(auth.customer_id, auth.tenant_id)
        .await?;

    Ok(Json(mapping::customer_to_client(customer)))
}

/// List subscriptions
///
/// The customer's current subscriptions, newest first, at most 100; cancelled, completed and
/// aborted ones are left out. Each carries API v2's summary of a subscription beside v2.3.3's
/// fields.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/client/v1/subscriptions",
    responses(
        (status = 200, description = "Customer subscriptions", body = ClientSubscriptionListResponse),
        (status = 401, description = "Missing, invalid or expired token (`TOKEN_EXPIRED`)", body = RestErrorResponse),
        (status = 403, description = "The token does not grant read access", body = RestErrorResponse),
        (status = 429, description = "Too many requests", body = RestErrorResponse),
    ),
    security(("customer_token" = []))
)]
pub async fn list_subscriptions(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(app_state): State<AppState>,
) -> Result<Json<ClientSubscriptionListResponse>, Problem> {
    let listed = app_state
        .store
        .list_subscriptions_after(
            auth.tenant_id,
            SubscriptionPageFilter {
                customer_id: Some(auth.customer_id),
                plan_id: None,
                status: Some(CURRENT_SUBSCRIPTION_STATUSES.to_vec()),
                newest_first: true,
                ..SubscriptionPageFilter::default()
            },
            None,
            MAX_SUBSCRIPTIONS,
        )
        .await?;
    let rows: Vec<_> = listed
        .iter()
        .map(|item| item.subscription.clone())
        .collect();
    let summaries = render::summaries(&app_state, auth.tenant_id, listed).await?;
    Ok(Json(ClientSubscriptionListResponse {
        data: summaries
            .into_iter()
            .zip(rows)
            .map(|(summary, row)| mapping::subscription_to_client(summary, row))
            .collect(),
    }))
}
