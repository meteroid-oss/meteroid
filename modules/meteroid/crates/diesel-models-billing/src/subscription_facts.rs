//! A subscription's dated facts: its plan windows, trial, settled start and endings.
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{PlanVersionId, SubscriptionId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use diesel::{Insertable, Queryable, QueryableByName, Selectable};
use uuid::Uuid;

use crate::enums::{ActorTypeEnum, BillingPeriodEnum};

/// The plan version in force over `[from_date, to_date)`, and the grid its cadence bills on.
#[derive(Debug, Clone, Queryable, Selectable, QueryableByName)]
#[diesel(table_name = crate::schema::subscription_plan_window)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionPlanWindowRow {
    pub id: Uuid,
    pub tenant_id: TenantId,
    pub subscription_id: SubscriptionId,
    pub plan_version_id: PlanVersionId,
    pub from_date: NaiveDate,
    pub to_date: Option<NaiveDate>,
    pub cadence: BillingPeriodEnum,
    pub cadence_origin: NaiveDate,
    pub created_at: NaiveDateTime,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::subscription_plan_window)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionPlanWindowRowNew {
    pub id: Uuid,
    pub tenant_id: TenantId,
    pub subscription_id: SubscriptionId,
    pub plan_version_id: PlanVersionId,
    pub from_date: NaiveDate,
    pub cadence: BillingPeriodEnum,
    pub cadence_origin: NaiveDate,
}

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::subscription_trial)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionTrialRow {
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub from_date: NaiveDate,
    pub until_date: NaiveDate,
    pub free: bool,
    pub created_at: NaiveDateTime,
    /// The plan whose features it gives, fixed at its start (ADR 0011 §3.9).
    pub trial_plan_id: Option<common_domain::ids::PlanId>,
    pub trial_offer_id: Option<common_domain::ids::OfferId>,
    /// CONVERT, CANCEL, FALLBACK or MANUAL, as given at its start.
    pub end_action: String,
    /// CONVERTED, CANCELLED, SWITCHED, AWAITING_PAYMENT or AWAITING_DECISION, once it ended.
    pub outcome: Option<String>,
    pub ended_at: Option<NaiveDateTime>,
    /// AWAIT_PAYMENT, CANCEL or SWITCH (to `without_card_plan_version_id`), as given at its start.
    pub without_card: String,
    pub without_card_plan_version_id: Option<common_domain::ids::PlanVersionId>,
    /// The option of `without_card_plan_version_id` switched to, by alias.
    pub without_card_option: Option<String>,
}

/// Who settled a subscription's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartSettledBy {
    /// Its insert: a subscription starting on its start date.
    Start,
    /// A quote's conversion into one starting on its start date.
    Quote,
    Checkout,
    Payment,
    Manual,
}

impl StartSettledBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "START",
            Self::Quote => "QUOTE",
            Self::Checkout => "CHECKOUT",
            Self::Payment => "PAYMENT",
            Self::Manual => "MANUAL",
        }
    }
}

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::subscription_start_settled)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionStartSettledRow {
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub at: NaiveDateTime,
    pub settled_by: String,
    pub created_at: NaiveDateTime,
}

pub const ENDING_CANCEL: &str = "CANCEL";
pub const ENDING_COMPLETE: &str = "COMPLETE";

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::subscription_ending)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionEndingRow {
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub kind: String,
    pub at: NaiveDateTime,
    pub reason: Option<String>,
    pub actor_type: ActorTypeEnum,
    pub actor_uuid: Option<Uuid>,
    pub actor_alias: Option<String>,
    pub created_at: NaiveDateTime,
    /// When the ending was decided, which its row's writing need not be.
    pub requested_at: NaiveDateTime,
    /// What was billed in advance for the period it falls in is kept: no unused time comes back.
    pub keeps_advance: bool,
}

impl SubscriptionEndingRow {
    /// A cancellation requested after the day it ends.
    pub fn is_backdated_cancellation(&self, timezone_history: &TimezoneHistory) -> bool {
        self.kind == ENDING_CANCEL
            && timezone_history.day_of(self.requested_at.and_utc())
                > timezone_history.day_of(self.at.and_utc())
    }
}
