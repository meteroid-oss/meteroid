use chrono::NaiveDateTime;
use common_domain::ids::{CustomerId, TenantId};
use diesel::{Insertable, Queryable, QueryableByName, Selectable};

#[derive(Debug, Clone, PartialEq, Queryable, QueryableByName, Selectable, Insertable)]
#[diesel(table_name = crate::schema::customer_acquisition)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct CustomerAcquisitionRow {
    pub customer_id: CustomerId,
    pub tenant_id: TenantId,
    pub source: Option<String>,
    pub medium: Option<String>,
    pub campaign: Option<String>,
    pub content: Option<String>,
    pub term: Option<String>,
    pub landing_page: Option<String>,
    pub referrer: Option<String>,
    pub touched_at: Option<NaiveDateTime>,
    pub motion: Option<String>,
    pub partner: Option<String>,
    pub captured_via: String,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub created_via: Option<String>,
}
