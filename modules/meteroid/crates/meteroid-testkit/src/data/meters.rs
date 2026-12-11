use super::ids;
use diesel_async::AsyncConnection;
use diesel_models::billable_metrics::BillableMetricRowNew;
use diesel_models::enums::BillingMetricAggregateEnum;
use diesel_models::errors::DatabaseErrorContainer;
use meteroid_store::store::PgPool;

pub async fn run_meters_seed(pool: &PgPool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        BillableMetricRowNew {
            id: ids::METRIC_DATABASE_SIZE,
            name: "Database size (GB)".to_string(),
            description: None,
            code: "db_size".to_string(),
            catalog_code: None,
            aggregation_type: BillingMetricAggregateEnum::Latest,
            aggregation_key: Some("size_gb".to_string()),
            unit_conversion_factor: Some(1),
            unit_conversion_rounding: None,
            segmentation_matrix: None,
            usage_group_key: None,
            usage_breakdown_key: None,
            tenant_id: ids::TENANT_ID,
            product_family_id: ids::PRODUCT_FAMILY_ID,
            product_id: None,
            filters: None,
            unit_singular: None,
            unit_plural: None,
            attributed_to_type_id: None,
            attribution_property: None,
            counts_money: false,
            money_in_minor_units: false,
        }
        .insert(tx)
        .await?;

        BillableMetricRowNew {
            id: ids::METRIC_BANDWIDTH,
            name: "Bandwidth (GB)".to_string(),
            description: None,
            code: "bandwidth".to_string(),
            catalog_code: None,
            aggregation_type: BillingMetricAggregateEnum::Sum,
            aggregation_key: Some("value".to_string()),
            unit_conversion_factor: Some(1),
            unit_conversion_rounding: None,
            segmentation_matrix: None,
            usage_group_key: None,
            usage_breakdown_key: None,
            tenant_id: ids::TENANT_ID,
            product_family_id: ids::PRODUCT_FAMILY_ID,
            product_id: None,
            filters: None,
            unit_singular: None,
            unit_plural: None,
            attributed_to_type_id: None,
            attribution_property: None,
            counts_money: false,
            money_in_minor_units: false,
        }
        .insert(tx)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}
