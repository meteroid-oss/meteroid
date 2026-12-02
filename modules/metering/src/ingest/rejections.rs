use crate::config::ClickhouseConfig;
use crate::domain::RejectionReason;
use chrono::{DateTime, Utc};
use clickhouse::{Client, Row};
use common_domain::ids::TenantId;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use uuid::Uuid;

/// Written by the ingest plane; read through the `rejected_events` Distributed table.
pub const REJECTED_EVENTS_LOCAL_TABLE: &str = "rejected_events_local";
pub const REJECTED_EVENTS_TABLE: &str = "rejected_events";

const FLUSH_INTERVAL: Duration = Duration::from_secs(10);
/// clickhouse-rs sets no request timeout.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// A flush interval holds a few keys per active tenant; this only bounds a runaway.
const MAX_PENDING_KEYS: usize = 100_000;

type Key = (TenantId, DateTime<Utc>, RejectionReason);

/// Rejected events per tenant, hour and reason, held until the next flush.
#[derive(Default)]
pub struct RejectionCounter {
    pending: Mutex<HashMap<Key, u64>>,
}

impl RejectionCounter {
    pub fn record(
        &self,
        tenant_id: TenantId,
        at: DateTime<Utc>,
        reasons: impl IntoIterator<Item = RejectionReason>,
    ) {
        // Most requests refuse nothing: they never take the lock.
        let mut reasons = reasons.into_iter().peekable();
        if reasons.peek().is_none() {
            return;
        }
        let hour = hour_of(at);
        let mut dropped = 0u64;
        {
            // A panic under the lock leaves at worst a partial count behind.
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            for reason in reasons {
                let key = (tenant_id, hour, reason);
                if let Some(count) = pending.get_mut(&key) {
                    *count += 1;
                } else if pending.len() < MAX_PENDING_KEYS {
                    pending.insert(key, 1);
                } else {
                    dropped += 1;
                }
            }
        }
        if dropped > 0 {
            log::warn!("Dropped {dropped} rejected-event counts of {tenant_id}: too many pending");
        }
    }

    pub(crate) fn take(&self) -> HashMap<Key, u64> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn hour_of(at: DateTime<Utc>) -> DateTime<Utc> {
    let seconds = at.timestamp();
    DateTime::from_timestamp(seconds - seconds.rem_euclid(3600), 0).unwrap_or(at)
}

#[derive(Debug, Serialize, Row)]
struct RejectedEventsRow {
    #[serde(with = "clickhouse::serde::uuid")]
    tenant_id: Uuid,
    #[serde(with = "clickhouse::serde::chrono::datetime")]
    hour: DateTime<Utc>,
    reason: String,
    count: u64,
}

pub struct RejectionWriter {
    client: Client,
}

impl RejectionWriter {
    pub fn new(config: &ClickhouseConfig) -> Self {
        let client = Client::default()
            .with_url(&config.http_address)
            .with_user(&config.username)
            .with_password(&config.password)
            .with_database(&config.database)
            // Replicated tables drop a block identical to a recent one, and two flushes can
            // carry the same counts.
            .with_setting("insert_deduplicate", "0");
        RejectionWriter { client }
    }

    async fn write(&self, rows: &[RejectedEventsRow]) -> Result<(), clickhouse::error::Error> {
        let mut insert = self
            .client
            .insert::<RejectedEventsRow>(REJECTED_EVENTS_LOCAL_TABLE)
            .await?;
        for row in rows {
            insert.write(row).await?;
        }
        insert.end().await
    }
}

/// Counts are dropped, never retried, when ClickHouse cannot take them.
async fn flush(counter: &RejectionCounter, writer: &RejectionWriter) {
    let pending = counter.take();
    if pending.is_empty() {
        return;
    }
    let rows: Vec<RejectedEventsRow> = pending
        .into_iter()
        .map(|((tenant_id, hour, reason), count)| RejectedEventsRow {
            tenant_id: *tenant_id,
            hour,
            reason: reason.as_str().to_string(),
            count,
        })
        .collect();
    let events: u64 = rows.iter().map(|row| row.count).sum();
    match tokio::time::timeout(WRITE_TIMEOUT, writer.write(&rows)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => log::warn!("Dropped the counts of {events} rejected events: {e}"),
        Err(_) => log::warn!(
            "Dropped the counts of {events} rejected events: no answer within {WRITE_TIMEOUT:?}"
        ),
    }
}

/// Flushes the counter on an interval, and a last time when shut down or dropped.
pub struct RejectionFlusher {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl RejectionFlusher {
    pub fn spawn(counter: Arc<RejectionCounter>, writer: RejectionWriter) -> Self {
        let (stop, mut stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let mut interval = tokio::time::interval(FLUSH_INTERVAL);
            interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
            interval.tick().await;
            loop {
                tokio::select! {
                    _ = interval.tick() => flush(&counter, &writer).await,
                    // Sent, or the flusher dropped.
                    _ = &mut stopped => break,
                }
            }
            flush(&counter, &writer).await;
        });
        RejectionFlusher { stop, task }
    }

    /// Returns once the last counts are written or dropped.
    pub async fn shutdown(self) {
        let RejectionFlusher { stop, task } = self;
        drop(stop);
        if let Err(e) = task.await {
            log::warn!("The rejected-event flusher did not finish: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn counts_add_up_per_tenant_hour_and_reason() {
        let counter = RejectionCounter::default();
        let tenant = TenantId::from(Uuid::from_u128(1));
        let other = TenantId::from(Uuid::from_u128(2));
        let at = |minute| Utc.with_ymd_and_hms(2026, 12, 1, 10, minute, 7).unwrap();

        counter.record(
            tenant,
            at(5),
            [
                RejectionReason::UnknownCustomer,
                RejectionReason::UnknownCustomer,
                RejectionReason::InvalidTimestamp,
            ],
        );
        counter.record(tenant, at(59), [RejectionReason::UnknownCustomer]);
        counter.record(other, at(0), [RejectionReason::UnknownCustomer]);

        let hour = Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap();
        let pending = counter.take();
        assert_eq!(pending.len(), 3);
        assert_eq!(
            pending[&(tenant, hour, RejectionReason::UnknownCustomer)],
            3
        );
        assert_eq!(
            pending[&(tenant, hour, RejectionReason::InvalidTimestamp)],
            1
        );
        assert_eq!(pending[&(other, hour, RejectionReason::UnknownCustomer)], 1);
        assert!(counter.take().is_empty());
    }

    #[test]
    fn reasons_round_trip_and_unknown_ones_read_as_other() {
        for reason in [
            RejectionReason::UnknownCustomer,
            RejectionReason::InvalidTimestamp,
            RejectionReason::InvalidEvent,
            RejectionReason::Other,
        ] {
            assert_eq!(RejectionReason::from_stored(reason.as_str()), reason);
        }
        assert_eq!(
            RejectionReason::from_stored("too_many_properties"),
            RejectionReason::Other
        );
    }
}
