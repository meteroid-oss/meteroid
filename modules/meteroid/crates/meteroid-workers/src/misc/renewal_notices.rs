//! Sends the renewal notices due (R-157, R-161), hourly: term renewals everywhere, the other
//! renewals for tenants whose plan opens the retention gate.
use common_domain::ids::{OrganizationId, TenantId};
use distributed_lock::LeaderElection;
use meteroid_app::features::{Entitlements, gates, tenant_gate_open};
use meteroid_store::Store;
use meteroid_store::services::renewals::{self, RetentionGate};
use std::sync::Arc;
use std::time::Duration;

const INTERVAL_SECS: u64 = 3600;

struct Gate(Arc<dyn Entitlements>);

#[async_trait::async_trait]
impl RetentionGate for Gate {
    async fn open(&self, tenant_id: TenantId, organization_id: OrganizationId) -> bool {
        tenant_gate_open(
            self.0.as_ref(),
            organization_id,
            tenant_id,
            gates::RETENTION,
        )
        .await
    }
}

/// One replica sweeps: the leader.
pub async fn run_renewal_notices_worker(
    store: Arc<Store>,
    entitlements: Arc<dyn Entitlements>,
    elector: Arc<dyn LeaderElection>,
) {
    let gate = Gate(entitlements);
    loop {
        match elector.try_acquire().await {
            Ok(Some(guard)) => {
                sweep(&store, &gate).await;
                guard.release().await;
            }
            Ok(None) => {}
            Err(e) => log::error!("Renewal notices: leader-lock acquisition failed: {e}"),
        }
        let jitter = Duration::from_secs(rand::random::<u64>() % 300);
        tokio::time::sleep(Duration::from_secs(INTERVAL_SECS) + jitter).await;
    }
}

/// One sweep at billing's present.
pub async fn run_once(store: &Store, entitlements: Arc<dyn Entitlements>) {
    sweep(store, &Gate(entitlements)).await;
}

async fn sweep(store: &Store, gate: &Gate) {
    let today = common_clock::now().date_naive();
    match renewals::sweep(store, gate, today).await {
        Ok(report) if report.team + report.customer == 0 => {}
        Ok(report) => log::info!(
            "Renewal notices: {} to the team, {} to customers",
            report.team,
            report.customer
        ),
        Err(err) => log::error!("Renewal notices failed: {err:?}"),
    }
}
