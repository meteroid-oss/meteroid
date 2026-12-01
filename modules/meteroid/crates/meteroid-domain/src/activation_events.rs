//! Outbox payloads of customer activation (EE intelligence module). Ids derive from what they
//! announce, so a pass that runs twice announces once.
use chrono::{DateTime, Utc};
use common_domain::ids::{BaseId, CustomerId, EventId, TenantId};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use uuid::Uuid;

const EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x2f7a_91c4_6d0e_4b3a_8e15_c9b2_73a4_d058);

fn event_id(parts: &[&[u8]]) -> EventId {
    EventId::from(Uuid::new_v5(&EVENT_NAMESPACE, &parts.concat()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerMilestoneReachedEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    /// A built-in's label (`FIRST_INVOICE_PAID`) or a custom milestone's code.
    pub code: String,
    pub name: String,
    /// `BUILT_IN`, `USAGE` or `REPORTED`.
    pub kind: String,
    pub occurred_at: DateTime<Utc>,
}

impl CustomerMilestoneReachedEvent {
    pub const ROUTING_KEY: &'static str = "customer.milestone_reached";

    pub fn event_id(customer_id: CustomerId, code: &str) -> EventId {
        event_id(&[
            customer_id.as_uuid().as_bytes(),
            b"milestone:",
            code.as_bytes(),
        ])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerActivatedEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    /// The definition's Activated step.
    pub step: String,
    pub activated_at: DateTime<Utc>,
    pub definition_version: i32,
}

impl CustomerActivatedEvent {
    pub const ROUTING_KEY: &'static str = "customer.activated";

    pub fn event_id(customer_id: CustomerId, step: &str) -> EventId {
        event_id(&[
            customer_id.as_uuid().as_bytes(),
            b"activated:",
            step.as_bytes(),
        ])
    }
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerActivationStalledEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    /// `PAYMENT_FAILED`, `INVOICE_OVERDUE`, `CHECKOUT_ABANDONED`, `SIGNED_NOT_BILLING`,
    /// `QUOTE_IDLE`, `NO_USAGE` or `NO_PROGRESS`.
    pub reason: String,
    pub next_step: Option<String>,
    pub stalled_since: DateTime<Utc>,
    /// Contracted MRR of the customer's live subscriptions, in `currency`.
    pub mrr_cents: i64,
    pub currency: String,
}

impl CustomerActivationStalledEvent {
    pub const ROUTING_KEY: &'static str = "customer.activation_stalled";

    pub fn event_id(customer_id: CustomerId, reason: &str, since: DateTime<Utc>) -> EventId {
        event_id(&[
            customer_id.as_uuid().as_bytes(),
            b"stalled:",
            reason.as_bytes(),
            &since.timestamp_millis().to_be_bytes(),
        ])
    }
}
