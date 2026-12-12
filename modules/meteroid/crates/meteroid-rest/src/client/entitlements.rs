//! What the token's customer may use, read as API v2 reads it (ADR-0013 §25): the snapshot with
//! its `ETag`, and the `POST` check; the `GET` check keeps v2.3.3's answer. A token names only the
//! resources and attributes its claims allow; `explain` and `current_count` take a secret key.
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::client::model::ClientEntitlements;
use crate::entitlements::mapping::bracketed_params;
use crate::entitlements::mapping::effective_entitlement_to_rest;
use crate::entitlements::model::{EntitlementCheckQuery, EntitlementCheckRequest};
use crate::entitlements::router::{check_request_of, check_response};
use crate::v2::customers::checks::{CheckAsked, EntitlementCheck, check};
use crate::v2::customers::entitlements::{etag_header, query_input, snapshot_of};
use crate::v2::customers::resources::{ResourceName, query_resource, resource_input};
use crate::v2::extract::Body;
use crate::v2::problem::{Problem, ProblemCode};
use axum::Extension;
use axum::Json;
use axum::extract::{RawQuery, State};
use axum::response::{IntoResponse, Response};
use common_domain::ids::{AliasOr, FeatureId};
use http::{HeaderMap, StatusCode, header};
use meteroid_domain::entitlement_checks::SnapshotRead;
use meteroid_domain::resources::ResourceInput;
use meteroid_rest_common::QueryParams;
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_rest_common::extract::{ApiPath, ApiValid};
use meteroid_store::repositories::ResourcesInterface;
use rust_decimal::Decimal;
use serde::Deserialize;
use std::collections::BTreeMap;
use utoipa::ToSchema;

pub(crate) fn forbidden(detail: &str) -> Problem {
    Problem::new(StatusCode::FORBIDDEN, ProblemCode::Forbidden, detail)
}

/// What a check asks through the client API, as API v2's check asks it. `explain` and
/// `current_count` take a secret key.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
#[schema(as = ClientCheckEntitlement)]
pub struct ClientCheckEntitlement {
    /// The feature, by code or id.
    pub feature: String,
    /// The resource the token claims, `{"id": …}` or `{"type": …, "key": …}`; left out, the
    /// customer as a whole.
    #[serde(default)]
    pub resource: Option<ResourceName>,
    /// Attributes the token claims, `{"site.environment": "staging"}`.
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
    /// The units about to be used; 1 by default.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub requested: Option<Decimal>,
    /// Refused: it takes a secret key.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub current_count: Option<Decimal>,
    /// Refused: it takes a secret key.
    #[serde(default)]
    pub explain: bool,
}

/// A request naming only what the token claims runs with all of its claims.
pub(crate) async fn claimed(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    named: &ResourceInput,
) -> Result<ResourceInput, Problem> {
    let types = if named.resources.is_empty() {
        vec![]
    } else {
        state
            .store
            .list_resource_types(auth.tenant_id, true)
            .await?
    };
    if auth.claims.allows(named, &types) {
        Ok(auth.claims.input())
    } else {
        Err(forbidden(
            "The token does not claim the resource or the attributes named",
        ))
    }
}

/// The check with its resource resolved and the token's claims applied; `pointer` prefixes the
/// body's fields (`/`), or is empty for the query's parameters.
pub(crate) async fn authorized_check(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    request: ClientCheckEntitlement,
    pointer: &str,
) -> Result<CheckAsked, Problem> {
    if request.explain || request.current_count.is_some() {
        return Err(forbidden("`explain` and `current_count` take a secret key"));
    }
    let named = resource_input(
        state,
        auth.tenant_id,
        auth.customer_id,
        request.resource.as_ref(),
        request.attributes,
        &format!("{pointer}resource"),
    )
    .await?;
    Ok(CheckAsked {
        feature: request.feature,
        input: claimed(state, auth, &named).await?,
        requested: request.requested,
        current_count: request.current_count,
        explain: request.explain,
    })
}

/// Get entitlements
///
/// What the customer may use, for the customer as a whole and for the resource the token
/// claims, as the server API's `GET /api/v2/customers/{id_or_external_id}/entitlements` answers
/// it, with its `ETag`; `data` keeps v2.3.3's list of the customer's effective entitlements, and
/// errors keep v2.3.3's `{code, message}`.
#[utoipa::path(
    get,
    tag = "Entitlements",
    path = "/api/client/v1/entitlements",
    operation_id = "get_entitlements",
    params(
        ("resource" = Option<String>, Query, description = "A stored resource the token claims, by id"),
        ("resource[type]" = Option<String>, Query, description = "With `resource[key]`: a resource the token claims, by its type's code"),
        ("resource[key]" = Option<String>, Query, description = "With `resource[type]`: the resource's key value"),
        ("attributes" = Option<BTreeMap<String, String>>, Query, style = DeepObject, explode, description = "Attributes the token claims, as `attributes[<type>.<attribute>]=<value>`"),
        ("If-None-Match" = Option<String>, Header, description = "The `ETag` of a previous answer"),
    ),
    responses(
        (status = 200, description = "The snapshot, with v2.3.3's list", body = ClientEntitlements),
        (status = 304, description = "Unchanged since the `If-None-Match` etag"),
        (status = 401, description = "Missing, invalid or expired token (`TOKEN_EXPIRED`)", body = RestErrorResponse),
        (status = 403, description = "The token does not grant read access, or does not claim the resource or the attributes", body = RestErrorResponse),
        (status = 422, description = "A resource not the customer's or of no type, or an unknown attribute or value", body = RestErrorResponse),
        (status = 429, description = "Too many requests", body = RestErrorResponse),
        (status = 503, description = "The snapshot could not be answered in time; retry", body = RestErrorResponse),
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
    let if_none_match = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok());
    let read = state
        .store
        .entitlement_snapshot(auth.tenant_id, auth.customer_id, &input, if_none_match)
        .await
        .map_err(|error| Problem::at("resource", error))?;
    let snapshot = match read {
        SnapshotRead::NotModified { etag } => {
            return Ok((
                StatusCode::NOT_MODIFIED,
                [(header::ETAG, etag_header(&etag)?)],
            )
                .into_response());
        }
        SnapshotRead::Modified(snapshot) => snapshot,
    };
    let etag = etag_header(&snapshot.etag)?;
    let snapshot = snapshot_of(&state, auth.tenant_id, auth.customer_id, &input, snapshot).await?;
    let data = state
        .services
        .get_effective_entitlements(auth.customer_id, auth.tenant_id)
        .await?
        .into_iter()
        .map(effective_entitlement_to_rest)
        .collect();
    Ok((
        [(header::ETAG, etag)],
        Json(ClientEntitlements { snapshot, data }),
    )
        .into_response())
}

/// Check an entitlement
///
/// Whether the customer may use `requested` more of a feature now, as the server API's `POST
/// /api/v2/customers/{id_or_external_id}/entitlements/check` answers; `explain` and `current_count`
/// are refused.
#[utoipa::path(
    post,
    tag = "Entitlements",
    path = "/api/client/v1/entitlements/check",
    operation_id = "check_entitlement",
    request_body = ClientCheckEntitlement,
    responses(
        (status = 200, description = "Whether the customer may use the requested units", body = EntitlementCheck),
        (status = 401, description = "Missing, invalid or expired token (`token_expired`)", body = Problem, content_type = "application/problem+json"),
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
/// v2.3.3's check, kept: whether the customer may use `requested` more of a feature now, in the
/// v1 shape, with its `{code, message}` errors and `group[<property>]` refused: no limit is
/// grouped since the upgrade. The server API's equivalent is API v2's
/// `GET /api/v2/customers/{id_or_external_id}/entitlements/{feature}/check`. A resource the token claims is named as `resource` (an id) or
/// `resource[type]` and `resource[key]`, with `attributes[<type>.<attribute>]=<value>`;
/// `explain` and `current_count` are refused. API v2's answer is the `POST`'s.
#[utoipa::path(
    get,
    tag = "Entitlements",
    path = "/api/client/v1/entitlements/{feature}/check",
    operation_id = "check_entitlement_by_query",
    params(
        ("feature" = String, Path, description = "Feature code or id"),
        ("requested" = Option<String>, Query, description = "The units about to be used, a decimal string; 1 by default"),
        ("subscription_id" = Option<String>, Query, deprecated, description = "Also applies that subscription's credit at zero; one of the customer's"),
        ("group" = Option<BTreeMap<String, String>>, Query, style = DeepObject, explode, deprecated, description = "No longer supported: limits are not grouped, and a check sending `group[<property>]` is refused with 400"),
        ("resource" = Option<String>, Query, description = "A stored resource the token claims, by id"),
        ("resource[type]" = Option<String>, Query, description = "With `resource[key]`: a resource the token claims, by its type's code"),
        ("resource[key]" = Option<String>, Query, description = "With `resource[type]`: the resource's key value"),
        ("attributes" = Option<BTreeMap<String, String>>, Query, style = DeepObject, explode, description = "Attributes the token claims, as `attributes[<type>.<attribute>]=<value>`"),
    ),
    responses(
        (status = 200, description = "Whether the customer may consume the requested units, as v2.3.3 answered (`V1EntitlementCheck`)"),
        (status = 400, description = "Invalid request, a `group`, or a `subscription_id` not one of the customer's", body = RestErrorResponse),
        (status = 401, description = "Missing, invalid or expired token (`TOKEN_EXPIRED`)", body = RestErrorResponse),
        (status = 403, description = "The token does not grant read access, or does not claim the resource or the attributes, or the request asks for `explain` or `current_count`", body = RestErrorResponse),
        (status = 404, description = "Feature not found", body = RestErrorResponse),
        (status = 422, description = "A resource not the customer's or of no type, or an unknown attribute or value", body = RestErrorResponse),
        (status = 503, description = "The check could not be answered in time; retry", body = RestErrorResponse),
    ),
    security(("customer_token" = []))
)]
pub async fn check_entitlement_by_query(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    ApiValid(ApiPath(feature)): ApiValid<ApiPath<AliasOr<FeatureId>>>,
    ApiValid(QueryParams(query)): ApiValid<QueryParams<EntitlementCheckQuery>>,
    RawQuery(raw): RawQuery,
) -> Result<Response, Response> {
    if query.explain || query.current_count.is_some() {
        return Err(forbidden("`explain` and `current_count` take a secret key").into_response());
    }
    let named = async {
        let resource = query_resource(raw.as_deref())?;
        resource_input(
            &state,
            auth.tenant_id,
            auth.customer_id,
            resource.as_ref(),
            bracketed_params(raw.as_deref(), "attributes"),
            "resource",
        )
        .await
    }
    .await
    .map_err(IntoResponse::into_response)?;
    let ResourceInput {
        resources,
        attributes,
    } = claimed(&state, &auth, &named)
        .await
        .map_err(IntoResponse::into_response)?;
    let request = EntitlementCheckRequest {
        resources,
        attributes,
        ..check_request_of(feature, query, raw.as_deref())
    };
    check_response(
        &state.store,
        auth.tenant_id,
        auth.customer_id,
        request,
        None,
    )
    .await
    .map_err(IntoResponse::into_response)
}
