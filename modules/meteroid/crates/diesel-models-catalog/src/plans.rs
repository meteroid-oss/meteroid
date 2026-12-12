use chrono::NaiveDateTime;

use crate::enums::{PlanStatusEnum, PlanTypeEnum};
use crate::plan_versions::PlanVersionRow;
use crate::price_components::PriceComponentRow;
use crate::product_families::ProductFamilyOverviewRow;
use common_domain::ids::{
    OfferId, PlanId, PlanVersionId, ProductFamilyId, ProductId, ResourceTypeId, TenantId,
};
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};

#[derive(Queryable, Debug, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::plan)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PlanRow {
    pub id: PlanId,
    pub name: String,
    pub description: Option<String>,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub archived_at: Option<NaiveDateTime>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub plan_type: PlanTypeEnum,
    pub status: PlanStatusEnum,
    pub active_version_id: Option<PlanVersionId>,
    pub draft_version_id: Option<PlanVersionId>,
    pub self_service_rank: Option<i32>,
    /// Trigger-maintained analytics ingestion marker; never written by app code.
    pub store_committed_at: NaiveDateTime,
    pub issues_license: bool,
    pub pricing_tagline: Option<String>,
    pub pricing_popular: bool,
    pub pricing_cta_label: Option<String>,
    /// `[{"feature": id} | {"text": "..."}]`, in display order.
    pub pricing_highlights: serde_json::Value,
    /// Who may see or get the plan; live, never versioned.
    pub eligibility: Option<serde_json::Value>,
    /// Sold by contacting sales: on the pricing page, never offered self-serve.
    pub pricing_sales_led: bool,
    pub pricing_hide_price: bool,
    pub pricing_contact_url: Option<String>,
    /// The order the card reads its charges in, by product; those not listed follow as computed.
    pub pricing_product_order: Vec<Option<ProductId>>,
    /// Usage charges the card leaves off, by product, read together as "+ usage".
    pub pricing_hidden_product_ids: Vec<Option<ProductId>>,
    /// Unique per tenant and immutable; filled from the name on insert when not set (ADR-0013).
    pub code: String,
    /// The resource type its subscriptions are for; `None` for the customer.
    pub sold_for_resource_type_id: Option<ResourceTypeId>,
    /// The plan's trial: the offer it names, the same on every version (R-153).
    pub trial_offer_id: Option<OfferId>,
    /// Left off pricing pages; still on the self-serve ladder.
    pub pricing_unlisted: bool,
    /// The card's price as written, by option and currency (`PlanPricingPage::custom_prices`).
    pub pricing_custom_prices: serde_json::Value,
}

#[derive(Debug, Default, Insertable)]
#[diesel(table_name = crate::schema::plan)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PlanRowNew {
    pub id: PlanId,
    pub name: String,
    pub description: Option<String>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub plan_type: PlanTypeEnum,
    pub status: PlanStatusEnum,
}

#[derive(Debug, Queryable)]
pub struct PlanRowOverview {
    pub id: PlanId,
    pub name: String,
    pub description: Option<String>,
    pub created_at: NaiveDateTime,
    pub plan_type: PlanTypeEnum,
    pub status: PlanStatusEnum,
    pub product_family_name: String,
    pub product_family_id: ProductFamilyId,
    pub active_version: Option<PlanVersionRowInfo>,
    pub draft_version: Option<PlanVersionId>,
    pub self_service_rank: Option<i32>,
    pub issues_license: bool,
    pub eligibility: Option<serde_json::Value>,
    pub pricing_sales_led: bool,
    pub pricing_hide_price: bool,
    pub sold_for_resource_type_id: Option<ResourceTypeId>,
    pub pricing_unlisted: bool,
}

/// `SUM(mrr_cents)` of a plan's active subscriptions in one currency (minor units).
#[derive(diesel::QueryableByName, Debug, Clone)]
pub struct PlanMrrRow {
    #[diesel(sql_type = diesel::sql_types::Uuid)]
    pub plan_id: PlanId,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub mrr_cents: i64,
}

#[derive(Debug, Queryable)]
pub struct PlanRowForSubscription {
    pub version_id: PlanVersionId,
    pub net_terms: i32,
    pub name: String,
    pub currency: String,
    pub plan_type: PlanTypeEnum,
    pub plan_id: PlanId,
    pub trial_offer_id: Option<OfferId>,
    pub product_family_id: ProductFamilyId,
    pub tax_inclusive: bool,
}

#[derive(Debug, Queryable)]
pub struct PlanVersionRowInfo {
    pub id: PlanVersionId,
    pub version: i32,
}

#[derive(Debug, Queryable, Selectable)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PlanWithVersionRow {
    #[diesel(embed)]
    pub plan: PlanRow,
    #[diesel(embed)]
    pub version: Option<PlanVersionRow>,
}

// used to build FullPlanRow
#[derive(Debug, Queryable, Selectable)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub(super) struct _FullPlanRowEmbed {
    #[diesel(embed)]
    pub plan: PlanRow,
    #[diesel(embed)]
    pub version: PlanVersionRow,
    #[diesel(embed)]
    pub product_family: ProductFamilyOverviewRow,
}

pub struct FullPlanRow {
    pub plan: PlanRow,
    pub version: PlanVersionRow,
    pub product_family: ProductFamilyOverviewRow,
    pub price_components: Vec<PriceComponentRow>,
}

#[derive(Debug, AsChangeset)]
#[diesel(table_name = crate::schema::plan)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
#[diesel(primary_key(id, tenant_id))]
pub struct PlanRowPatch {
    pub id: PlanId,
    pub tenant_id: TenantId,
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub active_version_id: Option<Option<PlanVersionId>>,
    pub draft_version_id: Option<Option<PlanVersionId>>,
    pub self_service_rank: Option<Option<i32>>,
    pub issues_license: Option<bool>,
}

#[derive(Debug, Queryable)]
pub struct SelfServicePlanRow {
    pub plan_id: PlanId,
    pub plan_name: String,
    pub description: Option<String>,
    pub plan_version_id: PlanVersionId,
    pub self_service_rank: i32,
}

pub struct PlanFilters {
    pub search: Option<String>,
    pub filter_status: Vec<PlanStatusEnum>,
    pub filter_type: Vec<PlanTypeEnum>,
    pub filter_currency: Option<String>,
}
