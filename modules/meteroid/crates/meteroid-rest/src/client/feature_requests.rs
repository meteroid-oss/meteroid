//! The token's customer asking for features from inside the tenant's app, and the answers so far.
//! The operator's internal note never shows here.
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::v2::extract::Body;
use crate::v2::feature_requests::{
    CreateFeatureRequestItem, FeatureRequestItem, FeatureRequestStatus, item_reference_ids,
    requested_items,
};
use crate::v2::problem::Problem;
use crate::v2::refs::{ReferenceIds, Refs};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::actor::Actor;
use common_domain::ids::{FeatureRequestId, SubscriptionId};
use http::StatusCode;
use meteroid_domain::feature_requests::{
    FeatureRequest, FeatureRequestListFilter, FeatureRequestNew, FeatureRequestSource,
};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::FeatureRequestsInterface;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The newest requests a customer reads.
const MAX_LISTED: u32 = 50;

/// A request as its customer reads it: what was asked, and the answer once given.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = ClientFeatureRequest)]
pub struct ClientFeatureRequest {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: FeatureRequestId,
    pub status: FeatureRequestStatus,
    pub message: String,
    pub items: Vec<FeatureRequestItem>,
    /// What the team wrote back, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<ApiDateTime>,
    pub created_at: ApiDateTime,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = ClientFeatureRequestList)]
pub struct ClientFeatureRequestList {
    /// Newest first, at most 50.
    pub data: Vec<ClientFeatureRequest>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
#[schema(as = ClientCreateFeatureRequest)]
pub struct ClientCreateFeatureRequest {
    /// 1 to 20 things asked for, each once: a feature (access with no `value`, a limit, a
    /// decimal or `unlimited`, or a value), a plan, an add-on or a product; a trial with
    /// `trial_days`.
    pub items: Vec<CreateFeatureRequestItem>,
    #[serde(default)]
    pub message: Option<String>,
    /// Who asked, in your app (an email or a name).
    #[serde(default)]
    pub requested_by: Option<String>,
    /// One of the customer's subscriptions the request is about, by id.
    #[serde(default)]
    pub subscription: Option<String>,
}

async fn render(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    requests: Vec<FeatureRequest>,
) -> Result<Vec<ClientFeatureRequest>, Problem> {
    let ids = item_reference_ids(
        requests.iter().flat_map(|r| r.items.iter()),
        ReferenceIds::default(),
    );
    let refs = Refs::load(&state.store, auth.tenant_id, &ids).await?;
    Ok(requests
        .into_iter()
        .map(|request| ClientFeatureRequest {
            id: request.id,
            status: request.status.into(),
            message: request.message,
            items: request
                .items
                .into_iter()
                .map(|item| FeatureRequestItem::render(item, &refs))
                .collect(),
            reply: request.customer_message,
            resolved_at: request.resolved_at.map(Into::into),
            created_at: request.created_at.into(),
        })
        .collect())
}

/// List feature requests
///
/// The customer's requests, newest first, at most 50, with the team's reply once given.
#[utoipa::path(
    get,
    tag = "Feature requests",
    path = "/api/client/v1/feature-requests",
    responses(
        (status = 200, description = "The customer's requests", body = ClientFeatureRequestList),
        (status = 401, description = "Missing, invalid or expired token", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "The token does not grant read access", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn list_feature_requests(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
) -> Result<Json<ClientFeatureRequestList>, Problem> {
    let requests = state
        .store
        .list_feature_requests(
            auth.tenant_id,
            FeatureRequestListFilter {
                customer_id: Some(auth.customer_id),
                ..FeatureRequestListFilter::default()
            },
            MAX_LISTED,
        )
        .await?;
    Ok(Json(ClientFeatureRequestList {
        data: render(&state, &auth, requests).await?,
    }))
}

/// Request features
///
/// The customer asks for features (a trial of them, or more of a limit), a plan, an add-on or a
/// product. The team sees it on the customer and answers it; `feature_request.created` is sent.
#[utoipa::path(
    post,
    tag = "Feature requests",
    path = "/api/client/v1/feature-requests",
    request_body(
        content = ClientCreateFeatureRequest,
        example = json!({
            "items": [
                {"type": "feature", "feature": "seats", "value": "50"},
                {"type": "plan", "plan": "business", "trial_days": 14}
            ],
            "message": "We are onboarding a new team",
            "requested_by": "jane@acme.com"
        })
    ),
    responses(
        (status = 201, description = "Created", body = ClientFeatureRequest),
        (status = 401, description = "Missing, invalid or expired token", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "The token does not grant manage access", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "A feature or the subscription is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn create_feature_request(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Body(body): Body<ClientCreateFeatureRequest>,
) -> Result<(StatusCode, Json<ClientFeatureRequest>), Problem> {
    let items = requested_items(&state, auth.tenant_id, body.items).await?;
    let subscription_id = match body.subscription.as_deref() {
        Some(raw) => Some(crate::v2::ids::plain_id::<SubscriptionId>(
            raw,
            "subscription",
        )?),
        None => None,
    };
    let created = state
        .store
        .create_feature_request(
            &Actor::Customer {
                id: auth.customer_id,
            },
            auth.tenant_id,
            FeatureRequestNew {
                customer_id: auth.customer_id,
                subscription_id,
                resource_id: None,
                license_id: None,
                source: FeatureRequestSource::Client,
                message: body.message.unwrap_or_default(),
                requested_by: body.requested_by,
                items,
            },
        )
        .await
        .map_err(|error| Problem::at("", error))?;
    let rendered = render(&state, &auth, vec![created])
        .await?
        .pop()
        .ok_or_else(Problem::internal)?;
    Ok((StatusCode::CREATED, Json(rendered)))
}
