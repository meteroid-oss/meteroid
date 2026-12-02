//! `GET /api/v2/customers` and `GET /api/v2/customers/{id_or_external_id}`: lists page by keyset in
//! SQL, customers being an unbounded collection (ADR-0013 §3).
use super::model::{Customer, CustomerList, CustomerListQuery};
use crate::AppState;
use crate::v2::Reader;
use crate::v2::documents::moment;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::pagination::{Cursor, ListQuery, keyset};
use crate::v2::problem::Problem;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::{BaseId, CustomerId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_store::repositories::customer_pages::CustomerPageFilter;
use meteroid_store::repositories::{CustomerAcquisitionInterface, CustomerPagesInterface};
use std::collections::HashMap;

const LIST: &str = "customers";

/// The customer as v2 reads it, by id, archived or not.
pub(crate) async fn render(
    state: &impl Reader,
    tenant_id: TenantId,
    id: CustomerId,
) -> Result<Customer, Problem> {
    let listed = state.store().get_listed_customer(tenant_id, id).await?;
    let mut customer = Customer::new(listed.customer, listed.updated_at);
    customer.acquisition = state
        .store()
        .list_customer_acquisitions(tenant_id, &[id])
        .await?
        .pop()
        .filter(|a| !a.records_nothing())
        .map(Into::into);
    Ok(customer)
}

/// List customers
///
/// The tenant's live customers, newest first unless `order=asc`, paged by cursor; the archived
/// ones too with `include_archived=true`.
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers",
    params(CustomerListQuery),
    responses(
        (status = 200, description = "A page of customers", body = CustomerList, example = json!(crate::v2::examples::response("list_customers"))),
        (status = 401, description = "Unauthorized", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A filter is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_customers(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<CustomerListQuery>,
) -> Result<Json<CustomerList>, Problem> {
    let page = ListQuery::new(query.limit, query.after.clone(), query.order);
    let limit = page.limit()?;
    let cursor = page.cursor(LIST)?;
    let at = |raw: &Option<String>, parameter: &str| {
        raw.as_deref().map(|raw| moment(raw, parameter)).transpose()
    };
    let updated_after = at(&query.updated_after, "updated_after")?;
    let created_after = at(&query.created_after, "created_after")?;
    let created_before = at(&query.created_before, "created_before")?;
    let items = state
        .store
        .list_customers_after(
            auth.tenant_id,
            CustomerPageFilter {
                search: query.search.clone(),
                include_archived: query.include_archived.unwrap_or(false),
                newest_first: page.newest_first(),
                updated_after,
                created_after,
                created_before,
            },
            cursor.map(|Cursor(after)| CustomerId::from(after)),
            limit + 1,
        )
        .await?;
    let paged = keyset(items, limit, LIST, |item| item.customer.id.as_uuid());
    let ids: Vec<CustomerId> = paged.data.iter().map(|item| item.customer.id).collect();
    let mut acquisitions: HashMap<CustomerId, _> = state
        .store
        .list_customer_acquisitions(auth.tenant_id, &ids)
        .await?
        .into_iter()
        .map(|a| (a.customer_id, a))
        .collect();
    Ok(Json(
        paged
            .map(|item| {
                let id = item.customer.id;
                let mut customer = Customer::new(item.customer, item.updated_at);
                customer.acquisition = acquisitions
                    .remove(&id)
                    .filter(|a| !a.records_nothing())
                    .map(Into::into);
                customer
            })
            .into(),
    ))
}

/// Get a customer
///
/// By id or external id; an archived one too.
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    responses(
        (status = 200, description = "The customer", body = Customer, example = json!(crate::v2::examples::response("get_customer"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_customer(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
) -> Result<Json<Customer>, Problem> {
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    Ok(Json(render(&state, auth.tenant_id, customer.id).await?))
}
