use chrono::{DateTime, NaiveDateTime, Utc};
use common_domain::ids::{BillableMetricId, InvoiceId, TenantId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use rust_decimal::Decimal;
use uuid::Uuid;

/// The usage one group of one read of a finalized invoice's usage line billed, as metering
/// returned it to pricing, with the read's parameters.
#[derive(Debug, Clone, Identifiable, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::invoice_usage_snapshot)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct InvoiceUsageSnapshotRow {
    pub id: Uuid,
    pub tenant_id: TenantId,
    pub invoice_id: InvoiceId,
    pub line_id: String,
    pub metric_id: BillableMetricId,
    pub definition_hash: String,
    pub rated_dimensions: serde_json::Value,
    pub usage_scope: serde_json::Value,
    pub window_start: NaiveDateTime,
    pub window_end: NaiveDateTime,
    pub group_key: serde_json::Value,
    pub aggregate: Decimal,
    pub read_at: DateTime<Utc>,
}

/// A finalized invoice's usage line whose reads were not kept, and why.
#[derive(Debug, Clone, Identifiable, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::invoice_usage_not_captured)]
#[diesel(primary_key(tenant_id, invoice_id, line_id))]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct InvoiceUsageNotCapturedRow {
    pub tenant_id: TenantId,
    pub invoice_id: InvoiceId,
    pub line_id: String,
    pub metric_id: BillableMetricId,
    pub reason: String,
    pub recorded_at: DateTime<Utc>,
}
