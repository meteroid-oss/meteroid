//! `/api/v2/plans/{id_or_code}/entitlements`: the rows of the plan itself, applying to every
//! version and to the subscriptions already on them. A version's own rows stay written through
//! its draft. Each row is created, edited (a new version under the same id, its history kept)
//! and revoked one at a time.
use crate::AppState;
use crate::v2::entitlements::model::{
    Codes, Entitlement, EntitlementInput, EntitlementValue, LevelKind, Policy, checked_policy,
    grant_value, granted_feature, spec_of,
};
use crate::v2::entitlements::rows::entitlement_id;
use crate::v2::extract::{Body, Path, Query, kept};
use crate::v2::idempotency::committed_write;
use crate::v2::ids;
use crate::v2::pagination::{Cursor, ListQuery, Order, keyset};
use crate::v2::problem::{FieldError, Problem, ProblemCode};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use common_domain::ids::{BaseId, EntitlementEntityId, EntitlementId, FeatureId, PlanId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_domain::entitlement_fold::{Condition, Tier};
use meteroid_domain::entitlements::{Entitlement as DomainEntitlement, EntitlementUpdate};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::ResourcesInterface;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use serde::Deserialize;
use std::collections::BTreeMap;
use utoipa::{IntoParams, ToSchema};

crate::v2_list!(PlanEntitlementList, Entitlement);

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct PlanEntitlementListQuery {
    /// Only the rows of this feature (code or id).
    pub feature: Option<String>,
    pub limit: Option<u32>,
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<Order>,
}

/// A row of the plan, on every version: it sets the feature's value (`set`) for each
/// subscription to the plan, whichever version it is on.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreatePlanEntitlement {
    /// The feature, by code or id.
    pub feature: String,
    pub value: EntitlementValue,
    /// Left out, the feature's level: per resource of its `applies_per`, else the customer. An
    /// on/off feature takes none.
    #[serde(default)]
    pub level: Option<LevelKind>,
    /// With `level: resource_type`: the type, by code or id.
    #[serde(default)]
    pub resource_type: Option<String>,
    #[serde(default)]
    pub condition: Option<BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    pub valid_from: Option<ApiDateTime>,
    #[serde(default)]
    pub valid_until: Option<ApiDateTime>,
    #[serde(default)]
    pub reason: Option<String>,
    /// A limit's own policy, in place of the feature's.
    #[serde(default)]
    pub policy: Option<Policy>,
}

/// A merge patch of a plan's row: a field left out is unchanged, `null` clears it (except
/// `value`, which cannot be cleared). The feature and the level are fixed: revoke the row and
/// create another to change them.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdatePlanEntitlement {
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<EntitlementValue>)]
    pub value: Option<Option<EntitlementValue>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<BTreeMap<String, Vec<String>>>)]
    pub condition: Option<Option<BTreeMap<String, Vec<String>>>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<ApiDateTime>)]
    pub valid_from: Option<Option<ApiDateTime>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<ApiDateTime>)]
    pub valid_until: Option<Option<ApiDateTime>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub reason: Option<Option<String>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<Policy>)]
    pub policy: Option<Option<Policy>>,
}

/// The open row `raw` names, refused as not found unless the plan holds it.
async fn plan_row(
    state: &AppState,
    tenant_id: TenantId,
    plan_id: PlanId,
    raw: &str,
) -> Result<DomainEntitlement, Problem> {
    let id = entitlement_id(raw)?;
    let row = state.store.get_entitlement(id, tenant_id).await?;
    if row.entity != EntitlementEntityId::Plan(plan_id) {
        return Err(Problem::not_found(format!("plan entitlement {id}")));
    }
    Ok(row)
}

async fn render(
    state: &AppState,
    tenant_id: TenantId,
    row: DomainEntitlement,
) -> Result<Entitlement, Problem> {
    let codes = Codes::of_rows(state, tenant_id, std::slice::from_ref(&row)).await?;
    Ok(codes.entitlement(row))
}

/// List a plan's entitlements for all versions
///
/// The open rows of the plan itself, which apply to every version, newest first unless
/// `order=asc`. A version's own rows read in the version (`GET /plans/{id_or_code}`).
#[utoipa::path(
    get,
    tag = "Plans",
    path = "/api/v2/plans/{id_or_code}/entitlements",
    params(
        ("id_or_code" = String, Path, description = "Plan id or code"),
        PlanEntitlementListQuery,
    ),
    responses(
        (status = 200, description = "A page of the plan's rows", body = PlanEntitlementList),
        (status = 404, description = "The plan or the feature is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The cursor or limit is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_plan_entitlements(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
    Query(query): Query<PlanEntitlementListQuery>,
) -> Result<Json<PlanEntitlementList>, Problem> {
    const LIST: &str = "plan_entitlements";
    let paging = ListQuery::new(query.limit, query.after, query.order);
    let limit = paging.limit()?;
    let cursor = paging.cursor(LIST)?;
    let plan_id = ids::plan_id(&state, auth.tenant_id, &id_or_code).await?;
    let feature: Option<FeatureId> = match query.feature.as_deref() {
        Some(raw) => Some(ids::feature(&state, auth.tenant_id, raw).await?.id),
        None => None,
    };
    let rows = state
        .store
        .list_open_entitlements_after(
            auth.tenant_id,
            EntitlementEntityId::Plan(plan_id),
            feature,
            cursor.map(|Cursor(after)| EntitlementId::from(after)),
            paging.newest_first(),
            limit + 1,
        )
        .await?;
    let paged = keyset(rows, limit, LIST, |row| row.id.as_uuid());
    let codes = Codes::of_rows(&state, auth.tenant_id, &paged.data).await?;
    Ok(Json(PlanEntitlementList {
        data: paged
            .data
            .into_iter()
            .map(|row| codes.entitlement(row))
            .collect(),
        next_cursor: paged.next_cursor,
        has_more: paged.has_more,
    }))
}

/// Create a plan's entitlement for all versions
///
/// A row of the plan itself: it applies at once to every version, published ones included, and
/// to the subscriptions on them, without a new version. A version's own row of the feature wins
/// over it.
#[utoipa::path(
    post,
    tag = "Plans",
    path = "/api/v2/plans/{id_or_code}/entitlements",
    params(("id_or_code" = String, Path, description = "Plan id or code")),
    request_body(
        content = CreatePlanEntitlement,
        example = json!({
            "feature": "production_tenants",
            "value": {"type": "limit", "limit": "1"},
            "reason": "Every subscriber of the plan, whatever its version"
        })
    ),
    responses(
        (status = 201, description = "Created", body = Entitlement, example = json!(examples::created())),
        (status = 404, description = "The plan is not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`already_exists`: an open row of the plan has the same feature, level and condition", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_plan_entitlement(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
    Body(body): Body<CreatePlanEntitlement>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let plan_id = ids::plan_id(&state, tenant_id, &id_or_code).await?;
    let feature = granted_feature(&state, tenant_id, &body.feature, "/feature").await?;
    let types = state.store.list_resource_types(tenant_id, true).await?;
    let input = EntitlementInput {
        feature: body.feature,
        value: body.value,
        effect: None,
        level: body.level,
        resource_type: body.resource_type,
        condition: body.condition,
        valid_from: body.valid_from,
        valid_until: body.valid_until,
        reason: body.reason,
        policy: body.policy,
        reach: None,
        id: None,
        owner: None,
        credits: None,
        created_by: None,
        created_at: None,
        updated_at: None,
        revoked_at: None,
        revoked_by: None,
    };
    let spec = spec_of(&input, &feature, &types, Tier::Plan, false, "")?;
    let created = state
        .store
        .create_entitlements(
            &auth.as_actor(),
            tenant_id,
            EntitlementEntityId::Plan(plan_id),
            None,
            vec![spec],
        )
        .await
        .map_err(|error| {
            let mut problem = Problem::at("", error);
            if problem.code == ProblemCode::AlreadyExists {
                problem.detail = Some(
                    "An open row of the plan has the same feature, level and condition: edit it"
                        .to_owned(),
                );
                problem.errors.push(FieldError {
                    path: "/feature".to_owned(),
                    code: "duplicate".to_owned(),
                    message: "An open row of the plan has the same key".to_owned(),
                });
            }
            problem
        })?;
    let row = created.into_iter().next().ok_or_else(Problem::internal)?;
    let id = row.id;
    Ok(committed_write(
        StatusCode::CREATED,
        render(&state, tenant_id, row).await,
        || serde_json::json!({ "id": id.to_string() }),
    ))
}

/// Get a plan's entitlement for all versions
///
/// One of the plan's open rows, by id; a revoked one is `404`, its history kept
/// (`GET /entitlements/{id}/history`).
#[utoipa::path(
    get,
    tag = "Plans",
    path = "/api/v2/plans/{id_or_code}/entitlements/{id}",
    params(
        ("id_or_code" = String, Path, description = "Plan id or code"),
        ("id" = String, Path, description = "Entitlement id"),
    ),
    responses(
        (status = 200, description = "The row", body = Entitlement),
        (status = 404, description = "Not found, or revoked", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_plan_entitlement(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_code, id)): Path<(String, String)>,
) -> Result<Json<Entitlement>, Problem> {
    let plan_id = ids::plan_id(&state, auth.tenant_id, &id_or_code).await?;
    let row = plan_row(&state, auth.tenant_id, plan_id, &id).await?;
    Ok(Json(render(&state, auth.tenant_id, row).await?))
}

/// Update a plan's entitlement for all versions
///
/// A merge patch: the row is revoked and its successor written under the same id, its history
/// kept. A concurrent edit of the same row is `409`: read it again.
#[utoipa::path(
    patch,
    tag = "Plans",
    path = "/api/v2/plans/{id_or_code}/entitlements/{id}",
    params(
        ("id_or_code" = String, Path, description = "Plan id or code"),
        ("id" = String, Path, description = "Entitlement id"),
    ),
    request_body(
        content = UpdatePlanEntitlement,
        content_type = "application/merge-patch+json",
        example = json!({"value": {"type": "limit", "limit": "2"}, "reason": "Two Production tenants"})
    ),
    responses(
        (status = 200, description = "The successor", body = Entitlement),
        (status = 404, description = "Not found, or revoked", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Another edit of the row went first", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_plan_entitlement(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_code, id)): Path<(String, String)>,
    Body(patch): Body<UpdatePlanEntitlement>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let plan_id = ids::plan_id(&state, tenant_id, &id_or_code).await?;
    let row = plan_row(&state, tenant_id, plan_id, &id).await?;
    let feature = state.store.get_feature(row.feature_id, tenant_id).await?;

    let value = match kept(patch.value, "/value")? {
        Some(value) => Some(
            grant_value(&value, &feature.kind)
                .map_err(|message| Problem::field("/value", "invalid", message))?,
        ),
        None => None,
    };
    let policy = match &patch.policy {
        Some(Some(policy)) => Some(Some(checked_policy(policy, &feature.kind, "/policy")?)),
        Some(None) => Some(None),
        None => None,
    };
    if let Some(Some(reason)) = &patch.reason {
        crate::v2::bounds::description(Some(reason), "/reason")?;
    }
    let from = match patch.valid_from {
        Some(from) => from,
        None => row.valid_from.map(ApiDateTime::utc),
    };
    let until = match patch.valid_until {
        Some(until) => until,
        None => row.valid_until.map(ApiDateTime::utc),
    };
    if let (Some(from), Some(until)) = (from, until)
        && until <= from
    {
        return Err(Problem::field(
            "/valid_until",
            "invalid",
            "valid_until is after valid_from",
        ));
    }
    let updated = state
        .store
        .update_entitlement(
            &auth.as_actor(),
            row.id,
            tenant_id,
            EntitlementUpdate {
                value,
                effect: None,
                condition: patch
                    .condition
                    .map(|c| c.filter(|c| !c.is_empty()).map(Condition)),
                valid_from: patch.valid_from.map(|t| t.map(Into::into)),
                valid_until: patch.valid_until.map(|t| t.map(Into::into)),
                reason: patch
                    .reason
                    .map(|r| r.map(|r| r.trim().to_owned()).filter(|r| !r.is_empty())),
                policy_override: policy,
            },
        )
        .await
        .map_err(|error| Problem::at("", error))?;
    let id: EntitlementId = updated.id;
    Ok(committed_write(
        StatusCode::OK,
        render(&state, tenant_id, updated).await,
        || serde_json::json!({ "id": id.to_string() }),
    ))
}

/// Revoke a plan's entitlement for all versions
///
/// The row stops applying now, on every version; its history is kept
/// (`GET /entitlements/{id}/history`). Revoking it again answers `204` too.
#[utoipa::path(
    delete,
    tag = "Plans",
    path = "/api/v2/plans/{id_or_code}/entitlements/{id}",
    params(
        ("id_or_code" = String, Path, description = "Plan id or code"),
        ("id" = String, Path, description = "Entitlement id"),
    ),
    responses(
        (status = 204, description = "Revoked"),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Another edit of the row went first", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn delete_plan_entitlement(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_code, id)): Path<(String, String)>,
) -> Result<StatusCode, Problem> {
    let tenant_id = auth.tenant_id;
    let plan_id = ids::plan_id(&state, tenant_id, &id_or_code).await?;
    let id = entitlement_id(&id)?;
    let versions = state
        .store
        .entitlement_history_before(tenant_id, id, None, 1)
        .await?;
    let Some(last) = versions.first() else {
        return Err(Problem::not_found(format!("plan entitlement {id}")));
    };
    if last.entity != EntitlementEntityId::Plan(plan_id) {
        return Err(Problem::not_found(format!("plan entitlement {id}")));
    }
    if last.revoked_at.is_none() {
        state
            .store
            .delete_entitlement(&auth.as_actor(), id, tenant_id)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The row the create operation's documentation shows, as it reads back.
mod examples {
    use serde_json::{Value, json};

    pub fn created() -> Value {
        json!({
            "id": "ent_3hJ5kL7mN9bV2cX4zA6sD8",
            "feature": "production_tenants",
            "value": {"type": "limit", "limit": "1"},
            "effect": "set",
            "level": "customer",
            "reason": "Every subscriber of the plan, whatever its version",
            "owner": {"type": "plan", "id": "plan_5tY7uI9oP2aS4dF6gH8jK1"},
            "created_by": {"type": "api_key", "id": "tkn_2aS4dF6gH8jK1lZ3xC5vB7"},
            "created_at": "2026-12-07T10:15:00.000Z",
            "updated_at": "2026-12-07T10:15:00.000Z"
        })
    }
}
