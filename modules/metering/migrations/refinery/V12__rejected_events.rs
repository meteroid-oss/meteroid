use crate::migrations::get_clickhouse_config;

pub fn migration() -> String {
    let clickhouse_cfg = get_clickhouse_config();
    let cluster_name = &clickhouse_cfg.cluster_name;

    format!(
        r#"
        -- Events refused at ingestion, per tenant, hour of refusal and reason. Merges sum `count`, the
        -- only column outside the sorting key.
        CREATE TABLE IF NOT EXISTS meteroid.rejected_events_local ON CLUSTER '{cluster_name}' (
            tenant_id UUID,
            hour      DateTime('UTC'),
            reason    LowCardinality(String),
            count     UInt64
        ) ENGINE = ReplicatedSummingMergeTree('/clickhouse/tables/{{cluster}}/{{database}}/rejected_events_local', '{{replica}}')
          PARTITION BY toDate(hour)
          ORDER BY (tenant_id, hour, reason)
          TTL hour + INTERVAL 30 DAY
          SETTINGS ttl_only_drop_parts = 1;

        CREATE TABLE IF NOT EXISTS meteroid.rejected_events ON CLUSTER '{cluster_name}' (
            tenant_id UUID,
            hour      DateTime('UTC'),
            reason    LowCardinality(String),
            count     UInt64
        ) ENGINE = Distributed('{cluster_name}', 'meteroid', 'rejected_events_local', cityHash64(tenant_id))
        "#,
        cluster_name = cluster_name,
    )
}
