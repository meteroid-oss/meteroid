//! A subscription's phases: dated stretches with their own terms (a ramp's years). A phase is
//! authoring only: its boundary is a change whose facts are the rows billing reads (R-146).
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    AddOnId, PlanVersionId, PriceComponentId, ProductId, ScheduledEventId, SubscriptionAddOnId,
    SubscriptionId, SubscriptionPhaseId, SubscriptionPriceComponentId,
};
use diesel_models::subscription_phases::{SubscriptionPhaseRow, SubscriptionTimelineItemRow};
use serde::{Deserialize, Serialize};

use crate::StoreResult;
use crate::errors::{StoreError, StoreErrorReport};
use crate::offers::GrantDefinition;
use crate::price_components::PriceEntry;
use crate::prices::FeeStructure;
use crate::scheduled_events::PhaseSeats;
use crate::subscription_components::{ComponentParameterization, SubscriptionFee};
use crate::trial_offers::PlanPhaseTemplate;

/// What a phase bills from its start, absolute over the subscription's baseline (the rows no
/// phase wrote): never a delta on the phase before it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PhaseTerms {
    /// The charges it prices differently, adds or removes (R-146, R-190).
    #[serde(default)]
    pub components: Vec<PhaseComponent>,
    /// The add-ons it adds, prices differently or removes (R-190).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add_ons: Vec<PhaseAddOn>,
    /// Discounts, credit and entitlements over its window, given as its own offer (R-192).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub promotions: Vec<PhasePromotion>,
    /// The least seats of each unit billed from its start: a floor on the seats held, which
    /// stay as bought (R-146).
    #[serde(default)]
    pub min_seats: Vec<PhaseSeats>,
    /// The minimum commitment from its start: the one in force kept, ended, or another.
    #[serde(default)]
    pub minimum: PhaseMinimum,
    /// The plan switched to from its start, its cadence with it (R-150).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PhasePlan>,
    /// Starts inside a period: settled on its day as an immediate amendment would be (R-151).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prorated: bool,
}

/// A switch of plan at a phase's start: the fees mapped as a scheduled plan change maps them,
/// then priced by the phase's components and seats.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhasePlan {
    pub plan_version_id: PlanVersionId,
    /// The option switched to, by alias; none: chosen as a plan change naming none chooses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    #[serde(default)]
    pub component_params: Vec<ComponentParameterization>,
    /// The plan's name, as a quote's signers read it; set when the quote's phases are saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Whether `asked` sets a minimum amount none of `stored` sets: a commitment the
/// `minimum_commitments` gate opens, where keeping a stored one stays open after a downgrade.
pub fn introduces_minimum<'a>(
    asked: impl IntoIterator<Item = &'a PhaseTerms>,
    stored: &[&PhaseTerms],
) -> bool {
    asked.into_iter().any(|terms| {
        matches!(terms.minimum, PhaseMinimum::Amount { .. })
            && !stored.iter().any(|kept| kept.minimum == terms.minimum)
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhaseMinimum {
    #[default]
    Kept,
    Ended,
    /// `amount_subunit` a period, on `products` (every component when empty).
    Amount {
        amount_subunit: i64,
        #[serde(default)]
        products: Vec<ProductId>,
    },
}

/// A charge from the phase's start: named by its lineage, by its plan component (a fee a switch
/// opens, R-150), or by the product of a charge the phase adds (R-190); priced by at most one of
/// `price`, `price_entry` or `list_rate`, or removed.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PhaseComponent {
    #[serde(default)]
    pub lineage: Option<SubscriptionPriceComponentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_component: Option<PriceComponentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<PhaseProduct>,
    /// A fee sold at the start besides the plan's, by its name: how a phase at an offset (a
    /// quote's, a creation's) prices or removes it, before the subscription has its lineage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_fee: Option<String>,
    /// One amount: a rate, a seat's or a quantity's per-unit rate, or a capacity's base rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<rust_decimal::Decimal>,
    /// A price of any model (R-191): a catalog price of the charge's product, or its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_entry: Option<PriceEntry>,
    /// The whole fee, resolved: a share of a list price of another model than one amount, a
    /// renewal's uplift of one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<SubscriptionFee>,
    /// A template's share of the fee's list price in the subscription's currency, every amount of
    /// it scaled at the creation; a template of a plan sold in several currencies prices so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_rate: Option<rust_decimal::Decimal>,
    /// A template's own amount for each option and currency the plan sells the fee in: a
    /// creation takes its option's and currency's (R-154). Templates only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<PhaseCell>,
    /// Billed nothing over the phase; the next phase not removing it bills it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// The fee's name when the phase was set, for display.
    #[serde(default)]
    pub name: Option<String>,
}

/// The product of a charge a phase adds, and how the charge bills it: a catalog product, or one
/// named to make in the plan's family when the phase is set, its id stored from then on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseProduct {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<ProductId>,
    pub fee_structure: FeeStructure,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_product_name: Option<String>,
}

impl PhaseProduct {
    pub fn id(&self) -> Result<ProductId, StoreError> {
        self.product_id.ok_or_else(|| {
            StoreError::InvalidArgument("a charge a phase adds names its product".to_string())
        })
    }
}

/// An add-on from the phase's start: added (at its catalog price unless priced or free), priced
/// differently, or removed (R-190).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseAddOn {
    pub add_on_id: AddOnId,
    #[serde(default = "one")]
    pub quantity: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<rust_decimal::Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_entry: Option<PriceEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<SubscriptionFee>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_rate: Option<rust_decimal::Decimal>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

fn one() -> u32 {
    1
}

/// A promotion over a phase: a discount, credit or entitlement grant (ADR 0019) from the phase's
/// start for `months`, else the whole phase (R-192).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhasePromotion {
    pub definition: GrantDefinition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub months: Option<u32>,
}

/// A template's price for a fee in one option and currency, as the plan lists one and a
/// subscription's phase prices with it: a catalog price of the fee's product, or a price of its
/// own of any model (one amount, tiers, a rate card, a capacity…) in the cell's currency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseCell {
    pub option: common_domain::ids::PlanOptionId,
    pub currency: String,
    pub price: PriceEntry,
}

/// How a phase prices a charge or an add-on.
#[derive(Debug, Clone, Copy)]
pub enum PhasePricing<'a> {
    /// The row in force's price: a seat floor alone, an add-on added at its catalog price.
    Kept,
    Amount(rust_decimal::Decimal),
    Entry(&'a PriceEntry),
    Fee(&'a SubscriptionFee),
    /// A share of the list price, every amount of it scaled; 0 is free.
    ListRate(rust_decimal::Decimal),
    Removed,
}

impl<'a> PhasePricing<'a> {
    #[allow(clippy::too_many_arguments)]
    fn of(
        name: &str,
        price: Option<rust_decimal::Decimal>,
        entry: Option<&'a PriceEntry>,
        fee: Option<&'a SubscriptionFee>,
        list_rate: Option<rust_decimal::Decimal>,
        free: bool,
        removed: bool,
    ) -> Result<Self, StoreError> {
        let given = [
            price.is_some(),
            entry.is_some(),
            fee.is_some(),
            list_rate.is_some(),
            free,
            removed,
        ];
        if given.iter().filter(|given| **given).count() > 1 {
            return Err(StoreError::InvalidArgument(format!(
                "{name}: a phase prices a charge one way, or removes it"
            )));
        }
        Ok(match (price, entry, fee, list_rate) {
            _ if removed => PhasePricing::Removed,
            _ if free => PhasePricing::ListRate(rust_decimal::Decimal::ZERO),
            (Some(amount), ..) => PhasePricing::Amount(amount),
            (_, Some(entry), ..) => PhasePricing::Entry(entry),
            (_, _, Some(fee), _) => PhasePricing::Fee(fee),
            (.., Some(rate)) => PhasePricing::ListRate(rate),
            _ => PhasePricing::Kept,
        })
    }
}

impl PhaseComponent {
    pub fn pricing(&self) -> Result<PhasePricing<'_>, StoreError> {
        if !self.cells.is_empty()
            && (self.price.is_some()
                || self.price_entry.is_some()
                || self.fee.is_some()
                || self.list_rate.is_some()
                || self.removed)
        {
            return Err(StoreError::InvalidArgument(format!(
                "{}: a phase prices a charge one way, or removes it",
                self.name.as_deref().unwrap_or("A charge")
            )));
        }
        PhasePricing::of(
            self.name.as_deref().unwrap_or("A charge"),
            self.price,
            self.price_entry.as_ref(),
            self.fee.as_ref(),
            self.list_rate,
            false,
            self.removed,
        )
    }

    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| "A fee".to_string())
    }
}

impl PhaseAddOn {
    pub fn pricing(&self) -> Result<PhasePricing<'_>, StoreError> {
        PhasePricing::of(
            self.name.as_deref().unwrap_or("An add-on"),
            self.price,
            self.price_entry.as_ref(),
            self.fee.as_ref(),
            self.list_rate,
            self.free,
            self.removed,
        )
    }
}

#[derive(Debug, Clone)]
pub struct SubscriptionPhaseInput {
    pub start_date: NaiveDate,
    pub label: Option<String>,
    pub terms: PhaseTerms,
}

#[derive(Debug, Clone)]
pub struct SubscriptionPhase {
    pub id: SubscriptionPhaseId,
    pub subscription_id: SubscriptionId,
    pub seq: u32,
    pub start_date: NaiveDate,
    /// The next phase's start; open for the last.
    pub end_date: Option<NaiveDate>,
    pub label: Option<String>,
    pub terms: PhaseTerms,
    pub change_id: ScheduledEventId,
    pub created_at: NaiveDateTime,
    /// The rollout that wrote it (ADR-0026).
    pub rollout_id: Option<uuid::Uuid>,
}

impl TryFrom<SubscriptionPhaseRow> for SubscriptionPhase {
    type Error = StoreErrorReport;

    fn try_from(row: SubscriptionPhaseRow) -> Result<Self, Self::Error> {
        let terms: PhaseTerms = serde_json::from_value(row.terms).map_err(|error| {
            error_stack::Report::new(StoreError::SerdeError("phase terms".into(), error))
        })?;
        Ok(SubscriptionPhase {
            id: row.id,
            subscription_id: row.subscription_id,
            seq: u32::try_from(row.seq).unwrap_or_default(),
            start_date: row.start_date,
            end_date: None,
            label: row.label,
            terms,
            change_id: row.change_id,
            created_at: row.created_at,
            rollout_id: row.rollout_id,
        })
    }
}

/// Phases in `seq` order, each ending where the next starts.
pub fn chain(mut phases: Vec<SubscriptionPhase>) -> Vec<SubscriptionPhase> {
    phases.sort_by_key(|phase| phase.seq);
    let starts: Vec<NaiveDate> = phases.iter().map(|phase| phase.start_date).collect();
    for (i, phase) in phases.iter_mut().enumerate() {
        phase.end_date = starts.get(i + 1).copied();
    }
    phases
}

/// The fee at `price`: a rate, a seat's or a quantity's per-unit rate, or a capacity's base rate
/// replaced, the rest kept. None for a fee a phase does not price by one amount (tiers, packages).
/// Tiers of "the first units included, then a rate each": every tier but the last free, the
/// last a rate with no flat fee. Its one amount is that rate (seats with some included).
fn included_then_rate(tiers: &[crate::price_components::TierRow]) -> bool {
    let free = |fee: Option<rust_decimal::Decimal>| fee.is_none_or(|f| f.is_zero());
    tiers.len() >= 2
        && tiers[..tiers.len() - 1]
            .iter()
            .all(|tier| tier.rate.is_zero() && free(tier.flat_fee))
        && tiers.last().is_some_and(|tier| free(tier.flat_fee))
}

pub fn repriced(fee: &SubscriptionFee, price: rust_decimal::Decimal) -> Option<SubscriptionFee> {
    use crate::price_components::RatingModel;
    let mut fee = fee.clone();
    match &mut fee {
        // The units included stay so; the rate past them is the amount.
        SubscriptionFee::Recurring {
            model: Some(RatingModel::Tiered { tiers }),
            ..
        }
        | SubscriptionFee::Slot {
            model: RatingModel::Tiered { tiers },
            ..
        } if included_then_rate(tiers) => {
            if let Some(last) = tiers.last_mut() {
                last.rate = price;
            }
        }
        SubscriptionFee::Rate { rate }
        | SubscriptionFee::Recurring {
            rate, model: None, ..
        }
        | SubscriptionFee::Capacity { rate, .. } => *rate = price,
        SubscriptionFee::Recurring {
            model: Some(RatingModel::PerUnit { rate }),
            ..
        }
        | SubscriptionFee::Slot {
            model: RatingModel::PerUnit { rate },
            ..
        } => *rate = price,
        _ => return None,
    }
    Some(fee)
}

/// The one amount a phase prices `fee` by, as [`repriced`] sets it.
pub fn price_of(fee: &SubscriptionFee) -> Option<rust_decimal::Decimal> {
    match fee {
        SubscriptionFee::Rate { rate }
        | SubscriptionFee::Recurring {
            rate, model: None, ..
        }
        | SubscriptionFee::Capacity { rate, .. } => Some(*rate),
        SubscriptionFee::Recurring {
            model: Some(model), ..
        }
        | SubscriptionFee::Slot { model, .. } => model.per_unit_rate().or(match model {
            crate::price_components::RatingModel::Tiered { tiers } if included_then_rate(tiers) => {
                tiers.last().map(|tier| tier.rate)
            }
            _ => None,
        }),
        _ => None,
    }
}

/// What a dated add-on bills: free over its window or at its catalog price, then reverting
/// (ending) or converting to paid on the same lineage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineItemTerms {
    #[serde(default)]
    pub free: bool,
    pub end: ItemEnd,
    /// Its boundaries may fall inside a period, each settled on its day (R-151).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prorated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ItemEnd {
    Revert,
    /// Paid from its end: at `price` when set, else the catalog's.
    Convert {
        #[serde(default)]
        price: Option<rust_decimal::Decimal>,
    },
}

/// A new dated add-on, or `existing` given an end.
#[derive(Debug, Clone)]
pub struct TimelineItemInput {
    pub add_on_id: AddOnId,
    pub existing: Option<SubscriptionAddOnId>,
    pub quantity: i32,
    pub start_date: NaiveDate,
    pub until: NaiveDate,
    pub terms: TimelineItemTerms,
    pub label: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TimelineItem {
    pub id: uuid::Uuid,
    pub subscription_id: SubscriptionId,
    pub add_on_id: AddOnId,
    pub lineage: SubscriptionAddOnId,
    pub start_date: NaiveDate,
    pub until: NaiveDate,
    pub terms: TimelineItemTerms,
    pub label: Option<String>,
    pub reason: Option<String>,
    pub start_change_id: Option<ScheduledEventId>,
    pub end_change_id: ScheduledEventId,
}

impl TryFrom<SubscriptionTimelineItemRow> for TimelineItem {
    type Error = StoreErrorReport;

    fn try_from(row: SubscriptionTimelineItemRow) -> Result<Self, Self::Error> {
        let terms: TimelineItemTerms = serde_json::from_value(row.terms).map_err(|error| {
            error_stack::Report::new(StoreError::SerdeError("timeline item terms".into(), error))
        })?;
        let add_on_id = row.add_on_id.ok_or_else(|| {
            error_stack::Report::new(StoreError::InvalidArgument(format!(
                "timeline item {} is not an add-on",
                row.id
            )))
        })?;
        Ok(TimelineItem {
            id: row.id,
            subscription_id: row.subscription_id,
            add_on_id,
            lineage: SubscriptionAddOnId::from(row.lineage_id),
            start_date: row.start_date,
            until: row.until_date,
            terms,
            label: row.label,
            reason: row.reason,
            start_change_id: row.start_change_id,
            end_change_id: row.end_change_id,
        })
    }
}

pub const ITEM_ADD_ON: &str = "ADD_ON";
pub const ITEM_DISCOUNT: &str = "DISCOUNT";

/// A fee billed `percent` off over a window, its price before coming back at the end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscountTerms {
    pub percent: rust_decimal::Decimal,
    /// The fee's name when the discount was set, for display.
    #[serde(default)]
    pub name: Option<String>,
    /// Its boundaries may fall inside a period, each settled on its day (R-151).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prorated: bool,
}

#[derive(Debug, Clone)]
pub struct DatedDiscountInput {
    /// Any row of the fee's lineage.
    pub component: SubscriptionPriceComponentId,
    pub percent: rust_decimal::Decimal,
    pub start_date: NaiveDate,
    pub until: NaiveDate,
    pub prorated: bool,
    pub label: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DatedDiscount {
    pub id: uuid::Uuid,
    pub subscription_id: SubscriptionId,
    pub lineage: SubscriptionPriceComponentId,
    pub start_date: NaiveDate,
    pub until: NaiveDate,
    pub terms: DiscountTerms,
    pub label: Option<String>,
    pub reason: Option<String>,
    pub start_change_id: Option<ScheduledEventId>,
    pub end_change_id: ScheduledEventId,
}

impl TryFrom<SubscriptionTimelineItemRow> for DatedDiscount {
    type Error = StoreErrorReport;

    fn try_from(row: SubscriptionTimelineItemRow) -> Result<Self, Self::Error> {
        let terms: DiscountTerms = serde_json::from_value(row.terms).map_err(|error| {
            error_stack::Report::new(StoreError::SerdeError("discount terms".into(), error))
        })?;
        Ok(DatedDiscount {
            id: row.id,
            subscription_id: row.subscription_id,
            lineage: SubscriptionPriceComponentId::from(row.lineage_id),
            start_date: row.start_date,
            until: row.until_date,
            terms,
            label: row.label,
            reason: row.reason,
            start_change_id: row.start_change_id,
            end_change_id: row.end_change_id,
        })
    }
}

/// A subscription's contract term: where it ends and whether it renews (R-152).
#[derive(Debug, Clone)]
pub struct SubscriptionTermInput {
    pub term_end: NaiveDate,
    pub auto_renew: bool,
    pub renewal_months: u32,
    /// Percent added to each fee priced by one amount at each renewal.
    pub uplift_percent: Option<rust_decimal::Decimal>,
    pub notice_days: u32,
    /// `None` keeps the term's policy, anytime for a new term.
    pub cancellation: Option<Cancellation>,
}

/// How a term may be cancelled before it ends (R-195).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cancellation {
    /// Billed as any cancellation: the unused advance given back (R-077).
    #[default]
    Anytime,
    /// On a term's end only; earlier, the operator ends it with a reason.
    AtTermEnd,
    /// Earlier with the fee, the advance billed kept (R-196).
    WithFee { fee: TerminationFee },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TerminationFee {
    Fixed {
        amount_subunit: i64,
    },
    /// A percent of the fixed fees projected from the ending to the term's end (R-164).
    Remaining {
        percent: rust_decimal::Decimal,
    },
}

pub const CANCELLATION_ANYTIME: &str = "ANYTIME";
pub const CANCELLATION_AT_TERM_END: &str = "AT_TERM_END";
pub const CANCELLATION_WITH_FEE: &str = "WITH_FEE";

impl Cancellation {
    pub fn is_anytime(&self) -> bool {
        *self == Cancellation::Anytime
    }

    /// The `cancellation`, `termination_fee_subunit` and `termination_fee_percent` columns.
    pub fn columns(&self) -> (String, Option<i64>, Option<rust_decimal::Decimal>) {
        match self {
            Cancellation::Anytime => (CANCELLATION_ANYTIME.to_string(), None, None),
            Cancellation::AtTermEnd => (CANCELLATION_AT_TERM_END.to_string(), None, None),
            Cancellation::WithFee {
                fee: TerminationFee::Fixed { amount_subunit },
            } => (
                CANCELLATION_WITH_FEE.to_string(),
                Some(*amount_subunit),
                None,
            ),
            Cancellation::WithFee {
                fee: TerminationFee::Remaining { percent },
            } => (CANCELLATION_WITH_FEE.to_string(), None, Some(*percent)),
        }
    }

    pub fn from_columns(
        kind: &str,
        subunit: Option<i64>,
        percent: Option<rust_decimal::Decimal>,
    ) -> Self {
        match (kind, subunit, percent) {
            (CANCELLATION_AT_TERM_END, _, _) => Cancellation::AtTermEnd,
            (CANCELLATION_WITH_FEE, Some(amount_subunit), _) => Cancellation::WithFee {
                fee: TerminationFee::Fixed { amount_subunit },
            },
            (CANCELLATION_WITH_FEE, None, Some(percent)) => Cancellation::WithFee {
                fee: TerminationFee::Remaining { percent },
            },
            _ => Cancellation::Anytime,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Cancellation::WithFee {
                fee: TerminationFee::Fixed { amount_subunit },
            } if *amount_subunit < 0 => Err("a termination fee is at least zero".to_string()),
            Cancellation::WithFee {
                fee: TerminationFee::Remaining { percent },
            } if percent.is_sign_negative() || *percent > rust_decimal::Decimal::ONE_HUNDRED => {
                Err("a termination fee is 0 to 100 percent of the fees left".to_string())
            }
            _ => Ok(()),
        }
    }
}

/// A cancellation dated before the term end it may take, as its term prices it (R-195, R-196).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlyTerminationPreview {
    pub effective_date: NaiveDate,
    /// The first term end it could take instead.
    pub free_on: NaiveDate,
    pub cancellation: Cancellation,
    /// Billed on the ending unless waived; `None` when the policy bills none.
    pub fee_subunit: Option<i64>,
    /// The milestones not billed yet, billed on the ending unless waived.
    pub milestones_subunit: i64,
}

/// An operator ending a term early its policy refuses, or waiving what it costs (R-195).
#[derive(Debug, Clone)]
pub struct LockInOverride {
    pub reason: String,
    /// The advance billed for the period the ending falls in comes back.
    pub refund_unused: bool,
    /// No termination fee, and the milestones not billed yet are not billed.
    pub waive_charges: bool,
}

#[derive(Debug, Clone)]
pub struct SubscriptionTerm {
    pub subscription_id: SubscriptionId,
    /// The current term's last day: rolled on by each renewal.
    pub term_end: NaiveDate,
    pub auto_renew: bool,
    pub renewal_months: u32,
    pub uplift_percent: Option<rust_decimal::Decimal>,
    pub notice_days: u32,
    /// The last day an opt-out of the renewal is taken.
    pub notice_cutoff: NaiveDate,
    pub renewal_phase_id: Option<SubscriptionPhaseId>,
    pub cancellation: Cancellation,
}

/// One edit of a batch applied to a subscription's timeline in one transaction (R-156).
#[derive(Debug, Clone)]
pub enum TimelineOp {
    SetPhases(Vec<SubscriptionPhaseInput>),
    AddItem(TimelineItemInput),
    AddDiscount(DatedDiscountInput),
    RemoveItem(uuid::Uuid),
    SetTerm(SubscriptionTermInput),
    /// An opt-out taken after the notice cutoff, the operator waiving the notice (R-152).
    SetTermWaivingNotice(SubscriptionTermInput, crate::renewals::NoticeWaiver),
}

/// What a rewrite of the timeline over a change did to one of its owners (R-162).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RewriteEffect {
    /// Written again as it was.
    Kept,
    /// Written again, these terms naming nothing on the subscription on its start: kept, billing
    /// nothing until the change is withdrawn.
    Inactive(Vec<String>),
    /// Written again inside a period, its start no longer a renewal (R-151).
    Prorated,
    /// Withdrawn: what it changes is no longer on the subscription.
    Dropped(String),
    /// Its switch replaced by the plan change of its day.
    SwitchReplaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineOwner {
    Phase(SubscriptionPhaseId),
    /// A dated add-on or discount.
    Item(uuid::Uuid),
    /// The term's renewal.
    Renewal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewriteEntry {
    pub owner: TimelineOwner,
    pub label: String,
    pub on: NaiveDate,
    pub effect: RewriteEffect,
}

/// What a change does to a subscription's timeline: each owner rewritten, and what the
/// subscription bills ahead without and with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEffect {
    pub entries: Vec<RewriteEntry>,
    pub before: crate::timeline::Projection,
    pub after: crate::timeline::Projection,
}

/// The one amount a share of a list price or a renewal uplift of `fee` scales, as [`price_of`]:
/// none for a capacity, whose overage scales with its commitment (R-191).
pub fn shared_price_of(fee: &SubscriptionFee) -> Option<rust_decimal::Decimal> {
    price_of(fee).filter(|_| !matches!(fee, SubscriptionFee::Capacity { .. }))
}

/// `price` scaled by `factor`, in minor units of a currency of `precision` decimals, half away
/// from zero (R-001); one priced finer than that (a sub-cent rate) keeps `unit_rate_decimals`.
pub fn scaled_price(
    price: rust_decimal::Decimal,
    factor: rust_decimal::Decimal,
    precision: u32,
) -> rust_decimal::Decimal {
    let decimals = if price.normalize().scale() > precision {
        crate::price_components::unit_rate_decimals(price)
    } else {
        precision
    };
    (price * factor).round_dp_with_strategy(
        decimals,
        rust_decimal::RoundingStrategy::MidpointAwayFromZero,
    )
}

/// [`price_of`] `fee` scaled by `factor` as [`SubscriptionFee::scaled`] scales it: a unit rate
/// (seats, quantity fees), whose line rounds once, by `scaled_amount`, else by [`scaled_price`].
pub fn scaled_price_of(
    fee: &SubscriptionFee,
    price: rust_decimal::Decimal,
    factor: rust_decimal::Decimal,
    precision: u32,
) -> rust_decimal::Decimal {
    if is_unit_rate(fee) {
        crate::price_components::scaled_amount(price, factor)
    } else {
        scaled_price(price, factor, precision)
    }
}

/// Whether [`price_of`] `fee` is a rate a quantity multiplies: a seat's, a quantity fee's.
pub fn is_unit_rate(fee: &SubscriptionFee) -> bool {
    matches!(
        fee,
        SubscriptionFee::Slot { .. }
            | SubscriptionFee::Recurring { .. }
            | SubscriptionFee::OneTime { .. }
    )
}

/// The decimals of `currency`'s minor unit; 2 for one not known.
pub fn precision_of(currency: &str) -> u32 {
    u32::from(crate::constants::Currencies::resolve_currency_precision(currency).unwrap_or(2))
}

#[cfg(test)]
mod included_seats_tests {
    use super::{price_of, repriced};
    use crate::SubscriptionFee;
    use crate::price_components::{RatingModel, TierRow};
    use rust_decimal_macros::dec;

    fn seats(tiers: Vec<TierRow>) -> SubscriptionFee {
        SubscriptionFee::Slot {
            unit: "seat".to_string(),
            quantity_id: None,
            model: RatingModel::Tiered { tiers },
            min_slots: None,
            max_slots: None,
            initial_slots: 5,
        }
    }

    fn tier(first_unit: u64, rate: rust_decimal::Decimal) -> TierRow {
        TierRow {
            first_unit,
            rate,
            flat_fee: None,
            flat_cap: None,
        }
    }

    /// Three seats included, then 29.00 each: a phase's 25.00 prices the seats past the three,
    /// which stay included; real tiers have no one amount.
    #[test]
    fn an_amount_prices_the_seats_past_those_included() {
        let included = seats(vec![tier(0, dec!(0)), tier(3, dec!(29))]);
        assert_eq!(price_of(&included), Some(dec!(29)));
        let SubscriptionFee::Slot {
            model: RatingModel::Tiered { tiers },
            ..
        } = repriced(&included, dec!(25)).expect("one amount")
        else {
            panic!("still tiered");
        };
        assert_eq!(
            tiers
                .iter()
                .map(|t| (t.first_unit, t.rate))
                .collect::<Vec<_>>(),
            vec![(0, dec!(0)), (3, dec!(25))]
        );

        let tiered = seats(vec![tier(0, dec!(30)), tier(10, dec!(25))]);
        assert_eq!(price_of(&tiered), None);
        assert!(repriced(&tiered, dec!(20)).is_none());
    }
}

#[cfg(test)]
mod scaled_price_tests {
    use super::{price_of, scaled_price, scaled_price_of};
    use crate::SubscriptionFee;
    use crate::price_components::{RatingModel, TierRow};
    use rust_decimal_macros::dec;

    /// A third of a flat 10.70 capacity is 3.56 whether the share prices its amount or its fee;
    /// its overage, a unit rate, is not rounded to the cent.
    #[test]
    fn a_share_of_a_fee_rounds_its_flat_amounts_as_a_share_of_its_price() {
        let capacity = SubscriptionFee::Capacity {
            rate: dec!(10.70),
            included: 1000,
            overage_rate: dec!(0.0125),
            metric_id: common_domain::ids::BillableMetricId::default(),
            credit_unit: None,
        };
        let SubscriptionFee::Capacity {
            rate, overage_rate, ..
        } = capacity.scaled(dec!(0.333), 2)
        else {
            panic!("still a capacity");
        };
        assert_eq!(rate, scaled_price(dec!(10.70), dec!(0.333), 2));
        assert_eq!(rate, dec!(3.56));
        assert_eq!(overage_rate, dec!(0.0041625));

        let flat = SubscriptionFee::Rate { rate: dec!(10.70) };
        let shared = |fee: &SubscriptionFee| price_of(&fee.scaled(dec!(0.333), 2));
        assert_eq!(
            shared(&flat),
            Some(scaled_price_of(&flat, dec!(10.70), dec!(0.333), 2))
        );
        let seat = SubscriptionFee::Slot {
            unit: "seat".into(),
            quantity_id: None,
            model: RatingModel::PerUnit { rate: dec!(10.70) },
            min_slots: None,
            max_slots: None,
            initial_slots: 1,
        };
        assert_eq!(
            shared(&seat),
            Some(scaled_price_of(&seat, dec!(10.70), dec!(0.333), 2))
        );
        assert_eq!(shared(&seat), Some(dec!(3.5631)));
    }

    #[test]
    fn a_share_of_a_tier_rounds_its_flat_fee_to_the_currency_and_its_rate_finer() {
        let mut tier = TierRow {
            first_unit: 0,
            rate: dec!(0.000000075),
            flat_fee: Some(dec!(10.70)),
            flat_cap: Some(dec!(10.05)),
        };
        tier.scale(dec!(0.5), 2);
        assert_eq!(tier.rate, dec!(0.0000000375));
        assert_eq!(tier.flat_fee, Some(dec!(5.35)));
        assert_eq!(tier.flat_cap, Some(dec!(5.03)));
    }

    #[test]
    fn a_scaled_price_is_in_the_currency_s_minor_units_unless_priced_finer() {
        assert_eq!(scaled_price(dec!(10.70), dec!(1.07), 2), dec!(11.45));
        assert_eq!(scaled_price(dec!(1000), dec!(1.07), 0), dec!(1070));
        assert_eq!(scaled_price(dec!(0.0004), dec!(1.05), 2), dec!(0.00042));
    }

    #[test]
    fn a_scaled_price_rounds_half_away_from_zero() {
        assert_eq!(scaled_price(dec!(10.50), dec!(1.05), 2), dec!(11.03));
        assert_eq!(scaled_price(dec!(10.10), dec!(1.05), 2), dec!(10.61));
        assert_eq!(scaled_price(dec!(10.00), dec!(1.0125), 2), dec!(10.13));
        assert_eq!(scaled_price(dec!(-10.50), dec!(1.05), 2), dec!(-11.03));
        assert_eq!(scaled_price(dec!(1010), dec!(1.05), 0), dec!(1061));
        assert_eq!(scaled_price(dec!(1.005), dec!(1.1), 3), dec!(1.106));
    }
}

/// A quote's contract term (ADR-0022 §2): written as its subscription's term on conversion, its
/// ends counted in months from the billing start.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QuoteTerm {
    pub term_months: u32,
    pub auto_renew: bool,
    pub renewal_months: u32,
    pub notice_days: u32,
    pub uplift_percent: Option<rust_decimal::Decimal>,
    // Skipped when anytime so a document recorded before keeps its hash.
    #[serde(default, skip_serializing_if = "Cancellation::is_anytime")]
    pub cancellation: Cancellation,
}

impl QuoteTerm {
    pub fn from_row(row: &diesel_models::trial_offers::QuoteTermRow) -> Self {
        let months = |m: i32| u32::try_from(m).unwrap_or_default();
        QuoteTerm {
            term_months: months(row.term_months),
            auto_renew: row.auto_renew,
            renewal_months: months(row.renewal_months),
            notice_days: months(row.notice_days),
            uplift_percent: row.uplift_percent,
            cancellation: Cancellation::from_columns(
                &row.cancellation,
                row.termination_fee_subunit,
                row.termination_fee_percent,
            ),
        }
    }

    pub fn from_plan_row(row: &diesel_models::trial_offers::PlanVersionTermRow) -> Self {
        let months = |m: i32| u32::try_from(m).unwrap_or_default();
        QuoteTerm {
            term_months: months(row.term_months),
            auto_renew: row.auto_renew,
            renewal_months: months(row.renewal_months),
            notice_days: months(row.notice_days),
            uplift_percent: row.uplift_percent,
            cancellation: Cancellation::from_columns(
                &row.cancellation,
                row.termination_fee_subunit,
                row.termination_fee_percent,
            ),
        }
    }

    /// What every term needs (ADR-0022 §2): a term and a renewal of 1 to 120 months, each a whole
    /// number of every recurring fee's periods (`fees`: a name and the months of its cadences),
    /// a notice shorter than the term, an uplift and a policy in range.
    pub fn check<'a>(
        &self,
        fees: impl IntoIterator<Item = (&'a str, &'a [u32])>,
    ) -> Result<(), String> {
        if !(1..=120).contains(&self.term_months) || !(1..=120).contains(&self.renewal_months) {
            return Err("a term and its renewal last 1 to 120 months".to_string());
        }
        for (name, cadences) in fees {
            for months in cadences {
                for (what, length) in [("term", self.term_months), ("renewal", self.renewal_months)]
                {
                    if !length.is_multiple_of(*months) {
                        return Err(format!(
                            "{name} is billed every {months} months: a {length}-month {what} does not end one of its periods"
                        ));
                    }
                }
            }
        }
        if u64::from(self.notice_days) >= u64::from(self.term_months) * 28 {
            return Err(format!(
                "the notice is shorter than the term: fewer than {} days for a {}-month term",
                u64::from(self.term_months) * 28,
                self.term_months
            ));
        }
        if let Some(percent) = self.uplift_percent
            && (percent.is_sign_negative() || percent > rust_decimal::Decimal::ONE_HUNDRED)
        {
            return Err("an uplift is 0 to 100 percent".to_string());
        }
        self.cancellation.validate()
    }
}

/// When a milestone of a payment schedule is billed (R-197).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MilestoneDue {
    /// With the subscription's first invoice: its billing start.
    Signature,
    Date {
        date: NaiveDate,
    },
    /// Pending until the operator dates it ("at go-live").
    Event,
}

pub const MILESTONE_SIGNATURE: &str = "SIGNATURE";
pub const MILESTONE_DATE: &str = "DATE";
pub const MILESTONE_EVENT: &str = "EVENT";

impl MilestoneDue {
    pub fn columns(&self) -> (String, Option<NaiveDate>) {
        match self {
            MilestoneDue::Signature => (MILESTONE_SIGNATURE.to_string(), None),
            MilestoneDue::Date { date } => (MILESTONE_DATE.to_string(), Some(*date)),
            MilestoneDue::Event => (MILESTONE_EVENT.to_string(), None),
        }
    }

    /// An event dated by the operator reads as a date.
    pub fn from_columns(kind: &str, date: Option<NaiveDate>) -> Self {
        match (kind, date) {
            (MILESTONE_SIGNATURE, _) => MilestoneDue::Signature,
            (_, Some(date)) => MilestoneDue::Date { date },
            _ => MilestoneDue::Event,
        }
    }
}

/// Whether `given` states the payment schedule `stored` holds, labels compared as stored.
pub fn same_milestones(given: &[QuoteMilestone], stored: &[QuoteMilestone]) -> bool {
    given.len() == stored.len()
        && given.iter().zip(stored).all(|(given, stored)| {
            given.label.trim() == stored.label.trim()
                && given.amount_subunit == stored.amount_subunit
                && given.due == stored.due
        })
}

/// A charge of the signed payment schedule, in the quote's currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteMilestone {
    pub label: String,
    pub amount_subunit: i64,
    pub due: MilestoneDue,
}

impl QuoteMilestone {
    pub fn validate(&self) -> Result<(), String> {
        let label = self.label.trim();
        if label.is_empty() || label.chars().count() > 200 {
            return Err("a milestone is named, in at most 200 characters".to_string());
        }
        if self.amount_subunit <= 0 {
            return Err(format!("the milestone {label} bills more than zero"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MilestoneState {
    /// Not billed yet: on its date, or once the operator dates its event.
    Pending,
    /// Its fee row written: billed on its day, or on the subscription's early ending.
    Billed {
        at: NaiveDateTime,
        on_ending: bool,
    },
    Waived {
        at: NaiveDateTime,
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub struct SubscriptionMilestone {
    pub id: uuid::Uuid,
    pub subscription_id: SubscriptionId,
    pub label: String,
    pub amount_subunit: i64,
    /// As signed: an event stays an event once dated.
    pub due_kind: String,
    pub due: MilestoneDue,
    pub state: MilestoneState,
}

fn invalid(message: impl Into<String>) -> error_stack::Report<StoreError> {
    error_stack::Report::new(StoreError::InvalidArgument(message.into()))
}

/// What the phase at offset 0 prices into the creation's own rows: a plan charge by one amount
/// or a share of its list price. Everything else it states is a phase from the billing start.
pub fn baked(component: &crate::subscription_phases::PhaseComponent) -> bool {
    component.plan_component.is_some()
        && component.product.is_none()
        && !component.removed
        && component.price_entry.is_none()
        && (component.price.is_some()
            || component.fee.is_some()
            || component.list_rate.is_some()
            || !component.cells.is_empty())
}

/// Each of `fees` (by plan component) as the phase at offset 0 of `phases` prices it into the
/// creation's rows ([`baked`]) and floors it: none for one it leaves as it is. Refused when that
/// phase names a plan component none of them has, or prices one by tiers or packages by one
/// amount (R-154, R-155).
pub fn priced_at_start(
    phases: &[PlanPhaseTemplate],
    fees: &[(Option<PriceComponentId>, &SubscriptionFee)],
    precision: u32,
) -> StoreResult<Vec<Option<SubscriptionFee>>> {
    let Some(first) = phases.iter().find(|phase| phase.offset_months == 0) else {
        return Ok(vec![None; fees.len()]);
    };
    let mut first = [first.clone()];
    price_list_rates(&mut first, fees, precision)?;
    let terms = &first[0].terms;
    if let Some(missing) = terms
        .components
        .iter()
        .filter_map(|c| c.plan_component)
        .find(|id| !fees.iter().any(|(component, _)| *component == Some(*id)))
    {
        return Err(invalid(format!(
            "the first phase prices plan component {missing}, which the subscription does not have"
        )));
    }
    fees.iter()
        .map(|(component, fee)| {
            let priced_by = terms
                .components
                .iter()
                .find(|c| baked(c) && c.plan_component == *component);
            let mut priced = match priced_by {
                Some(c) if c.fee.is_some() => c.fee.clone().unwrap_or_else(|| (*fee).clone()),
                Some(c) if c.list_rate.is_some() => {
                    fee.scaled(c.list_rate.unwrap_or(rust_decimal::Decimal::ONE), precision)
                }
                Some(c) => crate::subscription_phases::repriced(
                    fee,
                    c.price.unwrap_or_default(),
                )
                .ok_or_else(|| {
                    invalid(format!(
                        "plan component {} is priced by tiers or packages: give the phase a price of it",
                        component.map_or_else(String::new, |id| id.to_string())
                    ))
                })?,
                None => (*fee).clone(),
            };
            let floor = terms.min_seats.iter().find(|s| s.counts(&priced)).cloned();
            if let SubscriptionFee::Slot { min_slots, .. } = &mut priced
                && let Some(floor) = floor
            {
                *min_slots = Some(min_slots.map_or(floor.slots, |min| min.max(floor.slots)));
            }
            Ok((serde_json::to_value(&priced).ok() != serde_json::to_value(*fee).ok())
                .then_some(priced))
        })
        .collect()
}

/// Each fee a template prices by option and currency, priced by the subscription's or quote's
/// own: its option's (none for a plan of one) and currency's price, as its phase then bills
/// any price of its own (R-154, R-191).
pub fn price_cells(
    phases: &mut [PlanPhaseTemplate],
    option: Option<common_domain::ids::PlanOptionId>,
    currency: &str,
) -> StoreResult<()> {
    for component in phases
        .iter_mut()
        .flat_map(|phase| &mut phase.terms.components)
        .filter(|component| !component.cells.is_empty())
    {
        let cell = component
            .cells
            .iter()
            .find(|cell| {
                option.is_none_or(|option| cell.option == option)
                    && cell.currency.eq_ignore_ascii_case(currency)
            })
            .ok_or_else(|| {
                invalid(format!(
                    "{}: the plan's phase has no price in {currency} for this option",
                    component.label()
                ))
            })?;
        component.price_entry = Some(cell.price.clone());
        component.cells.clear();
    }
    Ok(())
}

/// Each share of a list price in `phases` resolved against the fee its plan component lists in
/// `fees`, in the subscription's or quote's currency (R-154): an amount for a fee priced by one,
/// else (a capacity too) the whole fee, every amount of it scaled (R-191).
pub fn price_list_rates(
    phases: &mut [PlanPhaseTemplate],
    fees: &[(Option<PriceComponentId>, &SubscriptionFee)],
    precision: u32,
) -> StoreResult<()> {
    for component in phases
        .iter_mut()
        .flat_map(|phase| &mut phase.terms.components)
    {
        let Some(rate) = component.list_rate else {
            continue;
        };
        let id = component.plan_component;
        let fee = fees
            .iter()
            .find(|(of, _)| of.is_some() && *of == id)
            .map(|(_, fee)| *fee)
            .ok_or_else(|| {
                invalid(format!(
                    "a phase prices plan component {} as a share of its list price, which the subscription does not have",
                    id.map_or_else(String::new, |id| id.to_string())
                ))
            })?;
        component.list_rate = None;
        match crate::subscription_phases::shared_price_of(fee) {
            Some(list) => {
                component.price = Some(crate::subscription_phases::scaled_price_of(
                    fee, list, rate, precision,
                ));
            }
            // The whole list price, whatever prices it: a charge a later phase leaves as sold.
            None if rate == rust_decimal::Decimal::ONE => {
                component.fee = Some((*fee).clone());
            }
            None => {
                component.fee = Some(fee.share_of(rate, precision).ok_or_else(|| {
                    invalid(format!(
                        "plan component {} is priced by its events: a phase prices it by an amount of its own, not a share",
                        id.map_or_else(String::new, |id| id.to_string())
                    ))
                })?);
            }
        }
    }
    Ok(())
}
