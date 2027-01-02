//! `/api/v2/invoicing-entities`: the legal entities a tenant invoices from, read only. A customer's
//! `invoicing.entity` names one by id (the default entity when left out on create); they are
//! created and configured in the dashboard.
use crate::AppState;
use crate::v2::customers::model::Address;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::pagination::{ListQuery, page};
use crate::v2::problem::Problem;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::country::CountryCode;
use common_domain::ids::{BaseId, InvoicingEntityId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_domain::InvoicingEntity as DomainEntity;
use meteroid_store::repositories::invoicing_entities::{
    InvoicingEntityInterface, InvoicingEntityInterfaceAuto,
};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_invoicing_entities))
        .routes(routes!(get_invoicing_entity))
}

/// A legal entity the tenant invoices from: the seller its invoices and credit notes print, with
/// its own numbering, currency of account and payment providers.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct InvoicingEntity {
    /// Its id, `ive_…`: what a customer's `invoicing.entity` names.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: InvoicingEntityId,
    /// The seller's legal name, as its documents print it.
    pub legal_name: String,
    /// The tenant's default: the one a customer created without `invoicing.entity` is invoiced
    /// from. One entity of a tenant exactly.
    pub default: bool,
    /// ISO 3166-1 alpha-2: where it is established, which its tax follows.
    pub country: CountryCode,
    /// ISO 4217: the currency its books are kept in.
    pub accounting_currency: String,
    /// Its address, as its documents print it.
    pub address: Address,
    /// Its VAT or tax registration number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vat_number: Option<String>,
    /// Its national register identifier (SIREN/SIRET, HRB…).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legal_number: Option<String>,
    /// Days an invoice is due after it is issued, unless its customer or subscription says
    /// otherwise.
    pub net_terms: i32,
    /// The IANA timezone a customer created without one gets.
    pub timezone: String,
}

crate::v2_list!(InvoicingEntityList, InvoicingEntity);

impl From<DomainEntity> for InvoicingEntity {
    fn from(entity: DomainEntity) -> Self {
        InvoicingEntity {
            id: entity.id,
            legal_name: entity.legal_name,
            default: entity.is_default,
            address: Address {
                line1: entity.address_line1,
                line2: entity.address_line2,
                city: entity.city,
                state: entity.state,
                postal_code: entity.zip_code,
                country: Some(entity.country.clone()),
            },
            country: entity.country,
            accounting_currency: entity.accounting_currency,
            vat_number: entity.vat_number,
            legal_number: entity.legal_number,
            net_terms: entity.net_terms,
            timezone: entity.timezone.to_string(),
        }
    }
}

/// List invoicing entities
///
/// The tenant's invoicing entities, newest first unless `order=asc`, paged by cursor. Read only:
/// they are created and configured in the dashboard.
#[utoipa::path(
    get,
    tag = "Invoicing entities",
    path = "/api/v2/invoicing-entities",
    params(ListQuery),
    responses(
        (status = 200, description = "A page of the tenant's invoicing entities", body = InvoicingEntityList, example = json!(crate::v2::examples::response("list_invoicing_entities"))),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_invoicing_entities(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<InvoicingEntityList>, Problem> {
    let entities = state.store.list_invoicing_entities(auth.tenant_id).await?;
    Ok(Json(
        page(
            entities,
            |entity| entity.id.as_uuid(),
            &query,
            "invoicing_entities",
        )?
        .map(InvoicingEntity::from)
        .into(),
    ))
}

/// Get an invoicing entity
#[utoipa::path(
    get,
    tag = "Invoicing entities",
    path = "/api/v2/invoicing-entities/{id}",
    params(("id" = String, Path, description = "Invoicing entity id")),
    responses(
        (status = 200, description = "The invoicing entity", body = InvoicingEntity, example = json!(crate::v2::examples::response("get_invoicing_entity"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_invoicing_entity(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<InvoicingEntity>, Problem> {
    let id: InvoicingEntityId = ids::plain_id(&id, "invoicing entity")?;
    let entity = state
        .store
        .get_invoicing_entity(auth.tenant_id, Some(id))
        .await
        .map_err(|error| match Problem::from(error) {
            problem if problem.status == 404 => {
                Problem::not_found(format!("invoicing entity {id}"))
            }
            problem => problem,
        })?;
    Ok(Json(entity.into()))
}
