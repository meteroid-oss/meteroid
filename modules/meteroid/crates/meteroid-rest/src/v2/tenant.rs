//! `/api/v2/tenant`: the tenant the credentials act on, and the currencies it bills in. A
//! customer, a plan or an invoice in a currency the tenant does not bill in is refused.
use crate::AppState;
use crate::v2::extract::Body;
use crate::v2::me::TenantEnvironment;
use crate::v2::problem::Problem;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::TenantId;
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_domain::enums::TenantEnvironmentEnum;
use meteroid_store::repositories::TenantInterface;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_tenant, update_tenant))
}

/// The tenant: its environment and the currencies it bills in.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct Tenant {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: TenantId,
    pub name: String,
    pub environment: TenantEnvironment,
    /// Whether it is live: a `production` environment, whose invoices and payments are real.
    pub livemode: bool,
    /// Its reporting currency (ISO 4217).
    pub currency: String,
    /// The currencies its customers, plans and invoices may be in (ISO 4217).
    pub available_currencies: Vec<String>,
}

/// A JSON merge patch of the tenant.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateTenant {
    /// Replaced whole (ISO 4217, at least one). A currency removed is refused to new customers,
    /// plans and invoices; what is already in it keeps it.
    #[serde(default)]
    pub available_currencies: Option<Vec<String>>,
}

async fn read(state: &AppState, tenant_id: TenantId) -> Result<Tenant, Problem> {
    let tenant = state.store.find_tenant_by_id(tenant_id).await?.tenant;
    Ok(Tenant {
        id: tenant.id,
        name: tenant.name,
        livemode: tenant.environment == TenantEnvironmentEnum::Production,
        environment: tenant.environment.into(),
        currency: tenant.reporting_currency,
        available_currencies: tenant.available_currencies.into_iter().flatten().collect(),
    })
}

/// The currencies as the tenant keeps them: known ISO 4217 codes, upper case, each once.
fn currencies(asked: Vec<String>) -> Result<Vec<String>, Problem> {
    if asked.is_empty() {
        return Err(Problem::field(
            "/available_currencies",
            "invalid",
            "At least one currency",
        ));
    }
    let mut kept: Vec<String> = Vec::with_capacity(asked.len());
    for (index, code) in asked.into_iter().enumerate() {
        let code = code.trim().to_ascii_uppercase();
        if meteroid_domain::constants::Currencies::resolve_currency(&code).is_none() {
            return Err(Problem::field(
                format!("/available_currencies/{index}"),
                "invalid",
                format!("`{code}` is not an ISO 4217 currency"),
            ));
        }
        if !kept.contains(&code) {
            kept.push(code);
        }
    }
    Ok(kept)
}

/// Get the tenant
///
/// The tenant the credentials act on: its environment, reporting currency and the currencies it
/// bills in.
#[utoipa::path(
    get,
    tag = "Tenant",
    path = "/api/v2/tenant",
    responses(
        (status = 200, description = "The tenant", body = Tenant),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_tenant(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
) -> Result<Json<Tenant>, Problem> {
    Ok(Json(read(&state, auth.tenant_id).await?))
}

/// Update the tenant
///
/// A JSON merge patch: `available_currencies`, replaced whole. A customer in a new currency can
/// be created as soon as it is added.
#[utoipa::path(
    patch,
    tag = "Tenant",
    path = "/api/v2/tenant",
    request_body(content = UpdateTenant, content_type = "application/merge-patch+json", example = json!(crate::v2::examples::request("update_tenant"))),
    responses(
        (status = 200, description = "Updated", body = Tenant),
        (status = 422, description = "A currency refused (`/available_currencies/{index}`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_tenant(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Body(body): Body<UpdateTenant>,
) -> Result<Json<Tenant>, Problem> {
    if let Some(asked) = body.available_currencies {
        state
            .store
            .update_tenant_available_currencies(auth.tenant_id, currencies(asked)?)
            .await?;
    }
    Ok(Json(read(&state, auth.tenant_id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currencies_are_known_codes_each_once() {
        assert_eq!(
            currencies(vec!["eur".into(), "USD".into(), "EUR".into()]).unwrap(),
            vec!["EUR", "USD"]
        );
        assert_eq!(
            currencies(vec!["EUR".into(), "XXZ".into()])
                .unwrap_err()
                .errors[0]
                .path,
            "/available_currencies/1"
        );
        assert!(currencies(vec![]).is_err());
    }
}
