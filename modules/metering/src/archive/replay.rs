//! Produces archived records back into the raw topic, so the consumer applies them as it did the
//! first time: first-wins dedup, then amends and voids in order (ADR-0011, ADR-0012).

use super::{Archive, ArchiveError, ArchivedRecord, ObjectName};
use chrono::{DateTime, Days, Utc};
use common_domain::timezone::Timezone;
use object_store::path::Path;
use rdkafka::error::{KafkaError, RDKafkaErrorCode};
use rdkafka::producer::{DeliveryFuture, FutureProducer, FutureRecord};
use std::collections::{BTreeMap, VecDeque};

/// Records whose Kafka timestamp is in `[since, until)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub since: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

impl Window {
    fn contains(&self, record: &ArchivedRecord) -> bool {
        (self.since.timestamp_millis()..self.until.timestamp_millis()).contains(&record.timestamp)
    }
}

/// One cluster's partition, its objects in offset order.
#[derive(Debug, PartialEq)]
pub struct Run {
    pub cluster: String,
    pub partition: i32,
    pub objects: Vec<Path>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    pub produced: u64,
    /// Repeated by an object that overlaps an earlier one (a batch archived again after a crash).
    pub repeated: u64,
    pub outside_window: u64,
}

#[async_trait::async_trait]
pub trait RecordSink {
    async fn send(&mut self, record: &ArchivedRecord) -> Result<(), ArchiveError>;
    async fn flush(&mut self) -> Result<(), ArchiveError>;
}

/// Runs in replay order: clusters by their first record (a rebuilt Kafka's records come after the
/// lost one's), then partitions. A day either side of the window catches objects whose first
/// record falls outside it.
pub async fn plan(
    archive: &Archive,
    topic: &str,
    window: Window,
) -> Result<Vec<Run>, ArchiveError> {
    // The archive's day prefixes are UTC days.
    let first = Timezone::UTC.day_of(window.since) - Days::new(1);
    let last = Timezone::UTC.day_of(window.until) + Days::new(1);
    let mut runs: BTreeMap<(String, i32), Vec<(ObjectName, Path)>> = BTreeMap::new();
    for day in first.iter_days().take_while(|day| *day <= last) {
        for (name, path) in archive.list_day(topic, day).await? {
            runs.entry((name.cluster.clone(), name.partition))
                .or_default()
                .push((name, path));
        }
    }

    let mut clusters: BTreeMap<String, i64> = BTreeMap::new();
    for ((cluster, _), objects) in &mut runs {
        objects.sort_by_key(|(name, _)| (name.first_offset, name.last_offset));
        let start = first_timestamp(archive, &objects[0].1).await?;
        let entry = clusters.entry(cluster.clone()).or_insert(start);
        *entry = (*entry).min(start);
    }

    let mut ordered: Vec<Run> = runs
        .into_iter()
        .map(|((cluster, partition), objects)| Run {
            cluster,
            partition,
            objects: objects.into_iter().map(|(_, path)| path).collect(),
        })
        .collect();
    ordered.sort_by_key(|run| (clusters[&run.cluster], run.cluster.clone(), run.partition));
    Ok(ordered)
}

async fn first_timestamp(archive: &Archive, path: &Path) -> Result<i64, ArchiveError> {
    Ok(archive
        .get(path)
        .await?
        .first()
        .map_or(i64::MAX, |record| record.timestamp))
}

pub async fn replay(
    archive: &Archive,
    runs: &[Run],
    window: Window,
    sink: &mut (dyn RecordSink + Send),
) -> Result<Summary, ArchiveError> {
    let mut summary = Summary::default();
    for run in runs {
        let mut next = i64::MIN;
        for path in &run.objects {
            for record in archive.get(path).await? {
                if record.offset < next {
                    summary.repeated += 1;
                    continue;
                }
                next = record.offset + 1;
                if !window.contains(&record) {
                    summary.outside_window += 1;
                    continue;
                }
                sink.send(&record).await?;
                summary.produced += 1;
            }
        }
        log::info!(
            "Replayed cluster {} partition {} ({} objects)",
            run.cluster,
            run.partition,
            run.objects.len()
        );
    }
    sink.flush().await?;
    Ok(summary)
}

/// Bounded in flight; the producer is idempotent, so one key's records stay in order.
const MAX_IN_FLIGHT: usize = 10_000;

pub struct KafkaSink {
    producer: FutureProducer,
    topic: String,
    in_flight: VecDeque<DeliveryFuture>,
}

impl KafkaSink {
    pub fn new(producer: FutureProducer, topic: String) -> Self {
        KafkaSink {
            producer,
            topic,
            in_flight: VecDeque::new(),
        }
    }

    async fn settle_oldest(&mut self) -> Result<(), ArchiveError> {
        let Some(delivery) = self.in_flight.pop_front() else {
            return Ok(());
        };
        match delivery.await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err((error, _))) => Err(error.into()),
            Err(_) => Err(KafkaError::Canceled.into()),
        }
    }
}

#[async_trait::async_trait]
impl RecordSink for KafkaSink {
    async fn send(&mut self, record: &ArchivedRecord) -> Result<(), ArchiveError> {
        if self.in_flight.len() >= MAX_IN_FLIGHT {
            self.settle_oldest().await?;
        }
        loop {
            let mut message = FutureRecord::<str, str>::to(&self.topic);
            if let Some(key) = &record.key {
                message = message.key(key);
            }
            if let Some(payload) = &record.payload {
                message = message.payload(payload);
            }
            match self.producer.send_result(message) {
                Ok(delivery) => {
                    self.in_flight.push_back(delivery);
                    return Ok(());
                }
                Err((KafkaError::MessageProduction(RDKafkaErrorCode::QueueFull), _))
                    if !self.in_flight.is_empty() =>
                {
                    self.settle_oldest().await?
                }
                Err((error, _)) => return Err(error.into()),
            }
        }
    }

    async fn flush(&mut self) -> Result<(), ArchiveError> {
        while !self.in_flight.is_empty() {
            self.settle_oldest().await?;
        }
        Ok(())
    }
}

/// Counts what a replay would produce.
#[derive(Default)]
pub struct DryRun {
    pub per_partition: BTreeMap<i32, u64>,
}

#[async_trait::async_trait]
impl RecordSink for DryRun {
    async fn send(&mut self, record: &ArchivedRecord) -> Result<(), ArchiveError> {
        *self.per_partition.entry(record.partition).or_default() += 1;
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), ArchiveError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::record;
    use chrono::TimeZone;

    #[derive(Default)]
    struct Collect(Vec<(i32, i64)>);

    #[async_trait::async_trait]
    impl RecordSink for Collect {
        async fn send(&mut self, record: &ArchivedRecord) -> Result<(), ArchiveError> {
            self.0.push((record.partition, record.offset));
            Ok(())
        }
        async fn flush(&mut self) -> Result<(), ArchiveError> {
            Ok(())
        }
    }

    fn at(hour: u32) -> i64 {
        Utc.with_ymd_and_hms(2026, 11, 25, hour, 0, 0)
            .unwrap()
            .timestamp_millis()
    }

    fn records(
        partition: i32,
        offsets: std::ops::RangeInclusive<i64>,
        hour: u32,
    ) -> Vec<ArchivedRecord> {
        offsets
            .map(|offset| record(partition, offset, at(hour)))
            .collect()
    }

    fn window(from: u32, to: u32) -> Window {
        Window {
            since: Utc.timestamp_millis_opt(at(from)).unwrap(),
            until: Utc.timestamp_millis_opt(at(to)).unwrap(),
        }
    }

    async fn run(archive: &Archive, window: Window) -> (Vec<(i32, i64)>, Summary) {
        let runs = plan(archive, "raw", window).await.unwrap();
        let mut sink = Collect::default();
        let summary = replay(archive, &runs, window, &mut sink).await.unwrap();
        (sink.0, summary)
    }

    #[tokio::test]
    async fn an_object_archived_again_after_a_crash_is_replayed_once() {
        let archive = Archive::in_memory();
        archive
            .put("raw", "c1", &records(0, 0..=4, 1))
            .await
            .unwrap();
        // The batch re-read from the committed offset 0 also holds newer records.
        archive
            .put("raw", "c1", &records(0, 0..=6, 1))
            .await
            .unwrap();
        archive
            .put("raw", "c1", &records(0, 7..=8, 2))
            .await
            .unwrap();

        let (produced, summary) = run(&archive, window(0, 3)).await;
        assert_eq!(produced, (0..=8).map(|o| (0, o)).collect::<Vec<_>>());
        assert_eq!(summary.repeated, 5);
    }

    #[tokio::test]
    async fn only_the_window_is_replayed() {
        let archive = Archive::in_memory();
        archive
            .put("raw", "c1", &records(1, 0..=1, 1))
            .await
            .unwrap();
        archive
            .put("raw", "c1", &records(1, 2..=3, 5))
            .await
            .unwrap();

        let (produced, summary) = run(&archive, window(2, 6)).await;
        assert_eq!(produced, vec![(1, 2), (1, 3)]);
        assert_eq!(summary.outside_window, 2);
    }

    #[tokio::test]
    async fn a_rebuilt_kafka_is_replayed_after_the_lost_one() {
        let archive = Archive::in_memory();
        // "a-new" sorts first by name, but its records are the later ones.
        archive
            .put("raw", "a-new", &records(0, 0..=1, 4))
            .await
            .unwrap();
        archive
            .put("raw", "z-old", &records(0, 0..=2, 1))
            .await
            .unwrap();
        archive
            .put("raw", "z-old", &records(1, 0..=0, 1))
            .await
            .unwrap();

        let runs = plan(&archive, "raw", window(0, 6)).await.unwrap();
        let order: Vec<_> = runs
            .iter()
            .map(|r| (r.cluster.as_str(), r.partition))
            .collect();
        assert_eq!(order, vec![("z-old", 0), ("z-old", 1), ("a-new", 0)]);

        let (produced, _) = run(&archive, window(0, 6)).await;
        assert_eq!(
            produced,
            vec![(0, 0), (0, 1), (0, 2), (1, 0), (0, 0), (0, 1)]
        );
    }
}
