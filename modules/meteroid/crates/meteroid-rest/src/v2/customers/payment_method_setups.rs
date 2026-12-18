//! `/api/v2/customers/{id_or_external_id}/payment-method-setups` and the client API's
//! `/api/client/v2/payment-method-setups`: a payment method added from the merchant's own page. The
//! options say which the customer may set up; a set-up is the page to send them to, the
//! provider's own when it hosts one, else the portal's form.
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::v2::extract::{Body, Path};
use crate::v2::ids;
use crate::v2::problem::{Problem, ProblemCode};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::auth::PortalScope;
use common_domain::ids::{CustomerConnectionId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_domain::Customer;
use meteroid_domain::portal_policy::AccountAction;
use meteroid_store::adapters::payment::{MandateSetupMode, payment_capabilities};
use meteroid_store::repositories::connectors::ConnectorsInterface;
use meteroid_store::repositories::customer_connection::CustomerConnectionInterface;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::repositories::portal_policies::PortalPoliciesInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What a customer sets up: a card, or a direct debit mandate on their bank account.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PaymentMethodSetupType {
    Card,
    DirectDebit,
}

impl PaymentMethodSetupType {
    fn connection_type(self) -> meteroid_domain::ConnectionTypeEnum {
        match self {
            Self::Card => meteroid_domain::ConnectionTypeEnum::Card,
            Self::DirectDebit => meteroid_domain::ConnectionTypeEnum::DirectDebit,
        }
    }

    /// The portal's `rail` param.
    fn rail(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::DirectDebit => "direct_debit",
        }
    }
}

/// A payment method the customer may set up, per their invoicing entity's providers.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct PaymentMethodOption {
    #[serde(rename = "type")]
    pub kind: PaymentMethodSetupType,
    /// Whether a set-up starts; when not, `unavailable_reason` says why, as the customer may
    /// read it (a provider refusing the customer's details).
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct PaymentMethodOptionList {
    /// Only the types offered; none when the customer pays by bank transfer only.
    pub data: Vec<PaymentMethodOption>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PaymentMethodSetupInput {
    #[serde(rename = "type")]
    pub kind: PaymentMethodSetupType,
    /// Your page the customer comes back to, with
    /// `meteroid_status=succeeded|processing|failed|canceled`. A hint for your UI: confirm with
    /// the payment methods' list or a webhook.
    pub return_url: String,
}

/// Where to send the customer's browser to add the payment method.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct PaymentMethodSetup {
    #[serde(rename = "type")]
    pub kind: PaymentMethodSetupType,
    /// The provider's page (Mollie, GoCardless, Stancer), or the portal's form for a provider
    /// whose form mounts in a page (Stripe). Single use: start a new set-up for a new attempt.
    pub url: String,
}

/// How long the link to the portal's form lives.
const PORTAL_SETUP_TTL: chrono::Duration = chrono::Duration::hours(1);

/// A type the customer is offered, with the connection a set-up of it starts on, if any.
struct Offered {
    kind: PaymentMethodSetupType,
    connection: Option<CustomerConnectionId>,
    unavailable_reason: Option<String>,
}

async fn offered(
    state: &AppState,
    tenant_id: TenantId,
    customer: &Customer,
) -> Result<Vec<Offered>, Problem> {
    let resolved = state
        .services
        .resolve_subscription_payment_methods(tenant_id, None, customer)
        .await?;
    let card = resolved.card_enabled.then(|| Offered {
        kind: PaymentMethodSetupType::Card,
        connection: resolved.card_connection_id,
        unavailable_reason: resolved.card_unavailable_reason.clone(),
    });
    let debit = resolved.direct_debit_enabled.then(|| Offered {
        kind: PaymentMethodSetupType::DirectDebit,
        connection: resolved.direct_debit_connection_id,
        unavailable_reason: resolved.direct_debit_unavailable_reason.clone(),
    });
    // Enabled with no provider behind it is not offered; a provider refusing the customer is.
    Ok(card
        .into_iter()
        .chain(debit)
        .filter(|offer| offer.connection.is_some() || offer.unavailable_reason.is_some())
        .collect())
}

async fn options(
    state: &AppState,
    tenant_id: TenantId,
    customer: &Customer,
) -> Result<PaymentMethodOptionList, Problem> {
    Ok(PaymentMethodOptionList {
        data: offered(state, tenant_id, customer)
            .await?
            .into_iter()
            .map(|offer| PaymentMethodOption {
                kind: offer.kind,
                available: offer.connection.is_some(),
                unavailable_reason: offer
                    .connection
                    .is_none()
                    .then_some(offer.unavailable_reason)
                    .flatten(),
            })
            .collect(),
    })
}

async fn start(
    state: &AppState,
    tenant_id: TenantId,
    customer: &Customer,
    input: PaymentMethodSetupInput,
) -> Result<PaymentMethodSetup, Problem> {
    crate::v2::checkout_sessions::redirect("return_url", Some(&input.return_url))?;
    let Some(offer) = offered(state, tenant_id, customer)
        .await?
        .into_iter()
        .find(|offer| offer.kind == input.kind)
    else {
        return Err(Problem::field(
            "/type",
            "invalid",
            "The customer is not offered this payment method",
        ));
    };
    let connection_id = offer.connection.ok_or_else(|| {
        Problem::conflict(
            ProblemCode::Conflict,
            offer
                .unavailable_reason
                .unwrap_or_else(|| "This payment method cannot be set up yet".to_string()),
        )
    })?;

    let connection = state
        .store
        .get_connection_by_id(&tenant_id, &connection_id)
        .await?;
    let connector = state
        .store
        .get_connector_with_data(connection.connector_id, tenant_id)
        .await?;
    let hosted = payment_capabilities(&connector.provider())
        .is_some_and(|caps| caps.mandate_setup_mode() == MandateSetupMode::HostedRedirect);

    let url = if hosted {
        let portal = state.portal_url.trim_end_matches('/');
        let page = meteroid_domain::portal_tokens::with_merchant_return(
            &state.jwt_secret,
            &format!("{portal}/portal/customer"),
            &input.return_url,
        )
        .ok_or_else(Problem::internal)?;
        state
            .services
            .create_setup_intent(
                &tenant_id,
                &connection_id,
                None,
                Some(input.kind.connection_type()),
                Some(page),
                false,
                false,
            )
            .await?
            .client_secret
    } else {
        portal_form(state, tenant_id, customer, input.kind, input.return_url).await?
    };
    Ok(PaymentMethodSetup {
        kind: input.kind,
        url,
    })
}

async fn portal_form(
    state: &AppState,
    tenant_id: TenantId,
    customer: &Customer,
    kind: PaymentMethodSetupType,
    return_url: String,
) -> Result<String, Problem> {
    let issued = state
        .store
        .customer_portal_token(
            tenant_id,
            customer.id,
            PORTAL_SETUP_TTL,
            Some(vec![PortalScope::PaymentMethods]),
            false,
            Default::default(),
            Some(return_url),
        )
        .await?;
    let mut url = url::Url::parse(&format!(
        "{}/portal/customer",
        state.portal_url.trim_end_matches('/')
    ))
    .map_err(|_| Problem::internal())?;
    url.query_pairs_mut()
        .append_pair("token", &issued.token)
        .append_pair("page", "settings")
        .append_pair("action", "payment-method")
        .append_pair("rail", kind.rail());
    Ok(url.into())
}

/// List a customer's payment method options
///
/// The payment methods the customer may set up with `POST …/payment-method-setups`, per the
/// providers of their invoicing entity.
#[utoipa::path(
    get,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/payment-method-options",
    operation_id = "list_payment_method_options",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    responses(
        (status = 200, description = "The options", body = PaymentMethodOptionList, example = json!(crate::v2::examples::response("list_payment_method_options"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_payment_method_options(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
) -> Result<Json<PaymentMethodOptionList>, Problem> {
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    Ok(Json(options(&state, auth.tenant_id, &customer).await?))
}

/// Start a payment method set-up
///
/// The page to send the customer's browser to, to add a card or a direct debit mandate from your
/// own UI. They come back to `return_url`.
#[utoipa::path(
    post,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/payment-method-setups",
    operation_id = "create_payment_method_setup",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    request_body(content = PaymentMethodSetupInput, content_type = "application/json", example = json!(crate::v2::examples::request("create_payment_method_setup"))),
    responses(
        (status = 201, description = "Started", body = PaymentMethodSetup, example = json!(crate::v2::examples::response("create_payment_method_setup"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The provider cannot take the customer yet (e.g. no email), as `detail` says", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A type the customer is not offered, or a `return_url` that is not http(s)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_payment_method_setup(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    Body(input): Body<PaymentMethodSetupInput>,
) -> Result<(StatusCode, Json<PaymentMethodSetup>), Problem> {
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let setup = start(&state, auth.tenant_id, &customer, input).await?;
    Ok((StatusCode::CREATED, Json(setup)))
}

/// List payment method options
///
/// The payment methods the customer may set up with `POST /payment-method-setups`.
#[utoipa::path(
    get,
    tag = "Customer",
    path = "/api/client/v2/payment-method-options",
    operation_id = "list_payment_method_options",
    responses(
        (status = 200, description = "The options", body = PaymentMethodOptionList),
    ),
    security(("customer_token" = []))
)]
pub async fn client_list_payment_method_options(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
) -> Result<Json<PaymentMethodOptionList>, Problem> {
    let customer = state
        .store
        .find_customer_by_id(auth.customer_id, auth.tenant_id)
        .await?;
    Ok(Json(options(&state, auth.tenant_id, &customer).await?))
}

/// Start a payment method set-up
///
/// The page to send the customer to, to add a card or a direct debit mandate; they come back to
/// `return_url`. Requires the `manage` scope, and the portal letting the customer change their
/// payment methods.
#[utoipa::path(
    post,
    tag = "Customer",
    path = "/api/client/v2/payment-method-setups",
    operation_id = "create_payment_method_setup",
    request_body(content = PaymentMethodSetupInput, content_type = "application/json"),
    responses(
        (status = 201, description = "Started", body = PaymentMethodSetup),
        (status = 403, description = "The portal does not let the customer change their payment methods", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The provider cannot take the customer yet, as `detail` says", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A type the customer is not offered, or a `return_url` that is not http(s)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn client_create_payment_method_setup(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Body(input): Body<PaymentMethodSetupInput>,
) -> Result<(StatusCode, Json<PaymentMethodSetup>), Problem> {
    state
        .store
        .resolve_portal_account(auth.tenant_id, auth.customer_id)
        .await?
        .ensure(AccountAction::ManagePaymentMethods)
        .map_err(|refusal| {
            Problem::new(
                StatusCode::FORBIDDEN,
                ProblemCode::Forbidden,
                refusal.message(),
            )
        })?;
    let customer = state
        .store
        .find_customer_by_id(auth.customer_id, auth.tenant_id)
        .await?;
    let setup = start(&state, auth.tenant_id, &customer, input).await?;
    Ok((StatusCode::CREATED, Json(setup)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portal_names_the_rail_it_opens() {
        assert_eq!(PaymentMethodSetupType::Card.rail(), "card");
        assert_eq!(PaymentMethodSetupType::DirectDebit.rail(), "direct_debit");
    }
}
