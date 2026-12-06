//! A rollout carries one change to the live subscriptions of a cohort (ADR-0026): a move to
//! another published version, or an indexation of the prices held. What it proposes for one
//! subscription, and the pure rules that decide it.
use chrono::NaiveDate;
use common_domain::ids::{PlanVersionId, PriceComponentId, SubscriptionPriceComponentId};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

use crate::subscription_components::SubscriptionFee;
use crate::subscription_phases::{PhaseTerms, scaled_price_of};

/// What moves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RolloutChange {
    /// To a published version, of the same plan or another (fees mapped by product).
    MoveTo { plan_version_id: PlanVersionId },
    /// Every fee priced by one amount × (1 + percent / 100), on the version held.
    Index { percent: Decimal },
}

/// How a negotiated price (a fee with no catalog price) moves to the target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NegotiatedPrices {
    /// The target's list price × the fee's price over its list price on the version held.
    #[default]
    KeepDiscount,
    /// The same amount.
    Keep,
    /// The target's list price.
    List,
}

/// The increase a contract takes at its renewal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContractCap {
    /// At most the term's own uplift; none without one.
    #[default]
    ContractUplift,
    /// The rollout's cap, when it sets one.
    RolloutCap,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SalesLedHandling {
    /// Each sales-led subscription waits for its owner's decision.
    #[default]
    OwnerReview,
    /// Written as the self-serve ones, on their renewal or term end.
    Automatic,
}

fn default_notice_days() -> u32 {
    30
}

fn default_shock() -> Option<u32> {
    None
}

fn default_delay() -> u32 {
    6
}

/// How a rollout moves each subscription: dates, prices and who decides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RolloutSettings {
    #[serde(default = "default_notice_days")]
    pub notice_days: u32,
    /// Nothing moves before it.
    #[serde(default)]
    pub start_after: Option<NaiveDate>,
    #[serde(default)]
    pub negotiated: NegotiatedPrices,
    /// No fee rises more than this percent.
    #[serde(default)]
    pub cap_percent: Option<Decimal>,
    #[serde(default)]
    pub contract_cap: ContractCap,
    /// Over it, a self-serve increase is delayed; none: never.
    #[serde(default = "default_shock")]
    pub shock_percent: Option<u32>,
    #[serde(default = "default_delay")]
    pub delay_months: u32,
    /// Between half the shock line and it, half of each price change first.
    #[serde(default)]
    pub ramp: bool,
    #[serde(default)]
    pub sales_led: SalesLedHandling,
    /// Days an owner has to decide once scheduled; past them, `review_default` decides.
    #[serde(default = "default_review_days")]
    pub review_days: u32,
    #[serde(default)]
    pub review_default: ReviewDefault,
    /// Whether its customers are told of their change; each row may still be set by hand.
    #[serde(default = "default_notify")]
    pub notify: bool,
}

fn default_notify() -> bool {
    true
}

/// What an owner's silence decides at the review deadline.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    strum::AsRefStr,
    strum::EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewDefault {
    #[default]
    Keep,
    Accept,
}

fn default_review_days() -> u32 {
    14
}

impl Default for RolloutSettings {
    fn default() -> Self {
        RolloutSettings {
            notice_days: default_notice_days(),
            start_after: None,
            negotiated: NegotiatedPrices::default(),
            cap_percent: None,
            contract_cap: ContractCap::default(),
            shock_percent: default_shock(),
            delay_months: default_delay(),
            ramp: false,
            sales_led: SalesLedHandling::default(),
            review_days: default_review_days(),
            review_default: ReviewDefault::default(),
            notify: default_notify(),
        }
    }
}

pub const MAX_NOTICE_DAYS: u32 = 365;
pub const MAX_DELAY_MONTHS: u32 = 36;
pub const MAX_REVIEW_DAYS: u32 = 90;
/// Prices a rollout writes are at most this, in major units.
pub const MAX_PRICE: i64 = 1_000_000_000;

impl RolloutSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.notice_days > MAX_NOTICE_DAYS {
            return Err(format!("the notice is at most {MAX_NOTICE_DAYS} days"));
        }
        if !(1..=MAX_DELAY_MONTHS).contains(&self.delay_months) {
            return Err(format!("a delay is 1 to {MAX_DELAY_MONTHS} months"));
        }
        if !(1..=MAX_REVIEW_DAYS).contains(&self.review_days) {
            return Err(format!("owners have 1 to {MAX_REVIEW_DAYS} days to decide"));
        }
        if self.shock_percent.is_some_and(|p| !(1..=1000).contains(&p)) {
            return Err("the shock line is 1 to 1000 percent".into());
        }
        if self
            .cap_percent
            .is_some_and(|p| p.is_sign_negative() || p > Decimal::ONE_HUNDRED)
        {
            return Err("a cap is 0 to 100 percent".into());
        }
        Ok(())
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::AsRefStr, strum::EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum Segment {
    SelfServe,
    SalesLed,
}

/// Why a subscription is sales-led (ADR-0026 §2).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::AsRefStr, strum::EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum SegmentReason {
    /// Sold on a quote.
    Quote,
    /// Created by an operator in the app: on rows prepared when that alone made a subscription
    /// sales-led. Who clicked create says nothing of how it was sold, so it is no longer given.
    Operator,
    /// Its plan is sold by contacting sales, or custom.
    SalesLedPlan,
    /// A term in force.
    Contract,
    /// A fee at its own price, or a minimum override.
    Negotiated,
    /// Its customer has an account owner.
    Owner,
}

/// What a subscription's own facts say of how it was sold.
#[derive(Debug, Clone, Copy, Default)]
pub struct SaleFacts {
    pub sold_on_quote: bool,
    pub sales_led_plan: bool,
    pub under_term: bool,
    pub negotiated: bool,
    pub has_owner: bool,
}

pub fn segment_of(facts: &SaleFacts) -> (Segment, Vec<SegmentReason>) {
    let reasons: Vec<SegmentReason> = [
        (facts.sold_on_quote, SegmentReason::Quote),
        (facts.sales_led_plan, SegmentReason::SalesLedPlan),
        (facts.under_term, SegmentReason::Contract),
        (facts.negotiated, SegmentReason::Negotiated),
        (facts.has_owner, SegmentReason::Owner),
    ]
    .into_iter()
    .filter_map(|(holds, reason)| holds.then_some(reason))
    .collect();
    let segment = if reasons.is_empty() {
        Segment::SelfServe
    } else {
        Segment::SalesLed
    };
    (segment, reasons)
}

/// When it moves.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::AsRefStr, strum::EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum Track {
    AtRenewal,
    /// On the contract's term end, by its renewal.
    TermEnd,
    /// Half of each price change on a renewal, all of it on the next.
    Ramp,
    /// Over the shock line: on a renewal `delay_months` later.
    Delayed,
    /// Its bill goes no higher: on its next renewal, no notice to wait for.
    PayLess,
}

/// Whether a line may bill more: a price up, a fee added, or a repriced structure (tiers) whose
/// amounts say nothing. A usage rate up bills more though the recurring amount does not show it.
pub fn any_rise(lines: &[PriceLine]) -> bool {
    lines.iter().any(|l| match (l.change, l.current, l.new) {
        (LineChange::Added, _, _) => true,
        (LineChange::Repriced, Some(current), Some(new)) => new > current,
        (LineChange::Repriced, _, _) => true,
        _ => false,
    })
}

/// A self-serve track from the recurring amount before and after, at renewal; `rises`: some
/// line may bill more, so a recurring amount no higher is no price cut.
pub fn self_serve_track(
    before: i64,
    after: i64,
    rises: bool,
    settings: &RolloutSettings,
    can_ramp: bool,
) -> Track {
    if after <= before && !rises {
        return Track::PayLess;
    }
    let Some(shock) = settings.shock_percent else {
        return Track::AtRenewal;
    };
    if before <= 0 {
        return if after > 0 {
            Track::Delayed
        } else {
            Track::AtRenewal
        };
    }
    let percent = Decimal::from(after - before) * Decimal::ONE_HUNDRED / Decimal::from(before);
    let shock = Decimal::from(shock);
    if percent > shock {
        Track::Delayed
    } else if settings.ramp && can_ramp && percent * Decimal::TWO > shock {
        Track::Ramp
    } else {
        Track::AtRenewal
    }
}

/// How a line's new price was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceBasis {
    /// The target's list price.
    List,
    /// The negotiated discount kept on the target's list price.
    DiscountKept,
    /// The negotiated amount kept.
    Kept,
    /// Held by the cap.
    Capped,
    /// Indexed.
    Indexed,
    /// Set by the owner.
    Adjusted,
    /// Priced by tiers or packages: the target's structure, not one amount.
    Tiered,
    /// Not changed.
    Unchanged,
    /// Raised by the contract's own uplift: a move never renews a contract for less than it signed.
    Uplifted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LineChange {
    Repriced,
    Kept,
    Added,
    Removed,
}

/// One fee as the change leaves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceLine {
    pub name: String,
    /// The target's charge, for a move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_component_id: Option<PriceComponentId>,
    /// The subscription's fee it continues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<SubscriptionPriceComponentId>,
    /// Billed by usage: its rate changes, the amounts do not show it.
    pub usage: bool,
    /// The one amount it is priced by; none for tiers or packages.
    pub current: Option<Decimal>,
    pub new: Option<Decimal>,
    pub basis: PriceBasis,
    pub change: LineChange,
}

/// A phase a rollout writes, as `SubscriptionPhaseInput`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedPhase {
    pub start_date: NaiveDate,
    pub label: String,
    pub terms: PhaseTerms,
}

/// What a rollout writes on one subscription, and what it bills after.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proposal {
    pub track: Track,
    pub effective: NaiveDate,
    /// A ramp's first step.
    pub ramp_from: Option<NaiveDate>,
    pub notice_on: NaiveDate,
    pub lines: Vec<PriceLine>,
    /// The add-ons the target does not offer: they end with the move.
    pub ended_add_ons: Vec<String>,
    /// Phases appended after those ahead, or a contract's renewal terms.
    pub phases: Vec<ProposedPhase>,
    pub renewal_terms: Option<PhaseTerms>,
    pub currency: String,
    pub period_months: u32,
    /// Set when the move bills on another period than `period_months`: that one, in months.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed_every_months: Option<u32>,
    /// The recurring amount of a period from the date, before and after, coupons taken off,
    /// usage aside; none when the date is past the projection.
    pub before: Option<i64>,
    pub after: Option<i64>,
    /// A ramp's first step, its period's amount.
    pub after_first_step: Option<i64>,
    pub notes: Vec<String>,
    /// The segment it was prepared in: an owner since assigned changes who decides.
    #[serde(default)]
    pub segment: Option<Segment>,
}

impl Proposal {
    /// Whether its notice would tell a price: a line or the recurring amount changes.
    pub fn changes_a_price(&self) -> bool {
        self.before != self.after || self.lines.iter().any(|l| l.change != LineChange::Kept)
    }

    /// The option the move switches to, by alias.
    fn moved_option(&self) -> Option<&str> {
        self.renewal_terms
            .iter()
            .filter_map(|terms| terms.plan.as_ref())
            .chain(
                self.phases
                    .iter()
                    .filter_map(|phase| phase.terms.plan.as_ref()),
            )
            .find_map(|plan| plan.option.as_deref())
    }

    /// Without the option its move names: a proposal planned before moves named theirs compares
    /// to a new one without it.
    fn without_moved_option(&self) -> Proposal {
        let mut proposal = self.clone();
        let plans = proposal
            .renewal_terms
            .iter_mut()
            .filter_map(|terms| terms.plan.as_mut())
            .chain(
                proposal
                    .phases
                    .iter_mut()
                    .filter_map(|phase| phase.terms.plan.as_mut()),
            );
        for plan in plans {
            plan.option = None;
        }
        proposal
    }

    /// `self` and `other` as they compare: without the moved option when either lacks it.
    fn comparable(&self, other: &Proposal) -> (Proposal, Proposal) {
        if self.moved_option().is_some() && other.moved_option().is_none() {
            (self.without_moved_option(), other.clone())
        } else if self.moved_option().is_none() && other.moved_option().is_some() {
            (self.clone(), other.without_moved_option())
        } else {
            (self.clone(), other.clone())
        }
    }

    /// What decides the write: dates and prices, never the amounts read from them.
    pub fn same_change(&self, other: &Proposal) -> bool {
        let (this, other) = self.comparable(other);
        let (this, other) = (&this, &other);
        let written = |p: &Proposal| {
            let prices: Vec<_> = p
                .lines
                .iter()
                .map(|l| (&l.name, l.current, l.new, l.change))
                .collect();
            serde_json::to_value((
                &p.phases,
                &p.renewal_terms,
                prices,
                &p.ended_add_ons,
                p.segment,
            ))
            .unwrap_or_default()
        };
        this.effective == other.effective
            && this.ramp_from == other.ramp_from
            && written(this) == written(other)
    }

    /// The `planned` change on its dates or later ones: the same prices, phases and track, the
    /// renewal a later write still gives its notice. A planned date only ever comes later.
    pub fn holds_planned(&self, planned: &Proposal) -> bool {
        let (this, planned) = self.comparable(planned);
        let (this, planned) = (&this, &planned);
        let undated = |p: &Proposal| {
            let phases: Vec<_> = p.phases.iter().map(|ph| (&ph.label, &ph.terms)).collect();
            let prices: Vec<_> = p
                .lines
                .iter()
                .map(|l| (&l.name, l.current, l.new, l.change))
                .collect();
            serde_json::to_value((
                phases,
                &p.renewal_terms,
                prices,
                &p.ended_add_ons,
                p.segment,
            ))
            .unwrap_or_default()
        };
        let not_earlier = |now: Option<NaiveDate>, then: Option<NaiveDate>| match (now, then) {
            (Some(now), Some(then)) => now >= then,
            (None, None) => true,
            _ => false,
        };
        this.track == planned.track
            && this.effective >= planned.effective
            && not_earlier(this.ramp_from, planned.ramp_from)
            && undated(this) == undated(planned)
    }

    /// What differs from `other`, for the operator.
    pub fn difference(&self, planned: &Proposal) -> String {
        if self.segment != planned.segment {
            return "it is now sales-led: its owner decides".into();
        }
        if self.ended_add_ons != planned.ended_add_ons {
            return format!(
                "it would now end add-ons: {}",
                self.ended_add_ons.join(", ")
            );
        }
        if let (Some(was), now) = (planned.moved_option(), self.moved_option())
            && Some(was) != now
        {
            return format!("its option changed from {was} to {}", now.unwrap_or("none"));
        }
        if self.effective != planned.effective || self.ramp_from != planned.ramp_from {
            return format!(
                "its date moved from {} to {}",
                planned.ramp_from.unwrap_or(planned.effective),
                self.ramp_from.unwrap_or(self.effective)
            );
        }
        let changed: Vec<&str> =
            self.lines
                .iter()
                .filter(|line| {
                    !planned.lines.iter().any(|a| {
                        a.name == line.name && a.new == line.new && a.current == line.current
                    })
                })
                .map(|line| line.name.as_str())
                .collect();
        if changed.is_empty() {
            "the subscription's timeline changed".into()
        } else {
            format!("its prices changed: {}", changed.join(", "))
        }
    }
}

/// An owner's decision on a sales-led subscription: prices by line and another date.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Adjustment {
    #[serde(default)]
    pub prices: Vec<AdjustedPrice>,
    #[serde(default)]
    pub effective: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdjustedPrice {
    /// The target's charge for a move, else the fee's lineage.
    #[serde(default)]
    pub plan_component_id: Option<PriceComponentId>,
    #[serde(default)]
    pub lineage: Option<SubscriptionPriceComponentId>,
    pub price: Decimal,
}

impl AdjustedPrice {
    pub fn names(&self, line: &PriceLine) -> bool {
        (self.plan_component_id.is_some() && self.plan_component_id == line.plan_component_id)
            || (self.plan_component_id.is_none()
                && self.lineage.is_some()
                && self.lineage == line.lineage)
    }
}

/// What preparing a subscription found.
#[derive(Debug, Clone)]
pub enum Outcome {
    Ready(Box<Proposal>),
    /// Not moved, by the rules, with why.
    LeftOut(String),
    /// Refused by the engine, with its refusal.
    Blocked(String),
}

#[derive(Debug, Clone)]
pub struct Prepared {
    pub segment: Segment,
    pub reasons: Vec<SegmentReason>,
    pub owner: Option<common_domain::ids::UserId>,
    pub currency: String,
    pub outcome: Outcome,
}

/// Where a written change stands on its subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeState {
    /// Still to apply.
    Pending,
    /// Its date passed with it in force.
    Applied,
    /// Withdrawn by something else (a plan change, an edit, an ending).
    Gone,
}

/// `price` rounded toward zero to the currency's `precision`, or to 8 decimals when one of the
/// prices it is computed from is listed finer: a cap never lets a rounding raise a price past it
/// (ADR-0022 §5).
pub fn round_price(price: Decimal, precision: u32, from: &[Decimal]) -> Decimal {
    let decimals = if from.iter().any(|p| p.normalize().scale() > precision) {
        8
    } else {
        precision
    };
    price.round_dp_with_strategy(decimals, RoundingStrategy::ToZero)
}

/// The price a negotiated fee moves to.
pub fn negotiated_price(
    policy: NegotiatedPrices,
    current: Decimal,
    current_list: Option<Decimal>,
    target_list: Decimal,
    precision: u32,
) -> (Decimal, PriceBasis) {
    match policy {
        NegotiatedPrices::Keep => (current, PriceBasis::Kept),
        NegotiatedPrices::List => (target_list, PriceBasis::List),
        NegotiatedPrices::KeepDiscount => match current_list.filter(|list| !list.is_zero()) {
            Some(list) => (
                round_price(
                    target_list * current / list,
                    precision,
                    &[target_list, current, list],
                ),
                PriceBasis::DiscountKept,
            ),
            None => (current, PriceBasis::Kept),
        },
    }
}

/// `new` held to at most `cap` percent over `current`, `fee`'s price; `as_renewal`: the cap is a
/// contract's own uplift, so its ceiling is the price its renewal bills, rounded as the renewal
/// rounds it.
pub fn capped(
    fee: &SubscriptionFee,
    current: Decimal,
    new: Decimal,
    cap: Option<Decimal>,
    precision: u32,
    as_renewal: bool,
) -> Option<Decimal> {
    let cap = cap?;
    if current <= Decimal::ZERO || new <= current {
        return None;
    }
    let factor = (Decimal::ONE_HUNDRED + cap) / Decimal::ONE_HUNDRED;
    let ceiling = if as_renewal {
        scaled_price_of(fee, current, factor, precision)
    } else {
        round_price(current * factor, precision, &[current])
    }
    .max(current);
    (new > ceiling).then_some(ceiling)
}

/// `current`, `fee`'s price, indexed by `percent` as a renewal scales it, then held to `cap`.
pub fn indexed(
    fee: &SubscriptionFee,
    current: Decimal,
    percent: Decimal,
    (cap, as_renewal): (Option<Decimal>, bool),
    precision: u32,
) -> (Decimal, PriceBasis) {
    let factor = (Decimal::ONE_HUNDRED + percent) / Decimal::ONE_HUNDRED;
    let indexed = scaled_price_of(fee, current, factor, precision);
    match capped(fee, current, indexed, cap, precision, as_renewal) {
        Some(ceiling) => (ceiling, PriceBasis::Capped),
        None => (indexed, PriceBasis::Indexed),
    }
}

/// What `held`, `fee`'s price, renews at under a contract's `uplift` percent.
pub fn uplifted(fee: &SubscriptionFee, held: Decimal, uplift: Decimal, precision: u32) -> Decimal {
    scaled_price_of(
        fee,
        held,
        (Decimal::ONE_HUNDRED + uplift) / Decimal::ONE_HUNDRED,
        precision,
    )
}

/// The price of a ramp's first step: half way, in the currency's precision.
pub fn midpoint(current: Decimal, new: Decimal, precision: u32) -> Decimal {
    round_price((current + new) / Decimal::TWO, precision, &[current, new])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn move_in(option: Option<&str>) -> Proposal {
        let day = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        Proposal {
            track: Track::AtRenewal,
            effective: day,
            ramp_from: None,
            notice_on: day,
            lines: vec![],
            ended_add_ons: vec![],
            phases: vec![ProposedPhase {
                start_date: day,
                label: "Move to Pro".into(),
                terms: PhaseTerms {
                    plan: Some(crate::subscription_phases::PhasePlan {
                        plan_version_id: common_domain::ids::PlanVersionId::from(uuid::Uuid::nil()),
                        option: option.map(str::to_string),
                        component_params: vec![],
                        name: None,
                    }),
                    ..PhaseTerms::default()
                },
            }],
            renewal_terms: None,
            currency: "EUR".into(),
            period_months: 1,
            billed_every_months: None,
            before: None,
            after: None,
            after_first_step: None,
            notes: vec![],
            segment: None,
        }
    }

    #[test]
    fn a_plan_holds_the_option_moved_to() {
        let annual = move_in(Some("annual"));
        assert!(annual.holds_planned(&move_in(Some("annual"))));
        assert!(
            annual.holds_planned(&move_in(None)),
            "planned before moves named their option"
        );
        let monthly = move_in(Some("monthly"));
        assert!(!monthly.holds_planned(&annual));
        assert!(!monthly.same_change(&annual));
        assert_eq!(
            monthly.difference(&annual),
            "its option changed from annual to monthly"
        );
    }

    #[test]
    fn a_subscription_is_sales_led_with_its_reasons() {
        assert_eq!(
            segment_of(&SaleFacts::default()),
            (Segment::SelfServe, vec![])
        );
        let (segment, reasons) = segment_of(&SaleFacts {
            sold_on_quote: true,
            negotiated: true,
            ..SaleFacts::default()
        });
        assert_eq!(segment, Segment::SalesLed);
        assert_eq!(
            reasons,
            vec![SegmentReason::Quote, SegmentReason::Negotiated]
        );
    }

    #[test]
    fn self_serve_tracks_follow_the_change() {
        let s = RolloutSettings {
            shock_percent: Some(20),
            ramp: true,
            ..RolloutSettings::default()
        };
        assert_eq!(
            self_serve_track(10_000, 9_000, false, &s, true),
            Track::PayLess
        );
        assert_eq!(
            self_serve_track(10_000, 9_000, true, &s, true),
            Track::AtRenewal,
            "a lower fee with a usage rate up is no price cut"
        );
        assert_eq!(
            self_serve_track(10_000, 10_000, false, &s, true),
            Track::PayLess,
            "a move changing no price, features only, waits for nothing"
        );
        assert_eq!(
            self_serve_track(10_000, 10_500, false, &s, true),
            Track::AtRenewal
        );
        assert_eq!(
            self_serve_track(10_000, 11_500, false, &s, true),
            Track::Ramp
        );
        assert_eq!(
            self_serve_track(10_000, 11_500, false, &s, false),
            Track::AtRenewal,
            "no ramp when a changed price has no one amount"
        );
        assert_eq!(
            self_serve_track(10_000, 12_001, false, &s, true),
            Track::Delayed
        );
        assert_eq!(
            self_serve_track(10_000, 12_000, false, &s, true),
            Track::Ramp
        );
        let no_shock = RolloutSettings::default();
        assert_eq!(
            self_serve_track(10_000, 30_000, false, &no_shock, true),
            Track::AtRenewal
        );
        assert_eq!(self_serve_track(0, 1_000, false, &s, true), Track::Delayed);
    }

    #[test]
    fn negotiated_prices_keep_their_discount_rounded_toward_zero() {
        assert_eq!(
            negotiated_price(
                NegotiatedPrices::KeepDiscount,
                dec!(80),
                Some(dec!(100)),
                dec!(120),
                2
            ),
            (dec!(96), PriceBasis::DiscountKept)
        );
        assert_eq!(
            negotiated_price(
                NegotiatedPrices::KeepDiscount,
                dec!(33.33),
                Some(dec!(99.99)),
                dec!(119.99),
                2
            )
            .0,
            dec!(39.99)
        );
        assert_eq!(
            negotiated_price(NegotiatedPrices::KeepDiscount, dec!(80), None, dec!(120), 2),
            (dec!(80), PriceBasis::Kept),
            "with no list price to read a discount from, the amount is kept"
        );
        assert_eq!(
            negotiated_price(
                NegotiatedPrices::Keep,
                dec!(80),
                Some(dec!(100)),
                dec!(120),
                2
            ),
            (dec!(80), PriceBasis::Kept)
        );
        assert_eq!(
            negotiated_price(
                NegotiatedPrices::List,
                dec!(80),
                Some(dec!(100)),
                dec!(120),
                2
            ),
            (dec!(120), PriceBasis::List)
        );
    }

    #[test]
    fn a_cap_holds_an_increase_and_never_a_decrease() {
        let flat = SubscriptionFee::Rate { rate: dec!(10.70) };
        assert_eq!(
            capped(&flat, dec!(10.70), dec!(12), Some(dec!(7)), 2, false),
            Some(dec!(11.44))
        );
        assert_eq!(
            capped(&flat, dec!(10.70), dec!(11), Some(dec!(7)), 2, false),
            None
        );
        assert_eq!(
            capped(&flat, dec!(10.70), dec!(12), Some(dec!(7)), 2, true),
            Some(dec!(11.45)),
            "a contract's uplift caps at what its own renewal bills"
        );
        assert_eq!(
            capped(&flat, dec!(10.70), dec!(9), Some(dec!(7)), 2, false),
            None
        );
        assert_eq!(
            capped(&flat, dec!(60), dec!(70), Some(dec!(0)), 2, false),
            Some(dec!(60))
        );
        assert_eq!(capped(&flat, dec!(60), dec!(70), None, 2, false), None);
        assert_eq!(
            capped(&flat, dec!(0.0004), dec!(0.001), Some(dec!(5)), 2, false),
            Some(dec!(0.00042))
        );
    }

    /// A 2.50 seat +5% is 2.625 through the cap, the index and the uplift, as its renewal bills
    /// it; a flat 2.50 fee is 2.63.
    #[test]
    fn a_rollout_scales_a_unit_rate_as_its_renewal_does() {
        use crate::price_components::RatingModel;
        let seat = SubscriptionFee::Slot {
            unit: "seat".into(),
            quantity_id: None,
            model: RatingModel::PerUnit { rate: dec!(2.50) },
            min_slots: None,
            max_slots: None,
            initial_slots: 1,
        };
        let flat = SubscriptionFee::Rate { rate: dec!(2.50) };
        let renewal = |fee| scaled_price_of(fee, dec!(2.50), dec!(1.05), 2);
        assert_eq!(renewal(&seat), dec!(2.625));
        assert_eq!(renewal(&flat), dec!(2.63));
        for (fee, expected) in [(&seat, dec!(2.625)), (&flat, dec!(2.63))] {
            assert_eq!(
                capped(fee, dec!(2.50), dec!(3), Some(dec!(5)), 2, true),
                Some(expected)
            );
            assert_eq!(
                indexed(fee, dec!(2.50), dec!(5), (None, false), 2),
                (expected, PriceBasis::Indexed)
            );
            assert_eq!(
                indexed(fee, dec!(2.50), dec!(10), (Some(dec!(5)), true), 2),
                (expected, PriceBasis::Capped)
            );
            assert_eq!(uplifted(fee, dec!(2.50), dec!(5), 2), renewal(fee));
        }
    }

    #[test]
    fn a_price_is_in_the_currency_s_minor_units_unless_listed_finer() {
        assert_eq!(
            round_price(dec!(19.99) * dec!(1.032), 2, &[dec!(19.99)]),
            dec!(20.62)
        );
        assert_eq!(
            round_price(dec!(0.0004) * dec!(1.05), 2, &[dec!(0.0004)]),
            dec!(0.00042)
        );
        assert_eq!(
            round_price(dec!(1000) * dec!(1.07), 0, &[dec!(1000)]),
            dec!(1070)
        );
    }

    #[test]
    fn a_ramp_starts_half_way() {
        assert_eq!(midpoint(dec!(14), dec!(17), 2), dec!(15.5));
        assert_eq!(midpoint(dec!(10.01), dec!(10.04), 2), dec!(10.02));
        assert_eq!(midpoint(dec!(1000), dec!(1001), 0), dec!(1000));
    }
}
