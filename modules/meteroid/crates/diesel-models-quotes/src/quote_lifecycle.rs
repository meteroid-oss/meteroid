use chrono::NaiveDateTime;
use common_domain::ids::{QuoteId, TenantId};
use diesel::{Insertable, Queryable, Selectable};

/// Why converting an accepted quote failed; deleted once it converts.
#[derive(Debug, Clone, Insertable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::quote_conversion_failure)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteConversionFailureRow {
    pub quote_id: QuoteId,
    pub tenant_id: TenantId,
    pub error: String,
    pub failed_at: NaiveDateTime,
}
