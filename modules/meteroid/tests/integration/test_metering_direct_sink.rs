use crate::{helpers, metering_it};
use chrono::{Duration, Utc};
use common_domain::ids::{CustomerId, TenantId};
use metering::connectors::Connector;
use metering::connectors::clickhouse::ClickhouseConnector;
use metering::domain::{EventSortOrder, QueryRawEventsParams};
use metering::ingest::domain::{EventKind, RawEvent};
use metering::ingest::sinks::Sink;
use metering::ingest::sinks::clickhouse::ClickhouseSink;
use std::collections::HashMap;
use uuid::Uuid;

/// The single-node ingest path: events written straight to ClickHouse, deduplicated and voided as
/// the Kafka consumer does.
#[tokio::test]
async fn test_direct_sink_stores_dedups_and_voids() {
    helpers::init::logging();

    let metering_data = metering_it::shared::shared_metering().await;
    let config = metering_data.config(0, 0);
    let connector = ClickhouseConnector::init(
        &config.clickhouse,
        &config.consumer.tables,
        &config.kafka,
        vec![],
    )
    .await
    .expect("connector init");
    let sink = ClickhouseSink::start(&config.clickhouse, &config.consumer)
        .await
        .expect("sink start");

    let tenant_id = TenantId::from(Uuid::now_v7());
    let customer_id = CustomerId::from(Uuid::now_v7());
    let event = |id: &str, value: &str, kind: EventKind| {
        let at = Utc::now().naive_utc();
        RawEvent {
            id: id.to_string(),
            code: "api_calls".to_string(),
            customer_id,
            tenant_id,
            timestamp: at,
            ingested_at: at,
            properties: HashMap::from([("value".to_string(), value.to_string())]),
            keep_last: false,
            kind,
        }
    };

    let (first, retried) = tokio::join!(
        sink.send(
            vec![
                event("a", "1", EventKind::Event),
                event("b", "2", EventKind::Event)
            ],
            &[]
        ),
        sink.send(vec![event("a", "retried", EventKind::Event)], &[]),
    );
    assert!(first.expect("first request").is_empty());
    assert!(retried.expect("retried request").is_empty());
    let replayed = sink
        .send(vec![event("b", "replayed", EventKind::Event)], &[])
        .await
        .expect("replayed request");
    assert!(replayed.is_empty());

    let listing = || QueryRawEventsParams {
        tenant_id,
        from: Utc::now() - Duration::days(1),
        to: Some(Utc::now() + Duration::minutes(1)),
        limit: 10,
        offset: 0,
        search: None,
        event_codes: vec![],
        customer_ids: vec![],
        filters: vec![],
        sort_order: EventSortOrder::IngestedDesc,
        after: None,
        keep_last_events: false,
    };
    let mut stored: Vec<_> = connector
        .query_raw_events(listing())
        .await
        .expect("listing")
        .events
        .into_iter()
        .map(|e| (e.id, e.properties["value"].clone()))
        .collect();
    stored.sort();
    assert_eq!(
        stored,
        [
            ("a".to_string(), "1".to_string()),
            ("b".to_string(), "2".to_string())
        ]
    );

    let voided = sink
        .send(vec![event("b", "", EventKind::Void)], &[])
        .await
        .expect("void");
    assert!(voided.is_empty());
    let ids: Vec<_> = connector
        .query_raw_events(listing())
        .await
        .expect("listing")
        .events
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["a"]);
}
