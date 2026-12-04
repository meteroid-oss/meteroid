//! Trials (ADR 0015 §3, R-153, R-159): one definition, the trial offer. A plan's trial is the
//! offer it names; a subscription's trial is its fact, fixed at its start.
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{OfferId, PlanId, PlanVersionId};
use diesel_models::trial_offers::TrialOfferRow;
use error_stack::Report;

use crate::errors::{StoreError, StoreErrorReport};

/// The longest trial, in days, from its billing start.
pub const MAX_TRIAL_DAYS: u32 = 3650;

/// The days of notice a trial's end is given (`subscription.trial_ending_soon`, the
/// `TrialEnding` email): at its start when it is shorter (R-158).
pub const TRIAL_NOTICE_DAYS: i32 = 7;

/// A trial is free (R-153): a discounted start is a coupon or an introductory phase.
pub const TRIAL_IS_FREE: &str =
    "a trial is free: a discounted start is a coupon or an introductory phase";

/// A trial stated with its freeness, as a quote or a checkout session states it: never billed.
pub fn refuse_billed(free: Option<bool>) -> Result<(), StoreErrorReport> {
    match free {
        Some(false) => Err(crate::errors::TrialRefusal::Billed.report(TRIAL_IS_FREE)),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialEndAction {
    /// The subscription goes on, billed from the trial's end (`TrialWithoutCard` without a card).
    Convert,
    /// It ends with the trial.
    Cancel,
    /// It switches to another plan at the trial's end, in `option` (an alias) when named, else as
    /// a plan change naming none picks it.
    Fallback {
        plan_version_id: PlanVersionId,
        option: Option<String>,
    },
    /// Nothing is billed at the trial's end: the trial's access holds until an operator converts,
    /// extends or cancels it.
    Manual,
}

impl TrialEndAction {
    pub fn kind(&self) -> TrialEnd {
        match self {
            TrialEndAction::Convert => TrialEnd::Convert,
            TrialEndAction::Cancel => TrialEnd::Cancel,
            TrialEndAction::Fallback { .. } => TrialEnd::Fallback,
            TrialEndAction::Manual => TrialEnd::Manual,
        }
    }

    pub fn as_str(&self) -> &'static str {
        self.kind().as_str()
    }

    pub fn fallback_version(&self) -> Option<PlanVersionId> {
        match self {
            TrialEndAction::Fallback {
                plan_version_id, ..
            } => Some(*plan_version_id),
            _ => None,
        }
    }

    pub fn option(&self) -> Option<&str> {
        match self {
            TrialEndAction::Fallback { option, .. } => option.as_deref(),
            _ => None,
        }
    }
}

/// A recorded trial's end action: a switch as written on its end `until` (the plan, and the
/// option when the change records it), else as `offered` says, its offer's.
pub fn recorded_end_action(
    end: TrialEnd,
    until: NaiveDate,
    pending: &[crate::subscriptions::PendingScheduledEvent],
    offered: Option<&TrialEndAction>,
) -> TrialEndAction {
    match end {
        TrialEnd::Convert => TrialEndAction::Convert,
        TrialEnd::Manual => TrialEndAction::Manual,
        TrialEnd::Cancel => TrialEndAction::Cancel,
        TrialEnd::Fallback => {
            let scheduled = pending
                .iter()
                .filter(|event| event.scheduled_date == until)
                .find_map(|event| {
                    event
                        .new_plan_version_id
                        .map(|version| (version, event.new_plan_option.clone()))
                });
            let offered =
                offered.and_then(|action| action.fallback_version().map(|v| (v, action.option())));
            match (scheduled, offered) {
                (Some((plan_version_id, Some(option))), _) => TrialEndAction::Fallback {
                    plan_version_id,
                    option: Some(option),
                },
                // A switch written before changes recorded their option: the offer's, when it
                // switches to the offer's version.
                (Some((plan_version_id, None)), offered) => TrialEndAction::Fallback {
                    plan_version_id,
                    option: offered
                        .filter(|(version, _)| *version == plan_version_id)
                        .and_then(|(_, option)| option.map(str::to_owned)),
                },
                (None, Some((plan_version_id, option))) => TrialEndAction::Fallback {
                    plan_version_id,
                    option: option.map(str::to_owned),
                },
                (None, None) => TrialEndAction::Convert,
            }
        }
    }
}

/// What a running trial's end does, as its fact records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialEnd {
    Convert,
    /// Its end is the subscription's end date (a COMPLETE ending), no term.
    Cancel,
    /// A phase switching plan starts on its end.
    Fallback,
    /// Its end waits for an operator's decision, billing nothing meanwhile.
    Manual,
}

impl TrialEnd {
    pub fn as_str(&self) -> &'static str {
        match self {
            TrialEnd::Convert => "CONVERT",
            TrialEnd::Cancel => "CANCEL",
            TrialEnd::Fallback => "FALLBACK",
            TrialEnd::Manual => "MANUAL",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "CANCEL" => TrialEnd::Cancel,
            "FALLBACK" => TrialEnd::Fallback,
            "MANUAL" => TrialEnd::Manual,
            _ => TrialEnd::Convert,
        }
    }
}

/// What a converting trial's end does when the subscription, charged automatically, resolves no
/// payment method then (R-179).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TrialWithoutCard {
    /// TrialExpired, its opening invoice issued: Active once paid.
    #[default]
    AwaitPayment,
    /// It ends on the trial's end, nothing billed.
    Cancel,
    /// It switches to this plan version on the trial's end, in `option` (an alias) when named.
    Switch {
        plan_version_id: PlanVersionId,
        option: Option<String>,
    },
    /// A trial running at the upgrade (B1): it converts as on v2.3.3, Active with its opening
    /// invoice unpaid. Never written on an offer nor asked.
    Convert,
}

impl TrialWithoutCard {
    pub fn as_str(&self) -> &'static str {
        match self {
            TrialWithoutCard::AwaitPayment => "AWAIT_PAYMENT",
            TrialWithoutCard::Cancel => "CANCEL",
            TrialWithoutCard::Switch { .. } => "SWITCH",
            TrialWithoutCard::Convert => "CONVERT",
        }
    }

    pub fn plan_version_id(&self) -> Option<PlanVersionId> {
        match self {
            TrialWithoutCard::Switch {
                plan_version_id, ..
            } => Some(*plan_version_id),
            _ => None,
        }
    }

    pub fn option(&self) -> Option<&str> {
        match self {
            TrialWithoutCard::Switch { option, .. } => option.as_deref(),
            _ => None,
        }
    }

    pub fn parse(
        value: &str,
        plan_version_id: Option<PlanVersionId>,
        option: Option<String>,
    ) -> Option<Self> {
        Some(match (value, plan_version_id) {
            ("AWAIT_PAYMENT", _) => TrialWithoutCard::AwaitPayment,
            ("CANCEL", _) => TrialWithoutCard::Cancel,
            ("SWITCH", Some(plan_version_id)) => TrialWithoutCard::Switch {
                plan_version_id,
                option,
            },
            ("CONVERT", _) => TrialWithoutCard::Convert,
            _ => return None,
        })
    }
}

/// How a trial ended, recorded by the billing controller at its end, by an end now, or when an
/// awaiting outcome resolves (R-167).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrialOutcome {
    Converted,
    Cancelled,
    Switched,
    /// No payment method at its end: TrialExpired until its opening invoice is paid.
    AwaitingPayment,
    /// A manual end: the trial's access holds until an operator decides.
    AwaitingDecision,
}

/// What ending a running trial today does (R-153), as the end itself decides it: its outcome
/// and, switching plan, the version it switches to and the option it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialEndPreview {
    pub effective_date: NaiveDate,
    pub outcome: TrialOutcome,
    pub switch_to: Option<PlanVersionId>,
    pub switch_option: Option<String>,
}

impl TrialEndPreview {
    /// The plan change its switch makes, previewed as the switch writes it.
    pub fn switch_target(&self) -> Option<crate::subscription_changes::PlanTarget> {
        self.switch_to
            .map(|version| crate::subscription_changes::PlanTarget {
                version,
                option: self
                    .switch_option
                    .clone()
                    .map(crate::plan_options::PlanOptionRef::Alias),
                prices: Vec::new(),
            })
    }
}

impl TrialOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            TrialOutcome::Converted => "CONVERTED",
            TrialOutcome::Cancelled => "CANCELLED",
            TrialOutcome::Switched => "SWITCHED",
            TrialOutcome::AwaitingPayment => "AWAITING_PAYMENT",
            TrialOutcome::AwaitingDecision => "AWAITING_DECISION",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "CONVERTED" => TrialOutcome::Converted,
            "CANCELLED" => TrialOutcome::Cancelled,
            "SWITCHED" => TrialOutcome::Switched,
            "AWAITING_PAYMENT" => TrialOutcome::AwaitingPayment,
            "AWAITING_DECISION" => TrialOutcome::AwaitingDecision,
            _ => return None,
        })
    }

    /// Still to resolve: a payment or an operator's decision.
    pub fn is_awaiting(&self) -> bool {
        matches!(
            self,
            TrialOutcome::AwaitingPayment | TrialOutcome::AwaitingDecision
        )
    }
}

/// What a subscription bills from its trial's end: the recurring fees of its opening invoice
/// from then, one amount per cadence, before coupons and tax, usage and one-time fees aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfterTrial {
    pub currency: String,
    pub starts_on: NaiveDate,
    /// The subscription's own cadence first, then the others shortest first.
    pub recurring: Vec<RecurringAmount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecurringAmount {
    pub amount: i64,
    pub period: crate::enums::BillingPeriodEnum,
}

/// A subscription's trial as its customer reads it, while it runs or awaits a payment or a
/// decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerTrial {
    /// Its end, exclusive.
    pub ends_on: NaiveDate,
    pub status: TrialStatus,
    /// What follows a running converting trial.
    pub after_trial: Option<AfterTrial>,
    pub has_payment_method: bool,
    /// The customer's payment method it charges ("Visa •••• 4242").
    pub payment_method: Option<String>,
    /// When it ended, awaiting a payment or a decision.
    pub ended_on: Option<NaiveDate>,
    /// Awaiting payment: the opening invoice that converts it once paid.
    pub invoice_to_pay: Option<TrialInvoiceToPay>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialInvoiceToPay {
    pub invoice_id: common_domain::ids::InvoiceId,
    pub invoice_number: String,
    pub amount_due: i64,
    pub currency: String,
    pub due_at: Option<NaiveDateTime>,
}

/// The trials a subscription list narrows to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialListFilter {
    /// Running and ending within this many days from today.
    EndingWithinDays(u32),
    AwaitingDecision,
    AwaitingPayment,
}

impl TrialListFilter {
    pub fn row_filter(
        self,
        today: NaiveDate,
    ) -> diesel_models::query::subscriptions::TrialListFilter {
        use diesel_models::query::subscriptions::TrialListFilter as Row;
        match self {
            TrialListFilter::EndingWithinDays(days) => Row::EndingBetween {
                after: today,
                until: today
                    .checked_add_days(chrono::Days::new(u64::from(days)))
                    .unwrap_or(NaiveDate::MAX),
            },
            TrialListFilter::AwaitingDecision => {
                Row::Outcome(TrialOutcome::AwaitingDecision.as_str())
            }
            TrialListFilter::AwaitingPayment => {
                Row::Outcome(TrialOutcome::AwaitingPayment.as_str())
            }
        }
    }
}

/// A listed subscription's trial: when it ends, its status, and while it runs or awaits a
/// payment whether the subscription resolves a payment method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialSummary {
    pub ends_on: NaiveDate,
    pub status: TrialStatus,
    pub has_payment_method: Option<bool>,
    /// The customer's payment method it charges ("Visa •••• 4242"), when it has one.
    pub payment_method: Option<String>,
}

/// A subscription trial's status, read from its outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialStatus {
    Active,
    Converted,
    Cancelled,
    Switched,
    AwaitingPayment,
    AwaitingDecision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialEligibility {
    Offer,
    Plan,
    ProductFamily,
    /// Given without limit.
    None,
}

impl TrialEligibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            TrialEligibility::Offer => "OFFER",
            TrialEligibility::Plan => "PLAN",
            TrialEligibility::ProductFamily => "PRODUCT_FAMILY",
            TrialEligibility::None => "NONE",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "OFFER" => TrialEligibility::Offer,
            "PLAN" => TrialEligibility::Plan,
            "PRODUCT_FAMILY" => TrialEligibility::ProductFamily,
            "NONE" => TrialEligibility::None,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialOffer {
    pub id: OfferId,
    pub code: String,
    pub name: String,
    pub duration_days: u32,
    pub free: bool,
    /// The plan whose features the trial gives over the subscription's own (a reverse trial).
    pub trial_plan_id: Option<PlanId>,
    /// A default only, for checkout, sign-up and the pricing page: the subscription's activation
    /// condition decides.
    pub card_required: bool,
    pub end_action: TrialEndAction,
    pub without_card: TrialWithoutCard,
    pub eligibility: TrialEligibility,
    pub archived_at: Option<NaiveDateTime>,
}

impl TryFrom<TrialOfferRow> for TrialOffer {
    type Error = StoreErrorReport;

    fn try_from(row: TrialOfferRow) -> Result<Self, Self::Error> {
        let bad = |what: &str| {
            Report::new(StoreError::InvalidArgument(format!(
                "trial offer {}: {what}",
                row.id
            )))
        };
        let end_action = end_action_of(
            &row.end_action,
            row.fallback_plan_version_id,
            row.fallback_option.clone(),
        )
        .ok_or_else(|| bad("unknown end action"))?;
        let eligibility = TrialEligibility::parse(&row.eligibility_scope)
            .ok_or_else(|| bad("unknown eligibility"))?;
        let without_card = TrialWithoutCard::parse(
            &row.without_card,
            row.without_card_plan_version_id,
            row.without_card_option.clone(),
        )
        .ok_or_else(|| bad("unknown end without a card"))?;
        Ok(TrialOffer {
            id: row.id,
            code: row.code,
            name: row.name,
            // 0: the offer gives no trial (any more): resolution never gives it (`offers`).
            duration_days: row
                .duration_days
                .map_or(0, |days| u32::try_from(days).unwrap_or(1)),
            free: row.free,
            trial_plan_id: row.trial_plan_id,
            card_required: row.card_required,
            end_action,
            without_card,
            eligibility,
            archived_at: row.archived_at,
        })
    }
}

pub fn end_action_of(
    value: &str,
    fallback: Option<PlanVersionId>,
    option: Option<String>,
) -> Option<TrialEndAction> {
    Some(match (value, fallback) {
        ("CONVERT", _) => TrialEndAction::Convert,
        ("CANCEL", _) => TrialEndAction::Cancel,
        ("FALLBACK", Some(plan_version_id)) => TrialEndAction::Fallback {
            plan_version_id,
            option,
        },
        ("MANUAL", _) => TrialEndAction::Manual,
        _ => return None,
    })
}

impl TrialOffer {
    pub fn terms(&self) -> TrialTerms {
        TrialTerms {
            duration_days: self.duration_days,
            free: self.free,
            trial_plan_id: self.trial_plan_id,
            card_required: Some(self.card_required),
            end_action: Some(self.end_action.clone()),
            without_card: Some(self.without_card.clone()),
        }
    }
}

/// What a plan's trial gives, as the plan editor writes it; the rest of its offer is kept, and so
/// is each of the last three left `None` (else card required, convert, await payment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialTerms {
    pub duration_days: u32,
    /// Always true: a billed trial is refused (`TRIAL_IS_FREE`).
    pub free: bool,
    pub trial_plan_id: Option<PlanId>,
    pub card_required: Option<bool>,
    pub end_action: Option<TrialEndAction>,
    pub without_card: Option<TrialWithoutCard>,
}

impl TrialTerms {
    /// Free terms of `duration_days`, the rest kept.
    pub fn days(duration_days: u32, trial_plan_id: Option<PlanId>) -> Self {
        TrialTerms {
            duration_days,
            free: true,
            trial_plan_id,
            card_required: None,
            end_action: None,
            without_card: None,
        }
    }

    /// Every term set: those left `None` taken from `current`, else the defaults.
    pub fn over(self, current: Option<&TrialTerms>) -> TrialTerms {
        TrialTerms {
            card_required: self
                .card_required
                .or(current.and_then(|c| c.card_required))
                .or(Some(true)),
            end_action: self
                .end_action
                .clone()
                .or_else(|| current.and_then(|c| c.end_action.clone()))
                .or(Some(TrialEndAction::Convert)),
            without_card: self
                .without_card
                .clone()
                .or_else(|| current.and_then(|c| c.without_card.clone()))
                .or(Some(TrialWithoutCard::AwaitPayment)),
            ..self
        }
    }
}

/// A plan's trial written: its terms (`None` removes it), or its whole start offer, a catalog
/// offer named through it (API v2 `offer`, R-188).
#[derive(Debug, Clone)]
pub enum PlanTrialChange {
    Terms(Option<TrialTerms>),
    StartOffer(crate::offers::StartOfferChange),
}

/// A plan's trial: the offer it names, and every plan naming it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTrial {
    pub offer: TrialOffer,
    pub plans: Vec<PlanId>,
}

/// How long a trial asked at a creation lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialLength {
    Days(u32),
    /// Up to this day, exclusive.
    Until(NaiveDate),
}

/// The trial a creation asks for (R-153): the chosen offer's (`offers::resolve_tx`), none, or its
/// own terms. The chosen offer's trial asked by default gives none to a customer who already had
/// it; asked explicitly (`Plan`), it is refused (R-159).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TrialRequest {
    /// Nothing asked: the chosen offer's trial, when the customer may still have it.
    #[default]
    Default,
    /// The chosen offer's trial, asked explicitly (the plan's offer asked as such, a named offer).
    Plan,
    None,
    /// Its own terms; freeness, trial plan, end action and end without a card the chosen offer's
    /// trial's when left out, else free, none, convert, await payment.
    Custom {
        length: TrialLength,
        free: Option<bool>,
        trial_plan: Option<Option<PlanId>>,
        at_end: Option<TrialEndAction>,
        without_card: Option<TrialWithoutCard>,
    },
}

impl TrialRequest {
    /// A request in days as the older APIs give it: none asks nothing, 0 none.
    pub fn from_days(days: Option<u32>, free: Option<bool>) -> Self {
        match days {
            None => TrialRequest::Default,
            Some(0) => TrialRequest::None,
            Some(days) => TrialRequest::Custom {
                length: TrialLength::Days(days),
                free,
                trial_plan: None,
                at_end: None,
                without_card: None,
            },
        }
    }

    /// The plan versions its own terms switch to, at its end or without a payment method, each
    /// with the option it names.
    pub fn switches(&self) -> Vec<(PlanVersionId, Option<&str>)> {
        let TrialRequest::Custom {
            at_end,
            without_card,
            ..
        } = self
        else {
            return Vec::new();
        };
        let at_end = at_end
            .as_ref()
            .and_then(|a| a.fallback_version().map(|v| (v, a.option())));
        let without_card = without_card
            .as_ref()
            .and_then(|w| w.plan_version_id().map(|v| (v, w.option())));
        at_end.into_iter().chain(without_card).collect()
    }

    /// The plan versions its own terms switch to, at its end or without a payment method.
    pub fn switches_to(&self) -> Vec<PlanVersionId> {
        let TrialRequest::Custom {
            at_end,
            without_card,
            ..
        } = self
        else {
            return Vec::new();
        };
        at_end
            .as_ref()
            .and_then(TrialEndAction::fallback_version)
            .into_iter()
            .chain(without_card.as_ref().and_then(|w| w.plan_version_id()))
            .collect()
    }
}

/// The trial a creation gets, resolved once (`trials::resolve_trial_tx`) from its billing start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTrial {
    pub days: u32,
    pub free: bool,
    pub trial_plan_id: Option<PlanId>,
    pub offer: Option<OfferId>,
    pub end_action: TrialEndAction,
    pub without_card: TrialWithoutCard,
    /// What the customer is given once, when the offer limits it.
    pub eligibility: TrialEligibility,
}

impl ResolvedTrial {
    pub fn until(&self, billing_start: NaiveDate) -> NaiveDate {
        billing_start + chrono::Duration::days(i64::from(self.days))
    }
}

/// Where a running trial's end moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialMove {
    /// Later, ending on this day (exclusive).
    Until(NaiveDate),
    /// Later by this many days.
    Days(u32),
    /// Today, its recorded end action with it: a converting or manual trial bills from today, a
    /// cancelling one ends the subscription today, a falling back one switches today.
    Now,
    /// The subscription ends today with its trial, nothing billed: a manual trial's cancel.
    Cancel,
}

/// A subscription's trial, as its fact records it: from its billing start to `until` (exclusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionTrial {
    pub from: NaiveDate,
    pub until: NaiveDate,
    pub free: bool,
    pub trial_plan_id: Option<PlanId>,
    pub offer_id: Option<OfferId>,
    pub end_action: TrialEnd,
    /// Applies when `end_action` is Convert (R-179).
    pub without_card: TrialWithoutCard,
    /// Set once it ended (R-167).
    pub outcome: Option<TrialOutcome>,
    pub ended_at: Option<NaiveDateTime>,
}

impl SubscriptionTrial {
    pub fn days(&self) -> u32 {
        u32::try_from((self.until - self.from).num_days()).unwrap_or(0)
    }

    pub fn status(&self) -> TrialStatus {
        match self.outcome {
            None => TrialStatus::Active,
            Some(TrialOutcome::Converted) => TrialStatus::Converted,
            Some(TrialOutcome::Cancelled) => TrialStatus::Cancelled,
            Some(TrialOutcome::Switched) => TrialStatus::Switched,
            Some(TrialOutcome::AwaitingPayment) => TrialStatus::AwaitingPayment,
            Some(TrialOutcome::AwaitingDecision) => TrialStatus::AwaitingDecision,
        }
    }
}

impl From<diesel_models::subscription_facts::SubscriptionTrialRow> for SubscriptionTrial {
    fn from(row: diesel_models::subscription_facts::SubscriptionTrialRow) -> Self {
        SubscriptionTrial {
            from: row.from_date,
            until: row.until_date,
            free: row.free,
            trial_plan_id: row.trial_plan_id,
            offer_id: row.trial_offer_id,
            end_action: TrialEnd::parse(&row.end_action),
            without_card: TrialWithoutCard::parse(
                &row.without_card,
                row.without_card_plan_version_id,
                row.without_card_option,
            )
            .unwrap_or_default(),
            outcome: row.outcome.as_deref().and_then(TrialOutcome::parse),
            ended_at: row.ended_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TrialWithoutCard;

    #[test]
    fn a_trial_running_at_the_upgrade_reads_as_converting() {
        assert_eq!(
            TrialWithoutCard::parse("CONVERT", None, None),
            Some(TrialWithoutCard::Convert)
        );
        assert_eq!(TrialWithoutCard::Convert.as_str(), "CONVERT");
        assert_eq!(TrialWithoutCard::Convert.plan_version_id(), None);
    }
}
