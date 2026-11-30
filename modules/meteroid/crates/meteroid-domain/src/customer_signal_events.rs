//! Outbox payloads of a customer's built-in signal being raised, escalated or resolved (EE
//! intelligence module). The id derives from the signal's event, the transition and when it
//! happened, so a retried transaction announces each once.
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CustomerId, EventId, TenantId};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use uuid::Uuid;

const EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x3b9e_51c4_7a02_4d8f_a1e6_92c0_5f7d_18b3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CustomerSignalTransition {
    Raised,
    Escalated,
    Resolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomerSignalSeverity {
    Info,
    Warning,
    Critical,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerSignalEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub transition: CustomerSignalTransition,
    /// The signal's alert event: one per customer and window.
    pub signal_id: Uuid,
    pub customer_id: CustomerId,
    pub customer_name: Option<String>,
    pub code: String,
    pub name: String,
    pub category: String,
    pub severity: CustomerSignalSeverity,
    pub peak_severity: Option<CustomerSignalSeverity>,
    /// Signed, in `impact_currency`'s minor units.
    pub impact_cents: Option<i64>,
    pub impact_currency: Option<String>,
    pub window_date: NaiveDate,
    pub fired_at: NaiveDateTime,
    pub occurred_at: NaiveDateTime,
    pub evidence: Option<serde_json::Value>,
}

impl CustomerSignalEvent {
    pub const RAISED_ROUTING_KEY: &'static str = "customer_signal.raised";
    pub const ESCALATED_ROUTING_KEY: &'static str = "customer_signal.escalated";
    pub const RESOLVED_ROUTING_KEY: &'static str = "customer_signal.resolved";

    pub fn event_id(
        signal_id: Uuid,
        transition: CustomerSignalTransition,
        occurred_at: NaiveDateTime,
    ) -> EventId {
        let mut name = signal_id.as_bytes().to_vec();
        name.push(transition as u8);
        name.extend_from_slice(&occurred_at.and_utc().timestamp_micros().to_be_bytes());
        EventId::from(Uuid::new_v5(&EVENT_NAMESPACE, &name))
    }
}
