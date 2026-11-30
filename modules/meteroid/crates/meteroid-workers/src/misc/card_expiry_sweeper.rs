//! Expiring-card notices: once a day the leader tells customers whose card expires soon
//! (`Services::run_card_expiry_sweep`), on a switch and schedule of their own, so turning
//! payment reminders off, or a failing reminder sweep, never holds them back.

use distributed_lock::LeaderElection;
use meteroid_app::config::ParsedCron;
use meteroid_store::Services;
use std::sync::Arc;

pub async fn run_card_expiry_sweeper(
    services: Arc<Services>,
    elector: Arc<dyn LeaderElection>,
    schedule: ParsedCron,
) {
    super::run_scheduled("card expiry sweeper", schedule, elector, move || {
        let services = services.clone();
        async move { run_once(&services).await }
    })
    .await;
}

async fn run_once(services: &Arc<Services>) -> meteroid_domain::StoreResult<()> {
    let told = services
        .run_card_expiry_sweep(common_clock::now().naive_utc())
        .await?;
    if told > 0 {
        log::info!("Card expiry sweep: {told} customers told their card expires soon");
    }
    Ok(())
}
