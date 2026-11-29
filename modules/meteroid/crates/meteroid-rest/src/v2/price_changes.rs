//! A rollout's price change on a subscription in v2's model: what the
//! `subscription.price_change.*` webhooks carry, and what the rollouts module's routes read.
use chrono::NaiveDate;
use common_domain::ids::RolloutId;
use meteroid_store::domain::price_change_events::PriceChangeEvent;
use meteroid_store::domain::rollouts::{LineChange, PriceLine, Proposal};
use rust_decimal::Decimal;
use serde::Serialize;
use utoipa::ToSchema;

/// What a rollout does to one of a subscription's prices.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PriceLineChange {
    Repriced,
    Kept,
    /// A charge of the target the subscription did not have.
    Added,
    /// A charge the target does not have: it ends with the move.
    Removed,
}

impl From<LineChange> for PriceLineChange {
    fn from(change: LineChange) -> Self {
        match change {
            LineChange::Repriced => Self::Repriced,
            LineChange::Kept => Self::Kept,
            LineChange::Added => Self::Added,
            LineChange::Removed => Self::Removed,
        }
    }
}

/// One of a subscription's prices, before and after the change.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PriceChangeLine {
    pub name: String,
    /// The one amount it is priced by, in the currency's major unit; absent for tiers or
    /// packages, and for a price added.
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub current: Option<Decimal>,
    /// The same after the change; absent for a price removed.
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub new: Option<Decimal>,
    /// Billed by usage: its rate changes, the period's amounts do not show it.
    pub usage: bool,
    pub change: PriceLineChange,
}

impl From<&PriceLine> for PriceChangeLine {
    fn from(line: &PriceLine) -> Self {
        PriceChangeLine {
            name: line.name.clone(),
            current: line.current.filter(|_| line.change != LineChange::Added),
            new: line.new.filter(|_| line.change != LineChange::Removed),
            usage: line.usage,
            change: line.change.into(),
        }
    }
}

/// A rollout's price change on a subscription: its date, its prices before and after, and a
/// billing period's recurring amount before and after (coupons taken off, usage aside).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PriceChange {
    /// The rollout's id.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub rollout: RolloutId,
    /// When the whole change is in force: a renewal, or a contract's term end.
    pub effective_date: NaiveDate,
    /// A ramp's first step, half of each price change, before `effective_date`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ramp_from: Option<NaiveDate>,
    /// ISO 4217: the prices' and the amounts'.
    pub currency: String,
    /// Months in the billing period the amounts are of.
    pub period_months: u32,
    /// In minor units; absent when the date is past what can be projected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_amount: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_amount: Option<i64>,
    /// A ramp's first step, in minor units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_step_amount: Option<i64>,
    pub lines: Vec<PriceChangeLine>,
}

impl PriceChange {
    /// The change a rollout's approved proposal states.
    pub fn of(rollout: RolloutId, proposal: &Proposal) -> Self {
        PriceChange {
            rollout,
            effective_date: proposal.effective,
            ramp_from: proposal.ramp_from,
            currency: proposal.currency.clone(),
            period_months: proposal.period_months.max(1),
            before_amount: proposal.before,
            after_amount: proposal.after,
            first_step_amount: proposal.after_first_step,
            lines: proposal.lines.iter().map(Into::into).collect(),
        }
    }
}

impl From<&PriceChangeEvent> for PriceChange {
    fn from(event: &PriceChangeEvent) -> Self {
        PriceChange {
            rollout: event.rollout_id,
            effective_date: event.effective_date,
            ramp_from: event.ramp_from,
            currency: event.currency.clone(),
            period_months: event.period_months,
            before_amount: event.before,
            after_amount: event.after,
            first_step_amount: event.after_first_step,
            lines: event.lines.iter().map(Into::into).collect(),
        }
    }
}
