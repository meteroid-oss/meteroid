//! `GET /api/v2/me` (ADR-0013 §24): who the calling credentials are, for an integrator's first
//! call to check a key: its tenant and organization, and the key (never its secret). Delegated
//! credentials (Connect) do not reach API v2, so it answers an API key only.
use crate::AppState;
use crate::v2::problem::{Problem, ProblemCode};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::{ApiTokenId, OrganizationId, TenantId};
use common_grpc::middleware::server::auth::{AuthorizedAsTenant, TenantActor};
use meteroid_domain::enums::{ApiTokenKind, TenantEnvironmentEnum};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::api_tokens::ApiTokensInterface;
use meteroid_store::repositories::{OrganizationsInterface, TenantInterface};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_me))
}

/// The tenant's environment: `production` bills for real; the others are for tests.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TenantEnvironment {
    Production,
    Staging,
    Qa,
    Development,
    Sandbox,
    Demo,
}

impl From<TenantEnvironmentEnum> for TenantEnvironment {
    fn from(environment: TenantEnvironmentEnum) -> Self {
        match environment {
            TenantEnvironmentEnum::Production => TenantEnvironment::Production,
            TenantEnvironmentEnum::Staging => TenantEnvironment::Staging,
            TenantEnvironmentEnum::Qa => TenantEnvironment::Qa,
            TenantEnvironmentEnum::Development => TenantEnvironment::Development,
            TenantEnvironmentEnum::Sandbox => TenantEnvironment::Sandbox,
            TenantEnvironmentEnum::Demo => TenantEnvironment::Demo,
        }
    }
}

/// The tenant every call with these credentials reads and writes.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct MeTenant {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: TenantId,
    pub name: String,
    pub environment: TenantEnvironment,
    /// Whether it is live: a `production` environment, whose invoices and payments are real.
    /// Every other environment is a test one.
    pub livemode: bool,
    /// Its reporting currency (ISO 4217).
    pub currency: String,
}

/// The organization the tenant belongs to.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct MeOrganization {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OrganizationId,
    pub name: String,
}

/// `secret_key`: an API key.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MeKeyKind {
    SecretKey,
}

/// The API key of the request, never its secret.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct MeKey {
    pub kind: MeKeyKind,
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: ApiTokenId,
    pub name: String,
    /// When the API key was created.
    pub created_at: ApiDateTime,
}

/// Who the calling credentials are.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct Me {
    pub tenant: MeTenant,
    pub organization: MeOrganization,
    pub key: MeKey,
}

/// Get the calling credentials
///
/// What the key of the request is: its tenant (environment and currency), its organization and
/// the key itself (never its secret). A first call to check a key works; a restricted key reads it
/// too.
#[utoipa::path(
    get,
    tag = "Credentials",
    path = "/api/v2/me",
    responses(
        (status = 200, description = "The calling credentials", body = Me, example = json!(crate::v2::examples::response("get_me"))),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_me(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
) -> Result<Json<Me>, Problem> {
    let tenant = state
        .store
        .find_tenant_by_id_and_organization(auth.tenant_id, auth.organization_id)
        .await?;
    let organization = state
        .store
        .get_organization_by_id(auth.organization_id)
        .await?;
    let key = match auth.actor {
        TenantActor::ApiKey(id) => {
            let token = state
                .store
                .find_authenticated_api_token(id)
                .await?
                .filter(|token| token.kind == ApiTokenKind::Secret)
                .ok_or_else(Problem::internal)?;
            MeKey {
                kind: MeKeyKind::SecretKey,
                id: token.id,
                name: token.name,
                created_at: token.created_at.and_utc().into(),
            }
        }
        // The REST API authenticates keys; a Connect access token never reaches API v2, nor a
        // dashboard session or a workflow.
        TenantActor::OAuthApp(_) | TenantActor::User { .. } | TenantActor::Workflow(_) => {
            return Err(Problem::new(
                http::StatusCode::FORBIDDEN,
                ProblemCode::Forbidden,
                "Not an API credential",
            ));
        }
    };
    Ok(Json(Me {
        tenant: MeTenant {
            id: tenant.id,
            name: tenant.name,
            livemode: tenant.environment == TenantEnvironmentEnum::Production,
            environment: tenant.environment.into(),
            currency: tenant.reporting_currency,
        },
        organization: MeOrganization {
            id: organization.id,
            name: organization.trade_name,
        },
        key,
    }))
}
