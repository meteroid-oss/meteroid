//! Outbox payloads of a rollout's price change on one subscription (ADR-0026): written on it,
//! in force from its date, or withdrawn before it. The id derives from the write, so a retried
//! transaction announces each once.
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::ids::{CustomerId, EventId, RolloutId, SubscriptionId, TenantId};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use uuid::Uuid;

use crate::domain::rollouts::{PriceLine, Proposal};

const EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x7c41_0e9a_2b6d_4f13_9a58_e3b7_60d2_c914);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceChangeTransition {
    Scheduled,
    Applied,
    Withdrawn,
}

impl PriceChangeTransition {
    fn as_str(self) -> &'static str {
        match self {
            PriceChangeTransition::Scheduled => "scheduled",
            PriceChangeTransition::Applied => "applied",
            PriceChangeTransition::Withdrawn => "withdrawn",
        }
    }
}

/// A rollout's change on one subscription, as its approved proposal states it.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceChangeEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub transition: PriceChangeTransition,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub rollout_id: RolloutId,
    /// When the whole change is in force.
    pub effective_date: NaiveDate,
    /// A ramp's first step, half of each price change.
    pub ramp_from: Option<NaiveDate>,
    pub currency: String,
    /// A period's recurring amount, in minor units, coupons taken off and usage aside; none when
    /// the date is past the projection.
    pub before: Option<i64>,
    pub after: Option<i64>,
    /// A ramp's first step, its period's amount.
    pub after_first_step: Option<i64>,
    pub period_months: u32,
    pub lines: Vec<PriceLine>,
    pub occurred_at: NaiveDateTime,
}

impl PriceChangeEvent {
    pub const SCHEDULED_ROUTING_KEY: &'static str = "subscription.price_change.scheduled";
    pub const APPLIED_ROUTING_KEY: &'static str = "subscription.price_change.applied";
    pub const WITHDRAWN_ROUTING_KEY: &'static str = "subscription.price_change.withdrawn";

    /// `written_at` names the write the change came from: a row written again is announced again.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        transition: PriceChangeTransition,
        tenant_id: TenantId,
        customer_id: CustomerId,
        subscription_id: SubscriptionId,
        rollout_id: RolloutId,
        proposal: &Proposal,
        written_at: DateTime<Utc>,
        occurred_at: DateTime<Utc>,
    ) -> Self {
        let identity = format!(
            "price_change|{}|{rollout_id}|{subscription_id}|{}",
            transition.as_str(),
            written_at.timestamp_micros()
        );
        PriceChangeEvent {
            id: Uuid::new_v5(&EVENT_NAMESPACE, identity.as_bytes()).into(),
            tenant_id,
            transition,
            customer_id,
            subscription_id,
            rollout_id,
            effective_date: proposal.effective,
            ramp_from: proposal.ramp_from,
            currency: proposal.currency.clone(),
            before: proposal.before,
            after: proposal.after,
            after_first_step: proposal.after_first_step,
            period_months: proposal.period_months.max(1),
            lines: proposal.lines.clone(),
            occurred_at: occurred_at.naive_utc(),
        }
    }
}
