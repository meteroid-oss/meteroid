pub mod abandoned_purchase_cleanup;
pub mod card_expiry_sweeper;
pub mod checkout_session_cleanup;
pub mod contract_milestones;
pub mod credit_input_feed;
pub mod currency_rates_worker;
pub mod customer_credit;
pub mod entitlement_validity_scan;
pub mod hosted_payment_sweeper;
pub mod idempotency_key_cleanup;
pub mod instance_telemetry_worker;
pub mod lifecycle_notices;
pub mod payment_reminder_sweeper;
pub mod portal_token_cleanup;
pub mod quote_expiry;
pub mod reconciliation_worker;
pub mod renewal_notices;
pub mod tenant_deletion_cleanup;
pub mod vat_revalidation_worker;

pub use meteroid_app::workers::misc::{run_scheduled, sleep_until_next};

use meteroid_app::features::Entitlements;
use meteroid_store::{Services, Store};
use std::sync::Arc;

/// The hourly jobs that act on billing's date, run once at `common_clock::now()`: what a test
/// clock advance runs on each day it stops at, as the hours in between would have. A new hourly
/// job reading `common_clock::now()` belongs here.
pub async fn run_dated_jobs_once(
    store: &Arc<Store>,
    services: &Arc<Services>,
    entitlements: Arc<dyn Entitlements>,
) {
    lifecycle_notices::sweep(store).await;
    renewal_notices::run_once(store, entitlements).await;
    if let Err(err) = payment_reminder_sweeper::run_once(services).await {
        log::error!("Payment reminder sweep failed: {err:?}");
    }
    if let Err(err) = entitlement_validity_scan::run_once(store).await {
        log::error!("Entitlement validity scan failed: {err:?}");
    }
    contract_milestones::run_once(services).await;
    quote_expiry::run_once(store).await;
}
