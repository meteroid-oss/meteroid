//! Writing customers through API v2 (ADR-0013 §11): create, a merge patch applied to the customer
//! as written and stored by the full update the dashboard uses, archive and restore, and the
//! portal token. Each on the store call v1 uses.
use super::model::{
    Customer, CustomerInput, PortalToken, PortalTokenInput, ShippingAddress, SignupInput,
    UpdateCustomer,
};
use super::read::render;
use super::resources::resource_input;
use crate::AppState;
use crate::auth::{DelegatedCredentials, RestrictedKeyPermissions};
use crate::v2::extract::{Body, Path, merge_patch};
use crate::v2::idempotency::{committed_write, holds_secret};
use crate::v2::ids;
use crate::v2::problem::{FieldError, Problem, ProblemCode};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use common_domain::einvoicing::ElectronicAddress;
use common_domain::ids::{AliasOr, InvoicingEntityId, TenantId};
use common_domain::timezone::InvalidTimezone;
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use error_stack::Report;
use http::StatusCode;
use meteroid_app::portal::self_service::{SIGNUP_UNAVAILABLE, SignupRefusal};
use meteroid_domain::api_key_permissions::ApiResource;
use meteroid_domain::customer_acquisition::{
    AcquisitionCapture, AcquisitionInput, Arrival, FirstTouch,
};
use meteroid_domain::errors::StoreError;
use meteroid_domain::jwt_claims::default_customer_portal_token_ttl;
use meteroid_domain::usage_levels::ChosenLevel;
use meteroid_domain::{self as domain, CustomerNew, CustomerUpdate};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::{
    CustomerAcquisitionInterface, CustomersInterface, ResourcesInterface,
};
use meteroid_store::services::signup::SignupOffer;
use std::str::FromStr;

/// The acquisition as the store takes it, its date checked.
fn acquisition_input(
    acquisition: &Option<super::model::Acquisition>,
) -> Result<Option<AcquisitionInput>, Problem> {
    let Some(a) = acquisition else {
        return Ok(None);
    };
    let touched_at = a
        .touched_at
        .as_deref()
        .map(|raw| crate::v2::documents::moment(raw, "/acquisition/touched_at"))
        .transpose()?
        .map(|at| at.naive_utc());
    Ok(Some(AcquisitionInput {
        touch: FirstTouch {
            source: a.source.clone(),
            medium: a.medium.clone(),
            campaign: a.campaign.clone(),
            content: a.content.clone(),
            term: a.term.clone(),
            landing_page: a.landing_page.clone(),
            referrer: a.referrer.clone(),
            touched_at,
        },
        motion: a.motion.map(Into::into),
        partner: a.partner.clone(),
    }))
}

/// Recorded after the customer is updated: a committed write never answers an error, so a
/// failure here is logged and the customer returned without it.
async fn record_acquisition(
    state: &AppState,
    tenant_id: TenantId,
    customer_id: common_domain::ids::CustomerId,
    input: Option<AcquisitionInput>,
) {
    let Some(input) = input.filter(|i| !i.is_empty()) else {
        return;
    };
    if let Err(error) = state
        .store
        .record_customer_acquisition(
            tenant_id,
            customer_id,
            input,
            AcquisitionCapture::Api,
            false,
        )
        .await
    {
        log::warn!("Failed to record the acquisition of customer {customer_id}: {error:?}");
    }
}

/// The customer written, as v2 reads it; as the store returned it when it cannot be read back
/// (the write is made all the same: a write committed never answers an error).
async fn written(
    state: &AppState,
    tenant_id: TenantId,
    status: StatusCode,
    customer: domain::Customer,
) -> Response {
    let read = render(state, tenant_id, customer.id).await;
    committed_write(status, read, || {
        let updated_at = customer.updated_at.unwrap_or(customer.created_at).and_utc();
        Customer::new(customer, updated_at)
    })
}

/// A trimmed text, none when blank.
fn text(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// The move a patch asks for: `None` leaves it, `Some(None)` cancels the pending one.
fn timezone_change(
    change: Option<Option<super::model::ScheduledTimezoneChangeInput>>,
) -> Result<Option<Option<meteroid_domain::TimezoneChangeRequest>>, Problem> {
    let Some(change) = change else {
        return Ok(None);
    };
    let Some(change) = change else {
        return Ok(Some(None));
    };
    let timezone = change.timezone.parse().map_err(|error: InvalidTimezone| {
        Problem::field(
            "/scheduled_timezone_change/timezone",
            "invalid",
            error.to_string(),
        )
    })?;
    Ok(Some(Some(meteroid_domain::TimezoneChangeRequest {
        timezone,
        effective_on: change.effective_on,
    })))
}

/// What the store is handed, read off a customer as written, every field checked first.
struct Written {
    external_id: Option<String>,
    name: String,
    currency: Option<String>,
    timezone: Option<common_domain::timezone::Timezone>,
    invoicing_entity_id: Option<InvoicingEntityId>,
    preferred_locales: Vec<String>,
    custom_properties: Option<serde_json::Value>,
    electronic_address: Option<ElectronicAddress>,
}

fn checked(input: &CustomerInput) -> Result<Written, Problem> {
    if let Some(external_id) = input.external_id.as_deref()
        && (external_id.trim().is_empty() || external_id.trim().len() > 255)
    {
        return Err(Problem::field(
            "/external_id",
            "invalid",
            "An external id is 1 to 255 bytes",
        ));
    }
    let name = text(&input.name).unwrap_or_default();
    if input.kind == super::model::CustomerKind::Company && name.is_empty() {
        return Err(Problem::field("/name", "required", "A company has a name"));
    }
    crate::v2::bounds::name(&name, "/name")?;
    use crate::v2::bounds::{MAX_CUSTOMER_LIST, count};
    count(
        input.invoicing.emails.len(),
        MAX_CUSTOMER_LIST,
        "/invoicing/emails",
        "emails",
    )?;
    count(
        input.invoicing.preferred_locales.len(),
        MAX_CUSTOMER_LIST,
        "/invoicing/preferred_locales",
        "locales",
    )?;
    count(
        input.tax.custom_rates.len(),
        MAX_CUSTOMER_LIST,
        "/tax/custom_rates",
        "rates",
    )?;
    let currency = input
        .currency
        .as_deref()
        .map(|currency| currency.trim().to_ascii_uppercase());
    if currency
        .as_ref()
        .is_some_and(|currency| currency.len() != 3)
    {
        return Err(Problem::field(
            "/currency",
            "invalid",
            "An ISO 4217 currency code, like EUR",
        ));
    }
    let timezone = input
        .timezone
        .as_deref()
        .map(|name| {
            name.parse().map_err(|error: InvalidTimezone| {
                Problem::field("/timezone", "invalid", error.to_string())
            })
        })
        .transpose()?;
    let invoicing_entity_id = input
        .invoicing
        .entity
        .as_deref()
        .map(|raw| {
            InvoicingEntityId::from_str(raw.trim()).map_err(|_| {
                Problem::field(
                    "/invoicing/entity",
                    "invalid",
                    format!("Not an invoicing entity id: {raw}"),
                )
            })
        })
        .transpose()?;
    let preferred_locales: Vec<String> = input
        .invoicing
        .preferred_locales
        .iter()
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect();
    meteroid_invoicing::lang::reject_unsupported_preferences(&preferred_locales).map_err(
        |tag| {
            Problem::field(
                "/invoicing/preferred_locales",
                "invalid",
                format!(
                    "No document is rendered in '{tag}'; one of {:?} at least",
                    meteroid_invoicing::lang::SUPPORTED
                ),
            )
        },
    )?;
    if input
        .custom_properties
        .as_ref()
        .is_some_and(|properties| !properties.is_object())
    {
        return Err(Problem::field(
            "/custom_properties",
            "invalid",
            "Custom properties are an object of values by key",
        ));
    }
    let electronic_address = input
        .invoicing
        .electronic_address
        .as_ref()
        .map(|address| {
            ElectronicAddress::parse_optional(Some(&address.scheme), Some(&address.value))
        })
        .transpose()
        .map(Option::flatten)
        .map_err(|e| Problem::field("/invoicing/electronic_address", "invalid", e.to_string()))?;
    Ok(Written {
        external_id: input
            .external_id
            .as_deref()
            .map(|external_id| external_id.trim().to_owned()),
        electronic_address,
        name,
        currency,
        timezone,
        invoicing_entity_id,
        preferred_locales,
        custom_properties: input.custom_properties.clone(),
    })
}

fn shipping(input: &Option<ShippingAddress>) -> Option<domain::ShippingAddress> {
    input.clone().map(Into::into)
}

fn tax_rates(input: &CustomerInput) -> Vec<domain::CustomerTaxRate> {
    input
        .tax
        .custom_rates
        .iter()
        .cloned()
        .map(Into::into)
        .collect()
}

fn emails(input: &CustomerInput) -> Vec<String> {
    input
        .invoicing
        .emails
        .iter()
        .map(|email| email.trim().to_owned())
        .filter(|email| !email.is_empty())
        .collect()
}

/// A unique violation on write read as the external id being taken.
fn external_id_taken(external_id: Option<String>) -> impl FnOnce(Report<StoreError>) -> Problem {
    move |error| {
        let problem = Problem::from(error);
        match (problem.code, external_id) {
            (ProblemCode::AlreadyExists, Some(external_id)) => {
                let message = format!("The external id '{external_id}' names another customer");
                let mut taken = Problem::conflict(ProblemCode::CodeTaken, message.clone());
                taken.errors.push(FieldError {
                    path: "/external_id".to_owned(),
                    code: "duplicate".to_owned(),
                    message,
                });
                taken
            }
            (_, _) => problem,
        }
    }
}

/// Create a customer
///
/// Answers the customer created. A company needs a `name`; an individual a `first_name`, a
/// `last_name` and a billing country, its `name` made of them. `currency` is one of the
/// tenant's, else set by the customer's first subscription, invoice or wallet credit, and fixed
/// once it has one of them; the invoicing entity is the tenant's default unless `invoicing.entity` names
/// another. An `external_id` another customer has is refused (`409 code_taken` at `/external_id`).
/// With `signup`, the customer is subscribed to a product family's sign-up plan in the same
/// transaction: a plan that cannot sign it up refuses the customer too (`422` under `/signup`).
#[utoipa::path(
    post,
    tag = "Customers",
    path = "/api/v2/customers",
    request_body(content = CustomerInput, example = json!(crate::v2::examples::request("create_customer"))),
    responses(
        (status = 201, description = "Created", body = Customer, example = json!(crate::v2::examples::response("create_customer"))),
        (status = 403, description = "`signup` when sign-up plans are not available (`feature_not_available`), or with a restricted key that cannot write subscriptions (`forbidden`)", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The external id names another customer (`code_taken`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused, or the sign-up plan cannot sign the customer up", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_customer(
    Extension(auth): Extension<AuthorizedAsTenant>,
    restricted: Option<Extension<RestrictedKeyPermissions>>,
    State(state): State<AppState>,
    Body(body): Body<CustomerInput>,
) -> Result<Response, Problem> {
    let written = checked(&body)?;
    if let Some(alias) = written.external_id.as_deref() {
        ids::check_customer_external_id(&state.store, auth.tenant_id, alias).await?;
    }
    let acquisition = acquisition_input(&body.acquisition)?;
    let offer = signup_offer(
        &state,
        &auth,
        restricted.as_ref().map(|Extension(key)| key),
        body.signup.as_ref(),
        written.currency.as_deref(),
    )
    .await?;
    let customer = CustomerNew {
        timezone: written.timezone,
        name: written.name,
        alias: written.external_id.clone(),
        billing_email: text(&body.email),
        invoicing_emails: emails(&body),
        phone: text(&body.phone),
        currency: written.currency,
        billing_address: body.billing_address.clone().map(Into::into),
        shipping_address: shipping(&body.shipping_address),
        invoicing_entity_id: written.invoicing_entity_id,
        force_created_date: None,
        vat_number: text(&body.tax.vat_number),
        legal_number: text(&body.tax.legal_number),
        buyer_reference: text(&body.invoicing.buyer_reference),
        electronic_address: written.electronic_address,
        custom_taxes: tax_rates(&body),
        tax_status: body.tax.status.into(),
        exemption_reason: text(&body.tax.exemption_reason),
        connected_account_id: None,
        custom_properties: written.custom_properties.unwrap_or(serde_json::Value::Null),
        preferred_locales: written.preferred_locales,
        customer_type: body.kind.into(),
        first_name: text(&body.first_name),
        last_name: text(&body.last_name),
    };
    let arrival = Arrival {
        via: AcquisitionCapture::Api,
        acquisition: acquisition.unwrap_or_default(),
    };
    let created = match offer {
        Some(offer) => {
            state
                .services
                .create_customer_on_signup(
                    auth.as_actor(),
                    auth.tenant_id,
                    customer,
                    offer,
                    Some(arrival),
                )
                .await
        }
        None => {
            state
                .store
                .insert_customer_via(auth.as_actor(), customer, auth.tenant_id, arrival)
                .await
        }
    }
    .map_err(external_id_taken(written.external_id))?;
    Ok(self::written(&state, auth.tenant_id, StatusCode::CREATED, created).await)
}

/// The sign-up offer `signup` asks for a customer in `currency`, checked as v1 checks it: the
/// subscriptions write permission of a restricted key, then the edition. A refusal of the family's plan is at `/signup/product_family`, of a level at `/signup/levels`.
async fn signup_offer(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    restricted: Option<&RestrictedKeyPermissions>,
    signup: Option<&SignupInput>,
    currency: Option<&str>,
) -> Result<Option<SignupOffer>, Problem> {
    let Some(signup) = signup else {
        return Ok(None);
    };
    // The sign-up plan starts a subscription: as `POST /subscriptions` is checked.
    if !RestrictedKeyPermissions::allow(restricted, ApiResource::Subscriptions, true) {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            ProblemCode::Forbidden,
            "A customer subscribed to a sign-up plan needs the subscriptions write permission",
        ));
    }
    let family = match signup.product_family.as_deref() {
        Some(raw) => Some(
            ids::product_family_id(state, auth.tenant_id, raw)
                .await
                .map_err(|_| {
                    Problem::field(
                        "/signup/product_family",
                        "not_found",
                        format!("product family {} not found", raw.trim()),
                    )
                })?,
        ),
        None => None,
    };
    let mut levels = Vec::with_capacity(signup.levels.len());
    for (code, raw) in &signup.levels {
        let path = format!("/signup/levels/{code}");
        let included = crate::v2::subscriptions::resolve::count(raw, &path)?;
        let product_id = ids::product_id(state, auth.tenant_id, code)
            .await
            .map_err(|_| Problem::field(&path, "not_found", format!("product {code} not found")))?;
        levels.push(ChosenLevel {
            product_id: Some(product_id),
            included,
        });
    }
    let offer = |pointer: &'static str, chosen: Vec<ChosenLevel>| async move {
        state
            .portal_self_service
            .signup_offer(
                auth.organization_id,
                auth.tenant_id,
                family,
                currency,
                &chosen,
            )
            .await
            .map_err(|refusal| match refusal {
                SignupRefusal::Unavailable => Problem::feature_not_available(SIGNUP_UNAVAILABLE),
                SignupRefusal::Store(error) => Problem::at(pointer, error),
            })
    };
    let plain = offer("/signup/product_family", Vec::new()).await?;
    if levels.is_empty() {
        return Ok(Some(plain));
    }
    offer("/signup/levels", levels).await.map(Some)
}

/// Update a customer
///
/// A JSON merge patch of the customer as written (`POST /customers`): a field left out is
/// unchanged, `null` clears it, an object (an address, `tax`, `invoicing`,
/// `custom_properties`) is merged field by field and a list is replaced.
#[utoipa::path(
    patch,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    request_body(content = UpdateCustomer, content_type = "application/merge-patch+json", example = json!(crate::v2::examples::request("update_customer"))),
    responses(
        (status = 200, description = "Updated", body = Customer, example = json!(crate::v2::examples::response("update_customer"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The external id names another customer (`code_taken`)", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_customer(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    Body(patch): Body<serde_json::Value>,
) -> Result<Response, Problem> {
    if !patch.is_object() {
        return Err(Problem::invalid_request(
            "A merge patch of a customer is a JSON object",
        ));
    }
    // Refuses a field of the wrong type before anything is read.
    let update = crate::v2::extract::from_value::<UpdateCustomer>(patch.clone())?;
    let scheduled_timezone_change = timezone_change(update.scheduled_timezone_change)?;
    let mut patch = patch;
    if let Some(fields) = patch.as_object_mut() {
        // Not a field of the customer as written: handed to the store on its own.
        fields.remove("scheduled_timezone_change");
    }
    let existing = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let mut target =
        serde_json::to_value(CustomerInput::of(&existing)).map_err(|_| Problem::internal())?;
    merge_patch(&mut target, &patch);
    let body: CustomerInput = serde_json::from_value(target).map_err(|error| {
        Problem::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::ValidationFailed,
            format!("The customer patched is refused: {error}"),
        )
    })?;
    let written = checked(&body)?;
    if let Some(alias) = written.external_id.as_deref()
        && existing.alias.as_deref() != Some(alias)
    {
        ids::check_customer_external_id(&state.store, auth.tenant_id, alias).await?;
    }
    let acquisition = acquisition_input(&body.acquisition)?;
    let updated = state
        .store
        .update_customer(
            auth.as_actor(),
            auth.tenant_id,
            CustomerUpdate {
                scheduled_timezone_change,
                id_or_alias: AliasOr::Id(existing.id),
                name: written.name,
                alias: written.external_id.clone(),
                billing_email: text(&body.email),
                invoicing_emails: emails(&body),
                phone: text(&body.phone),
                currency: written.currency,
                billing_address: body.billing_address.clone().map(Into::into),
                shipping_address: shipping(&body.shipping_address),
                invoicing_entity_id: written
                    .invoicing_entity_id
                    .unwrap_or(existing.invoicing_entity_id),
                vat_number: text(&body.tax.vat_number),
                legal_number: text(&body.tax.legal_number),
                buyer_reference: text(&body.invoicing.buyer_reference),
                electronic_address: written.electronic_address,
                custom_taxes: tax_rates(&body),
                tax_status: body.tax.status.into(),
                exemption_reason: text(&body.tax.exemption_reason),
                // The whole bag as patched: a property cleared is gone.
                custom_properties: written
                    .custom_properties
                    .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new())),
                preferred_locales: written.preferred_locales,
                customer_type: body.kind.into(),
                first_name: text(&body.first_name),
                last_name: text(&body.last_name),
            },
        )
        .await
        .map_err(external_id_taken(written.external_id))?;
    record_acquisition(&state, auth.tenant_id, updated.id, acquisition).await;
    Ok(self::written(&state, auth.tenant_id, StatusCode::OK, updated).await)
}

/// A refusal of the customer's state (live subscriptions) reads as a conflict.
fn state_refusal(error: Report<StoreError>) -> Problem {
    let problem = Problem::from(error);
    if problem.code == ProblemCode::ValidationFailed {
        Problem::conflict(ProblemCode::Conflict, problem.detail.unwrap_or_default())
    } else {
        problem
    }
}

/// Archive a customer
///
/// Nothing linked to it is deleted. A customer with a subscription that is active, in trial or
/// waiting for its activation is refused: cancel them first.
#[utoipa::path(
    post,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/archive",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    responses(
        (status = 200, description = "Archived", body = Customer, example = json!(crate::v2::examples::response("archive_customer"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The customer has live subscriptions (`customer_has_live_subscriptions`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn archive_customer(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
) -> Result<Response, Problem> {
    let mut customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    if customer.archived_at.is_none() {
        state
            .store
            .archive_customer(auth.as_actor(), auth.tenant_id, AliasOr::Id(customer.id))
            .await
            .map_err(state_refusal)?;
        customer.archived_at = Some(common_clock::now().naive_utc());
    }
    Ok(written(&state, auth.tenant_id, StatusCode::OK, customer).await)
}

/// Restore an archived customer
///
/// Brings the customer back into lists and new uses, and answers it. Restoring a live customer
/// changes nothing.
#[utoipa::path(
    post,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/unarchive",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    responses(
        (status = 200, description = "Restored", body = Customer, example = json!(crate::v2::examples::response("unarchive_customer"))),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn unarchive_customer(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
) -> Result<Response, Problem> {
    let mut customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    if customer.archived_at.is_some() {
        state
            .store
            .unarchive_customer(auth.as_actor(), auth.tenant_id, AliasOr::Id(customer.id))
            .await
            .map_err(state_refusal)?;
        customer.archived_at = None;
    }
    Ok(written(&state, auth.tenant_id, StatusCode::OK, customer).await)
}

/// Issue a portal token
///
/// A token opening the customer portal, or reading the customer's billing state from a browser
/// with the read scope. The body may be left out: a day, every scope.
#[utoipa::path(
    post,
    tag = "Customers",
    path = "/api/v2/customers/{id_or_external_id}/portal-token",
    params(("id_or_external_id" = String, Path, description = "Customer id, or its external id")),
    request_body(content = PortalTokenInput, content_type = "application/json", example = json!(crate::v2::examples::request("create_portal_token"))),
    responses(
        (status = 201, description = "Issued", body = PortalToken),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_portal_token(
    Extension(auth): Extension<AuthorizedAsTenant>,
    delegated: Option<Extension<DelegatedCredentials>>,
    State(state): State<AppState>,
    Path(id_or_external_id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Response, Problem> {
    let input: PortalTokenInput = if body.iter().all(u8::is_ascii_whitespace) {
        PortalTokenInput::default()
    } else {
        crate::v2::extract::read_body(&body)?
    };
    let ttl = match input.expires_in {
        Some(seconds) if !(60..=2_592_000).contains(&seconds) => {
            return Err(Problem::field(
                "/expires_in",
                "invalid",
                "A token lives 60 seconds to 30 days (2592000)",
            ));
        }
        Some(seconds) => chrono::Duration::seconds(i64::from(seconds)),
        None => default_customer_portal_token_ttl(),
    };
    if input.scopes.as_ref().is_some_and(Vec::is_empty) {
        return Err(Problem::field(
            "/scopes",
            "invalid",
            "A token has a scope at least; leave scopes out for every one",
        ));
    }
    crate::v2::checkout_sessions::redirect("return_url", input.return_url.as_deref())?;
    let customer = ids::customer(&state, auth.tenant_id, &id_or_external_id).await?;
    let claims = resource_input(
        &state,
        auth.tenant_id,
        customer.id,
        input.resource.as_ref(),
        input.attributes,
        "/resource",
    )
    .await?;
    state
        .store
        .resolve_resource_input(auth.tenant_id, customer.id, &claims)
        .await
        .map_err(|error| Problem::at("/attributes", error))?;
    let issued = state
        .store
        .customer_portal_token(
            auth.tenant_id,
            customer.id,
            ttl,
            input
                .scopes
                .map(|scopes| scopes.into_iter().map(Into::into).collect()),
            delegated.is_some(),
            claims.into(),
            input.return_url,
        )
        .await?;
    let expires_at = issued.expires_at.ok_or_else(Problem::internal)?;
    let token = issued.token;
    let issued = Json(PortalToken {
        url: format!(
            "{}/portal/customer?token={token}",
            state.portal_url.trim_end_matches('/')
        ),
        token,
        expires_at: ApiDateTime::utc(expires_at),
        api_url: state.api_url.clone(),
    });
    // A bearer token, valid up to 30 days: its key never keeps the token.
    Ok(holds_secret(axum::response::IntoResponse::into_response((
        StatusCode::CREATED,
        issued,
    ))))
}

#[cfg(test)]
mod tests {
    use super::merge_patch;
    use serde_json::json;

    #[test]
    fn a_merge_patch_merges_objects_clears_nulls_and_replaces_lists() {
        let mut target = json!({
            "name": "Acme",
            "email": "billing@acme.test",
            "billing_address": {"line1": "1 rue", "city": "Paris", "country": "FR"},
            "invoicing": {"emails": ["a@acme.test"], "preferred_locales": ["fr-FR"]},
            "custom_properties": {"tier": "gold", "region": "eu"}
        });
        merge_patch(
            &mut target,
            &json!({
                "email": null,
                "billing_address": {"city": "Lyon"},
                "invoicing": {"emails": ["b@acme.test"]},
                "custom_properties": {"tier": null, "segment": "smb"}
            }),
        );
        assert_eq!(
            target,
            json!({
                "name": "Acme",
                "billing_address": {"line1": "1 rue", "city": "Lyon", "country": "FR"},
                "invoicing": {"emails": ["b@acme.test"], "preferred_locales": ["fr-FR"]},
                "custom_properties": {"region": "eu", "segment": "smb"}
            })
        );
    }
}
