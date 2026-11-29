//! Outbox payload of a monitor or a signal of the EE intelligence module firing, so workflows
//! and webhooks can act on it. Built-in signals also publish `customer_signal.*`.
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::ids::{AlertId, CustomerId, EventId, TenantId};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertTriggeredEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub alert_id: AlertId,
    pub name: String,
    /// `monitor` (a metric crossing its condition) or `signal` (customers entering a segment).
    pub kind: String,
    /// `INFO`, `WARNING` or `CRITICAL`.
    pub severity: String,
    pub summary: String,
    pub metric_key: String,
    pub window_date: NaiveDate,
    /// The monitor's value; none for a signal.
    pub value: Option<f64>,
    /// The customers a signal flagged, at most 100.
    #[serde(default)]
    pub customer_ids: Vec<CustomerId>,
    pub triggered_at: DateTime<Utc>,
}

impl AlertTriggeredEvent {
    pub const ROUTING_KEY: &'static str = "alert.triggered";
}
