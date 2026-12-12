use chrono::NaiveDateTime;

use crate::enums::{BillingMetricAggregateEnum, UnitConversionRoundingEnum};

use common_domain::ids::{BillableMetricId, ProductFamilyId, ProductId, ResourceTypeId, TenantId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};

#[derive(Debug, Identifiable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::billable_metric)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct BillableMetricRow {
    pub id: BillableMetricId,
    pub name: String,
    pub description: Option<String>,
    pub code: String,
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    pub unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
    pub segmentation_matrix: Option<serde_json::Value>,
    pub usage_group_key: Option<String>,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub archived_at: Option<NaiveDateTime>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub product_id: Option<ProductId>,
    pub filters: Option<serde_json::Value>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    pub usage_breakdown_key: Option<String>,
    /// The code API v2 names the metric by, unique per tenant and immutable; `code` is the one its
    /// usage events carry, which several metrics may share (ADR-0013).
    pub catalog_code: String,
    /// `None`: attributed to the customer only.
    pub attributed_to_type_id: Option<ResourceTypeId>,
    /// `None`: the first of the type's keys present on the event.
    pub attribution_property: Option<String>,
    /// Its usage is an amount in the subscription's currency.
    pub counts_money: bool,
    /// Amounts of money in the currency's minor unit, whatever its number of decimals.
    pub money_in_minor_units: bool,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::billable_metric)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct BillableMetricRowNew {
    pub id: BillableMetricId,
    pub name: String,
    pub description: Option<String>,
    pub code: String,
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    pub unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
    pub segmentation_matrix: Option<serde_json::Value>,
    pub filters: Option<serde_json::Value>,
    pub usage_group_key: Option<String>,
    pub usage_breakdown_key: Option<String>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub product_id: Option<ProductId>,
    /// Filled from the event code, unique in the tenant, when none.
    pub catalog_code: Option<String>,
    pub attributed_to_type_id: Option<ResourceTypeId>,
    pub attribution_property: Option<String>,
    pub counts_money: bool,
    pub money_in_minor_units: bool,
}

#[derive(Debug, Identifiable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::billable_metric)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct BillableMetricMetaRow {
    pub id: BillableMetricId,
    pub name: String,
    pub code: String,
    pub description: Option<String>,
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    pub segmentation_matrix: Option<serde_json::Value>,
    pub filters: Option<serde_json::Value>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    pub created_at: NaiveDateTime,
    pub archived_at: Option<NaiveDateTime>,
    pub attributed_to_type_id: Option<ResourceTypeId>,
    pub attribution_property: Option<String>,
    pub counts_money: bool,
    pub money_in_minor_units: bool,
}

#[derive(Debug, Clone, diesel::AsChangeset)]
#[diesel(table_name = crate::schema::billable_metric)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct BillableMetricRowPatch {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub unit_conversion_factor: Option<Option<i32>>,
    pub unit_conversion_rounding: Option<Option<UnitConversionRoundingEnum>>,
    pub segmentation_matrix: Option<Option<serde_json::Value>>,
    pub filters: Option<Option<serde_json::Value>>,
    pub unit_singular: Option<Option<String>>,
    pub unit_plural: Option<Option<String>>,
    pub usage_breakdown_key: Option<Option<String>>,
    pub updated_at: Option<NaiveDateTime>,
    pub attributed_to_type_id: Option<Option<ResourceTypeId>>,
    pub attribution_property: Option<Option<String>>,
    pub counts_money: Option<bool>,
    pub money_in_minor_units: Option<bool>,
}

/// A live price of a charge billing a metric: a plan's, an add-on's or its product's.
#[derive(diesel::QueryableByName, Debug)]
pub struct MetricPriceRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = diesel::sql_types::Jsonb)]
    pub pricing: serde_json::Value,
}
