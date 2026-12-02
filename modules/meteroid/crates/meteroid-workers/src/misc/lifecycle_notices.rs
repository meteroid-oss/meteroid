//! Publishes the notices of overrides ending (R-148), of trials ending (R-158) and of offer grants
//! whose window ended (R-178), hourly.
use distributed_lock::LeaderElection;
use meteroid_store::Store;
use meteroid_store::services::{grant_notices, override_notices, trial_notices};
use std::sync::Arc;
use std::time::Duration;

const INTERVAL_SECS: u64 = 3600;

/// One replica sweeps: the leader.
pub async fn run_lifecycle_notices_worker(store: Arc<Store>, elector: Arc<dyn LeaderElection>) {
    loop {
        match elector.try_acquire().await {
            Ok(Some(guard)) => {
                sweep(&store).await;
                guard.release().await;
            }
            Ok(None) => {}
            Err(e) => log::error!("Lifecycle notices: leader-lock acquisition failed: {e}"),
        }
        let jitter = Duration::from_secs(rand::random::<u64>() % 300);
        tokio::time::sleep(Duration::from_secs(INTERVAL_SECS) + jitter).await;
    }
}

pub async fn sweep(store: &Store) {
    let now = common_clock::now();
    match override_notices::notify_override_endings(store, now).await {
        Ok((0, 0)) => {}
        Ok((ending, ended)) => {
            log::info!("Override notices: {ending} ending soon, {ended} ended")
        }
        Err(err) => log::error!("Override notices failed: {err:?}"),
    }
    match trial_notices::notify_trial_endings(store, now).await {
        Ok(0) => {}
        Ok(noticed) => log::info!("Trial ending notices: {noticed} published"),
        Err(err) => log::error!("Trial ending notices failed: {err:?}"),
    }
    match grant_notices::notify_grant_windows_ended(store, now).await {
        Ok(0) => {}
        Ok(ended) => log::info!("Grant notices: {ended} windows ended"),
        Err(err) => log::error!("Grant notices failed: {err:?}"),
    }
}
