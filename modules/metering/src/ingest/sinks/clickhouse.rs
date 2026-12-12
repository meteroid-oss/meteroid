//! Writes events straight to ClickHouse, without Kafka: for a single-node install. A request is
//! acknowledged once its batch is stored, and one writer stores the batches in arrival order.

use crate::config::{ClickhouseConfig, ConsumerConfig};
use crate::ingest::consumer::{self, BATCH_MAX_ROWS, InsertBudget};
use crate::ingest::domain::{EventKind, RawEvent};
use crate::ingest::errors::IngestError;
use crate::ingest::metrics::{INGEST_BATCH_SIZE, INGESTED_EVENTS_TOTAL};
use crate::ingest::sinks::{FailedRecord, Sink};
use clickhouse::Client;
use opentelemetry::KeyValue;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{self, Instant};
use tonic::async_trait;

/// Bounds how long a request waits on a failing ClickHouse before it is told to retry.
const WRITE_BUDGET: Duration = Duration::from_secs(10);
const QUEUED_REQUESTS: usize = 256;

struct Pending {
    events: Vec<RawEvent>,
    stored: oneshot::Sender<bool>,
}

pub struct ClickhouseSink {
    queue: mpsc::Sender<Pending>,
}

impl ClickhouseSink {
    /// Call once the metering migrations have run.
    pub async fn start(
        clickhouse: &ClickhouseConfig,
        consumer: &ConsumerConfig,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let client = consumer::connect(clickhouse, consumer).await?;
        let (queue, pending) = mpsc::channel(QUEUED_REQUESTS);
        tokio::spawn(write(
            client,
            clickhouse.cluster_name.clone(),
            consumer.clone(),
            pending,
        ));
        Ok(ClickhouseSink { queue })
    }
}

/// Fills a batch from the queued requests for `flush_interval_ms`, or until it is full.
async fn write(
    client: Client,
    cluster: String,
    config: ConsumerConfig,
    mut queue: mpsc::Receiver<Pending>,
) {
    let linger = Duration::from_millis(config.flush_interval_ms.max(1));
    while let Some(first) = queue.recv().await {
        let deadline = Instant::now() + linger;
        let mut rows = first.events.len();
        let mut waiting = vec![first];
        while rows < BATCH_MAX_ROWS {
            match time::timeout_at(deadline, queue.recv()).await {
                Ok(Some(pending)) => {
                    rows += pending.events.len();
                    waiting.push(pending);
                }
                _ => break,
            }
        }

        let (changes, events): (Vec<RawEvent>, Vec<RawEvent>) = waiting
            .iter_mut()
            .flat_map(|pending| std::mem::take(&mut pending.events))
            .partition(|event| event.kind != EventKind::Event);
        let mut budget = InsertBudget::within(&config, WRITE_BUDGET);
        let stored = consumer::store(&client, &cluster, &config, events, &changes, &mut budget)
            .await
            .inspect_err(|e| log::error!("Could not store {rows} events in ClickHouse: {e:?}"))
            .is_ok();
        for pending in waiting {
            let _ = pending.stored.send(stored);
        }
    }
}

#[async_trait]
impl Sink for ClickhouseSink {
    async fn send(
        &self,
        events: Vec<RawEvent>,
        attributes: &[KeyValue],
    ) -> Result<Vec<FailedRecord>, IngestError> {
        INGEST_BATCH_SIZE.record(events.len() as u64, attributes);
        let (stored, reply) = oneshot::channel();
        self.queue
            .send(Pending {
                events: events.clone(),
                stored,
            })
            .await
            .map_err(|_| IngestError::RetryableSinkError)?;

        if reply.await.unwrap_or(false) {
            let ingested = events.iter().filter(|e| e.kind == EventKind::Event).count();
            INGESTED_EVENTS_TOTAL.add(ingested as u64, attributes);
            Ok(vec![])
        } else {
            Ok(events
                .into_iter()
                .map(|event| FailedRecord {
                    event,
                    error: IngestError::RetryableSinkError,
                })
                .collect())
        }
    }
}
