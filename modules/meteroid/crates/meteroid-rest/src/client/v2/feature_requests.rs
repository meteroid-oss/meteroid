use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::client::feature_requests::{
    self as v1, ClientCreateFeatureRequest, ClientFeatureRequest, ClientFeatureRequestList,
};
use crate::v2::extract::Body;
use crate::v2::problem::Problem;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use http::StatusCode;

/// List feature requests
///
/// The customer's requests, newest first, with the merchant's reply once answered.
#[utoipa::path(
    get,
    tag = "Feature requests",
    path = "/api/client/v2/feature-requests",
    operation_id = "list_feature_requests",
    responses(
        (status = 200, description = "The customer's requests", body = ClientFeatureRequestList),
    ),
    security(("customer_token" = []))
)]
pub async fn list_feature_requests(
    auth: Extension<AuthorizedAsCustomer>,
    state: State<AppState>,
) -> Result<Json<ClientFeatureRequestList>, Problem> {
    v1::list_feature_requests(auth, state).await
}

/// Request features
///
/// Asks the merchant for features, a plan or add-ons, from inside its app. Requires the `manage`
/// scope.
#[utoipa::path(
    post,
    tag = "Feature requests",
    path = "/api/client/v2/feature-requests",
    operation_id = "create_feature_request",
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
        (status = 404, description = "A feature or the subscription is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn create_feature_request(
    auth: Extension<AuthorizedAsCustomer>,
    state: State<AppState>,
    body: Body<ClientCreateFeatureRequest>,
) -> Result<(StatusCode, Json<ClientFeatureRequest>), Problem> {
    v1::create_feature_request(auth, state, body).await
}
