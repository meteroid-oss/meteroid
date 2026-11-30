//! Where a row a subscription bills comes from: its sale, a phase, or a change made since.
use chrono::NaiveDate;
use common_domain::ids::{AddOnId, SubscriptionPhaseId};

use crate::domain::enums::SubscriptionFeeBillingPeriod;
use crate::domain::subscription_components::SubscriptionFee;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeSourceKind {
    /// Written with the subscription: what was sold.
    AsSold,
    /// Written by a phase, for its window.
    Phase,
    /// Written by an amendment (or a level change) from its day, kept after it.
    Amendment,
    PlanChange,
    /// Written by a dated add-on or discount, for its window.
    Dated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChargeSource {
    pub kind: ChargeSourceKind,
    /// The day the row bills from.
    pub since: NaiveDate,
    pub phase_id: Option<SubscriptionPhaseId>,
    pub phase_label: Option<String>,
}

/// One row of a charge or add-on, its dates and the fee it bills.
#[derive(Debug, Clone)]
pub struct ChargeRevision {
    pub row_id: uuid::Uuid,
    pub lineage_id: uuid::Uuid,
    /// Set for an add-on's row.
    pub add_on_id: Option<AddOnId>,
    pub name: String,
    pub from: NaiveDate,
    /// Exclusive; `None` while it runs on.
    pub until: Option<NaiveDate>,
    pub period: SubscriptionFeeBillingPeriod,
    pub fee: SubscriptionFee,
    pub quantity: i32,
    pub source: ChargeSource,
}
