use super::{Archive, ArchiveError, ArchivedRecord};
use crate::config::{ArchiveConfig, KafkaConfig};
use kafka::consumer::{RebalanceFlag, create_kafka_consumer_with_context};
use rdkafka::consumer::{CommitMode, Consumer};
use rdkafka::message::{BorrowedMessage, Message};
use rdkafka::{Offset, TopicPartitionList};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time;

/// Its own group: the archive keeps the topic's every record, whatever the ClickHouse consumer
/// drops, and lags or fails on its own.
pub const CONSUMER_GROUP_ID: &str = "s3-events-archive";
const RESTART_DELAY: Duration = Duration::from_secs(5);
const METADATA_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn run(kafka_config: &KafkaConfig, config: &ArchiveConfig, archive: Archive) {
    loop {
        if let Err(e) = run_inner(kafka_config, config, &archive).await {
            log::error!(
                "Events archive error, restarting in {}s: {e:?}",
                RESTART_DELAY.as_secs()
            );
            time::sleep(RESTART_DELAY).await;
        }
    }
}

#[derive(Default)]
struct Batch {
    partitions: BTreeMap<i32, Vec<ArchivedRecord>>,
    bytes: usize,
}

impl Batch {
    fn push(&mut self, message: &BorrowedMessage<'_>) {
        let text = |bytes: Option<&[u8]>| bytes.map(|b| String::from_utf8_lossy(b).into_owned());
        let record = ArchivedRecord {
            partition: message.partition(),
            offset: message.offset(),
            timestamp: message.timestamp().to_millis().unwrap_or_default(),
            key: text(message.key()),
            payload: text(message.payload()),
        };
        self.bytes += message.payload_len() + message.key().map_or(0, <[u8]>::len);
        self.partitions
            .entry(record.partition)
            .or_default()
            .push(record);
    }
}

async fn run_inner(
    kafka_config: &KafkaConfig,
    config: &ArchiveConfig,
    archive: &Archive,
) -> Result<(), ArchiveError> {
    let topic = kafka_config.kafka_raw_topic.as_str();
    let flag = RebalanceFlag::default();
    let rebalanced = flag.raised();
    let consumer = create_kafka_consumer_with_context(
        &kafka_config.kafka_connection,
        &[topic],
        CONSUMER_GROUP_ID,
        flag,
    );
    let cluster = consumer
        .client()
        .fetch_cluster_id(METADATA_TIMEOUT)
        .ok_or(ArchiveError::NoClusterId)?;
    let cluster = cluster.as_str();
    let max_bytes = config.max_batch_mib * 1024 * 1024;
    let mut batch = Batch::default();
    let mut interval = time::interval(Duration::from_secs(config.flush_seconds.max(1)));
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Delay);

    let commit = |offsets: TopicPartitionList| consumer.commit(&offsets, CommitMode::Sync);

    loop {
        tokio::select! {
            message = consumer.recv() => {
                let message = message?;
                if rebalanced.swap(false, Ordering::SeqCst) {
                    batch = Batch::default();
                }
                batch.push(&message);
                drop(message);
                if batch.bytes >= max_bytes {
                    flush(archive, topic, cluster, std::mem::take(&mut batch), commit).await?;
                }
            }
            _ = interval.tick() => {
                if rebalanced.swap(false, Ordering::SeqCst) {
                    batch = Batch::default();
                } else {
                    flush(archive, topic, cluster, std::mem::take(&mut batch), commit).await?;
                }
            }
        }
    }
}

/// Offsets are committed once every partition's object is stored: a failure re-reads the batch,
/// whose objects then overlap the ones already stored, which a replay skips by offset.
async fn flush(
    archive: &Archive,
    topic: &str,
    cluster: &str,
    batch: Batch,
    commit: impl FnOnce(TopicPartitionList) -> Result<(), rdkafka::error::KafkaError>,
) -> Result<(), ArchiveError> {
    if batch.partitions.is_empty() {
        return Ok(());
    }
    let mut offsets = TopicPartitionList::new();
    let mut count = 0;
    for (partition, records) in &batch.partitions {
        archive.put(topic, cluster, records).await?;
        let last = records.last().expect("a partition holds a record").offset;
        offsets.add_partition_offset(topic, *partition, Offset::Offset(last + 1))?;
        count += records.len();
    }
    commit(offsets)?;
    log::info!(
        "Archived {count} records of {} partitions",
        batch.partitions.len()
    );
    Ok(())
}
