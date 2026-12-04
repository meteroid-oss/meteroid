//! Tenant rows are cached in each process. A trigger on `tenant` notifies every change on
//! [`CHANNEL`], and each process listens, so a change made by one replica reaches them all.
//! The listener holds a session-level `LISTEN`: `DATABASE_URL` must reach PostgreSQL directly
//! or through a session pool, never a PgBouncer transaction pool (changes would only age out).

use std::time::Duration;

use common_domain::ids::TenantId;
use futures::StreamExt;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_postgres::AsyncMessage;

use crate::Store;

pub const CHANNEL: &str = "meteroid_tenant_changed";
/// API keys change far more often than tenants: on their own channel, a key change forgets the
/// keys' cache only, not every replica's tenant caches.
pub const API_TOKEN_CHANNEL: &str = "meteroid_api_token_changed";
/// The instance's stored license changed: every process reloads it at once.
pub const LICENSE_CHANNEL: &str = "meteroid_license_changed";

/// `None`: any tenant may have changed (the listener reconnected and may have missed some).
pub type TenantChange = Option<TenantId>;

pub fn channel() -> broadcast::Sender<TenantChange> {
    broadcast::channel(256).0
}

impl Store {
    /// Changes to forget in caches outside the store, such as the REST API keys'.
    pub fn subscribe_tenant_changes(&self) -> broadcast::Receiver<TenantChange> {
        self.tenant_changes.subscribe()
    }

    pub async fn forget_tenant(&self, change: TenantChange) {
        // Slugs are keyed by name, not by tenant: any change may have moved one.
        self.slug_ids.clear();
        match change {
            Some(tenant_id) => {
                self.invalidate_tenant_cache(&tenant_id);
                self.invalidate_reporting_currency_cache(&tenant_id);
                self.keep_last_events.invalidate(&tenant_id);
            }
            None => {
                self.tenant_cache.clear();
                self.reporting_currency_cache.clear();
                self.keep_last_events.clear();
            }
        }
        let _ = self.tenant_changes.send(change);
    }

    /// The stored license changed, or may have while the listener was away.
    pub fn subscribe_license_changes(&self) -> broadcast::Receiver<()> {
        self.license_changes.subscribe()
    }

    /// An API key of the tenant changed: the REST API keys' cache forgets it.
    pub fn forget_api_tokens(&self, change: TenantChange) {
        let _ = self.tenant_changes.send(change);
    }
}

/// Listens for the process's lifetime, reconnecting with a capped backoff.
pub fn spawn_listener(store: Store) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = Duration::from_millis(500);
        loop {
            match listen(&store).await {
                Ok(()) => backoff = Duration::from_millis(500),
                Err(e) => log::warn!("Tenant change listener: {e}; retrying in {backoff:?}"),
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    })
}

/// Returns when the connection ends.
async fn listen(store: &Store) -> Result<(), tokio_postgres::Error> {
    let (client, mut connection) =
        tokio_postgres::connect(&store.database_url, crate::store::tls_connector()).await?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let pump = tokio::spawn(async move {
        let mut messages = futures::stream::poll_fn(move |cx| connection.poll_message(cx));
        while let Some(Ok(message)) = messages.next().await {
            if let AsyncMessage::Notification(n) = message
                && tx
                    .send((n.channel().to_string(), n.payload().to_string()))
                    .is_err()
            {
                break;
            }
        }
    });
    client
        .batch_execute(&format!(
            "LISTEN {CHANNEL}; LISTEN {API_TOKEN_CHANNEL}; LISTEN {LICENSE_CHANNEL}"
        ))
        .await?;
    store.forget_tenant(None).await;
    let _ = store.license_changes.send(());
    while let Some((channel, payload)) = rx.recv().await {
        let change = uuid::Uuid::parse_str(&payload).ok().map(TenantId::from);
        if channel == LICENSE_CHANNEL {
            let _ = store.license_changes.send(());
        } else if channel == API_TOKEN_CHANNEL {
            store.forget_api_tokens(change);
        } else {
            store.forget_tenant(change).await;
        }
    }
    pump.abort();
    drop(client);
    Ok(())
}
