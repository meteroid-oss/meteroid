use chrono::NaiveDateTime;

use common_domain::ids::{ProductFamilyId, TenantId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};

#[derive(Queryable, Debug, Identifiable)]
#[diesel(table_name = crate::schema::product_family)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct ProductFamilyRow {
    pub id: ProductFamilyId,
    pub name: String,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub archived_at: Option<NaiveDateTime>,
    pub tenant_id: TenantId,
    /// Unique per tenant and immutable; filled from the name on insert when not set (ADR-0013).
    pub code: String,
}

#[derive(Debug, Queryable, Selectable)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct ProductFamilyOverviewRow {
    #[diesel(select_expression = crate::schema::product_family::id)]
    #[diesel(select_expression_type = crate::schema::product_family::id)]
    pub id: ProductFamilyId,
    #[diesel(select_expression = crate::schema::product_family::name)]
    #[diesel(select_expression_type = crate::schema::product_family::name)]
    pub name: String,
}

#[derive(Insertable, Debug)]
#[diesel(table_name = crate::schema::product_family)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct ProductFamilyRowNew {
    pub id: ProductFamilyId,
    pub name: String,
    pub tenant_id: TenantId,
}
