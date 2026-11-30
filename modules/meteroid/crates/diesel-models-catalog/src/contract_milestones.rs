use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{QuoteId, SubscriptionId, SubscriptionPriceComponentId, TenantId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use uuid::Uuid;

/// A charge of a quote's signed payment schedule (ADR-0022 §6).
#[derive(Debug, Clone, PartialEq, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::quote_milestone)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteMilestoneRow {
    pub id: Uuid,
    pub tenant_id: TenantId,
    pub quote_id: QuoteId,
    pub position: i32,
    pub label: String,
    pub amount_subunit: i64,
    pub due: String,
    pub due_date: Option<NaiveDate>,
    pub created_at: NaiveDateTime,
}

/// A milestone of a subscription: billed once its fee row is written (R-197).
#[derive(Debug, Clone, Queryable, Selectable, Insertable, Identifiable)]
#[diesel(table_name = crate::schema::subscription_milestone)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionMilestoneRow {
    pub id: Uuid,
    pub tenant_id: TenantId,
    pub subscription_id: SubscriptionId,
    pub quote_milestone_id: Option<Uuid>,
    pub position: i32,
    pub label: String,
    pub amount_subunit: i64,
    pub due: String,
    pub due_date: Option<NaiveDate>,
    pub component_id: Option<SubscriptionPriceComponentId>,
    pub on_ending: bool,
    pub billed_at: Option<NaiveDateTime>,
    pub waived_at: Option<NaiveDateTime>,
    pub waived_reason: Option<String>,
    pub created_at: NaiveDateTime,
}
