use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use error_stack::Report;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::StoreResult;
use crate::enums::{QuoteApprovalStatusEnum, QuoteSignatureLevelEnum, QuoteSignerRoleEnum};
use crate::errors::{StoreError, StoreErrorReport};
use crate::json_value_serde;
use crate::offers::{OfferGrant, OfferRequest, QuoteOfferSnapshot};
use crate::quote_document::{QuoteDocumentGrant, QuoteDocumentOffer};
use crate::{
    Customer, InvoicingEntity, QuoteStatusEnum, SubscriptionActivationCondition, SubscriptionFee,
    SubscriptionFeeBillingPeriod, subscriptions::PaymentMethodsConfig,
};
use common_domain::ids::BaseId;
use common_domain::ids::{
    AddOnId, CouponId, CustomerId, InvoiceId, OfferGrantId, OfferId, PlanVersionId,
    PriceComponentId, PriceId, ProductId, QuoteAddOnId, QuoteAttachmentId, QuoteCouponId, QuoteId,
    QuotePriceComponentId, QuoteSignatureId, QuoteTemplateId, ResourceId, StoredDocumentId,
    SubscriptionId, TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::quote_add_ons::{QuoteAddOnRow, QuoteAddOnRowNew};
use diesel_models::quote_coupons::{QuoteCouponRow, QuoteCouponRowNew};
use diesel_models::quote_offers::QuoteOfferRow;
use diesel_models::quotes::{
    QuoteComponentRow, QuoteComponentRowNew, QuoteRow, QuoteRowNew, QuoteSignatureRow,
    QuoteSignatureRowNew, QuoteWithCustomerRow,
};
use o2o::o2o;

/// What a quote's trial does at its end: it converts, or an operator decides ("decide at the
/// end", R-167).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuoteTrialEnd {
    #[default]
    Convert,
    Manual,
}

impl QuoteTrialEnd {
    pub fn as_str(&self) -> &'static str {
        match self {
            QuoteTrialEnd::Convert => "CONVERT",
            QuoteTrialEnd::Manual => "MANUAL",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "MANUAL" => QuoteTrialEnd::Manual,
            _ => QuoteTrialEnd::Convert,
        }
    }

    pub fn is_convert(&self) -> bool {
        *self == QuoteTrialEnd::Convert
    }
}

#[derive(o2o, Debug, Clone)]
#[try_from_owned(QuoteRow, StoreErrorReport)]
pub struct Quote {
    pub id: QuoteId,
    #[from(~.into())]
    pub status: QuoteStatusEnum,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub plan_version_id: PlanVersionId,
    pub currency: String,
    pub quote_number: String,
    // Subscription-like fields
    pub trial_duration_days: Option<i32>,
    /// With `trial_duration_days`: whether the trial is free, signed with it; `None` on a quote
    /// saved before, read as the plan's trial (R-155).
    pub trial_free: Option<bool>,
    /// With `trial_duration_days`: the plan whose features the trial gives.
    pub trial_plan_id: Option<common_domain::ids::PlanId>,
    /// With `trial_duration_days`: what the trial does at its end.
    #[from(QuoteTrialEnd::parse(&~))]
    pub trial_end_action: QuoteTrialEnd,
    pub billing_start_date: Option<NaiveDate>,
    pub billing_end_date: Option<NaiveDate>,
    pub billing_day_anchor: Option<i32>,
    #[from(~.into())]
    pub activation_condition: SubscriptionActivationCondition,
    // Quote-specific fields
    pub valid_until: Option<NaiveDateTime>,
    pub expires_at: Option<NaiveDateTime>,
    pub accepted_at: Option<NaiveDateTime>,
    pub declined_at: Option<NaiveDateTime>,
    pub internal_notes: Option<String>,
    pub cover_image: Option<StoredDocumentId>,
    // the markdown text before pricing
    pub overview: Option<String>,
    // the markdown text after pricing
    pub terms_and_services: Option<String>,
    pub net_terms: i32,
    #[from(serde_json::from_value(~).map_err(| e | {
    StoreError::SerdeError("Failed to deserialize attachments".to_string(), e)
    }) ?)]
    pub attachments: Vec<QuoteAttachment>,
    pub pdf_document_id: Option<StoredDocumentId>,
    pub sharing_key: Option<String>,
    pub converted_to_invoice_id: Option<InvoiceId>,
    pub converted_to_subscription_id: Option<SubscriptionId>,
    pub converted_at: Option<NaiveDateTime>,
    #[from(serde_json::from_value(~).map_err(| e | {
    StoreError::SerdeError("Failed to deserialize recipients".to_string(), e)
    }) ?)]
    pub recipients: Vec<RecipientDetails>,
    pub purchase_order: Option<String>,
    // Payment configuration fields
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub invoice_memo: Option<String>,
    pub create_subscription_on_acceptance: bool,
    #[from(~.map(serde_json::from_value).transpose().map_err(|e| {
        StoreError::SerdeError("Failed to deserialize payment_methods_config".to_string(), e)
    })?)]
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    /// User-defined property values, keyed by definition `key` (empty object when unset).
    pub custom_properties: serde_json::Value,
    pub revision: i32,
    /// SHA-256 of the canonical document the signers see (`QuoteDocument`).
    pub document_hash: Option<String>,
    pub published_at: Option<NaiveDateTime>,
    pub first_viewed_at: Option<NaiveDateTime>,
    pub owner_id: Option<common_domain::ids::UserId>,
    pub template_id: Option<QuoteTemplateId>,
    pub decline_reason: Option<String>,
    #[from(serde_json::from_value(~).map_err(|e| {
        StoreError::SerdeError("Failed to deserialize display_options".to_string(), e)
    })?)]
    pub display_options: QuoteDisplayOptions,
    #[from(serde_json::from_value(~).map_err(|e| {
        StoreError::SerdeError("Failed to deserialize sections".to_string(), e)
    })?)]
    pub sections: Vec<QuoteSection>,
    #[from(~.into())]
    pub signature_level: QuoteSignatureLevelEnum,
    pub consent_text: Option<String>,
    #[from(serde_json::from_value(~).map_err(|e| {
        StoreError::SerdeError("Failed to deserialize countersigners".to_string(), e)
    })?)]
    pub countersigners: Vec<QuoteCountersigner>,
    #[from(~.into())]
    pub approval_status: QuoteApprovalStatusEnum,
    pub hubspot_deal_id: Option<String>,
    pub max_discount_percent: Option<Decimal>,
    pub changes_requested_at: Option<NaiveDateTime>,
    pub allow_questions: bool,
    pub allow_change_requests: bool,
    pub allow_decline: bool,
    pub last_sent_at: Option<NaiveDateTime>,
    /// The plan option sold, by alias; none: the plan's default.
    pub plan_option: Option<String>,
    /// The stored resource its subscription will be for; kept by the conversion.
    pub resource_id: Option<ResourceId>,
    /// On a write, what its subscription would be accepted with: `plan_sold_for_mismatch`,
    /// `metric_not_attributed`.
    #[ghost({Vec::new()})]
    pub warnings: Vec<String>,
    /// With `metric_not_attributed`: the codes of the metrics its resource would never bill.
    #[ghost({Vec::new()})]
    pub metrics_not_attributed: Vec<crate::usage_attribution::MetricCodes>,
}

/// How the priced lines read on the document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuoteDisplayOptions {
    /// Lines whose amount is zero are left out of the document.
    pub hide_zero_lines: bool,
    /// Discounted lines show their list price struck through.
    pub show_list_price: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuoteSectionPlacement {
    #[default]
    BeforePricing,
    AfterPricing,
}

/// A free-text block of the document, in Markdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuoteSection {
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub placement: QuoteSectionPlacement,
}

/// Someone on the seller's side who signs after the customer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuoteCountersigner {
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Signed on the seller's behalf as soon as the customer has signed.
    #[serde(default)]
    pub automatic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipientDetails {
    pub name: String,
    pub email: String,
}

json_value_serde!(RecipientDetails);

/// An uploaded file that is part of the agreement. Immutable: the document hashes it as is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteAttachment {
    pub id: QuoteAttachmentId,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub sha256: String,
}

/// Until when a quote can be signed, as its writer gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteExpiry {
    /// It closes as this day of the customer's calendar starts: the first day it can't be signed.
    Day(NaiveDate),
    /// It closes at this instant (UTC), whatever day it falls on.
    At(NaiveDateTime),
}

impl QuoteExpiry {
    /// The instant it closes, `Day` read in the customer's zones.
    pub fn resolved(self, timezone_history: &TimezoneHistory) -> Self {
        match self {
            Self::Day(day) => Self::At(timezone_history.start_of(day).naive_utc()),
            at @ Self::At(_) => at,
        }
    }

    /// The instant it closes, once `resolved`: a day not resolved yet is refused rather than
    /// guessed in some zone.
    pub fn closes_at(self) -> Result<NaiveDateTime, StoreErrorReport> {
        match self {
            Self::At(at) => Ok(at),
            Self::Day(day) => Err(Report::new(StoreError::InvalidArgument(format!(
                "quote expiry {day} written before it was read in the customer's timezone"
            )))),
        }
    }
}

#[derive(o2o, Debug, Clone)]
#[owned_try_into(QuoteRowNew, StoreErrorReport)]
pub struct QuoteNew {
    pub id: QuoteId,
    #[map(~.into())]
    pub status: QuoteStatusEnum,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub plan_version_id: PlanVersionId,
    pub currency: String,
    pub quote_number: String,
    // Subscription-like fields
    pub trial_duration_days: Option<i32>,
    /// With `trial_duration_days`: whether the trial is free, signed with it; `None` on a quote
    /// saved before, read as the plan's trial (R-155).
    pub trial_free: Option<bool>,
    /// With `trial_duration_days`: the plan whose features the trial gives.
    pub trial_plan_id: Option<common_domain::ids::PlanId>,
    /// With `trial_duration_days`: what the trial does at its end.
    #[into(~.as_str().to_owned())]
    pub trial_end_action: QuoteTrialEnd,
    pub billing_start_date: Option<NaiveDate>,
    pub billing_end_date: Option<NaiveDate>,
    pub billing_day_anchor: Option<i32>,
    #[map(~.into())]
    pub activation_condition: SubscriptionActivationCondition,
    // Quote-specific fields
    pub valid_until: Option<NaiveDateTime>,
    /// Resolved to its instant with the customer's zones read under the customer lock, before
    /// the quote is written.
    #[into(~.map(QuoteExpiry::closes_at).transpose()?)]
    pub expires_at: Option<QuoteExpiry>,
    pub internal_notes: Option<String>,
    pub cover_image: Option<StoredDocumentId>,
    pub overview: Option<String>,
    pub terms_and_services: Option<String>,
    pub net_terms: i32,
    #[into(serde_json::to_value(&~).map_err(|e| {
        StoreError::SerdeError("Failed to serialize attachments".to_string(), e)
    })?)]
    pub attachments: Vec<QuoteAttachment>,
    pub pdf_document_id: Option<StoredDocumentId>,
    pub sharing_key: Option<String>,
    #[into(serde_json::to_value(& ~).map_err(| e | {
    StoreError::SerdeError("Failed to serialize recipients".to_string(), e)
    }) ?)]
    pub recipients: Vec<RecipientDetails>,
    // Payment configuration fields
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub invoice_memo: Option<String>,
    pub create_subscription_on_acceptance: bool,
    #[into(~.map(|c| serde_json::to_value(c)).transpose().map_err(|e| {
    StoreError::SerdeError("Failed to serialize payment_methods_config".to_string(), e)
    })?)]
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    /// User-supplied custom property values. Validated against the tenant's `QUOTE` definitions
    /// by `insert_quote_with_details`; `Null` means "not managed" (stored as an empty object).
    pub custom_properties: serde_json::Value,
    pub resource_id: Option<ResourceId>,
    /// Entitlement specs to create inline when the quote is created.
    /// Not persisted to `quote_rows` — inserted into the entitlements table instead.
    #[ghost]
    pub entitlements: Vec<crate::entitlements::EntitlementSpec>,
    pub owner_id: Option<common_domain::ids::UserId>,
    pub template_id: Option<QuoteTemplateId>,
    #[into(serde_json::to_value(&~).map_err(|e| {
        StoreError::SerdeError("Failed to serialize display_options".to_string(), e)
    })?)]
    pub display_options: QuoteDisplayOptions,
    #[into(serde_json::to_value(&~).map_err(|e| {
        StoreError::SerdeError("Failed to serialize sections".to_string(), e)
    })?)]
    pub sections: Vec<QuoteSection>,
    #[map(~.into())]
    pub signature_level: QuoteSignatureLevelEnum,
    pub consent_text: Option<String>,
    #[into(serde_json::to_value(&~).map_err(|e| {
        StoreError::SerdeError("Failed to serialize countersigners".to_string(), e)
    })?)]
    pub countersigners: Vec<QuoteCountersigner>,
    pub hubspot_deal_id: Option<String>,
    pub max_discount_percent: Option<Decimal>,
    pub allow_questions: bool,
    pub allow_change_requests: bool,
    pub allow_decline: bool,
    /// The plan option sold, by alias; none: the plan's default.
    pub plan_option: Option<String>,
    /// The offer it states; none on a quote saved before quotes stated one (R-187).
    #[ghost]
    pub offer: Option<QuoteOfferAsk>,
}

/// The offer a quote states: its plan's start offer, or a catalog offer (R-187).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteOfferAsk {
    Plan,
    Offer(OfferId),
}

impl QuoteOfferAsk {
    pub fn row(self, tenant_id: TenantId, quote_id: QuoteId) -> QuoteOfferRow {
        let (asked, offer_id) = match self {
            QuoteOfferAsk::Plan => ("PLAN", None),
            QuoteOfferAsk::Offer(id) => ("OFFER", Some(id)),
        };
        QuoteOfferRow {
            quote_id,
            tenant_id,
            offer_id,
            offer_snapshot: None,
            created_at: common_clock::now(),
            asked: asked.to_owned(),
            frozen_at: None,
        }
    }

    pub fn of_row(row: &QuoteOfferRow) -> StoreResult<Self> {
        match (row.asked.as_str(), row.offer_id) {
            ("PLAN", _) => Ok(QuoteOfferAsk::Plan),
            ("OFFER", Some(id)) => Ok(QuoteOfferAsk::Offer(id)),
            (asked, _) => Err(Report::new(StoreError::InvalidArgument(format!(
                "quote {}: unknown offer asked {asked}",
                row.quote_id
            )))),
        }
    }
}

/// A quote's offer as read: the one it gives, frozen at publish, else as it is now.
#[derive(Debug, Clone)]
pub struct QuoteOfferView {
    pub ask: QuoteOfferAsk,
    /// `None`: it gives none, its plan having no start offer.
    pub offer_id: Option<OfferId>,
    pub offer_name: Option<String>,
    pub grants: Vec<OfferGrant>,
    pub frozen_at: Option<DateTime<Utc>>,
    /// As its document reads it: the grants it gives in the quote's currency.
    pub document: Option<QuoteDocumentOffer>,
}

impl QuoteOfferView {
    /// What its conversion asks: the grants it gives, whatever the offer became (R-187).
    pub fn request(&self) -> OfferRequest {
        match &self.document {
            None => OfferRequest::None,
            Some(offer) => OfferRequest::Frozen(QuoteOfferSnapshot {
                offer_id: offer.offer_id,
                name: offer.name.clone(),
                grant_ids: offer.grant_ids(),
            }),
        }
    }
}

/// `quote_offer.offer_snapshot`: the offer a quote gave when published, `null` for none.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrozenQuoteOffer {
    pub offer: Option<FrozenOffer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrozenOffer {
    pub offer_id: OfferId,
    pub name: String,
    pub grant_ids: Vec<OfferGrantId>,
    pub grants: Vec<QuoteDocumentGrant>,
}

impl FrozenOffer {
    pub fn of(offer: QuoteDocumentOffer) -> Self {
        FrozenOffer {
            offer_id: offer.offer_id,
            grant_ids: offer.grant_ids(),
            name: offer.name,
            grants: offer.grants,
        }
    }

    pub fn document(self) -> QuoteDocumentOffer {
        QuoteDocumentOffer {
            offer_id: self.offer_id,
            name: self.name,
            grants: self.grants,
        }
    }
}

impl Quote {
    /// The trial its subscription converts with: the one it states, none when it states none
    /// (R-155). A quote saved before its freeness was stored takes the plan's trial's.
    pub fn trial_request(&self) -> crate::trials::TrialRequest {
        match self
            .trial_duration_days
            .and_then(|days| u32::try_from(days).ok())
        {
            None | Some(0) => crate::trials::TrialRequest::None,
            Some(days) => crate::trials::TrialRequest::Custom {
                length: crate::trials::TrialLength::Days(days),
                free: self.trial_free,
                trial_plan: self.trial_free.map(|_| self.trial_plan_id),
                at_end: Some(match self.trial_end_action {
                    QuoteTrialEnd::Convert => crate::trials::TrialEndAction::Convert,
                    QuoteTrialEnd::Manual => crate::trials::TrialEndAction::Manual,
                }),
                without_card: None,
            },
        }
    }

    /// The quote as it would read once inserted, for computations over an editor's unsaved state.
    pub fn unsaved(new: QuoteNew, timezone_history: &TimezoneHistory) -> StoreResult<Self> {
        Ok(Quote {
            id: new.id,
            status: new.status,
            created_at: common_clock::now().naive_utc(),
            updated_at: None,
            tenant_id: new.tenant_id,
            customer_id: new.customer_id,
            plan_version_id: new.plan_version_id,
            currency: new.currency,
            quote_number: new.quote_number,
            trial_duration_days: new.trial_duration_days,
            trial_free: new.trial_free,
            trial_plan_id: new.trial_plan_id,
            trial_end_action: new.trial_end_action,
            billing_start_date: new.billing_start_date,
            billing_end_date: new.billing_end_date,
            billing_day_anchor: new.billing_day_anchor,
            activation_condition: new.activation_condition,
            valid_until: new.valid_until,
            expires_at: new
                .expires_at
                .map(|expiry| expiry.resolved(timezone_history))
                .map(QuoteExpiry::closes_at)
                .transpose()?,
            accepted_at: None,
            declined_at: None,
            internal_notes: new.internal_notes,
            cover_image: new.cover_image,
            overview: new.overview,
            terms_and_services: new.terms_and_services,
            net_terms: new.net_terms,
            attachments: new.attachments,
            pdf_document_id: new.pdf_document_id,
            sharing_key: new.sharing_key,
            converted_to_invoice_id: None,
            converted_to_subscription_id: None,
            converted_at: None,
            recipients: new.recipients,
            purchase_order: None,
            auto_advance_invoices: new.auto_advance_invoices,
            charge_automatically: new.charge_automatically,
            invoice_memo: new.invoice_memo,
            create_subscription_on_acceptance: new.create_subscription_on_acceptance,
            payment_methods_config: new.payment_methods_config,
            custom_properties: new.custom_properties,
            revision: 1,
            document_hash: None,
            published_at: None,
            first_viewed_at: None,
            owner_id: new.owner_id,
            template_id: new.template_id,
            decline_reason: None,
            display_options: new.display_options,
            sections: new.sections,
            signature_level: new.signature_level,
            consent_text: new.consent_text,
            countersigners: new.countersigners,
            approval_status: QuoteApprovalStatusEnum::NotRequired,
            hubspot_deal_id: new.hubspot_deal_id,
            max_discount_percent: new.max_discount_percent,
            changes_requested_at: None,
            allow_questions: new.allow_questions,
            allow_change_requests: new.allow_change_requests,
            allow_decline: new.allow_decline,
            last_sent_at: None,
            plan_option: new.plan_option,
            resource_id: new.resource_id,
            warnings: Vec::new(),
            metrics_not_attributed: Vec::new(),
        })
    }
}

#[derive(o2o, Debug, Clone)]
#[try_from_owned(QuoteWithCustomerRow, StoreErrorReport)]
pub struct QuoteWithCustomer {
    #[from(~.try_into()?)]
    pub quote: Quote,
    #[from(~.try_into()?)]
    pub customer: Customer,
}

/// What a quote adds up to, for display: amounts in the quote currency's major units.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteTotals {
    pub currency: String,
    /// By cadence, shortest first; one-time charges last.
    pub recurring: Vec<QuoteRecurringTotal>,
    /// Some line bills consumption, which `recurring` leaves out.
    pub has_usage: bool,
    pub first_invoice_subtotal: Option<Decimal>,
    pub first_invoice_on: Option<chrono::NaiveDate>,
    pub contract: Option<QuoteContractValue>,
}

/// A quote's price schedule and contract term, saved with it (R-155, ADR-0022 §2).
#[derive(Debug, Clone, Default)]
pub struct QuoteSchedule {
    pub phases: Vec<crate::trial_offers::PlanPhaseTemplate>,
    pub term: Option<crate::subscription_phases::QuoteTerm>,
}

/// A quote's payment schedule, volume agreement and purchase order, written with it. `None`:
/// kept as stored on an update, none on a create; `Some(None)` clears the agreement or the order.
#[derive(Debug, Clone, Default)]
pub struct QuoteContractParts {
    pub milestones: Option<Vec<crate::subscription_phases::QuoteMilestone>>,
    pub volume_agreement: Option<Option<common_domain::ids::VolumeAgreementId>>,
    pub purchase_order: Option<Option<String>>,
}

/// The volume agreement a quote's subscription joins on conversion, as its document states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteVolumeAgreement {
    pub id: common_domain::ids::VolumeAgreementId,
    pub name: String,
    /// The names of the metrics it pools.
    pub metrics: Vec<String>,
}

/// Why converting an accepted quote failed, until it converts.
#[derive(Debug, Clone)]
pub struct QuoteConversionFailure {
    pub error: String,
    pub failed_at: chrono::NaiveDateTime,
}

/// What a quote is worth as billing bills the subscription it converts to (R-165): its fixed
/// fees after coupons, trial and phases, before tax; usage aside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteContractValue {
    /// From its start to its end date; None when it has none.
    pub term_months: Option<u32>,
    /// The months valued: the term, else at least the first year and the last phase's.
    pub months: u32,
    pub total: Decimal,
    /// `total` with the minimum commitments' shortfalls at no usage.
    pub committed_total: Decimal,
    /// A year's worth of `total`: all of it for a term shorter than a year.
    pub annual: Decimal,
    /// By contract year from the start; the last one may be partial.
    pub years: Vec<Decimal>,
    /// By phase of the price schedule, over its span; None for an open-ended last phase.
    pub phases: Vec<Option<Decimal>>,
    pub first_invoice: Option<Decimal>,
    /// The day `first_invoice` is issued; absent from a value kept before it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_invoice_on: Option<chrono::NaiveDate>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuoteRecurringTotal {
    pub period: SubscriptionFeeBillingPeriod,
    pub amount: Decimal,
    pub list_amount: Decimal,
}

/// An editor's quote, prepared like a create but not stored.
#[derive(Debug, Clone)]
pub struct UnsavedQuote {
    pub quote: QuoteNew,
    pub components: Vec<QuotePriceComponentNew>,
    pub add_ons: Vec<QuoteAddOnNew>,
    pub coupons: Vec<QuoteCouponNew>,
    pub minimum: Option<(i64, crate::plan_minimums::CreateMinimumScope)>,
    /// None: the schedule saved with the quote, if any.
    pub schedule: Option<QuoteSchedule>,
    /// None: the payment schedule saved with the quote, if any.
    pub milestones: Option<Vec<crate::subscription_phases::QuoteMilestone>>,
}

#[derive(Debug, Clone)]
pub struct DetailedQuote {
    pub quote: Quote,
    pub customer: Customer,
    pub invoicing_entity: InvoicingEntity,
    pub components: Vec<QuotePriceComponent>,
    pub add_ons: Vec<QuoteAddOn>,
    pub coupons: Vec<QuoteCoupon>,
    /// The coupons `coupons` refers to, as currently defined.
    pub coupon_details: Vec<crate::coupons::Coupon>,
    pub signatures: Vec<QuoteSignature>,
    pub entitlements: Vec<crate::entitlements::Entitlement>,
    pub minimum: Option<crate::QuoteMinimum>,
    /// The ramp the subscription it converts to starts with (R-155).
    pub phases: Vec<crate::trial_offers::PlanPhaseTemplate>,
    /// The name of the plan whose features its trial gives.
    pub trial_plan_name: Option<String>,
    /// The contract term it signs (ADR-0022 §2).
    pub term: Option<crate::subscription_phases::QuoteTerm>,
    pub conversion_failure: Option<QuoteConversionFailure>,
    /// The names of the features its phases' promotions give.
    pub feature_names: std::collections::BTreeMap<common_domain::ids::FeatureId, String>,
    /// The signed payment schedule (R-197).
    pub milestones: Vec<crate::subscription_phases::QuoteMilestone>,
    /// The offer it states; none on a quote saved before quotes stated one (R-187).
    pub offer: Option<QuoteOfferView>,
    /// The volume agreement its subscription joins (ADR-0021).
    pub volume_agreement: Option<QuoteVolumeAgreement>,
}

/// The features `phases`' promotions give.
pub fn promoted_features(
    phases: &[crate::trial_offers::PlanPhaseTemplate],
) -> Vec<common_domain::ids::FeatureId> {
    let mut ids: Vec<_> = phases
        .iter()
        .flat_map(|phase| &phase.terms.promotions)
        .filter_map(|promotion| match &promotion.definition {
            crate::offers::GrantDefinition::Entitlement(grant) => Some(grant.feature_id),
            _ => None,
        })
        .collect();
    ids.sort_by_key(|id| id.as_uuid());
    ids.dedup();
    ids
}

/// The names of the features `phases`' promotions give, as the tenant names them.
pub async fn promoted_feature_names_tx(
    conn: &mut diesel_models::PgConn,
    tenant_id: TenantId,
    phases: &[crate::trial_offers::PlanPhaseTemplate],
) -> crate::StoreResult<std::collections::BTreeMap<common_domain::ids::FeatureId, String>> {
    let ids = promoted_features(phases);
    if ids.is_empty() {
        return Ok(Default::default());
    }
    Ok(
        diesel_models::query::quote_lifecycle::feature_names(conn, tenant_id, &ids)
            .await
            .map_err(Into::<error_stack::Report<StoreError>>::into)?
            .into_iter()
            .collect(),
    )
}

/// A quote copied as a new draft: what it sells and how, without its number, signatures,
/// sending, approval or conversion.
#[derive(Debug, Clone)]
pub struct QuoteCopy {
    pub quote: QuoteNew,
    pub components: Vec<QuotePriceComponentNew>,
    pub add_ons: Vec<QuoteAddOnNew>,
    pub coupons: Vec<QuoteCouponNew>,
    pub minimum: Option<(i64, crate::plan_minimums::CreateMinimumScope)>,
    pub schedule: QuoteSchedule,
}

impl DetailedQuote {
    /// This quote as a new draft `id`, for `customer_id` when given (its resource then dropped).
    pub fn copy_as(
        &self,
        id: QuoteId,
        customer_id: Option<CustomerId>,
        owner_id: Option<common_domain::ids::UserId>,
    ) -> QuoteCopy {
        let q = &self.quote;
        let other_customer = customer_id.is_some_and(|customer| customer != q.customer_id);
        let quote = QuoteNew {
            id,
            status: QuoteStatusEnum::Draft,
            tenant_id: q.tenant_id,
            customer_id: customer_id.unwrap_or(q.customer_id),
            plan_version_id: q.plan_version_id,
            currency: q.currency.clone(),
            quote_number: String::new(),
            trial_duration_days: q.trial_duration_days,
            trial_free: q.trial_free,
            trial_plan_id: q.trial_plan_id,
            trial_end_action: q.trial_end_action,
            billing_start_date: q.billing_start_date,
            billing_end_date: q.billing_end_date,
            billing_day_anchor: q.billing_day_anchor,
            activation_condition: q.activation_condition.clone(),
            valid_until: None,
            expires_at: None,
            internal_notes: q.internal_notes.clone(),
            cover_image: q.cover_image,
            overview: q.overview.clone(),
            terms_and_services: q.terms_and_services.clone(),
            net_terms: q.net_terms,
            attachments: q.attachments.clone(),
            pdf_document_id: None,
            sharing_key: None,
            recipients: if other_customer {
                vec![]
            } else {
                q.recipients.clone()
            },
            auto_advance_invoices: q.auto_advance_invoices,
            charge_automatically: q.charge_automatically,
            invoice_memo: q.invoice_memo.clone(),
            create_subscription_on_acceptance: q.create_subscription_on_acceptance,
            payment_methods_config: q.payment_methods_config.clone(),
            custom_properties: q.custom_properties.clone(),
            resource_id: q.resource_id.filter(|_| !other_customer),
            entitlements: self
                .entitlements
                .iter()
                .map(crate::entitlements::EntitlementSpec::from)
                .collect(),
            owner_id: owner_id.or(q.owner_id),
            template_id: q.template_id,
            display_options: q.display_options.clone(),
            sections: q.sections.clone(),
            signature_level: q.signature_level,
            consent_text: q.consent_text.clone(),
            countersigners: q.countersigners.clone(),
            hubspot_deal_id: None,
            max_discount_percent: q.max_discount_percent,
            allow_questions: q.allow_questions,
            allow_change_requests: q.allow_change_requests,
            allow_decline: q.allow_decline,
            plan_option: q.plan_option.clone(),
            // Asked again: a published copy freezes it then.
            offer: self.offer.as_ref().map(|offer| offer.ask),
        };
        QuoteCopy {
            quote,
            components: self
                .components
                .iter()
                .map(|c| QuotePriceComponentNew {
                    name: c.name.clone(),
                    quote_id: id,
                    price_component_id: c.price_component_id,
                    product_id: c.product_id,
                    period: c.period,
                    fee: c.fee.clone(),
                    is_override: c.is_override,
                    price_id: c.price_id,
                    example_usage_quantity: c.example_usage_quantity,
                    description: c.description.clone(),
                    sort_order: c.sort_order,
                    discount_percent: c.discount_percent,
                    list_fee: c.list_fee.clone(),
                })
                .collect(),
            add_ons: self
                .add_ons
                .iter()
                .map(|a| QuoteAddOnNew {
                    name: a.name.clone(),
                    quote_id: id,
                    add_on_id: a.add_on_id,
                    period: a.period,
                    fee: a.fee.clone(),
                    product_id: a.product_id,
                    price_id: a.price_id,
                    quantity: a.quantity,
                    description: a.description.clone(),
                    sort_order: a.sort_order,
                    discount_percent: a.discount_percent,
                    list_fee: a.list_fee.clone(),
                })
                .collect(),
            coupons: self
                .coupons
                .iter()
                .map(|c| QuoteCouponNew {
                    quote_id: id,
                    coupon_id: c.coupon_id,
                })
                .collect(),
            minimum: self
                .minimum
                .as_ref()
                .map(|m| (m.amount_subunit, m.create_scope())),
            schedule: QuoteSchedule {
                phases: self.phases.clone(),
                term: self.term.clone(),
            },
        }
    }

    /// The quote as its subscription starts: its components priced by the phase at offset 0, as
    /// conversion prices them (R-155). A phase refused there leaves the lines as they are.
    pub fn at_start(&self) -> Self {
        let mut quote = self.clone();
        let fees: Vec<_> = self
            .components
            .iter()
            .map(|component| (component.price_component_id, &component.fee))
            .collect();
        if let Ok(priced) = crate::subscription_phases::priced_at_start(
            &self.phases,
            &fees,
            crate::subscription_phases::precision_of(&self.quote.currency),
        ) {
            for (component, fee) in quote.components.iter_mut().zip(priced) {
                if let Some(fee) = fee {
                    component.fee = fee;
                }
            }
        }
        quote
    }

    /// The terms of the quote's coupons, in the order they were added, a fixed amount in the
    /// quote's currency; a code giving an offer with that offer's grants.
    pub fn coupon_terms(&self) -> Vec<crate::quote_document::QuoteDocumentCoupon> {
        self.coupons
            .iter()
            .filter_map(|c| {
                let details = self.coupon_details.iter().find(|d| d.id == c.coupon_id)?;
                let mut terms = crate::quote_document::QuoteDocumentCoupon::from(details);
                terms.discount = details.discount_in(&self.quote.currency);
                terms.offer = c.offer.clone();
                Some(terms)
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct QuotePriceComponent {
    pub id: QuotePriceComponentId,
    pub name: String,
    pub quote_id: QuoteId,
    pub price_component_id: Option<PriceComponentId>,
    pub product_id: Option<ProductId>,
    pub period: SubscriptionFeeBillingPeriod,
    pub fee: SubscriptionFee,
    pub is_override: bool,
    pub price_id: Option<PriceId>,
    pub example_usage_quantity: Option<Decimal>,
    pub description: Option<String>,
    pub sort_order: i32,
    pub discount_percent: Option<Decimal>,
    /// The fee before `discount_percent`, when discounted.
    pub list_fee: Option<SubscriptionFee>,
}

impl TryFrom<QuoteComponentRow> for QuotePriceComponent {
    type Error = StoreErrorReport;

    fn try_from(row: QuoteComponentRow) -> Result<Self, Self::Error> {
        let fee: SubscriptionFee = row
            .legacy_fee
            .ok_or_else(|| {
                StoreError::InvalidArgument("quote_component has no legacy_fee".to_string())
            })?
            .try_into()?;

        Ok(QuotePriceComponent {
            id: row.id,
            name: row.name,
            quote_id: row.quote_id,
            price_component_id: row.price_component_id,
            product_id: row.product_id,
            period: row.period.into(),
            fee,
            is_override: row.is_override,
            price_id: row.price_id,
            example_usage_quantity: row.example_usage_quantity,
            description: row.description,
            sort_order: row.sort_order,
            discount_percent: row.discount_percent,
            list_fee: row.list_fee.map(TryInto::try_into).transpose()?,
        })
    }
}

impl QuotePriceComponent {
    pub fn unsaved(new: QuotePriceComponentNew) -> Self {
        QuotePriceComponent {
            id: QuotePriceComponentId::new(),
            name: new.name,
            quote_id: new.quote_id,
            price_component_id: new.price_component_id,
            product_id: new.product_id,
            period: new.period,
            fee: new.fee,
            is_override: new.is_override,
            price_id: new.price_id,
            example_usage_quantity: new.example_usage_quantity,
            description: new.description,
            sort_order: new.sort_order,
            discount_percent: new.discount_percent,
            list_fee: new.list_fee,
        }
    }
}

#[derive(Debug, Clone)]
pub struct QuotePriceComponentNew {
    pub name: String,
    pub quote_id: QuoteId,
    pub price_component_id: Option<PriceComponentId>,
    pub product_id: Option<ProductId>,
    pub period: SubscriptionFeeBillingPeriod,
    pub fee: SubscriptionFee,
    pub is_override: bool,
    pub price_id: Option<PriceId>,
    pub example_usage_quantity: Option<Decimal>,
    pub description: Option<String>,
    pub sort_order: i32,
    pub discount_percent: Option<Decimal>,
    /// The fee before `discount_percent`, when discounted.
    pub list_fee: Option<SubscriptionFee>,
}

impl TryInto<QuoteComponentRowNew> for QuotePriceComponentNew {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<QuoteComponentRowNew, Self::Error> {
        let legacy_fee = Some(self.fee.try_into()?);
        let list_fee = self.list_fee.map(TryInto::try_into).transpose()?;

        Ok(QuoteComponentRowNew {
            id: QuotePriceComponentId::new(),
            name: self.name,
            quote_id: self.quote_id,
            price_component_id: self.price_component_id,
            product_id: self.product_id,
            period: self.period.into(),
            legacy_fee,
            is_override: self.is_override,
            price_id: self.price_id,
            example_usage_quantity: self.example_usage_quantity,
            description: self.description,
            sort_order: self.sort_order,
            discount_percent: self.discount_percent,
            list_fee,
        })
    }
}

#[derive(o2o, Debug, Clone)]
#[from_owned(QuoteSignatureRow)]
pub struct QuoteSignature {
    pub id: QuoteSignatureId,
    pub quote_id: QuoteId,
    pub signed_by_name: String,
    pub signed_by_email: String,
    pub signed_by_title: Option<String>,
    pub signature_data: Option<String>,
    pub signature_method: String,
    pub signed_at: NaiveDateTime,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub verification_token: Option<String>,
    pub verified_at: Option<NaiveDateTime>,
    #[from(~.into())]
    pub signer_role: QuoteSignerRoleEnum,
    pub revision: Option<i32>,
    pub document_hash: Option<String>,
    pub consent_text: Option<String>,
    pub otp_verified_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, o2o)]
#[owned_into(QuoteSignatureRowNew)]
#[ghosts(id: {QuoteSignatureId::new()})]
pub struct QuoteSignatureNew {
    pub quote_id: QuoteId,
    pub signed_by_name: String,
    pub signed_by_email: String,
    pub signed_by_title: Option<String>,
    pub signature_data: Option<String>,
    pub signature_method: String,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub verification_token: Option<String>,
    #[into(~.into())]
    pub signer_role: QuoteSignerRoleEnum,
    pub revision: Option<i32>,
    pub document_hash: Option<String>,
    pub consent_text: Option<String>,
    pub otp_verified_at: Option<NaiveDateTime>,
}

// Quote Add-On structs
#[derive(Debug, Clone)]
pub struct QuoteAddOn {
    pub id: QuoteAddOnId,
    pub name: String,
    pub quote_id: QuoteId,
    pub add_on_id: AddOnId,
    pub period: SubscriptionFeeBillingPeriod,
    pub fee: SubscriptionFee,
    pub product_id: Option<ProductId>,
    pub price_id: Option<PriceId>,
    pub quantity: i32,
    pub description: Option<String>,
    pub sort_order: i32,
    pub discount_percent: Option<Decimal>,
    pub list_fee: Option<SubscriptionFee>,
    /// Sold at a price of its own, not one of the add-on's (read from a stored quote only).
    pub custom_price: bool,
}

impl TryFrom<QuoteAddOnRow> for QuoteAddOn {
    type Error = StoreErrorReport;

    fn try_from(row: QuoteAddOnRow) -> Result<Self, Self::Error> {
        let fee: SubscriptionFee = row
            .legacy_fee
            .ok_or_else(|| {
                StoreError::InvalidArgument("quote_add_on has no legacy_fee".to_string())
            })?
            .try_into()?;

        Ok(QuoteAddOn {
            id: row.id,
            name: row.name,
            quote_id: row.quote_id,
            add_on_id: row.add_on_id,
            period: row.period.into(),
            fee,
            product_id: row.product_id,
            price_id: row.price_id,
            quantity: row.quantity,
            description: row.description,
            sort_order: row.sort_order,
            discount_percent: row.discount_percent,
            list_fee: row.list_fee.map(TryInto::try_into).transpose()?,
            custom_price: false,
        })
    }
}

impl QuoteAddOn {
    pub fn unsaved(new: QuoteAddOnNew) -> Self {
        QuoteAddOn {
            id: QuoteAddOnId::new(),
            name: new.name,
            quote_id: new.quote_id,
            add_on_id: new.add_on_id,
            period: new.period,
            fee: new.fee,
            product_id: new.product_id,
            price_id: new.price_id,
            quantity: new.quantity,
            description: new.description,
            sort_order: new.sort_order,
            discount_percent: new.discount_percent,
            list_fee: new.list_fee,
            custom_price: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct QuoteAddOnNew {
    pub name: String,
    pub quote_id: QuoteId,
    pub add_on_id: AddOnId,
    pub period: SubscriptionFeeBillingPeriod,
    pub fee: SubscriptionFee,
    pub product_id: Option<ProductId>,
    pub price_id: Option<PriceId>,
    pub quantity: i32,
    pub description: Option<String>,
    pub sort_order: i32,
    pub discount_percent: Option<Decimal>,
    pub list_fee: Option<SubscriptionFee>,
}

impl TryInto<QuoteAddOnRowNew> for QuoteAddOnNew {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<QuoteAddOnRowNew, Self::Error> {
        let legacy_fee = Some(self.fee.try_into()?);
        let list_fee = self.list_fee.map(TryInto::try_into).transpose()?;

        Ok(QuoteAddOnRowNew {
            id: QuoteAddOnId::new(),
            name: self.name,
            quote_id: self.quote_id,
            add_on_id: self.add_on_id,
            period: self.period.into(),
            legacy_fee,
            product_id: self.product_id,
            price_id: self.price_id,
            quantity: self.quantity,
            description: self.description,
            sort_order: self.sort_order,
            discount_percent: self.discount_percent,
            list_fee,
        })
    }
}

// Quote Coupon structs
#[derive(Debug, Clone, o2o)]
#[from_owned(QuoteCouponRow)]
pub struct QuoteCoupon {
    pub id: QuoteCouponId,
    pub quote_id: QuoteId,
    pub coupon_id: CouponId,
    /// A coupon giving an offer: the grants it gives, frozen at publish, else as they are now.
    #[ghost({None})]
    pub offer: Option<QuoteDocumentOffer>,
}

impl QuoteCoupon {
    pub fn unsaved(new: QuoteCouponNew) -> Self {
        QuoteCoupon {
            id: QuoteCouponId::new(),
            quote_id: new.quote_id,
            coupon_id: new.coupon_id,
            offer: None,
        }
    }
}

#[derive(Debug, Clone, o2o)]
#[owned_into(QuoteCouponRowNew)]
#[ghosts(id: {QuoteCouponId::new()})]
pub struct QuoteCouponNew {
    pub quote_id: QuoteId,
    pub coupon_id: CouponId,
}

#[cfg(test)]
mod expiry_tests {
    use super::QuoteExpiry;
    use chrono::NaiveDate;
    use common_domain::timezone::Timezone;
    use common_domain::timezone_history::TimezoneHistory;

    #[test]
    fn a_day_closes_at_the_customers_midnight_and_is_never_written_unread() {
        let mar_10 = NaiveDate::from_ymd_opt(2030, 3, 10).unwrap();
        let tokyo = TimezoneHistory::from("Asia/Tokyo".parse::<Timezone>().unwrap());

        assert!(QuoteExpiry::Day(mar_10).closes_at().is_err());
        let closes = QuoteExpiry::Day(mar_10)
            .resolved(&tokyo)
            .closes_at()
            .unwrap();
        assert_eq!(closes.to_string(), "2030-03-09 15:00:00");

        let exact = QuoteExpiry::At(closes + chrono::TimeDelta::hours(3));
        assert_eq!(exact.resolved(&tokyo), exact, "an exact instant stays");
    }
}
