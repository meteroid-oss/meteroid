use chrono::{DateTime, Utc};
use common_domain::ids::{InvoiceId, TenantId};
use diesel::{Identifiable, Queryable, Selectable};

/// Why a draft could not be issued: kept while it is a draft that failed, deleted once it leaves
/// draft (issued, closed, merged) or is deleted.
#[derive(Debug, Clone, Identifiable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::invoice_finalize_failure)]
#[diesel(primary_key(invoice_id))]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct InvoiceFinalizeFailureRow {
    pub invoice_id: InvoiceId,
    pub tenant_id: TenantId,
    pub reason: String,
    pub error: String,
    pub attempts: i32,
    pub first_failed_at: DateTime<Utc>,
    pub last_failed_at: DateTime<Utc>,
}
