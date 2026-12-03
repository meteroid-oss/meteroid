use crate::{helpers, metering_it};
use backon::Retryable;
use chrono::{Duration as ChronoDuration, Utc};
use kafka::config::KafkaConnectionConfig;
use metering::archive::replay::{self, DryRun, KafkaSink, Window};
use metering::archive::{Archive, writer};
use metering::config::{ArchiveConfig, KafkaConfig};
use rdkafka::ClientConfig;
use rdkafka::consumer::{Consumer, StreamConsumer};
use rdkafka::message::Message;
use rdkafka::producer::{FutureProducer, FutureRecord};
use std::collections::BTreeMap;
use std::time::Duration;

const TOPIC: &str = "archive-raw";
const REPLAY_TOPIC: &str = "archive-replayed";
const KEYS: usize = 7;
const PER_KEY: usize = 30;

fn kafka_config(port: u16, topic: &str) -> KafkaConfig {
    KafkaConfig {
        kafka_connection: KafkaConnectionConfig {
            bootstrap_servers: Some(format!("127.0.0.1:{port}")),
            security_protocol: None,
            sasl_mechanism: None,
            sasl_username: None,
            sasl_password: None,
        },
        kafka_internal_addr: String::new(),
        kafka_raw_topic: topic.to_string(),
        kafka_consumer_group: "clickhouse-events-raw".to_string(),
        kafka_producer_linger_ms: 5,
        kafka_producer_queue_mib: 64,
        kafka_message_timeout_ms: 20_000,
        kafka_compression_codec: "none".to_string(),
    }
}

fn window() -> Window {
    Window {
        since: Utc::now() - ChronoDuration::hours(1),
        until: Utc::now() + ChronoDuration::hours(1),
    }
}

/// Every key's payloads, in the order a consumer of `topic` reads them.
async fn read_per_key(port: u16, topic: &str, expected: usize) -> BTreeMap<String, Vec<String>> {
    let consumer: StreamConsumer = ClientConfig::new()
        .set("bootstrap.servers", format!("127.0.0.1:{port}"))
        .set("group.id", format!("read-{topic}"))
        .set("auto.offset.reset", "earliest")
        .create()
        .expect("consumer");
    consumer.subscribe(&[topic]).expect("subscribe");
    let mut per_key: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for _ in 0..expected {
        let message = tokio::time::timeout(Duration::from_secs(30), consumer.recv())
            .await
            .expect("a replayed record within 30s")
            .expect("a record");
        let text = |b: Option<&[u8]>| String::from_utf8(b.unwrap().to_vec()).unwrap();
        per_key
            .entry(text(message.key()))
            .or_default()
            .push(text(message.payload()));
    }
    per_key
}

#[tokio::test]
async fn test_events_archive_replays_each_key_in_order() {
    helpers::init::logging();
    let (_kafka, port) = metering_it::container::start_kafka()
        .await
        .expect("Could not start kafka");
    for topic in [TOPIC, REPLAY_TOPIC] {
        metering_it::kafka::create_topic(port, topic)
            .await
            .expect("Could not create topic");
    }

    let producer: FutureProducer = kafka_config(port, TOPIC)
        .to_client_config()
        .create()
        .unwrap();
    for i in 0..PER_KEY {
        for key in 0..KEYS {
            let (key, payload) = (
                format!("tenant:{key}"),
                format!(r#"{{"key":{key},"seq":{i}}}"#),
            );
            producer
                .send(
                    FutureRecord::to(TOPIC).key(&key).payload(&payload),
                    Duration::from_secs(10),
                )
                .await
                .expect("produced");
        }
    }

    let archive = Archive::in_memory();
    let config = ArchiveConfig {
        flush_seconds: 1,
        ..ArchiveConfig::disabled()
    };
    let archiver = {
        let (kafka, archive) = (kafka_config(port, TOPIC), archive.clone());
        tokio::spawn(async move { writer::run(&kafka, &config, archive).await })
    };

    let total = (KEYS * PER_KEY) as u64;
    let archived = || async {
        let runs = replay::plan(&archive, TOPIC, window()).await?;
        let summary = replay::replay(&archive, &runs, window(), &mut DryRun::default()).await?;
        if summary.produced == total {
            Ok(())
        } else {
            Err(anyhow::anyhow!("{} of {total} archived", summary.produced))
        }
    };
    archived
        .retry(
            backon::ConstantBuilder::default()
                .with_delay(Duration::from_millis(500))
                .with_max_times(60),
        )
        .await
        .expect("every record archived");
    archiver.abort();

    let runs = replay::plan(&archive, TOPIC, window()).await.unwrap();
    let replay_producer: FutureProducer = kafka_config(port, REPLAY_TOPIC)
        .to_client_config()
        .create()
        .unwrap();
    let mut sink = KafkaSink::new(replay_producer, REPLAY_TOPIC.to_string());
    let summary = replay::replay(&archive, &runs, window(), &mut sink)
        .await
        .unwrap();
    assert_eq!(summary.produced, total);

    let original = read_per_key(port, TOPIC, total as usize).await;
    let replayed = read_per_key(port, REPLAY_TOPIC, total as usize).await;
    assert_eq!(replayed.len(), KEYS);
    assert_eq!(replayed, original, "each key replays in its original order");
}
