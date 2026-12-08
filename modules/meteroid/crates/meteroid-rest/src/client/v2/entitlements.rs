//! What the token's customer may use, as API v2 reads it. A token names only the resources and
//! attributes its claims allow; `explain` and `current_count` take a secret key.
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::client::entitlements::{ClientCheckEntitlement, authorized_check, claimed};
use crate::entitlements::mapping::bracketed_params;
use crate::v2::customers::checks::{EntitlementCheck, check};
use crate::v2::customers::entitlements::{EntitlementSnapshot, query_input, snapshot_response};
use crate::v2::customers::resources::query_resource;
use crate::v2::extract::{Body, Path};
use crate::v2::problem::Problem;
use axum::Extension;
use axum::Json;
use axum::extract::{RawQuery, State};
use axum::response::Response;
use http::HeaderMap;

/// Get entitlements
///
/// What the customer may use, for the customer as a whole and for the resource the token
/// claims, with an `ETag` that changes with values, not usage: send it as `If-None-Match` for a
/// `304`.
#[utoipa::path(
    get,
    tag = "Entitlements",
    path = "/api/client/v2/entitlements",
    operation_id = "get_entitlements",
    params(
        ("resource" = Option<String>, Query, description = "A stored resource the token claims, by id"),
        ("resource[type]" = Option<String>, Query, description = "With `resource[key]`: a resource the token claims, by its type's code"),
        ("resource[key]" = Option<String>, Query, description = "With `resource[type]`: the resource's key value"),
        ("attributes" = Option<BTreeMap<String, String>>, Query, style = DeepObject, explode, description = "Attributes the token claims, as `attributes[<type>.<attribute>]=<value>`"),
        ("If-None-Match" = Option<String>, Header, description = "The `ETag` of a previous answer"),
    ),
    responses(
        (status = 200, description = "The snapshot", body = EntitlementSnapshot),
        (status = 304, description = "Unchanged since the `If-None-Match` etag"),
        (status = 403, description = "The token does not claim the resource or the attributes", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A resource not the customer's or of no type, or an unknown attribute or value", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "The snapshot could not be answered in time; retry", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn get_entitlements(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Result<Response, Problem> {
    let named = query_input(&state, auth.tenant_id, auth.customer_id, query.as_deref()).await?;
    let input = claimed(&state, &auth, &named).await?;
    snapshot_response(
        &state,
        auth.tenant_id,
        auth.customer_id,
        input,
        &headers,
        "resource",
    )
    .await
}

/// Check an entitlement
///
/// Whether the customer may use `requested` more of a feature now.
#[utoipa::path(
    post,
    tag = "Entitlements",
    path = "/api/client/v2/entitlements/check",
    operation_id = "check_entitlement",
    request_body = ClientCheckEntitlement,
    responses(
        (status = 200, description = "Whether the customer may use the requested units", body = EntitlementCheck),
        (status = 403, description = "The token does not claim the resource or the attributes, or the request asks for `explain` or `current_count`", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "The feature is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A negative `requested`, a resource not the customer's or of no type, or an unknown attribute or value", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "The check could not be answered in time; retry", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn check_entitlement(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Body(body): Body<ClientCheckEntitlement>,
) -> Result<Json<EntitlementCheck>, Problem> {
    let request = authorized_check(&state, &auth, body, "/").await?;
    let answer = check(
        &state,
        auth.tenant_id,
        auth.customer_id,
        request,
        None,
        "/",
        "resource",
    )
    .await?;
    Ok(Json(answer))
}

/// Check an entitlement (GET)
///
/// The `GET` form of the check, cacheable by the browser: `requested`, the resource the token
/// claims (`resource`, or `resource[type]` and `resource[key]`) and
/// `attributes[<type>.<attribute>]=<value>` as query parameters.
#[utoipa::path(
    get,
    tag = "Entitlements",
    path = "/api/client/v2/entitlements/{feature}/check",
    operation_id = "check_entitlement_by_query",
    params(
        ("feature" = String, Path, description = "Feature code or id"),
        ("requested" = Option<String>, Query, description = "The units about to be used, a decimal string; 1 by default"),
        ("resource" = Option<String>, Query, description = "A stored resource the token claims, by id"),
        ("resource[type]" = Option<String>, Query, description = "With `resource[key]`: a resource the token claims, by its type's code"),
        ("resource[key]" = Option<String>, Query, description = "With `resource[type]`: the resource's key value"),
        ("attributes" = Option<BTreeMap<String, String>>, Query, style = DeepObject, explode, description = "Attributes the token claims, as `attributes[<type>.<attribute>]=<value>`"),
    ),
    responses(
        (status = 200, description = "Whether the customer may use the requested units", body = EntitlementCheck),
        (status = 403, description = "The token does not claim the resource or the attributes", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "The feature is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A parameter is refused", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "The check could not be answered in time; retry", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn check_entitlement_by_query(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(feature): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Json<EntitlementCheck>, Problem> {
    let raw = raw.as_deref();
    let requested = crate::client::v2::query_param(raw, "requested")
        .map(|value| {
            value
                .parse()
                .map_err(|_| Problem::query_refused("`requested` is a decimal string"))
        })
        .transpose()?;
    let request = ClientCheckEntitlement {
        feature,
        resource: query_resource(raw)?,
        attributes: bracketed_params(raw, "attributes"),
        requested,
        current_count: None,
        explain: false,
    };
    let request = authorized_check(&state, &auth, request, "").await?;
    let answer = check(
        &state,
        auth.tenant_id,
        auth.customer_id,
        request,
        None,
        "",
        "resource",
    )
    .await?;
    Ok(Json(answer))
}
