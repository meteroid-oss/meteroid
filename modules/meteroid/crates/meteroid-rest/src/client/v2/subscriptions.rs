use super::model::{ClientSubscription, ClientSubscriptionList};
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::pagination::{Cursor, ListQuery, Order, keyset};
use crate::v2::problem::Problem;
use crate::v2::subscriptions::model::{PortalActions, SubscriptionStatus};
use crate::v2::subscriptions::render;
use crate::v2::usage::{SubscriptionUsageQuery, Usage, subscription_usage};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::{BaseId, SubscriptionId};
use meteroid_app::errors::RestApiError;
use meteroid_domain::enums::SubscriptionStatusEnum;
use meteroid_store::repositories::SubscriptionPagesInterface;
use meteroid_store::repositories::TenantInterface;
use meteroid_store::repositories::subscription_pages::SubscriptionPageFilter;
use meteroid_store::repositories::subscriptions::SubscriptionInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use serde::Deserialize;
use utoipa::IntoParams;

const LIST: &str = "client_subscriptions";

/// Not cancelled, completed nor aborted.
const CURRENT: [SubscriptionStatusEnum; 4] = [
    SubscriptionStatusEnum::PendingActivation,
    SubscriptionStatusEnum::TrialActive,
    SubscriptionStatusEnum::Active,
    SubscriptionStatusEnum::TrialExpired,
];

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct SubscriptionListQuery {
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`.
    pub order: Option<Order>,
    /// Only those in one of these statuses, repeated for several; the current ones (not
    /// `cancelled`, `completed` nor `aborted`) by default.
    #[param(style = Form, explode)]
    pub status: Option<Vec<SubscriptionStatus>>,
}

/// List subscriptions
///
/// The customer's subscriptions, newest first, paged by cursor; the current ones unless `status`
/// names others.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/client/v2/subscriptions",
    operation_id = "list_subscriptions",
    params(SubscriptionListQuery),
    responses(
        (status = 200, description = "A page of subscriptions", body = ClientSubscriptionList),
        (status = 422, description = "A parameter is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn list_subscriptions(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Query(query): Query<SubscriptionListQuery>,
) -> Result<Json<ClientSubscriptionList>, Problem> {
    let page = ListQuery::new(query.limit, query.after.clone(), query.order);
    let limit = page.limit()?;
    let cursor = page.cursor(LIST)?;
    let status = query.status.map_or_else(
        || CURRENT.to_vec(),
        |statuses| statuses.into_iter().map(Into::into).collect(),
    );
    let items = state
        .store
        .list_subscriptions_after(
            auth.tenant_id,
            SubscriptionPageFilter {
                customer_id: Some(auth.customer_id),
                status: Some(status),
                newest_first: page.newest_first(),
                ..SubscriptionPageFilter::default()
            },
            cursor.map(|Cursor(after)| SubscriptionId::from(after)),
            limit + 1,
        )
        .await?;
    let paged = keyset(items, limit, LIST, |item| item.subscription.id.as_uuid());
    let names: Vec<String> = paged
        .data
        .iter()
        .map(|item| item.subscription.plan_name.clone())
        .collect();
    let summaries = render::summaries(&state, auth.tenant_id, paged.data).await?;
    Ok(Json(ClientSubscriptionList {
        data: summaries
            .into_iter()
            .zip(names)
            .map(|(summary, name)| ClientSubscription::summary(summary, name))
            .collect(),
        next_cursor: paged.next_cursor,
        has_more: paged.has_more,
    }))
}

/// Get a subscription
///
/// With its quantities, add-ons, schedule and cancellation, and what the customer may change
/// themselves (`actions`), as its portal policy allows.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/client/v2/subscriptions/{id}",
    operation_id = "get_subscription",
    params(("id" = String, Path, description = "Subscription id")),
    responses(
        (status = 200, description = "The subscription", body = ClientSubscription),
        (status = 404, description = "Not one of the customer's subscriptions", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn get_subscription(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ClientSubscription>, Problem> {
    let id: SubscriptionId = ids::plain_id(&id, "subscription")?;
    let not_found = || Problem::not_found(format!("subscription {id}"));
    let listed = state
        .store
        .get_listed_subscription(auth.tenant_id, id)
        .await
        .map_err(|_| not_found())?;
    if listed.subscription.customer_id != auth.customer_id {
        return Err(not_found());
    }
    let plan_name = listed.subscription.plan_name.clone();
    let details = state
        .store
        .get_subscription_details(auth.tenant_id, id)
        .await?;
    let subscription = render::detailed(&state, auth.tenant_id, listed, &details).await?;
    let policy = state
        .portal_policies
        .of(auth.tenant_id, id)
        .await
        .map_err(RestApiError::from)?;
    Ok(Json(ClientSubscription::whole(
        subscription,
        plan_name,
        PortalActions::of(policy.actions()),
    )))
}

/// Get a subscription's usage
///
/// Usage of each metric it bills over `[from, to)`, the current period by default, as API v2's
/// `GET /api/v2/subscriptions/{id}/usage` reads it. Counts towards the usage reads' rate limit.
#[utoipa::path(
    get,
    tag = "Subscriptions",
    path = "/api/client/v2/subscriptions/{id}/usage",
    operation_id = "get_subscription_usage",
    params(
        ("id" = String, Path, description = "Subscription id"),
        SubscriptionUsageQuery,
    ),
    responses(
        (status = 200, description = "The subscription's usage by metric", body = Usage),
        (status = 404, description = "Not one of the customer's subscriptions", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A parameter is refused", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many usage reads", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn get_subscription_usage(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SubscriptionUsageQuery>,
) -> Result<Json<Usage>, Problem> {
    let id: SubscriptionId = ids::plain_id(&id, "subscription")?;
    let not_found = || Problem::not_found(format!("subscription {id}"));
    let subscription = state
        .store
        .get_subscription(auth.tenant_id, id)
        .await
        .map_err(|_| not_found())?;
    if subscription.customer_id != auth.customer_id {
        return Err(not_found());
    }
    let organization_id = state
        .store
        .find_tenant_by_id(auth.tenant_id)
        .await?
        .organization
        .id;
    crate::rate_limit::rate_limit_usage_costs_of(
        &state,
        organization_id,
        auth.tenant_id,
        auth.tenant_env.clone(),
    )
    .await?;
    Ok(Json(
        subscription_usage(&state, organization_id, auth.tenant_id, id, &query).await?,
    ))
}
