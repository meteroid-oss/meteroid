use meteroid_store::Store;
use meteroid_store::repositories::quotes::QuotesInterface;
use std::sync::Arc;
use std::time::Duration;

const INTERVAL_SECS: u64 = 3600;
const BATCH: i64 = 500;

/// Expires the pending quotes past their expiry date: they can no longer be signed.
pub async fn run_quote_expiry_worker(store: Arc<Store>) {
    loop {
        let jitter = Duration::from_secs(rand::random::<u64>() % 300);
        run_once(&store).await;
        tokio::time::sleep(Duration::from_secs(INTERVAL_SECS) + jitter).await;
    }
}

pub async fn run_once(store: &Store) {
    loop {
        match store.expire_overdue_quotes(BATCH).await {
            Ok(0) => break,
            Ok(expired) => {
                log::info!("Quote expiry: expired {expired} quotes");
                if expired < BATCH as usize {
                    break;
                }
            }
            Err(err) => {
                log::error!("Quote expiry failed: {err:?}");
                break;
            }
        }
    }
}
