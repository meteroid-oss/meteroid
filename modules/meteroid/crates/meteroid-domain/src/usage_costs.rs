use crate::BillableMetric;

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{BillableMetricId, ProductId, SubscriptionId};
use rust_decimal::Decimal;
use std::collections::HashMap;

/// What a cost is counted in: money, or the credit unit a credit-priced fee bills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostUnit {
    Currency,
    CreditUnit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageCost {
    pub amount: Decimal,
    /// A currency or a credit unit code, as `unit` says.
    pub currency: String,
    pub unit: CostUnit,
}

/// Which usage windows a wallet's daily usage covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalletUsageSpan {
    /// What each subscription's next invoice bills.
    CurrentPeriod,
    /// What the invoice opening each subscription's current period billed: its previous period's
    /// usage, fees a plan change closed mid-period included.
    PreviousPeriod,
    /// Every window overlapping the days `[from, to)`.
    Days { from: NaiveDate, to: NaiveDate },
}

/// What one day's usage of a metric costs the wallet, priced as its invoice prices it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletDailyUsageCost {
    pub date: NaiveDate,
    pub subscription_id: SubscriptionId,
    pub metric_id: BillableMetricId,
    pub metric_name: String,
    pub product_id: Option<ProductId>,
    /// Billed units the day added to the period's.
    pub quantity: Decimal,
    /// In the wallet's minor units, before tax.
    pub amount_minor: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletDailyUsage {
    /// The days the windows cover, `to` exclusive; unset without any window.
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub rows: Vec<WalletDailyUsageCost>,
}

/// What a metric's usage adds so far to the subscription's next invoice, by currency or credit
/// unit, before discounts and credits.
#[derive(Debug, Clone)]
pub struct MetricRunningCost {
    pub metric: BillableMetric,
    pub costs: Vec<UsageCost>,
    /// Where the usage would end each window at its pace so far, a part cut where a rate takes
    /// over later included; `None` while a window is too young to tell, or a price still to come
    /// has not started.
    pub projected: Option<MetricProjection>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricProjection {
    /// The windows' projected usage added up; `None` for a metric that does not add up over
    /// time, which is projected as it stands.
    pub quantity: Option<Decimal>,
    /// The windows priced whole at their projected usage. A credit-priced window counts its
    /// credits: the money overage once the wallet runs out is not projected.
    pub costs: Vec<UsageCost>,
}

/// Below this much of a window, a linear projection says more about noise than about usage.
pub const MIN_PROJECTION_ELAPSED_SECONDS: i64 = 3600;

/// What a subscription's usage adds so far to its next invoice, metric by metric.
#[derive(Debug, Clone)]
pub struct RunningTotal {
    pub computed_at: NaiveDateTime,
    pub metrics: Vec<MetricRunningCost>,
}

/// A position in a customer's event stream: events order by (timestamp, id).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricEventCursor {
    pub timestamp_nanos: i64,
    pub id: String,
}

#[derive(Debug, Clone)]
pub struct MetricEvent {
    pub id: String,
    pub timestamp: NaiveDateTime,
    pub properties: HashMap<String, String>,
}
