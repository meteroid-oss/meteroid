//! The quote resources of API v2: what a quote reads as, what creating and replacing one take,
//! and what sending, cancelling and duplicating one take and answer.
use crate::v2::charges::{Cadence, Charge};
use crate::v2::phase_terms::{
    PhaseAddOn, PhaseCharge, PhaseMinimum, PhasePlan, PhasePromotion, PhaseSeatFloor,
};
use crate::v2::plans::Minimum;
use crate::v2::refs::{AddOnRef, CouponRef, CustomerRef, PlanRef, SubscriptionRef};
use crate::v2::subscriptions::model::{Activation, AddOnPurchase, CreateCharges, CreatePhase};
use chrono::NaiveDate;
use common_domain::ids::QuoteId;
use meteroid_domain::enums::{
    QuoteApprovalStatusEnum, QuoteSignatureLevelEnum, QuoteSignerRoleEnum, QuoteStatusEnum,
};
use meteroid_domain::quotes::QuoteSectionPlacement;
use meteroid_rest_common::datetime::ApiDateTime;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, ToSchema};

// ── Reading ─────────────────────────────────────────────────────────

/// Where the quote is: `draft` being written; `pending` sent, waiting for its signatures;
/// `accepted` signed; `declined` by the customer; `expired` unsigned past its expiry;
/// `cancelled` withdrawn.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuoteStatus {
    Draft,
    Pending,
    Accepted,
    Declined,
    Expired,
    Cancelled,
}

impl From<QuoteStatusEnum> for QuoteStatus {
    fn from(status: QuoteStatusEnum) -> Self {
        match status {
            QuoteStatusEnum::Draft => QuoteStatus::Draft,
            QuoteStatusEnum::Pending => QuoteStatus::Pending,
            QuoteStatusEnum::Accepted => QuoteStatus::Accepted,
            QuoteStatusEnum::Declined => QuoteStatus::Declined,
            QuoteStatusEnum::Expired => QuoteStatus::Expired,
            QuoteStatusEnum::Cancelled => QuoteStatus::Cancelled,
        }
    }
}

impl From<QuoteStatus> for QuoteStatusEnum {
    fn from(status: QuoteStatus) -> Self {
        match status {
            QuoteStatus::Draft => QuoteStatusEnum::Draft,
            QuoteStatus::Pending => QuoteStatusEnum::Pending,
            QuoteStatus::Accepted => QuoteStatusEnum::Accepted,
            QuoteStatus::Declined => QuoteStatusEnum::Declined,
            QuoteStatus::Expired => QuoteStatusEnum::Expired,
            QuoteStatus::Cancelled => QuoteStatusEnum::Cancelled,
        }
    }
}

/// How a signer proves who they are: `simple` by the link sent to them; `verified` also by a
/// code sent to their email or phone.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SignatureLevel {
    #[default]
    Simple,
    Verified,
}

impl From<QuoteSignatureLevelEnum> for SignatureLevel {
    fn from(level: QuoteSignatureLevelEnum) -> Self {
        match level {
            QuoteSignatureLevelEnum::Simple => SignatureLevel::Simple,
            QuoteSignatureLevelEnum::Verified => SignatureLevel::Verified,
        }
    }
}

impl From<SignatureLevel> for QuoteSignatureLevelEnum {
    fn from(level: SignatureLevel) -> Self {
        match level {
            SignatureLevel::Simple => QuoteSignatureLevelEnum::Simple,
            SignatureLevel::Verified => QuoteSignatureLevelEnum::Verified,
        }
    }
}

/// Whether the quote needs an approval before it is sent: `not_required`, `pending`,
/// `approved`, `rejected`.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuoteApproval {
    NotRequired,
    Pending,
    Approved,
    Rejected,
}

impl From<QuoteApprovalStatusEnum> for QuoteApproval {
    fn from(status: QuoteApprovalStatusEnum) -> Self {
        match status {
            QuoteApprovalStatusEnum::NotRequired => QuoteApproval::NotRequired,
            QuoteApprovalStatusEnum::Pending => QuoteApproval::Pending,
            QuoteApprovalStatusEnum::Approved => QuoteApproval::Approved,
            QuoteApprovalStatusEnum::Rejected => QuoteApproval::Rejected,
        }
    }
}

/// Someone on the customer's side who signs the quote.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuoteRecipient {
    pub name: String,
    pub email: String,
}

/// Someone on the seller's side who signs after the customer.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuoteCountersigner {
    pub name: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Signed on the seller's behalf as soon as the customer has signed.
    #[serde(default)]
    pub automatic: bool,
}

/// Who signs the quote, and how.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct QuoteSigners {
    /// The customer's signers: more than one needs advanced quoting.
    #[serde(default)]
    pub recipients: Vec<QuoteRecipient>,
    /// The seller's signers, after the customer (advanced quoting).
    #[serde(default)]
    pub countersigners: Vec<QuoteCountersigner>,
    /// `simple` when left out; `verified` needs advanced quoting.
    #[serde(default)]
    pub level: SignatureLevel,
}

/// A signature given: `customer` by a recipient, `countersigner` by the seller.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SignerRole {
    Customer,
    Countersigner,
}

impl From<QuoteSignerRoleEnum> for SignerRole {
    fn from(role: QuoteSignerRoleEnum) -> Self {
        match role {
            QuoteSignerRoleEnum::Customer => SignerRole::Customer,
            QuoteSignerRoleEnum::Countersigner => SignerRole::Countersigner,
        }
    }
}

#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuoteSignature {
    pub name: String,
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub role: SignerRole,
    pub signed_at: ApiDateTime,
}

/// Where a section reads on the document: `before_pricing` or `after_pricing`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SectionPlacement {
    #[default]
    BeforePricing,
    AfterPricing,
}

impl From<QuoteSectionPlacement> for SectionPlacement {
    fn from(placement: QuoteSectionPlacement) -> Self {
        match placement {
            QuoteSectionPlacement::BeforePricing => SectionPlacement::BeforePricing,
            QuoteSectionPlacement::AfterPricing => SectionPlacement::AfterPricing,
        }
    }
}

impl From<SectionPlacement> for QuoteSectionPlacement {
    fn from(placement: SectionPlacement) -> Self {
        match placement {
            SectionPlacement::BeforePricing => QuoteSectionPlacement::BeforePricing,
            SectionPlacement::AfterPricing => QuoteSectionPlacement::AfterPricing,
        }
    }
}

/// A free-text block of the document, in Markdown.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuoteSection {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub placement: SectionPlacement,
}

/// What the customer may do from the quote's page; each true when left out. Restricting any
/// needs advanced quoting.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CustomerActions {
    #[serde(default = "yes")]
    pub questions: bool,
    #[serde(default = "yes")]
    pub change_requests: bool,
    #[serde(default = "yes")]
    pub decline: bool,
}

fn yes() -> bool {
    true
}

impl Default for CustomerActions {
    fn default() -> Self {
        CustomerActions {
            questions: true,
            change_requests: true,
            decline: true,
        }
    }
}

/// The trial the subscription starts with: `days` free, with the features of `features_of`
/// (a plan, by code or id) when named.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuoteTrial {
    /// 1 to 3650.
    pub days: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features_of: Option<String>,
}

/// The contract term the quote signs (Enterprise): its subscription ends `term_months` after its
/// start, and renews by `renewal_months` when `auto_renew`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuoteTerm {
    /// 1 to 120, a whole number of every period its charges bill on.
    pub term_months: u32,
    /// True when left out.
    #[serde(default = "yes")]
    pub auto_renew: bool,
    /// Each renewal's length, 1 to 120; `term_months` when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewal_months: Option<u32>,
    /// Days before a term's end an opt-out is still accepted; 0 when left out.
    #[serde(default)]
    pub notice_days: u32,
    /// The price rise at each renewal, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub uplift_percent: Option<Decimal>,
}

/// A phase of the quote's price schedule, from `offset_months` after the billing start.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct QuotePhase {
    pub offset_months: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub charges: Vec<PhaseCharge>,
    pub add_ons: Vec<PhaseAddOn>,
    pub promotions: Vec<PhasePromotion>,
    pub min_seats: Vec<PhaseSeatFloor>,
    pub minimum: PhaseMinimum,
    /// The plan switched to from the phase's start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<PhasePlan>,
}

/// Where a quote's charge comes from: `plan` its plan's (its price the plan's, overridden or
/// discounted); `add_on` an add-on's; `added` added to this quote beside its plan.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuoteChargeOrigin {
    Plan,
    AddOn,
    Added,
}

/// A charge the quote sells, as a plan's charge reads: its one price is the one quoted.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuoteCharge {
    pub origin: QuoteChargeOrigin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_on: Option<AddOnRef>,
    /// The discount taken off its list price on the document, in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub discount_percent: Option<Decimal>,
    #[serde(flatten)]
    pub charge: Charge,
}

/// An add-on the quote sells.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuotedAddOn {
    pub add_on: AddOnRef,
    pub name: String,
    pub quantity: i32,
}

/// What the quote bills by cadence, in minor units, before tax.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuoteRecurringTotal {
    /// Absent: billed once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cadence: Option<Cadence>,
    pub amount: i64,
    /// Before the lines' discounts.
    pub list_amount: i64,
}

/// What the subscription the quote converts to is worth, in minor units, before tax and usage.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct ContractValue {
    /// From its start to its end; absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term_months: Option<u32>,
    /// The months valued: the term, else at least the first year and the last phase's.
    pub months: u32,
    pub total: i64,
    /// `total` with the minimum commitments' shortfalls at no usage.
    pub committed_total: i64,
    /// A year's worth of `total`.
    pub annual: i64,
    /// By contract year from the start; the last one may be partial.
    pub years: Vec<i64>,
    /// By phase of the price schedule; none for an open-ended last phase.
    pub phases: Vec<Option<i64>>,
}

/// What the quote adds up to, amounts in minor units of `currency`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuoteTotals {
    pub currency: String,
    /// By cadence, shortest first; one-time charges last.
    pub recurring: Vec<QuoteRecurringTotal>,
    /// Some line bills usage, which the totals leave out.
    pub usage: bool,
    /// The subscription's first invoice, before tax.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_invoice: Option<i64>,
    /// The day it is issued.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_invoice_date: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<ContractValue>,
}

/// Why converting the accepted quote into its subscription failed, until it converts.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct ConversionError {
    pub message: String,
    pub failed_at: ApiDateTime,
}

/// How the subscription it converts to is invoiced.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuoteInvoicing {
    pub net_terms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_order: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    pub auto_finalize: bool,
    pub charge_automatically: bool,
}

/// A quote. Lists carry what the quote itself holds; `charges`, `add_ons`, `coupons`,
/// `minimum`, `phases`, `term`, `signatures` and `totals` are read on a single one.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct Quote {
    /// The quote's id, `quo_…`.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: QuoteId,
    pub number: String,
    pub status: QuoteStatus,
    pub customer: CustomerRef,
    /// The plan, with the version and option it sells.
    pub plan: PlanRef,
    pub currency: String,
    /// The day its subscription starts; the acceptance's when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_date: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing_day_anchor: Option<u16>,
    pub activation: Activation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial: Option<QuoteTrial>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charges: Option<Vec<QuoteCharge>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_ons: Option<Vec<QuotedAddOn>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coupons: Option<Vec<CouponRef>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<Minimum>,
    /// Its price schedule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<QuotePhase>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<QuoteTerm>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totals: Option<QuoteTotals>,
    pub signers: QuoteSigners,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signatures: Option<Vec<QuoteSignature>>,
    pub approval: QuoteApproval,
    pub customer_actions: CustomerActions,
    pub invoicing: QuoteInvoicing,
    /// Accepted, it converts into its subscription at once.
    pub create_subscription_on_acceptance: bool,
    /// The subscription it converted to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversion_error: Option<ConversionError>,
    /// The offer it gives with its subscription: its plan's start offer, or a catalog offer;
    /// absent: none. Set on a quote read whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<crate::v2::offers::OfferInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<ApiDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<ApiDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<ApiDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declined_at: Option<ApiDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decline_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub converted_at: Option<ApiDateTime>,
    /// Markdown before the pricing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    /// Markdown after the pricing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terms: Option<String>,
    pub sections: Vec<QuoteSection>,
    /// Never shown to the customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub internal_notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hubspot_deal_id: Option<String>,
    /// Values of the tenant's quote properties, by key.
    #[schema(value_type = HashMap<String, Value>)]
    pub custom_properties: serde_json::Value,
    /// What its subscription would be accepted with, as created or replaced:
    /// `plan_sold_for_mismatch`, `metric_not_attributed`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub created_at: ApiDateTime,
    pub updated_at: ApiDateTime,
}

crate::v2_list!(QuoteList, Quote);

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct QuoteListQuery {
    /// Only this customer's: its id or its external id.
    pub customer: Option<String>,
    /// Only those in one of these statuses: repeat the parameter for several
    /// (`?status=draft&status=pending`).
    #[param(style = Form, explode)]
    pub status: Option<Vec<QuoteStatus>>,
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<crate::v2::pagination::Order>,
}

// ── Writing ─────────────────────────────────────────────────────────

/// How the subscription it converts to is invoiced.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct QuoteInvoicingInput {
    /// 0 to 365; the plan's when left out (due on receipt when it sells credit).
    #[serde(default)]
    pub net_terms: Option<u32>,
    #[serde(default)]
    pub memo: Option<String>,
    /// True when left out.
    #[serde(default)]
    pub auto_finalize: Option<bool>,
    /// True when left out.
    #[serde(default)]
    pub charge_automatically: Option<bool>,
}

/// A floor on what the subscription is billed each period.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct QuoteMinimumInput {
    /// In minor units of the quote's currency.
    pub amount: i64,
    /// The products whose charges count, by code or id; none: every charge.
    #[serde(default)]
    pub products: Option<Vec<String>>,
}

/// A quote written whole: on create, and to replace a draft or a pending quote nobody signed.
/// What it sells is named as `POST /subscriptions` names it.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateQuote {
    /// The customer's id or external id.
    pub customer: String,
    /// The plan, by code or id.
    pub plan: String,
    /// A published version's number; the active one when left out.
    #[serde(default)]
    pub version: Option<i32>,
    /// The option's alias; the first the plan's currency sells when left out.
    #[serde(default)]
    pub option: Option<String>,
    /// Checked when sent: a quote is in its plan's currency.
    #[serde(default)]
    pub currency: Option<String>,
    /// Its number; the next of the tenant's when left out.
    #[serde(default)]
    pub number: Option<String>,
    /// The offer it gives with its subscription: its plan's start offer when left out; `none`
    /// for none; a catalog offer by id (Enterprise).
    #[serde(default)]
    pub offer: Option<crate::v2::offers::OfferInput>,
    /// The starting count of each managed quantity its seat charges count, by code.
    #[serde(default)]
    pub quantities: BTreeMap<String, String>,
    /// The level of each usage-levels charge, by product code.
    #[serde(default)]
    pub levels: BTreeMap<String, String>,
    /// How its charges differ from its plan's.
    #[serde(default)]
    pub charges: CreateCharges,
    #[serde(default)]
    pub add_ons: Vec<AddOnPurchase>,
    /// Coupon codes, 20 at most.
    #[serde(default)]
    pub coupons: Vec<String>,
    #[serde(default)]
    pub minimum: Option<QuoteMinimumInput>,
    /// Its price schedule (Enterprise), as a subscription's creation names it.
    #[serde(default)]
    pub phases: Option<Vec<CreatePhase>>,
    /// Its contract term (Enterprise); a quote with a term has no end date.
    #[serde(default)]
    pub term: Option<QuoteTerm>,
    /// The day its subscription starts; the acceptance's when left out.
    #[serde(default)]
    pub start_date: Option<NaiveDate>,
    #[serde(default)]
    pub end_date: Option<NaiveDate>,
    /// 1 to 31.
    #[serde(default)]
    pub billing_day_anchor: Option<u16>,
    #[serde(default)]
    pub activation: Activation,
    #[serde(default)]
    pub trial: Option<QuoteTrial>,
    /// Past it, an unsigned quote expires.
    #[serde(default)]
    pub expires_at: Option<ApiDateTime>,
    #[serde(default)]
    pub signers: QuoteSigners,
    /// Accepted, it converts into its subscription at once; false when left out.
    #[serde(default)]
    pub create_subscription_on_acceptance: bool,
    #[serde(default)]
    pub invoicing: QuoteInvoicingInput,
    /// Markdown before the pricing.
    #[serde(default)]
    pub overview: Option<String>,
    /// Markdown after the pricing.
    #[serde(default)]
    pub terms: Option<String>,
    #[serde(default)]
    pub sections: Vec<QuoteSection>,
    #[serde(default)]
    pub internal_notes: Option<String>,
    #[serde(default)]
    pub customer_actions: Option<CustomerActions>,
    /// The HubSpot deal it is linked to, by id (advanced quoting).
    #[serde(default)]
    pub hubspot_deal_id: Option<String>,
    /// Validated against the tenant's quote property definitions.
    #[serde(default)]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub custom_properties: Option<serde_json::Value>,
}

/// Who to send the quote to: every recipient and manual countersigner when `recipient` is left
/// out.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct SendQuote {
    /// One recipient's or countersigner's email.
    #[serde(default)]
    pub recipient: Option<String>,
    /// Added to the email.
    #[serde(default)]
    pub message: Option<String>,
}

/// Whose signing link it is.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SigningRole {
    Recipient,
    Countersigner,
}

/// A signer's own link to the quote's page.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SigningLink {
    pub email: String,
    pub name: String,
    pub role: SigningRole,
    pub url: String,
}

/// A quote sent, with the signing link of each signer emailed.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct SentQuote {
    pub quote: Quote,
    pub signing_links: Vec<SigningLink>,
}

/// Who accepted the quote for the customer outside the portal (on paper, in another signing
/// tool): their signature, recorded in their name.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct AcceptQuote {
    /// 1 to 255 characters.
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub title: Option<String>,
    /// How and where it was accepted (the signed document's reference), kept with the
    /// signature; 4,096 characters at most.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct CancelQuote {
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct DuplicateQuote {
    /// The new draft's customer (its id or its external id); the quote's when left out. Another
    /// customer's draft has no recipients.
    #[serde(default)]
    pub customer: Option<String>,
}
