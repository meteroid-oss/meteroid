//! Payment reminder sweeper: every cron tick the leader executes the due reminder steps and
//! enrols newly eligible invoices (`Services::run_payment_reminder_sweep`). Leader election
//! keeps the per-entity keyset scan on one replica; execution locks per invoice. Expiring-card
//! notices run on their own sweeper (`card_expiry_sweeper`).

use distributed_lock::LeaderElection;
use meteroid_app::config::ParsedCron;
use meteroid_store::Services;
use std::sync::Arc;

pub async fn run_payment_reminder_sweeper(
    services: Arc<Services>,
    elector: Arc<dyn LeaderElection>,
    schedule: ParsedCron,
) {
    super::run_scheduled("payment reminder sweeper", schedule, elector, move || {
        let services = services.clone();
        async move { run_once(&services).await }
    })
    .await;
}

pub async fn run_once(services: &Arc<Services>) -> meteroid_domain::StoreResult<()> {
    let now = common_clock::now().naive_utc();
    let stats = services.run_payment_reminder_sweep(now).await?;
    if stats.did_work() {
        log::info!(
            "Payment reminder sweep: {} executed, {} deferred, {} completed, {} ended, \
             {} enrolled, {} not enrolled, {} quarantined, {} entities skipped{}",
            stats.executed,
            stats.deferred,
            stats.completed,
            stats.ended,
            stats.enrolled,
            stats.not_enrolled,
            stats.quarantined,
            stats.entity_errors,
            if stats.truncated {
                " (budget hit, backlog continues next run)"
            } else {
                ""
            }
        );
    }
    Ok(())
}
