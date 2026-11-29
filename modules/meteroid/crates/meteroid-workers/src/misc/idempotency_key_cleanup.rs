//! Retention of `api_idempotency_key` (ADR-0013 §3): the v2 middleware's replay records and their
//! write marks (`V2_PURGED_OPERATIONS`) are kept for 24 hours, the window a retry replays its
//! response in; afterwards the same key runs the request again, and the store's own keys (kept
//! forever, as v1's always were) replay the writes that derive an id from it (a payment, a credit
//! grant). Each run forgets one bounded batch per operation, oldest first.
use distributed_lock::LeaderElection;
use meteroid_store::Store;
use meteroid_store::repositories::{ApiIdempotentResponsesInterface, V2_PURGED_OPERATIONS};
use std::sync::Arc;
use std::time::Duration;

const RETENTION_HOURS: i64 = 24;
const CLEANUP_INTERVAL_SECS: u64 = 10 * 60;
/// At most this many keys per run: 144 runs a day keep up with ~720k writes a day.
const PURGE_BATCH: i64 = 5_000;

/// One retention pass: forgets at most `limit` keys of each v2 operation claimed before `cutoff`.
pub async fn purge_v2_idempotency_keys(
    store: &Store,
    cutoff: chrono::DateTime<chrono::Utc>,
    limit: i64,
) -> usize {
    let mut deleted = 0;
    for operation in V2_PURGED_OPERATIONS {
        match store
            .purge_api_idempotency_keys(operation, cutoff, limit)
            .await
        {
            Ok(count) => deleted += count,
            Err(err) => log::error!("Idempotency key cleanup of {operation} failed: {err:?}"),
        }
    }
    deleted
}

/// One replica purges, the leader: replicas would otherwise delete the same batch.
pub async fn run_idempotency_key_cleanup_worker(
    store: Arc<Store>,
    elector: Arc<dyn LeaderElection>,
) {
    loop {
        let jitter_duration = Duration::from_secs(rand::random::<u64>() % 60);

        match elector.try_acquire().await {
            Ok(Some(guard)) => {
                let cutoff = common_clock::wall() - chrono::Duration::hours(RETENTION_HOURS);
                match purge_v2_idempotency_keys(&store, cutoff, PURGE_BATCH).await {
                    0 => {}
                    deleted => log::info!(
                        "Idempotency key cleanup: deleted {deleted} keys older than {cutoff}"
                    ),
                }
                guard.release().await;
            }
            Ok(None) => {}
            Err(e) => log::error!("Idempotency key cleanup: leader-lock acquisition failed: {e}"),
        }

        tokio::time::sleep(Duration::from_secs(CLEANUP_INTERVAL_SECS) + jitter_duration).await;
    }
}
