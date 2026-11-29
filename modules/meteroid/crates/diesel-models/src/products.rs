use chrono::NaiveDateTime;

use crate::enums::FeeTypeEnum;
use common_domain::ids::{ProductFamilyId, ProductId, TaxCategoryId, TenantId};
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};

#[derive(Queryable, Debug, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::product)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct ProductRow {
    pub id: ProductId,
    pub name: String,
    pub description: Option<String>,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub archived_at: Option<NaiveDateTime>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    /// No longer written nor read by billing: a charge owns its structure. Dropped later.
    pub fee_type: Option<FeeTypeEnum>,
    pub fee_structure: Option<serde_json::Value>,
    pub catalog: bool,
    /// Trigger-maintained analytics ingestion marker; never written by app code.
    pub store_committed_at: NaiveDateTime,
    pub tax_category_id: Option<TaxCategoryId>,
    pub icon: Option<String>,
    pub color: Option<String>,
    /// Unique per tenant and immutable; filled from the name on insert when not set (ADR-0013).
    pub code: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = crate::schema::product)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct ProductRowNew {
    pub id: ProductId,
    pub name: String,
    pub description: Option<String>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub catalog: bool,
    pub tax_category_id: Option<TaxCategoryId>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, AsChangeset)]
#[diesel(table_name = crate::schema::product)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
#[diesel(primary_key(id, tenant_id))]
pub struct ProductRowPatch {
    pub id: ProductId,
    pub tenant_id: TenantId,
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub tax_category_id: Option<Option<TaxCategoryId>>,
    pub icon: Option<Option<String>>,
    pub color: Option<Option<String>>,
}
