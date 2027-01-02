use crate::addresses::model::{Address, ShippingAddress};
use crate::currencies::model::Currency;
use crate::einvoicing::ElectronicAddress;
use common_domain::auth::PortalScope;
use common_domain::ids::{CustomerId, InvoicingEntityId, string_serde, string_serde_opt};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_rest_common::model::{PaginatedRequest, PaginationResponse};
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

/// Company vs. individual (B2C). Defaults to `COMPANY`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToSchema, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CustomerType {
    #[default]
    Company,
    Individual,
}

#[derive(Clone, ToSchema, serde::Serialize, serde::Deserialize, Debug)]
pub struct CustomTaxRate {
    pub tax_code: String,
    pub name: String,
    /// A decimal string; a JSON number is read too.
    #[serde(serialize_with = "rust_decimal::serde::str::serialize")]
    #[schema(value_type = String)]
    pub rate: rust_decimal::Decimal,
}

#[derive(ToSchema, IntoParams, serde::Serialize, serde::Deserialize, Validate)]
#[into_params(parameter_in = Query)]
pub struct CustomerFilters {
    pub search: Option<String>,
    /// Flattened into the list's query, a value reads as text: parsed from it.
    #[serde(
        default,
        deserialize_with = "meteroid_rest_common::query::empty_string_as_none"
    )]
    pub archived: Option<bool>,
}

#[derive(ToSchema, IntoParams, serde::Serialize, serde::Deserialize, Validate)]
#[into_params(parameter_in = Query)]
pub struct CustomerListRequest {
    #[serde(flatten)]
    #[validate(nested)]
    pub pagination: PaginatedRequest,
    #[serde(flatten)]
    #[validate(nested)]
    pub customer_filters: CustomerFilters,
    /// Sort order. Format: `column.direction`. Allowed columns: `name`, `email`, `alias`, `created_at`. Direction: `asc` or `desc`. Default: `created_at.desc`.
    pub order_by: Option<String>,
}

#[derive(Clone, ToSchema, serde::Serialize, serde::Deserialize)]
pub struct Customer {
    #[serde(with = "string_serde")]
    pub id: CustomerId,
    pub name: String,
    #[serde(default)]
    pub customer_type: CustomerType,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub alias: Option<String>,
    pub billing_email: Option<String>,
    pub invoicing_emails: Vec<String>,
    pub phone: Option<String>,
    pub billing_address: Option<Address>,
    pub shipping_address: Option<ShippingAddress>,
    /// The customer's currency; the tenant's reporting currency until its first subscription,
    /// invoice or wallet credit sets one.
    pub currency: Currency,
    /// The IANA timezone the customer's billing days start in, at local midnight.
    pub timezone: String,
    #[serde(with = "string_serde")]
    pub invoicing_entity_id: InvoicingEntityId,
    pub vat_number: Option<String>,
    /// BT-47 — the buyer's national register identifier (SIREN/SIRET, HRB).
    pub legal_number: Option<String>,
    /// BT-10 — the reference the buyer routes invoices by (a Leitweg-ID for German
    /// public bodies). Required by XRechnung.
    pub buyer_reference: Option<String>,
    /// BT-49 — where the buyer receives e-invoices.
    pub electronic_address: Option<ElectronicAddress>,
    pub custom_taxes: Vec<CustomTaxRate>,
    pub connected_account_id: Option<String>,
    /// User-defined custom property values, keyed by definition `key`.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
    /// Preferred document languages, most-preferred first (BCP-47 tags, e.g.
    /// `["fr-FR", "en"]`); overrides the invoicing entity default.
    pub preferred_locales: Vec<String>,
    /// Deprecated: the first entry of `preferred_locales`.
    #[schema(deprecated)]
    pub invoicing_language: Option<String>,
}

#[derive(ToSchema, serde::Serialize, serde::Deserialize, Validate, Debug)]
pub struct CustomerCreateRequest {
    /// Required for `COMPANY`. Ignored for `INDIVIDUAL`: derived from `first_name` + `last_name`.
    #[serde(default)]
    pub name: String,
    /// `INDIVIDUAL` requires `first_name`, `last_name`, and a billing-address country.
    #[serde(default)]
    pub customer_type: CustomerType,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub alias: Option<String>,
    pub billing_email: Option<String>,
    #[serde(default)]
    #[validate(length(max = 50))]
    pub invoicing_emails: Vec<String>,
    pub phone: Option<String>,
    /// One of the tenant's currencies. Omitted: the first subscription, invoice or wallet
    /// credit sets it.
    pub currency: Option<Currency>,
    /// An IANA timezone (`Europe/Paris`) the customer's billing days start in, at local midnight;
    /// the invoicing entity's when omitted.
    pub timezone: Option<String>,
    pub billing_address: Option<Address>,
    pub shipping_address: Option<ShippingAddress>,
    #[serde(default, with = "string_serde_opt")]
    pub invoicing_entity_id: Option<InvoicingEntityId>,
    pub vat_number: Option<String>,
    /// BT-47 — the buyer's national register identifier (SIREN/SIRET, HRB).
    pub legal_number: Option<String>,
    /// BT-10 — the reference the buyer routes invoices by (a Leitweg-ID for German
    /// public bodies). Required by XRechnung.
    pub buyer_reference: Option<String>,
    /// BT-49 — where the buyer receives e-invoices.
    pub electronic_address: Option<ElectronicAddress>,
    #[serde(default)]
    #[validate(length(max = 50))]
    pub custom_taxes: Vec<CustomTaxRate>,
    pub is_tax_exempt: Option<bool>,
    /// Free-text legal exemption mention surfaced on exempt invoices.
    pub exemption_reason: Option<String>,
    pub connected_account_id: Option<String>,
    /// User-defined custom property values, keyed by definition `key`. Validated against the
    /// tenant's `CUSTOMER` property definitions. Omit to leave unset.
    #[serde(default)]
    #[schema(value_type = Option<serde_json::Value>)]
    pub custom_properties: Option<serde_json::Value>,
    /// Preferred document languages, most-preferred first (BCP-47 tags, e.g.
    /// `["fr-FR", "en"]`); overrides the invoicing entity default. The first one the
    /// renderer has a template for wins, so an unsupported entry alongside a supported
    /// one just falls through; a list of only unsupported ones is rejected.
    #[serde(default)]
    #[validate(length(max = 50))]
    pub preferred_locales: Option<Vec<String>>,
    /// Deprecated: use `preferred_locales`. Applied only when `preferred_locales` is absent.
    #[serde(default)]
    #[schema(deprecated)]
    pub invoicing_language: Option<String>,
    /// Subscribes the customer to the sign-up plan of `signup_product_family_id`, or of the only
    /// product line that has one, where sign-up plans are available.
    #[serde(default)]
    pub subscribe_to_signup_plan: bool,
    #[serde(default, with = "string_serde_opt")]
    #[schema(value_type = Option<String>)]
    pub signup_product_family_id: Option<common_domain::ids::ProductFamilyId>,
}

#[derive(ToSchema, serde::Serialize, serde::Deserialize, Validate)]
pub struct CustomerUpdateRequest {
    /// Required for `COMPANY`. Ignored for `INDIVIDUAL`: derived from `first_name` + `last_name`.
    #[serde(default)]
    pub name: String,
    /// `INDIVIDUAL` requires `first_name`, `last_name`, and a billing-address country.
    /// Omit to keep the stored type — a full replace never silently reclassifies a customer.
    #[serde(default)]
    pub customer_type: Option<CustomerType>,
    /// Omit to keep the stored value (a full replace does not blank a person's name).
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub alias: Option<String>,
    pub billing_email: Option<String>,
    #[validate(length(max = 50))]
    pub invoicing_emails: Vec<String>,
    pub phone: Option<String>,
    /// Omit to keep the stored value. Fixed once the customer has a live subscription, a
    /// finalized invoice or credits in it; never removed.
    pub currency: Option<Currency>,
    /// An IANA timezone (`Europe/Paris`) the customer's billing days start in; omit to keep it.
    /// A new timezone takes effect right away if the customer hasn't been billed yet. Otherwise it
    /// starts on a later day, at the earliest tomorrow in whichever timezone is ahead. Sending
    /// the timezone in effect today cancels a scheduled change.
    pub timezone: Option<String>,
    pub billing_address: Option<Address>,
    pub shipping_address: Option<ShippingAddress>,
    #[serde(with = "string_serde")]
    pub invoicing_entity_id: InvoicingEntityId,
    pub vat_number: Option<String>,
    /// BT-47 — the buyer's national register identifier (SIREN/SIRET, HRB).
    pub legal_number: Option<String>,
    /// BT-10 — the reference the buyer routes invoices by (a Leitweg-ID for German
    /// public bodies). Required by XRechnung.
    pub buyer_reference: Option<String>,
    /// BT-49 — where the buyer receives e-invoices. A full replace: omit it to clear it.
    pub electronic_address: Option<ElectronicAddress>,
    #[validate(length(max = 50))]
    pub custom_taxes: Vec<CustomTaxRate>,
    pub is_tax_exempt: Option<bool>,
    /// User-defined custom property values (full replace). Omit to leave unchanged.
    #[serde(default)]
    #[schema(value_type = Option<serde_json::Value>)]
    pub custom_properties: Option<serde_json::Value>,
    /// Preferred document languages, most-preferred first (BCP-47 tags, e.g.
    /// `["fr-FR", "en"]`); overrides the invoicing entity default. Omit or send `[]` to
    /// reset to that default (full-replace update).
    #[serde(default)]
    #[validate(length(max = 50))]
    pub preferred_locales: Option<Vec<String>>,
    /// Deprecated: use `preferred_locales`. Applied only when `preferred_locales` is absent.
    #[serde(default)]
    #[schema(deprecated)]
    pub invoicing_language: Option<String>,
    /// Free-text legal exemption mention surfaced on exempt invoices.
    pub exemption_reason: Option<String>,
}

#[derive(ToSchema, serde::Serialize, serde::Deserialize, Validate, Default)]
pub struct CustomerPatchRequest {
    pub name: Option<String>,
    pub customer_type: Option<CustomerType>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub alias: Option<String>,
    pub billing_email: Option<String>,
    #[validate(length(max = 50))]
    pub invoicing_emails: Option<Vec<String>>,
    pub phone: Option<String>,
    pub currency: Option<Currency>,
    /// An IANA timezone (`Europe/Paris`) the customer's billing days start in; omit to keep it.
    /// A new timezone takes effect right away if the customer hasn't been billed yet. Otherwise it
    /// starts on a later day, at the earliest tomorrow in whichever timezone is ahead. Sending
    /// the timezone in effect today cancels a scheduled change.
    pub timezone: Option<String>,
    pub billing_address: Option<Address>,
    pub shipping_address: Option<ShippingAddress>,
    #[serde(default, with = "string_serde_opt")]
    pub invoicing_entity_id: Option<InvoicingEntityId>,
    pub vat_number: Option<String>,
    /// BT-47 — the buyer's national register identifier (SIREN/SIRET, HRB).
    pub legal_number: Option<String>,
    /// BT-10 — the reference the buyer routes invoices by (a Leitweg-ID for German
    /// public bodies). Required by XRechnung.
    pub buyer_reference: Option<String>,
    /// BT-49 — where the buyer receives e-invoices. Omit to leave it unchanged; an empty
    /// `scheme` and `value` clear it.
    pub electronic_address: Option<ElectronicAddress>,
    #[validate(length(max = 50))]
    pub custom_taxes: Option<Vec<CustomTaxRate>>,
    pub is_tax_exempt: Option<bool>,
    /// Partial update of custom property values (merge; send a key with `null` to remove it).
    /// Omit to leave unchanged.
    #[serde(default)]
    #[schema(value_type = Option<serde_json::Value>)]
    pub custom_properties: Option<serde_json::Value>,
    /// Preferred document languages, most-preferred first (BCP-47 tags, e.g.
    /// `["fr-FR", "en"]`); overrides the invoicing entity default. Omit to leave
    /// unchanged, send `[]` to reset to that default.
    #[serde(default)]
    #[validate(length(max = 50))]
    pub preferred_locales: Option<Vec<String>>,
    /// Deprecated: use `preferred_locales`. Applied only when `preferred_locales` is absent.
    #[serde(default)]
    #[schema(deprecated)]
    pub invoicing_language: Option<String>,
    /// Free-text legal exemption mention surfaced on exempt invoices.
    pub exemption_reason: Option<String>,
}

// TODO : allow importing from stripe
// => Allow providing a stripe customer id and load the customer methods from stripe

#[derive(ToSchema, serde::Serialize, serde::Deserialize)]
pub struct CustomerListResponse {
    pub data: Vec<Customer>,
    pub pagination_meta: PaginationResponse,
}

/// What a customer portal token may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ToSchema, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomerPortalScope {
    /// Read the customer's billing data: subscriptions, usage, invoices, entitlements.
    Read,
    /// Change plans, pay invoices and manage payment methods. Implies `read`.
    Manage,
}

impl From<CustomerPortalScope> for PortalScope {
    fn from(scope: CustomerPortalScope) -> Self {
        match scope {
            CustomerPortalScope::Read => PortalScope::Read,
            CustomerPortalScope::Manage => PortalScope::Manage,
        }
    }
}

#[derive(ToSchema, serde::Serialize, serde::Deserialize, Default)]
pub struct CustomerPortalTokenRequest {
    /// Token lifetime in seconds. Defaults to 86400 (24 hours).
    /// Must be between 60 and 2592000 (30 days).
    pub expires_in_seconds: Option<u32>,
    /// Scopes granted to the token. Defaults to `["read", "manage"]`.
    /// Use `["read"]` for tokens that only read billing state, e.g. to gate features in a browser.
    #[schema(min_items = 1)]
    pub scopes: Option<Vec<CustomerPortalScope>>,
    /// The one resource the token's entitlement checks are for, by one of its type's keys, e.g.
    /// `{"site_id": "s1"}`. The client API refuses any other; without it, the customer only.
    pub resources: Option<std::collections::BTreeMap<String, String>>,
    /// Attributes of that resource the token asserts, e.g. `{"site.environment": "staging"}`.
    pub attributes: Option<std::collections::BTreeMap<String, String>>,
    /// Your page to send the customer back to after a payment provider's own page (adding a card
    /// or a mandate, paying an invoice), with `meteroid_status=succeeded|processing|failed|canceled`.
    /// A hint for your UI: confirm through the API or a webhook. Without it, the customer stays on
    /// the portal. An embedded portal ignores it: its tab closes and the embed reports the outcome.
    pub return_url: Option<String>,
}

#[derive(ToSchema, serde::Serialize, serde::Deserialize)]
pub struct CustomerPortalTokenResponse {
    /// Opaque token for portal access
    pub token: String,
    /// When the token expires (RFC 3339)
    pub expires_at: ApiDateTime,
    /// Base URL of the customer portal
    pub portal_url: String,
    /// Hosted customer portal URL, token included
    pub portal_link: String,
    /// Base URL of the public REST API
    pub api_url: String,
}
