use crate::enums::SubscriptionFeeBillingPeriod;
use crate::invoice_lines::ComputedInvoiceContent;
use crate::subscription_components::SubscriptionFee;
use chrono::NaiveDate;
use common_domain::ids::{
    CreditNoteId, InvoiceId, PlanVersionId, PriceComponentId, ProductId, SubscriptionAddOnId,
    SubscriptionPriceComponentId,
};
use diesel_models::enums::BillingCycleAlignmentEnum;
use serde::{Deserialize, Serialize};

/// What a plan change moves to: an option of a plan version, in the subscription's currency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanTarget {
    pub version: PlanVersionId,
    /// None: chosen as [`crate::plan_options::OptionChoice`] says, in the subscription's currency.
    pub option: Option<crate::plan_options::PlanOptionRef>,
    /// Prices the change sets on the target's charges priced by one amount, over the catalog's
    /// (R-163).
    pub prices: Vec<TargetPrice>,
    /// Where an immediate change starts the first full billing period. None: the tenant's
    /// default for a change to another billing period, else unchanged.
    pub billing_cycle: Option<BillingCycle>,
}

/// A charge of the plan changed to, at its own price: an override row, never carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetPrice {
    pub component_id: PriceComponentId,
    pub price: rust_decimal::Decimal,
}

impl From<PlanVersionId> for PlanTarget {
    fn from(version: PlanVersionId) -> Self {
        PlanTarget {
            version,
            option: None,
            prices: Vec::new(),
            billing_cycle: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanChangeMode {
    Immediate,
    EndOfPeriod,
}

/// Where an immediate plan change starts the first full billing period, as a setting can say it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BillingCycleAlignment {
    /// On the current billing day, after a stub period to it (R-084).
    #[default]
    Unchanged,
    /// On the effective date, with no stub period.
    PlanChangeDate,
    /// On the first 1st of a month on or after the effective date.
    StartOfMonth,
}

impl From<BillingCycleAlignmentEnum> for BillingCycleAlignment {
    fn from(value: BillingCycleAlignmentEnum) -> Self {
        match value {
            BillingCycleAlignmentEnum::Unchanged => Self::Unchanged,
            BillingCycleAlignmentEnum::PlanChangeDate => Self::PlanChangeDate,
            BillingCycleAlignmentEnum::StartOfMonth => Self::StartOfMonth,
        }
    }
}

impl From<BillingCycleAlignment> for BillingCycleAlignmentEnum {
    fn from(value: BillingCycleAlignment) -> Self {
        match value {
            BillingCycleAlignment::Unchanged => Self::Unchanged,
            BillingCycleAlignment::PlanChangeDate => Self::PlanChangeDate,
            BillingCycleAlignment::StartOfMonth => Self::StartOfMonth,
        }
    }
}

/// What an immediate plan change asks for: an alignment, or one specific date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BillingCycle {
    Unchanged,
    PlanChangeDate,
    StartOfMonth,
    /// The first day of the first full billing period: after the effective date, and at most one
    /// new billing period after it.
    Date(NaiveDate),
}

impl BillingCycle {
    /// The alignment it follows; None for a date.
    pub fn alignment(self) -> Option<BillingCycleAlignment> {
        match self {
            BillingCycle::Unchanged => Some(BillingCycleAlignment::Unchanged),
            BillingCycle::PlanChangeDate => Some(BillingCycleAlignment::PlanChangeDate),
            BillingCycle::StartOfMonth => Some(BillingCycleAlignment::StartOfMonth),
            BillingCycle::Date(_) => None,
        }
    }
}

/// A checkout settles a cycle counted from its change's day: a fixed date could pass before then.
impl TryFrom<BillingCycle> for BillingCycleAlignment {
    type Error = String;

    fn try_from(cycle: BillingCycle) -> Result<Self, Self::Error> {
        match cycle {
            BillingCycle::Unchanged => Ok(Self::Unchanged),
            BillingCycle::PlanChangeDate => Ok(Self::PlanChangeDate),
            BillingCycle::StartOfMonth => Ok(Self::StartOfMonth),
            BillingCycle::Date(_) => {
                Err("a checkout's billing cycle cannot start on a fixed date".to_string())
            }
        }
    }
}

impl From<BillingCycleAlignment> for BillingCycle {
    fn from(alignment: BillingCycleAlignment) -> Self {
        match alignment {
            BillingCycleAlignment::Unchanged => BillingCycle::Unchanged,
            BillingCycleAlignment::PlanChangeDate => BillingCycle::PlanChangeDate,
            BillingCycleAlignment::StartOfMonth => BillingCycle::StartOfMonth,
        }
    }
}

/// The tenant's plan change defaults.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlanChangeSettings {
    /// Applied to an immediate change to another billing period whose request names no billing
    /// cycle. A change keeping its billing period keeps its billing day.
    pub period_change_alignment: BillingCycleAlignment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeDirection {
    Upgrade,
    Downgrade,
    Lateral,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanChangePreview {
    pub matched: Vec<MatchedComponent>,
    pub added: Vec<AddedComponent>,
    pub removed: Vec<RemovedComponent>,
    pub effective_date: NaiveDate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanChangePreviewExtended {
    pub preview: PlanChangePreview,
    pub proration: Option<ProrationSummary>,
    pub change_direction: ChangeDirection,
    /// False when a minimum commitment holds the change to the period's end.
    pub immediate_allowed: bool,
    /// What the tenant's default does to an immediate change's billing cycle, whatever the
    /// change asks; None at the period's end.
    pub default_billing_cycle: Option<BillingCycleAlignment>,
    /// The currency the change is priced in: the subscription's, unless a provisional one is
    /// fixed in another by it (ADR-0028).
    pub currency: String,
}

/// The document an immediate change bills on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeDocument {
    /// An adjustment invoice beside the period's, the unused fees credited on notes.
    #[default]
    Adjustment,
    /// The subscription's opening invoice: a change ending a free trial, or leaving a plan billing
    /// nothing inside its period, starts billing that day at the new plan's rate (R-011).
    OpeningInvoice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProrationSummary {
    /// The document `charges_total_cents` is billed on.
    #[serde(default)]
    pub document: ChangeDocument,
    pub credits_total_cents: i64,
    pub charges_total_cents: i64,
    pub net_amount_cents: i64,
    /// The credit that would actually be issued as a credit note: the sum of the
    /// post-netting negative lines. For a price override the credit and charge net
    /// into a single line, so an upgrade contributes 0 here even though
    /// `credits_total_cents` (gross) is negative. Use this — not the gross credit —
    /// to decide whether a credit is genuinely owed.
    #[serde(default)]
    pub net_credit_cents: i64,
    /// Prorated arrears charge for newly-added arrears-billing components. These
    /// are NOT billed on the immediate adjustment invoice — they land on the next
    /// renewal invoice. Kept separate so the summary's charges/net match the
    /// adjustment invoice exactly, while the UI can still communicate the
    /// deferred amount to the user.
    #[serde(default)]
    pub arrears_charge_cents: i64,
    pub proration_factor: f64,
    pub days_remaining: u32,
    pub days_in_period: u32,
    /// What the change does to credit packs: new packs billed, old packs' credit removed and
    /// the fee credited back for it.
    #[serde(default)]
    pub pack_changes: Vec<PackChange>,
    /// What paying for the change settles now, as its checkout charges it; None when not priced.
    #[serde(default)]
    pub due_now: Option<DueNow>,
    /// The period an immediate plan change's charge pays for; None for other changes and for an
    /// opening invoice.
    #[serde(default)]
    pub charged_period: Option<ChargedPeriod>,
}

/// The days a plan change's charge pays for, from the change's day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChargedPeriod {
    pub from: NaiveDate,
    /// Exclusive: the first day the charge no longer covers.
    pub until: NaiveDate,
    pub share: PeriodShare,
}

/// How much of a full billing period a charge covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeriodShare {
    Whole,
    Prorated,
}

/// The totals of the document an immediate change bills on: taxed, its coupons applied, and the
/// customer's credit drawn, what the change's notes return to the balance among it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DueNow {
    pub subtotal_cents: i64,
    pub discount_cents: i64,
    pub promotional_credits_cents: i64,
    pub tax_cents: i64,
    pub total_cents: i64,
    pub applied_credits_cents: i64,
    pub amount_due_cents: i64,
}

impl From<&ComputedInvoiceContent> for DueNow {
    fn from(content: &ComputedInvoiceContent) -> Self {
        DueNow {
            subtotal_cents: content.subtotal,
            discount_cents: content.discount,
            promotional_credits_cents: content.promotional_credits,
            tax_cents: content.tax_amount,
            total_cents: content.total,
            applied_credits_cents: content.applied_credits,
            amount_due_cents: content.amount_due,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PackChangeKind {
    /// A new pack billed on the adjustment invoice, with the credit it grants.
    Charge,
    /// An old pack's unused credit for the period, removed.
    CreditRemoved,
    /// The fee credited back for an old pack, never above what its unused paid credit is worth.
    FeeCredit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackChange {
    pub name: String,
    pub kind: PackChangeKind,
    /// Money, in the subscription currency's minor units; negative for a fee credit.
    pub amount_cents: i64,
    /// Credit granted or removed, in minor units of `credit_unit` (or of the currency).
    pub credit_minor: i64,
    pub credit_unit: Option<crate::credit_units::CreditUnitRef>,
    /// Decimal places of `credit_minor`: the unit's, or the currency's.
    pub credit_precision: u8,
    pub promotional: bool,
}

/// What cancelling a subscription would issue, nothing written: what the facts with its ending
/// laid over them bill and give back.
#[derive(Debug, Clone)]
pub struct CancellationPreview {
    /// The day it ends.
    pub effective_date: NaiveDate,
    /// Never activated: it is aborted at once and bills nothing.
    pub aborts: bool,
    /// The invoice settling the period it ends: what was consumed until the ending, and what its
    /// day's invoice still bills; `None` when nothing is left to bill or it could not be priced.
    pub final_invoice: Option<ComputedInvoiceContent>,
    /// What the fees billed in advance give back for the time after the ending, as one note.
    /// Its lines carry negative amounts.
    pub credit_note: Option<ComputedInvoiceContent>,
    /// What the facts could not price, left out: a document missing here is not one billing
    /// nothing.
    pub missing: Vec<PreviewPart>,
    /// The contract term it ends early: its fee and the milestones the ending bills, as the
    /// final invoice bills them (none waived); `None` when it is not early (R-195, R-196).
    pub early_termination: Option<crate::subscription_phases::EarlyTerminationPreview>,
}

/// A part of a preview its facts could not price, left out of it (logged): the preview is
/// incomplete, never read as a change issuing nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewPart {
    /// The invoice the change issues.
    Invoice,
    /// The credit note it issues.
    CreditNote,
    /// The renewal under it.
    NextInvoice,
    /// The subscription it leaves and its MRR.
    SubscriptionAfter,
}

/// A cancellation made: the subscription after it, and the documents its ending issued when it
/// applied in the request (an ending reached already, as an immediate cancellation).
#[derive(Debug, Clone)]
pub struct CancellationOutcome {
    pub subscription: crate::Subscription,
    /// The invoices the ending issued: the final one, or the ending day's recurring one.
    pub invoice_ids: Vec<InvoiceId>,
    /// The notes giving back what was billed in advance after the ending.
    pub credit_note_ids: Vec<CreditNoteId>,
    /// The ending was reached but did not apply in the request: the cancellation is recorded and
    /// the controller applies it on its retry (R-121), its documents with it.
    pub applies_later: bool,
}

/// What a plan change issues and how it leaves the subscription, read in full by a preview.
#[derive(Debug, Clone, Default)]
pub struct PlanChangeOutcome {
    /// Issued when the change applies: its adjustment invoice, or the new plan's opening invoice
    /// when billing starts on it.
    pub invoice: Option<ComputedInvoiceContent>,
    /// What the change gives back of the finalized invoices, as one note. Lines are negative.
    pub credit_note: Option<ComputedInvoiceContent>,
    /// The renewal under the new plan.
    pub next_invoice: Option<ComputedInvoiceContent>,
    /// The subscription as the change leaves it from its date, in memory: its components and
    /// add-ons, its minimum, its plan version and cadence.
    pub subscription_after: Option<crate::SubscriptionDetails>,
    /// The MRR once the change applies, in minor units.
    pub mrr_after_cents: Option<i64>,
    /// What the facts could not price, left out.
    pub missing: Vec<PreviewPart>,
}

/// A plan change preview with what it issues and leaves.
#[derive(Debug, Clone)]
pub struct PlanChangePreviewFull {
    pub preview: PlanChangePreviewExtended,
    pub outcome: PlanChangeOutcome,
}

#[derive(Debug, Clone)]
pub struct ImmediatePlanChangeResult {
    pub adjustment_invoice_id: Option<InvoiceId>,
    /// Notes crediting the old plan's unused fees against the invoices that billed them.
    pub credit_note_ids: Vec<CreditNoteId>,
    /// The new plan's opening invoice, when billing starts on the change.
    pub first_invoice_id: Option<InvoiceId>,
    pub effective_date: NaiveDate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchedComponent {
    pub product_id: ProductId,
    pub current_name: String,
    pub current_fee: SubscriptionFee,
    pub current_period: SubscriptionFeeBillingPeriod,
    pub new_name: String,
    pub new_fee: SubscriptionFee,
    pub new_period: SubscriptionFeeBillingPeriod,
    /// Lineage root of the current component, matching the lines that billed it.
    #[serde(default)]
    pub current_net_key: Option<String>,
    /// Id the new component is inserted with, stamped on the line billing it.
    #[serde(default)]
    pub billed_component_id: Option<SubscriptionPriceComponentId>,
    #[serde(default)]
    pub price_component_id: Option<PriceComponentId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddedComponent {
    pub name: String,
    pub fee: SubscriptionFee,
    pub period: SubscriptionFeeBillingPeriod,
    /// Correlation key tying an override's new charge to the matching old
    /// credit (e.g. the subscription component/add-on id being edited), so the
    /// adjustment invoice can net them and tax only the delta. `None` for
    /// genuinely new components, which are not netted.
    #[serde(default)]
    pub net_key: Option<String>,
    /// For a genuinely-added component applied immediately, the pre-generated
    /// subscription-component id it will be inserted with. Carried onto the
    /// adjustment-invoice line (as `sub_component_id`) so a later removal can
    /// credit the prorated unused portion against that line. `None` for
    /// overrides and add-on adds.
    #[serde(default)]
    pub billed_component_id: Option<SubscriptionPriceComponentId>,
    /// For a genuinely-added add-on applied immediately, the pre-generated
    /// subscription-add-on id it will be inserted with. The add-on analogue of
    /// `billed_component_id`.
    #[serde(default)]
    pub billed_add_on_id: Option<SubscriptionAddOnId>,
    /// For add-ons, the number of instances. Carried through to the proration
    /// line so the adjustment invoice can display qty × unit_price rather than
    /// 1 × total. `None` for price-component adds (which have no instance count).
    #[serde(default)]
    pub instance_quantity: Option<rust_decimal::Decimal>,
    #[serde(default)]
    pub price_component_id: Option<PriceComponentId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemovedComponent {
    pub name: String,
    pub current_fee: SubscriptionFee,
    pub current_period: SubscriptionFeeBillingPeriod,
    /// See `AddedComponent::net_key`.
    #[serde(default)]
    pub net_key: Option<String>,
}

/// Proration result for a plan change — contains individual line items.
#[derive(Debug, Clone)]
pub struct ProrationResult {
    pub lines: Vec<ProrationLineItem>,
    pub net_amount_cents: i64,
    pub change_date: NaiveDate,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    /// Display only: amounts are prorated by the exact day ratio in Decimal.
    pub proration_factor: f64,
}

#[derive(Debug, Clone)]
pub struct ProrationLineItem {
    pub name: String,
    pub amount_cents: i64,
    pub full_period_amount_cents: i64,
    pub is_credit: bool,
    pub is_prorated: bool,
    /// Billed quantity for display, when meaningful (e.g. a one-time charge of
    /// N units, or an add-on with N instances). The amount stays the line total.
    /// `None` leaves the invoice line to fall back to a single unit.
    pub quantity: Option<rust_decimal::Decimal>,
    /// Per-unit price for display, when known (the original fee rate). Preferred
    /// over deriving `amount / quantity`, which can yield a long repeating decimal
    /// when the amount isn't evenly divisible by the quantity. `None` falls back to
    /// the derived value. The line total is always `amount_cents`, not this × quantity.
    pub unit_price: Option<rust_decimal::Decimal>,
    pub product_id: Option<ProductId>,
    pub price_component_id: Option<PriceComponentId>,
    /// Correlation key for netting override credit/charge pairs in the
    /// adjustment invoice. See `AddedComponent::net_key`.
    pub net_key: Option<String>,
    /// Subscription-component id this line bills (genuine immediate adds only),
    /// stamped onto the adjustment-invoice line so a later removal can match and
    /// credit it. See `AddedComponent::billed_component_id`.
    pub sub_component_id: Option<SubscriptionPriceComponentId>,
    /// Subscription-add-on id this line bills (genuine immediate adds only).
    /// See `AddedComponent::billed_add_on_id`.
    pub sub_add_on_id: Option<SubscriptionAddOnId>,
    /// Revenue taxonomy resolved from the originating fee variant, carried onto the
    /// adjustment-invoice line so analytics classifies it correctly.
    pub charge_type: Option<crate::ChargeType>,
    /// A credit pack's line: the credit it grants once billed.
    pub pack: Option<PackGrant>,
    /// Where the prorated stub this line bills ends, when not at the proration's period end:
    /// a fee on another cadence than the subscription's runs to the end of its own period.
    pub period_end: Option<NaiveDate>,
}

/// The credit a pack line sells, frozen on its invoice line like a period invoice's pack line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackGrant {
    pub credit_minor: i64,
    pub unit: Option<crate::credit_units::CreditUnitRef>,
    pub expiry: Option<crate::price_components::CreditExpiry>,
    pub included: bool,
    pub rollover: Option<crate::credit::GrantRollover>,
    /// The products whose charges the credit pays; empty pays for any.
    pub products: Vec<common_domain::ids::ProductId>,
}
