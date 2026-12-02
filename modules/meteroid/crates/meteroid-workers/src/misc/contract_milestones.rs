//! Bills the contract milestones whose date has come (R-197), hourly.
use meteroid_store::Services;
use std::sync::Arc;
use std::time::Duration;

const INTERVAL_SECS: u64 = 3600;

pub async fn run_contract_milestones_worker(services: Arc<Services>) {
    loop {
        run_once(&services).await;
        let jitter = Duration::from_secs(rand::random::<u64>() % 300);
        tokio::time::sleep(Duration::from_secs(INTERVAL_SECS) + jitter).await;
    }
}

pub async fn run_once(services: &Services) {
    match services
        .bill_due_milestones(common_clock::now().date_naive())
        .await
    {
        Ok(0) => {}
        Ok(billed) => log::info!("Contract milestones: {billed} billed"),
        Err(err) => log::error!("Contract milestones failed: {err:?}"),
    }
}
