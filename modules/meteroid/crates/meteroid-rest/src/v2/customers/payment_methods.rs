//! `/api/v2/customers/{id_or_external_id}/payment-methods`: the instruments a customer saved
//! with a payment provider (a card, a direct debit mandate). They are added through checkout or
//! the portal, and only removed here; a top-up or an automatic top-up names one by id.
use crate::AppState;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::pagination::{ListQuery, page};
use crate::v2::problem::Problem;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::{BaseId, CustomerPaymentMethodId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_domain::customer_payment_methods::CustomerPaymentMethod;
use meteroid_domain::enums::PaymentMethodTypeEnum;
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
use serde::Serialize;
use utoipa::ToSchema;

/// What a payment method is.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PaymentMethodType {
    Card,
    Transfer,
    DirectDebitSepa,
    DirectDebitAch,
    DirectDebitBacs,
    Other,
}

impl From<&PaymentMethodTypeEnum> for PaymentMethodType {
    fn from(kind: &PaymentMethodTypeEnum) -> Self {
        match kind {
            PaymentMethodTypeEnum::Card => PaymentMethodType::Card,
            PaymentMethodTypeEnum::Transfer => PaymentMethodType::Transfer,
            PaymentMethodTypeEnum::DirectDebitSepa => PaymentMethodType::DirectDebitSepa,
            PaymentMethodTypeEnum::DirectDebitAch => PaymentMethodType::DirectDebitAch,
            PaymentMethodTypeEnum::DirectDebitBacs => PaymentMethodType::DirectDebitBacs,
            PaymentMethodTypeEnum::Other => PaymentMethodType::Other,
        }
    }
}

/// A card's details, as its provider tells them.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct PaymentCard {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    /// Its last four digits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last4: Option<String>,
    /// 1 to 12.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exp_month: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exp_year: Option<i32>,
}

/// An instrument the customer saved with a payment provider.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PaymentMethod {
    /// Its id: what a top-up's `payment_method` names.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: CustomerPaymentMethodId,
    #[serde(rename = "type")]
    pub kind: PaymentMethodType,
    /// As the customer knows it: `Visa •••• 4242`, `SEPA Direct Debit •••• 1234`.
    pub label: String,
    /// A card's details; absent on another type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<PaymentCard>,
    /// The end of a bank account's number, for a debit or a transfer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_number_hint: Option<String>,
    /// The customer's default: what an invoice, a top-up or an automatic top-up is charged with
    /// when it names none. One payment method of a customer at most.
    pub default: bool,
    pub created_at: ApiDateTime,
    pub updated_at: ApiDateTime,
}

crate::v2_list!(PaymentMethodList, PaymentMethod);

pub fn to_api(
    method: CustomerPaymentMethod,
    default: Option<CustomerPaymentMethodId>,
) -> PaymentMethod {
    let kind = PaymentMethodType::from(&method.payment_method_type);
    PaymentMethod {
        default: default == Some(method.id),
        id: method.id,
        kind,
        label: method.label(),
        card: (kind == PaymentMethodType::Card).then(|| PaymentCard {
            brand: method.card_brand.clone(),
            last4: method.card_last4.clone(),
            exp_month: method.card_exp_month,
            exp_year: method.card_exp_year,
        }),
        account_number_hint: method.account_number_hint.clone(),
        created_at: ApiDateTime::utc(method.created_at),
        updated_at: ApiDateTime::utc(method.updated_at),
    }
}

/// List a customer's payment methods
///
/// The instruments the customer saved and has not removed, newest first unless `order=asc`,
/// paged by cursor. A customer adds one through checkout or the portal.
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/payment-methods",
    params(
        ("id_or_external_id" = String, Path, description = "Customer id, or its external id"),
        ListQuery,
    ),
    responses(
        (status = 200, description = "A page of the customer's payment methods", body = PaymentMethodList, example = json!(crate::v2::examples::response("list_payment_methods"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_payment_methods(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    Query(query): Query<ListQuery>,
) -> Result<Json<PaymentMethodList>, Problem> {
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let methods: Vec<CustomerPaymentMethod> = state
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
            "payment_methods",
        )?
        .map(|method| to_api(method, customer.current_payment_method_id))
        .into(),
    ))
}

/// Get a customer's payment method
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/payment-methods/{id}",
    params(
        ("id_or_external_id" = String, Path, description = "Customer id, or its external id"),
        ("id" = String, Path, description = "Payment method id"),
    ),
    responses(
        (status = 200, description = "The payment method", body = PaymentMethod, example = json!(crate::v2::examples::response("get_payment_method"))),
        (status = 404, description = "Not found, or removed", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_payment_method(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_external_id, id)): Path<(String, String)>,
) -> Result<Json<PaymentMethod>, Problem> {
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let id: CustomerPaymentMethodId = ids::plain_id(&id, "payment method")?;
    let not_found = || Problem::not_found(format!("payment method {id}"));
    let method = state
        .store
        .get_payment_method_by_id(&auth.tenant_id, &id)
        .await
        .map_err(|error| match Problem::from(error) {
            problem if problem.status == 404 => not_found(),
            problem => problem,
        })?;
    if method.customer_id != customer.id || method.archived_at.is_some() {
        return Err(not_found());
    }
    Ok(Json(to_api(method, customer.current_payment_method_id)))
}

/// Remove a customer's payment method
///
/// Detaches it at the payment provider, which can no longer charge it. When it was the default,
/// the customer's newest usable method becomes the default. A subscription it paid falls back to
/// the customer's other methods, or to dunning when none is left. Removing it again is a no-op.
#[utoipa::path(
    delete,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/payment-methods/{id}",
    operation_id = "remove_payment_method",
    params(
        ("id_or_external_id" = String, Path, description = "Customer id, or its external id"),
        ("id" = String, Path, description = "Payment method id"),
    ),
    responses(
        (status = 204, description = "Removed"),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn remove_payment_method(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_external_id, id)): Path<(String, String)>,
) -> Result<StatusCode, Problem> {
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let id: CustomerPaymentMethodId = ids::plain_id(&id, "payment method")?;
    state
        .store
        .remove_payment_method(auth.as_actor(), auth.tenant_id, customer.id, id, false)
        .await
        .map_err(|error| match Problem::from(error) {
            problem if problem.status == 404 => Problem::not_found(format!("payment method {id}")),
            problem => problem,
        })?;
    Ok(StatusCode::NO_CONTENT)
}
