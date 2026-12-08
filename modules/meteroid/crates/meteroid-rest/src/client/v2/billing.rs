//! The customer's own billing setup: its customer record, saved payment methods and wallets.
use super::model::ClientCustomer;
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::v2::customers::credits::{Wallet, WalletList, wallet_ids, wallets};
use crate::v2::customers::payment_methods::{PaymentMethodList, to_api};
use crate::v2::extract::Query;
use crate::v2::pagination::{ListQuery, page};
use crate::v2::problem::Problem;
use crate::v2::refs::Refs;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::BaseId;
use meteroid_store::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;

/// Get the customer
///
/// The customer the token was minted for.
#[utoipa::path(
    get,
    tag = "Customer",
    path = "/api/client/v2/customer",
    operation_id = "get_customer",
    responses(
        (status = 200, description = "The customer", body = ClientCustomer),
    ),
    security(("customer_token" = []))
)]
pub async fn get_customer(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
) -> Result<Json<ClientCustomer>, Problem> {
    let customer = state
        .store
        .find_customer_by_id(auth.customer_id, auth.tenant_id)
        .await?;
    Ok(Json(customer.into()))
}

/// List payment methods
///
/// The instruments the customer saved and has not removed, newest first, the default flagged.
/// The customer adds one through checkout or the portal.
#[utoipa::path(
    get,
    tag = "Customer",
    path = "/api/client/v2/payment-methods",
    operation_id = "list_payment_methods",
    params(ListQuery),
    responses(
        (status = 200, description = "A page of payment methods", body = PaymentMethodList),
    ),
    security(("customer_token" = []))
)]
pub async fn list_payment_methods(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<PaymentMethodList>, Problem> {
    let customer = state
        .store
        .find_customer_by_id(auth.customer_id, auth.tenant_id)
        .await?;
    let methods = state
        .store
        .list_payment_methods_by_customer(&auth.tenant_id, &customer.id)
        .await?
        .into_iter()
        .filter(|method| method.archived_at.is_none())
        .collect();
    Ok(Json(
        page(
            methods,
            |method| method.id.as_uuid(),
            &query,
            "client_payment_methods",
        )?
        .map(|method| to_api(method, customer.current_payment_method_id))
        .into(),
    ))
}

/// List wallets
///
/// The customer's credit per currency and credit unit: on account, upcoming, and its balance
/// after the usage not invoiced yet.
#[utoipa::path(
    get,
    tag = "Customer",
    path = "/api/client/v2/wallets",
    operation_id = "list_wallets",
    responses(
        (status = 200, description = "The customer's wallets", body = WalletList),
    ),
    security(("customer_token" = []))
)]
pub async fn list_wallets(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
) -> Result<Json<WalletList>, Problem> {
    let customer = state
        .store
        .find_customer_by_id(auth.customer_id, auth.tenant_id)
        .await?;
    let wallets = wallets(&state, auth.tenant_id, &customer).await?;
    let refs = Refs::load(&state.store, auth.tenant_id, &wallet_ids(&wallets)).await?;
    Ok(Json(WalletList {
        data: wallets
            .into_iter()
            .map(|wallet| Wallet::new(wallet, &refs))
            .collect(),
    }))
}
