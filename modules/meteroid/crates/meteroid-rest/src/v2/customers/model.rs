//! The customer resources of API v2 (ADR-0013 §11): what a customer reads as, what creating one
//! takes (and what a merge patch is applied to), and the portal token.
use crate::einvoicing::ElectronicAddress;
use crate::v2::pagination::Order;
use chrono::{DateTime, Utc};
use common_domain::country::CountryCode;
use common_domain::ids::{CustomerId, InvoicingEntityId};
use meteroid_domain::enums::CustomerType;
use meteroid_domain::{
    self as domain, CustomerTaxRate, CustomerTaxStatus, VatNumberValidationStatus,
};
use meteroid_rest_common::datetime::ApiDateTime;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, ToSchema};

// ── Shared ──────────────────────────────────────────────────────────

/// A company, or a person (B2C): a person is named by `first_name` and `last_name`, and needs a
/// billing country. `company`: a business, named by `name` (the default); `individual`: a person,
/// whose `name` is made of `first_name` and `last_name`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CustomerKind {
    #[default]
    Company,
    Individual,
}

impl From<CustomerType> for CustomerKind {
    fn from(kind: CustomerType) -> Self {
        match kind {
            CustomerType::Company => CustomerKind::Company,
            CustomerType::Individual => CustomerKind::Individual,
        }
    }
}

impl From<CustomerKind> for CustomerType {
    fn from(kind: CustomerKind) -> Self {
        match kind {
            CustomerKind::Company => CustomerType::Company,
            CustomerKind::Individual => CustomerType::Individual,
        }
    }
}

/// How the customer's invoices are taxed: normally, not at all (with an `exemption_reason`), or
/// with the tax due by the customer (reverse charge). `taxable`: taxed at the rates that apply
/// (the default); `exempt`: no tax, the `exemption_reason` printed; `reverse_charge`: no tax
/// charged, the customer accounts for it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaxStatus {
    #[default]
    Taxable,
    Exempt,
    ReverseCharge,
}

impl From<CustomerTaxStatus> for TaxStatus {
    fn from(status: CustomerTaxStatus) -> Self {
        match status {
            CustomerTaxStatus::Taxable => TaxStatus::Taxable,
            CustomerTaxStatus::Exempt => TaxStatus::Exempt,
            CustomerTaxStatus::ReverseCharge => TaxStatus::ReverseCharge,
        }
    }
}

impl From<TaxStatus> for CustomerTaxStatus {
    fn from(status: TaxStatus) -> Self {
        match status {
            TaxStatus::Taxable => CustomerTaxStatus::Taxable,
            TaxStatus::Exempt => CustomerTaxStatus::Exempt,
            TaxStatus::ReverseCharge => CustomerTaxStatus::ReverseCharge,
        }
    }
}

/// The VIES check of the VAT number: `pending` (not checked yet), `valid`, `invalid`, or
/// `unavailable` (VIES could not answer).
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VatNumberStatus {
    Pending,
    Valid,
    Invalid,
    Unavailable,
}

impl From<VatNumberValidationStatus> for VatNumberStatus {
    fn from(status: VatNumberValidationStatus) -> Self {
        match status {
            VatNumberValidationStatus::Pending => VatNumberStatus::Pending,
            VatNumberValidationStatus::Valid => VatNumberStatus::Valid,
            VatNumberValidationStatus::Invalid => VatNumberStatus::Invalid,
            VatNumberValidationStatus::Unavailable => VatNumberStatus::Unavailable,
        }
    }
}

/// A postal address; every part may be left out.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Address {
    /// The street and number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line1: Option<String>,
    /// The rest of the street address: a building, a suite, a floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line2: Option<String>,
    /// The city or locality.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    /// State, province or region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The postal or ZIP code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postal_code: Option<String>,
    /// ISO 3166-1 alpha-2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<CountryCode>,
}

impl From<domain::Address> for Address {
    fn from(address: domain::Address) -> Self {
        Address {
            line1: address.line1,
            line2: address.line2,
            city: address.city,
            state: address.state,
            postal_code: address.zip_code,
            country: address.country,
        }
    }
}

impl From<Address> for domain::Address {
    fn from(address: Address) -> Self {
        domain::Address {
            line1: address.line1,
            line2: address.line2,
            city: address.city,
            state: address.state,
            zip_code: address.postal_code,
            country: address.country,
        }
    }
}

/// Where goods are shipped: the billing address, or another.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct ShippingAddress {
    /// Goods are shipped to the billing address; `address` is then not read. `false` by default.
    #[serde(default)]
    pub same_as_billing: bool,
    /// Where goods are shipped, when not to the billing address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<Address>,
}

impl From<domain::ShippingAddress> for ShippingAddress {
    fn from(shipping: domain::ShippingAddress) -> Self {
        ShippingAddress {
            same_as_billing: shipping.same_as_billing,
            address: shipping.address.map(Into::into),
        }
    }
}

impl From<ShippingAddress> for domain::ShippingAddress {
    fn from(shipping: ShippingAddress) -> Self {
        domain::ShippingAddress {
            same_as_billing: shipping.same_as_billing,
            address: shipping.address.map(Into::into),
        }
    }
}

/// A tax rate applied to this customer's invoices in place of the computed ones.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CustomTaxRate {
    /// The tax's accounting code, kept on the invoice's tax breakdown.
    pub tax_code: String,
    /// The tax's name, printed on the invoice (`VAT`, `GST`).
    pub name: String,
    /// A percentage as a decimal string: `"20"` is 20%.
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal", example = "20")]
    pub rate: Decimal,
}

impl From<CustomerTaxRate> for CustomTaxRate {
    fn from(rate: CustomerTaxRate) -> Self {
        CustomTaxRate {
            tax_code: rate.tax_code,
            name: rate.name,
            rate: crate::v2::documents::percent(rate.rate),
        }
    }
}

impl From<CustomTaxRate> for CustomerTaxRate {
    fn from(rate: CustomTaxRate) -> Self {
        CustomerTaxRate {
            tax_code: rate.tax_code,
            name: rate.name,
            rate: crate::v2::documents::fraction(rate.rate),
        }
    }
}

// ── Reading ─────────────────────────────────────────────────────────

/// How the customer is taxed, and the identifiers its invoices carry.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerTax {
    /// How the customer's invoices are taxed.
    pub status: TaxStatus,
    /// The legal mention printed on an exempt customer's invoices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exemption_reason: Option<String>,
    /// The customer's VAT or tax identification number, printed on its invoices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vat_number: Option<String>,
    /// The VIES check of `vat_number`; absent when there is none to check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vat_number_status: Option<VatNumberStatus>,
    /// The national register identifier (SIREN/SIRET, HRB…), BT-47 of an e-invoice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legal_number: Option<String>,
    /// Tax rates applied to the customer's invoices in place of the computed ones; empty when
    /// the computed ones apply.
    pub custom_rates: Vec<CustomTaxRate>,
}

/// How the customer's invoices are issued and sent.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerInvoicing {
    /// The invoicing entity issuing them (`GET /api/v2/invoicing-entities/{id}`).
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub entity: InvoicingEntityId,
    /// Where invoices are sent, beside `email`.
    pub emails: Vec<String>,
    /// Document languages, most preferred first (BCP 47); empty follows the invoicing entity.
    pub preferred_locales: Vec<String>,
    /// The reference the customer routes invoices by (a Leitweg-ID), BT-10 of an e-invoice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buyer_reference: Option<String>,
    /// Where the customer receives e-invoices, BT-49 of an e-invoice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub electronic_address: Option<ElectronicAddress>,
}

/// How the customer was acquired.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AcquisitionMotion {
    /// Signed up and bought on its own.
    SelfServe,
    /// Brought in by sales.
    Sales,
    /// Brought in by a partner or marketplace.
    Partner,
}

impl From<AcquisitionMotion> for domain::customer_acquisition::AcquisitionMotion {
    fn from(motion: AcquisitionMotion) -> Self {
        match motion {
            AcquisitionMotion::SelfServe => Self::SelfServe,
            AcquisitionMotion::Sales => Self::Sales,
            AcquisitionMotion::Partner => Self::Partner,
        }
    }
}

impl From<domain::customer_acquisition::AcquisitionMotion> for AcquisitionMotion {
    fn from(motion: domain::customer_acquisition::AcquisitionMotion) -> Self {
        use domain::customer_acquisition::AcquisitionMotion as M;
        match motion {
            M::SelfServe => Self::SelfServe,
            M::Sales => Self::Sales,
            M::Partner => Self::Partner,
        }
    }
}

/// Where the customer came from. The first touch (`source` to `touched_at`) is kept as first
/// written: a later write leaves a recorded touch unchanged. `motion` and `partner` take the
/// latest value.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Acquisition {
    /// Where the visit came from, as `utm_source` (`google`, `newsletter`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The channel, as `utm_medium` (`cpc`, `email`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<String>,
    /// The campaign, as `utm_campaign`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign: Option<String>,
    /// The ad or link variant, as `utm_content`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// The paid keyword, as `utm_term`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    /// The first page visited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing_page: Option<String>,
    /// The referring URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    /// When the first touch happened (RFC 3339); when it was recorded if left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touched_at: Option<String>,
    /// Self-serve, sales or partner. Left out, the activation infers it: partner when a partner
    /// is recorded, sales with a quote or when created in the dashboard, self-serve when created
    /// by a checkout, unknown otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<AcquisitionMotion>,
    /// The partner or marketplace that brought the customer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner: Option<String>,
}

impl From<domain::customer_acquisition::CustomerAcquisition> for Acquisition {
    fn from(a: domain::customer_acquisition::CustomerAcquisition) -> Self {
        Acquisition {
            source: a.touch.source,
            medium: a.touch.medium,
            campaign: a.touch.campaign,
            content: a.touch.content,
            term: a.touch.term,
            landing_page: a.touch.landing_page,
            referrer: a.touch.referrer,
            touched_at: a
                .touch
                .touched_at
                .map(|at| ApiDateTime::utc(at).to_string()),
            motion: a.motion.map(Into::into),
            partner: a.partner,
        }
    }
}

/// A customer: who is billed, in one currency, with its addresses, tax and invoicing settings.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct Customer {
    /// The customer's id; paths take it, or the external id.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: CustomerId,
    /// The integrator's own id, unique per tenant; paths take it as the id does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// A company or a person.
    #[serde(rename = "type")]
    pub kind: CustomerKind,
    /// A company's name, or a person's full name.
    pub name: String,
    /// The person's given name; with `last_name`, an individual's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_name: Option<String>,
    /// The person's family name; with `first_name`, an individual's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_name: Option<String>,
    /// The billing email.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The customer's phone number, as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    /// What the customer is billed in (ISO 4217); absent until its first subscription, invoice
    /// or wallet credit sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// The IANA timezone the customer's billing days start in today, at local midnight.
    pub timezone: String,
    /// A move to another timezone that has not taken effect yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_timezone_change: Option<ScheduledTimezoneChange>,
    /// The address printed on its invoices, which its tax is computed from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing_address: Option<Address>,
    /// Where goods are shipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shipping_address: Option<ShippingAddress>,
    /// How the customer is taxed, and the identifiers its invoices carry.
    pub tax: CustomerTax,
    /// How the customer's invoices are issued and sent.
    pub invoicing: CustomerInvoicing,
    /// Values of the tenant's customer properties, by key.
    #[schema(value_type = HashMap<String, Value>)]
    pub custom_properties: serde_json::Value,
    /// Where the customer came from; absent when nothing was recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acquisition: Option<Acquisition>,
    /// Archived: kept, with what is linked to it, but left out of lists unless asked.
    pub archived: bool,
    /// When it was archived; absent on a live customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<ApiDateTime>,
    /// When it was created.
    pub created_at: ApiDateTime,
    /// When it last changed.
    pub updated_at: ApiDateTime,
}

/// A customer bag of properties that is not an object reads as none.
fn properties(value: serde_json::Value) -> serde_json::Value {
    if value.is_object() {
        value
    } else {
        serde_json::Value::Object(serde_json::Map::new())
    }
}

impl Customer {
    pub fn new(customer: domain::Customer, updated_at: DateTime<Utc>) -> Self {
        let now = common_clock::now();
        let timezone = customer.timezone_at(now).name().to_owned();
        let scheduled_timezone_change =
            customer
                .scheduled_timezone_change(now)
                .map(|switch| ScheduledTimezoneChange {
                    timezone: switch.timezone.name().to_owned(),
                    effective_on: switch.effective_on,
                });
        Customer {
            id: customer.id,
            external_id: customer.alias,
            kind: customer.customer_type.into(),
            name: customer.name,
            first_name: customer.first_name,
            last_name: customer.last_name,
            email: customer.billing_email,
            phone: customer.phone,
            currency: customer.currency,
            timezone,
            scheduled_timezone_change,
            billing_address: customer.billing_address.map(Into::into),
            shipping_address: customer.shipping_address.map(Into::into),
            tax: CustomerTax {
                status: customer.tax_status.into(),
                exemption_reason: customer.exemption_reason,
                vat_number_status: customer
                    .vat_number
                    .as_ref()
                    .and(customer.vat_number_validation_status)
                    .map(Into::into),
                vat_number: customer.vat_number,
                legal_number: customer.legal_number,
                custom_rates: customer.custom_taxes.into_iter().map(Into::into).collect(),
            },
            invoicing: CustomerInvoicing {
                entity: customer.invoicing_entity_id,
                emails: customer.invoicing_emails,
                preferred_locales: customer.preferred_locales,
                buyer_reference: customer.buyer_reference,
                electronic_address: customer.electronic_address.map(Into::into),
            },
            custom_properties: properties(customer.custom_properties),
            acquisition: None,
            archived: customer.archived_at.is_some(),
            archived_at: customer.archived_at.map(ApiDateTime::utc),
            created_at: ApiDateTime::utc(customer.created_at),
            updated_at: ApiDateTime::utc(updated_at),
        }
    }
}

crate::v2_list!(CustomerList, Customer);

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct CustomerListQuery {
    /// Matched anywhere in the name, the external id or the email, ignoring case.
    pub search: Option<String>,
    /// The archived customers too; `false` by default.
    pub include_archived: Option<bool>,
    /// Only those changed after this moment (RFC 3339), to sync changes since a last read. A
    /// change can commit under a time earlier than one already read: ask from the latest
    /// `updated_at` read minus 5 minutes, and skip what reads again unchanged.
    #[param(format = DateTime)]
    pub updated_after: Option<String>,
    /// Only those created after this moment (RFC 3339).
    #[param(format = DateTime)]
    pub created_after: Option<String>,
    /// Only those created before this moment (RFC 3339).
    #[param(format = DateTime)]
    pub created_before: Option<String>,
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<Order>,
}

// ── Writing ─────────────────────────────────────────────────────────

/// How the customer is taxed, as written; every field may be left out.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct CustomerTaxInput {
    /// How the customer's invoices are taxed; `taxable` by default.
    #[serde(default)]
    pub status: TaxStatus,
    /// The legal mention printed on an exempt customer's invoices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exemption_reason: Option<String>,
    /// The customer's VAT or tax identification number; an EU one is checked with VIES.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vat_number: Option<String>,
    /// The national register identifier (SIREN/SIRET, HRB…), BT-47 of an e-invoice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_number: Option<String>,
    /// Tax rates applied to the customer's invoices in place of the computed ones; none by
    /// default.
    #[serde(default)]
    pub custom_rates: Vec<CustomTaxRate>,
}

/// How the customer's invoices are issued and sent, as written; every field may be left out.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct CustomerInvoicingInput {
    /// The invoicing entity, by id (`GET /api/v2/invoicing-entities`); the tenant's default when
    /// left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<String>,
    /// Where invoices are sent, beside `email`; blank ones are dropped.
    #[serde(default)]
    pub emails: Vec<String>,
    /// BCP 47 tags, most preferred first; one at least must be a language invoices are rendered
    /// in.
    #[serde(default)]
    pub preferred_locales: Vec<String>,
    /// The reference the customer routes invoices by (a Leitweg-ID), BT-10 of an e-invoice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buyer_reference: Option<String>,
    /// Where the customer receives e-invoices (BT-49).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub electronic_address: Option<ElectronicAddress>,
}

/// A customer as written: the body of `POST /customers`, and what a merge patch of
/// `PATCH /customers/{id_or_external_id}` applies to.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[schema(as = CreateCustomer)]
#[serde(deny_unknown_fields)]
pub struct CustomerInput {
    /// The integrator's own id, unique per tenant (`409 code_taken` when another customer has
    /// it), which paths then take. 1 to 255 bytes, never starting like a customer id (`cus_`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// A company or a person; `company` by default.
    #[serde(default, rename = "type")]
    pub kind: CustomerKind,
    /// Required for a company, 1 to 255 characters; a person's is made of `first_name` and
    /// `last_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The person's given name; required, with `last_name`, for an individual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_name: Option<String>,
    /// The person's family name; required, with `first_name`, for an individual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_name: Option<String>,
    /// The billing email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The customer's phone number, kept as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    /// One of the tenant's currencies (ISO 4217), read in upper case. Omitted: the customer's
    /// first subscription, invoice or wallet credit sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// An IANA timezone (`Europe/Paris`) the customer's billing days start in, at local midnight;
    /// the invoicing entity's when omitted. Changed later with `scheduled_timezone_change`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// The address printed on its invoices; an individual needs one with a `country`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_address: Option<Address>,
    /// Where goods are shipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shipping_address: Option<ShippingAddress>,
    /// How the customer is taxed; taxable, with no identifier, when left out.
    #[serde(default)]
    pub tax: CustomerTaxInput,
    /// How its invoices are issued and sent; the tenant's default invoicing entity when left
    /// out.
    #[serde(default)]
    pub invoicing: CustomerInvoicingInput,
    /// Values of the tenant's customer properties, by key, checked against their definitions
    /// (`GET /custom-property-definitions`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub custom_properties: Option<serde_json::Value>,
    /// Where the customer came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acquisition: Option<Acquisition>,
    /// On creation only: subscribes the customer to a product family's sign-up plan, both
    /// written or neither, where sign-up plans are available. A restricted key needs the
    /// subscriptions write permission as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signup: Option<SignupInput>,
}

/// The sign-up plan a new customer starts on, in its currency (else the plan's): the plan a
/// product family's self-serve journey names, free or starting with a trial.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct SignupInput {
    /// The product family, by id or code. Left out, the only family with a sign-up plan; refused
    /// when several have one, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_family: Option<String>,
    /// The level of each usage-levels charge of the sign-up plan, by product code, as the usage
    /// it includes: `{"api": "125000"}`. The lowest when left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub levels: BTreeMap<String, String>,
}

impl CustomerInput {
    /// The customer as it would be written back unchanged: what a merge patch applies to.
    pub fn of(customer: &domain::Customer) -> Self {
        CustomerInput {
            external_id: customer.alias.clone(),
            kind: customer.customer_type.into(),
            name: Some(customer.name.clone()),
            first_name: customer.first_name.clone(),
            last_name: customer.last_name.clone(),
            email: customer.billing_email.clone(),
            phone: customer.phone.clone(),
            currency: customer.currency.clone(),
            timezone: Some(customer.timezone_at(common_clock::now()).name().to_owned()),
            billing_address: customer.billing_address.clone().map(Into::into),
            shipping_address: customer.shipping_address.clone().map(Into::into),
            tax: CustomerTaxInput {
                status: customer.tax_status.into(),
                exemption_reason: customer.exemption_reason.clone(),
                vat_number: customer.vat_number.clone(),
                legal_number: customer.legal_number.clone(),
                custom_rates: customer
                    .custom_taxes
                    .iter()
                    .cloned()
                    .map(Into::into)
                    .collect(),
            },
            invoicing: CustomerInvoicingInput {
                entity: Some(customer.invoicing_entity_id.to_string()),
                emails: customer.invoicing_emails.clone(),
                preferred_locales: customer.preferred_locales.clone(),
                buyer_reference: customer.buyer_reference.clone(),
                electronic_address: customer.electronic_address.clone().map(Into::into),
            },
            custom_properties: Some(properties(customer.custom_properties.clone())),
            acquisition: None,
            signup: None,
        }
    }
}

/// A move to another timezone.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduledTimezoneChangeInput {
    /// An IANA timezone (`Asia/Tokyo`).
    pub timezone: String,
    /// The first day billed in the new timezone, at the earliest tomorrow in whichever timezone is
    /// ahead. Left out: the earliest day allowed, which is today for a customer not billed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_on: Option<chrono::NaiveDate>,
}

/// A pending move to another timezone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ScheduledTimezoneChange {
    /// The timezone the customer moves to.
    pub timezone: String,
    /// The first day billed in it.
    pub effective_on: chrono::NaiveDate,
}

/// A JSON merge patch of a customer (RFC 7396): a field left out is unchanged, `null` clears it,
/// an object (an address, `tax`, `invoicing`, `custom_properties`) is merged field by field, a
/// list is replaced. Every field of the customer as written may be sent.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateCustomer {
    /// The integrator's own id, unique per tenant; `null` removes it.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub external_id: Option<Option<String>>,
    /// A company or a person.
    #[serde(default, rename = "type")]
    pub kind: Option<CustomerKind>,
    /// A company's name, 1 to 255 characters.
    #[serde(default)]
    pub name: Option<String>,
    /// The person's given name.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub first_name: Option<Option<String>>,
    /// The person's family name.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub last_name: Option<Option<String>>,
    /// The billing email.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub email: Option<Option<String>>,
    /// The customer's phone number.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub phone: Option<Option<String>>,
    /// One of the tenant's currencies (ISO 4217). Replaced only while the customer has no live
    /// subscription, finalized invoice or credits in it; never removed.
    #[serde(default)]
    pub currency: Option<String>,
    /// Moves the customer to another timezone from a day of your choice; `null` cancels a
    /// pending move.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<ScheduledTimezoneChangeInput>)]
    pub scheduled_timezone_change: Option<Option<ScheduledTimezoneChangeInput>>,
    /// Merged part by part; `null` removes the address.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<Address>)]
    pub billing_address: Option<Option<serde_json::Value>>,
    /// Merged field by field; `null` removes it.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<ShippingAddress>)]
    pub shipping_address: Option<Option<serde_json::Value>>,
    /// Merged field by field; `custom_rates` is replaced.
    #[serde(default)]
    #[schema(value_type = Option<CustomerTaxInput>)]
    pub tax: Option<serde_json::Value>,
    /// Merged field by field; `emails` and `preferred_locales` are replaced.
    #[serde(default)]
    #[schema(value_type = Option<CustomerInvoicingInput>)]
    pub invoicing: Option<serde_json::Value>,
    /// Merged by key: `null` removes a property.
    #[serde(default)]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub custom_properties: Option<serde_json::Value>,
    /// Recorded as on create: a first touch already recorded is kept.
    #[serde(default)]
    pub acquisition: Option<Acquisition>,
}

/// What a portal token may do: `read` the customer's billing state, or `manage` it too.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PortalScope {
    /// Read billing state: subscriptions, usage, invoices, entitlements.
    Read,
    /// Change plans, pay invoices, manage payment methods. Implies `read`.
    Manage,
}

impl From<PortalScope> for common_domain::auth::PortalScope {
    fn from(scope: PortalScope) -> Self {
        match scope {
            PortalScope::Read => common_domain::auth::PortalScope::Read,
            PortalScope::Manage => common_domain::auth::PortalScope::Manage,
        }
    }
}

/// The token asked for; the body may be left out (a day, every scope).
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[schema(as = CreatePortalToken)]
#[serde(deny_unknown_fields)]
pub struct PortalTokenInput {
    /// Lifetime in seconds, 60 to 2592000 (30 days); a day by default.
    #[serde(default)]
    pub expires_in: Option<u32>,
    /// Every scope by default; `["read"]` for a token that only reads, e.g. to gate features in
    /// a browser.
    #[serde(default)]
    pub scopes: Option<Vec<PortalScope>>,
    /// The one resource a browser holding the token may check and read the entitlements of
    /// (`{"id": …}` or `{"type": …, "key": …}`); without it, the customer only.
    #[serde(default)]
    pub resource: Option<super::resources::ResourceName>,
    /// The attributes it may assert, `{"site.environment": "staging"}`.
    #[serde(default)]
    pub attributes: std::collections::BTreeMap<String, String>,
    /// Your page to send the customer back to after a payment provider's own page (adding a card
    /// or a mandate, paying an invoice), with `meteroid_status=succeeded|processing|failed|canceled`.
    /// A hint for your UI: confirm through the API or a webhook. Without it, the customer stays on
    /// the portal. An embedded portal ignores it: its tab closes and the embed reports the outcome.
    #[serde(default)]
    pub return_url: Option<String>,
}

/// A token opening the customer portal. A call may return the token of an earlier one with the
/// same scopes, with up to 10% less lifetime: rely on `expires_at`.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PortalToken {
    /// The bearer token the portal and the client API (`api_url`) take.
    pub token: String,
    /// When the token stops being accepted.
    pub expires_at: ApiDateTime,
    /// The hosted portal, the token included.
    pub url: String,
    /// The base URL of the API a browser calls with the token.
    pub api_url: String,
}
