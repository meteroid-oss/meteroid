//! Trial-specific tests.
//!
//! Tests for:
//! - Effective plan resolution during trial
//! - Trial end transitions
//! - Free vs Paid trial behavior

use chrono::NaiveDate;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, SubscriptionAssertExt, TestEnv, subscription, test_env};
use common_domain::timezone::UtcDay;
use diesel_models::enums::SubscriptionStatusEnum;
use meteroid_domain::subscription_trial::EffectivePlanSource;

// =============================================================================
// EFFECTIVE PLAN RESOLUTION TESTS
// =============================================================================

/// During trial with trialing_plan configured: effective plan = trialing_plan
#[rstest]
#[tokio::test]
async fn test_trial_uses_trialing_plan_when_configured(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // PLAN_VERSION_PRO_WITH_TRIAL_ID has trialing_plan_id pointing to Enterprise
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PRO_WITH_TRIAL_ID)
        .on_start()
        .trial_days(7)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // Resolve effective plan - should be Enterprise (trialing plan)
    let mut conn = env.conn().await;
    let effective_plan = env
        .services()
        .get_subscription_effective_plan(&mut conn, TENANT_ID, sub_id)
        .await
        .expect("Failed to get effective plan");

    assert_eq!(effective_plan.plan_id, PLAN_ENTERPRISE_ID);
    assert_eq!(effective_plan.plan_version_id, PLAN_VERSION_ENTERPRISE_ID);
    assert_eq!(effective_plan.plan_name, "Enterprise");
    assert_eq!(effective_plan.source, EffectivePlanSource::TrialingPlan);
}

/// Trial without trialing_plan: effective plan = original plan
#[rstest]
#[tokio::test]
async fn test_trial_uses_original_plan_when_no_trialing_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // LeetCode plan has no trialing_plan_id configured
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    let mut conn = env.conn().await;
    let effective_plan = env
        .services()
        .get_subscription_effective_plan(&mut conn, TENANT_ID, sub_id)
        .await
        .expect("Failed to get effective plan");

    assert_eq!(effective_plan.plan_id, PLAN_LEETCODE_ID);
    assert_eq!(effective_plan.plan_version_id, PLAN_VERSION_1_LEETCODE_ID);
    assert_eq!(effective_plan.plan_name, "LeetCode");
    assert_eq!(effective_plan.source, EffectivePlanSource::OriginalPlan);
}

/// After trial ends: effective plan = original plan
#[rstest]
#[tokio::test]
async fn test_after_trial_uses_original_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .trial_days(7)
        .create(env.services())
        .await;

    // Process trial end
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let mut conn = env.conn().await;
    let effective_plan = env
        .services()
        .get_subscription_effective_plan(&mut conn, TENANT_ID, sub_id)
        .await
        .expect("Failed to get effective plan");

    assert_eq!(effective_plan.plan_id, PLAN_PAID_FREE_TRIAL_ID);
    assert_eq!(
        effective_plan.plan_version_id,
        PLAN_VERSION_PAID_FREE_TRIAL_ID
    );
    assert_eq!(effective_plan.plan_name, "Paid with Free Trial");
    assert_eq!(effective_plan.source, EffectivePlanSource::OriginalPlan);
}

/// No trial: effective plan = original plan
#[rstest]
#[tokio::test]
async fn test_no_trial_uses_original_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let mut conn = env.conn().await;
    let effective_plan = env
        .services()
        .get_subscription_effective_plan(&mut conn, TENANT_ID, sub_id)
        .await
        .expect("Failed to get effective plan");

    assert_eq!(effective_plan.plan_id, PLAN_LEETCODE_ID);
    assert_eq!(effective_plan.source, EffectivePlanSource::OriginalPlan);
}

// =============================================================================
// TRIAL END TRANSITION TESTS
// =============================================================================

/// OnStart + Free Trial ends: becomes Active with invoice
#[rstest]
#[tokio::test]
async fn test_onstart_free_trial_ends_becomes_active_with_invoice(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;

    // Verify trial state
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // Process trial end
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active().has_pending_checkout(false);
    assert_eq!(env.trial_days(sub_id).await, Some(14));

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_unpaid()
        .has_total(4900); // $49.00
}

/// OnCheckout + Free Trial ends without checkout: becomes TrialExpired
#[rstest]
#[tokio::test]
async fn test_oncheckout_free_trial_ends_without_checkout_becomes_expired(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;

    // Process trial end without completing checkout
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_expired().has_pending_checkout(true);

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();
}

/// OnCheckout + Free Trial + auto-charge but no payment method: TrialExpired
/// This tests the important edge case where auto-charge is enabled but no payment
/// method exists. The subscription should still expire because can_auto_charge
/// requires BOTH charge_automatically=true AND a payment method on file.
#[rstest]
#[tokio::test]
async fn test_oncheckout_free_trial_auto_charge_no_payment_method_expires(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .auto_charge() // enabled but no payment method
        .create(env.services())
        .await;

    // Verify initial state: TrialActive with pending_checkout
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active().has_pending_checkout(true);

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Process trial end
    env.process_cycles().await;

    // Should be TrialExpired because even with auto-charge enabled,
    // there's no payment method on file
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_expired().has_pending_checkout(true);

    // No invoices created (trial expired, not activated)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();
}

/// OnStart + Paid Trial: trial end doesn't create invoice, but renewal does.
///
/// Key insight: Paid trials decouple billing from trial status.
/// - Billing: normal monthly cycle (RenewSubscription)
/// - Trial status: derived from the trial fact at its end
///
/// Timeline for 7-day paid trial with monthly billing starting Jan 1:
/// - Day 0 (Jan 1): Invoice 1 created, status = TrialActive
/// - Day 7 (Jan 8): Trial ends via scheduled event, status = Active, NO new invoice
/// - Day 31 (Feb 1): Billing cycle ends, Invoice 2 created via RenewSubscription
///
/// When process_cycles() runs, both events fire (since all dates are in the past).
#[rstest]
#[tokio::test]
async fn test_onstart_paid_trial_billing_cycle(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID) // $99/month, paid trial
        .start_date(start_date)
        .on_start()
        .trial_days(7)
        .no_auto_charge()
        .create(env.services())
        .await;

    // === Phase 1: Initial state - TrialActive with 1 invoice ===
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Initial state")
        .is_trial_active()
        .has_cycle_index(0);
    assert_eq!(env.trial_days(sub_id).await, Some(7));

    // First invoice: covers the first billing period (Jan 1 - Feb 1)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice 1: at creation")
        .is_finalized_unpaid()
        .has_total(9900)
        .has_billing_period_start(start_date) // Jan 1
        .has_period(start_date, NaiveDate::from_ymd_opt(2024, 2, 1).unwrap());

    // === Phase 2: process_cycles fires both trial end AND billing renewal ===
    // Since we're running in 2026, both Jan 8 (trial end) and Feb 1 (renewal) are past
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("After process_cycles")
        .is_active() // Trial ended via scheduled event
        .has_cycle_index(1); // Cycle advanced due to renewal

    // Two invoices: creation + renewal at month-end
    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(env.trial_days(sub_id).await, Some(7));
    invoices.assert().has_count(2);

    // Invoice 1: still the original at Jan 1
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice 1: at creation")
        .has_billing_period_start(start_date);

    // Invoice 2: at Feb 1 (billing cycle end), NOT at Jan 8 (trial end)
    // This proves trial end doesn't create an invoice - the renewal does
    let expected_renewal_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Invoice 2: at billing cycle end, not trial end")
        .is_finalized_unpaid()
        .has_total(9900)
        .has_billing_period_start(expected_renewal_date)
        .has_period(
            expected_renewal_date,
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        );

    // Verify: no invoice on Jan 8 (trial end date)
    let trial_end_date = NaiveDate::from_ymd_opt(2024, 1, 8).unwrap();
    for invoice in invoices.iter() {
        assert_ne!(
            invoice.billing_period_start, trial_end_date,
            "No invoice should be dated at trial end ({})",
            trial_end_date
        );
    }
}

// =============================================================================
// FREE PLAN TESTS
// =============================================================================

/// Free plan with trial: never bills, goes to Active (not TrialExpired)
#[rstest]
#[tokio::test]
async fn test_free_plan_with_trial_never_bills(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // PLAN_VERSION_PRO_WITH_TRIAL_ID is a Free plan type
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PRO_WITH_TRIAL_ID)
        .on_start()
        .trial_days(7)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // No invoices during trial
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Process trial end
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active(); // NOT TrialExpired!
    assert_eq!(env.trial_days(sub_id).await, Some(7));

    // Still no invoices (free plan)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();
}

// =============================================================================
// ONSTART VS ONCHECKOUT COMPARISON
// =============================================================================

/// Compare OnStart vs OnCheckout behavior after trial ends
#[rstest]
#[tokio::test]
async fn test_onstart_vs_oncheckout_trial_end_comparison(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;

    // OnStart subscription
    let onstart_sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;

    // OnCheckout subscription (different customer)
    let oncheckout_sub_id = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;

    // Both start in TrialActive
    let onstart_sub = env.get_subscription(onstart_sub_id).await;
    let oncheckout_sub = env.get_subscription(oncheckout_sub_id).await;
    onstart_sub
        .assert()
        .has_status(SubscriptionStatusEnum::TrialActive);
    oncheckout_sub
        .assert()
        .has_status(SubscriptionStatusEnum::TrialActive);

    // Process trial end
    env.process_cycles().await;

    // OnStart → Active (trust-based)
    let onstart_sub = env.get_subscription(onstart_sub_id).await;
    onstart_sub
        .assert()
        .with_context("OnStart after trial")
        .is_active();

    let onstart_invoices = env.get_invoices(onstart_sub_id).await;
    assert!(!onstart_invoices.is_empty(), "OnStart should have invoice");

    // OnCheckout → TrialExpired (checkout required)
    let oncheckout_sub = env.get_subscription(oncheckout_sub_id).await;
    oncheckout_sub
        .assert()
        .with_context("OnCheckout after trial")
        .is_trial_expired()
        .has_pending_checkout(true);

    let oncheckout_invoices = env.get_invoices(oncheckout_sub_id).await;
    oncheckout_invoices.assert().assert_empty();
}

// =============================================================================
// ONSTART FREE TRIAL WITH AUTO-CHARGE
// =============================================================================

/// OnStart free trial charged automatically through a routed provider, with no payment method:
/// its end awaits payment (the offer's default without_card, R-179), its opening invoice issued.
/// Paid, it is active again, with a second `Activated` webhook: its trial's start sent the first.
#[rstest]
#[tokio::test]
async fn test_onstart_free_trial_with_auto_charge_enabled(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .trial_days(14)
        .auto_charge() // Auto-charge enabled (but no payment method)
        .create(env.services())
        .await;

    // Subscription should be TrialActive
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("OnStart with free trial should start in TrialActive")
        .is_trial_active()
        .has_pending_checkout(false); // OnStart is trust-based

    // No invoice yet (free trial)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Process cycle to end trial
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("no payment method to charge at the trial's end: awaits payment")
        .is_trial_expired();

    // Should have an invoice after trial ends
    let invoices = env.get_invoices(sub_id).await;
    assert!(!invoices.is_empty(), "Should have invoice after trial ends");
    assert_eq!(
        activated_webhooks(&env, sub_id).await,
        1,
        "its trial's start, not its expiry"
    );

    // Paid, it is running again: its consumers hear of it as they heard of its start.
    let opening = &invoices[0];
    env.services()
        .mark_invoice_as_paid(
            meteroid_domain::entity_activity::Actor::System,
            TENANT_ID,
            opening.id,
            rust_decimal::Decimal::new(opening.total, 2),
            chrono::Utc::now().fixed_offset(),
            None,
        )
        .await
        .expect("paid");
    env.run_outbox_and_orchestration().await;
    env.process_cycles().await;
    env.get_subscription(sub_id).await.assert().is_active();
    assert_eq!(activated_webhooks(&env, sub_id).await, 2);
    env.process_cycles().await;
    assert_eq!(activated_webhooks(&env, sub_id).await, 2);
}

/// The subscription's `Activated` webhooks on the `webhook_out` queue.
async fn activated_webhooks(env: &TestEnv, id: common_domain::ids::SubscriptionId) -> usize {
    use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
    use meteroid_domain::outbox_event::{OutboxEvent, SubscriptionUpdateType};
    use meteroid_domain::pgmq::PgmqQueue;
    use meteroid_store::repositories::pgmq::PgmqInterface;

    env.store()
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(500),
            MessageReadVtSec(0),
        )
        .await
        .unwrap()
        .into_iter()
        .filter_map(|message| message.message)
        .filter_map(|message| serde_json::from_value::<OutboxEvent>(message.0).ok())
        .filter(|event| {
            matches!(event, OutboxEvent::SubscriptionUpdated(updated)
                if updated.subscription_id == id
                    && updated.change_type == Some(SubscriptionUpdateType::Activated))
        })
        .count()
}

// =============================================================================
// PORTED TESTS FROM test_trials.rs
// =============================================================================

/// Paid plan with free trial on OnStart becomes Active when trial ends
/// even without a payment method. Invoice is created, subscription continues.
/// This is the expected behavior: OnStart = subscription already activated, just bill.
#[rstest]
#[tokio::test]
async fn test_paid_plan_free_trial_onstart_no_payment_method_becomes_active(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;

    // Create a subscription on a paid plan with free trial, no payment method
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;

    // Verify initial state
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // Process cycle transitions to end the trial
    env.process_cycles().await;

    // Get updated subscription
    let sub = env.get_subscription(sub_id).await;

    // Should be Active because:
    // - OnStart means subscription was already activated
    // - Trial ending just triggers billing, not a "needs checkout" state
    // - Invoice is created, subscription continues regardless of payment
    sub.assert()
        .with_context("OnStart subscription should be Active after trial ends (invoice sent, service continues)")
        .is_active();

    // Verify an invoice was created
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices.assert().invoice_at(0).has_total(4900); // $49.00
}

/// OnCheckout + auto-charge + no payment method → TrialExpired
/// When a paid trial ends with OnCheckout activation, auto-charge enabled,
/// but no payment method on file, the subscription should transition to TrialExpired
/// because can_auto_charge requires both charge_automatically AND payment_method.
#[rstest]
#[tokio::test]
async fn test_oncheckout_trial_with_payment_method_becomes_active(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Seed the mock payment provider (payments will succeed)
    env.seed_mock_payment_provider(false).await;

    // Create a subscription with OnCheckout activation and auto-charge enabled
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .auto_charge() // enabled but no payment method
        .create(env.services())
        .await;

    // Verify initial state
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // Note: At this point the customer doesn't have a payment method yet.
    // In a real scenario, they would complete checkout before trial ends.
    // For this test, without a payment method, it should still go to TrialExpired
    // because can_auto_charge requires both charge_automatically AND payment_method.

    // Process cycle transitions to end the trial
    env.process_cycles().await;

    // Get updated subscription
    let sub = env.get_subscription(sub_id).await;

    // Should be TrialExpired because even with auto-charge enabled,
    // there's no payment method on file yet (customer hasn't completed checkout)
    sub.assert()
        .with_context("OnCheckout subscription without payment method should be TrialExpired even with auto-charge")
        .is_trial_expired()
        .has_pending_checkout(true);
}

// =============================================================================
// PAID TRIAL INVOICE GENERATION BUG REPRODUCTION
// =============================================================================

/// BUG REPRODUCTION: Paid plan with monthly rate and 90-day paid trial.
///
/// This test reproduces a bug where one invoice is missing from the first 4 generated invoices
/// when you have:
/// - A paid plan with a monthly rate
/// - A paid trial giving another plan's features for 90 days
///
/// Expected behavior:
/// - Cycle 0 (creation): 1 invoice created immediately (paid trial bills from day 1)
/// - Process cycle 1 (month 1 renewal): 2nd invoice
/// - Process cycle 2 (month 2 renewal): 3rd invoice
/// - Process cycle 3 (trial ends ~90 days, month 3 renewal): 4th invoice
///
/// The trial spans approximately 3 billing periods. After 4 process_cycles calls,
/// we should have 4 invoices total.
#[rstest]
#[tokio::test]
async fn test_paid_trial_90_days_generates_all_invoices(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // Create a subscription with:
    // - Paid plan with monthly rate ($99/month)
    // - 90-day paid trial giving Enterprise features
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID) // $99/month, paid trial with trialing_plan
        .start_date(start_date)
        .on_start()
        .trial_days(90) // 90-day paid trial (overrides default 7-day)
        .no_auto_charge()
        .create(env.services())
        .await;

    // === Initial state: TrialActive with 1 invoice ===
    // Paid trial bills immediately at creation
    // Note: A paid trial bills its periods from its start, as without a trial
    // Trial end is handled via scheduled event, not cycle action
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Initial state")
        .has_status(SubscriptionStatusEnum::TrialActive)
        .has_cycle_index(0);
    assert_eq!(env.trial_days(sub_id).await, Some(90));

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice at creation")
        .is_finalized_unpaid()
        .has_total(9900); // $99.00

    // === Process cycle 1: First renewal during trial ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(invoices.len(), 2, "After cycle 1: should have 2 invoices");

    // === Process cycle 2: Second renewal ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(invoices.len(), 3, "After cycle 2: should have 3 invoices");

    // === Process cycle 3: Third renewal (trial should end around here) ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(invoices.len(), 4, "After cycle 3: should have 4 invoices");

    // === Process cycle 4: Fourth renewal ===
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().with_context("After 4 cycles").is_active(); // Should be active after 90-day trial ends

    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(invoices.len(), 5, "After cycle 4: should have 5 invoices");

    // Debug: Print invoice dates to see the gap
    println!("Invoice periods (should be consecutive months starting Jan 1, 2024):");
    for (i, invoice) in invoices.iter().enumerate() {
        println!("  Invoice {}: {}", i, invoice.invoice_date);
    }

    // Expected invoice dates for monthly billing starting Jan 1, 2024:
    // Invoice 0: 2024-01-01 (creation)
    // Invoice 1: 2024-02-01 (1st renewal)
    // Invoice 2: 2024-03-01 (2nd renewal)
    // Invoice 3: 2024-04-01 (3rd renewal, trial ends around here)
    // Invoice 4: 2024-05-01 (4th renewal)
    //
    // BUG: One invoice is missing - check the dates to see the gap
    let expected_dates = [
        NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
        NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
        NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        NaiveDate::from_ymd_opt(2024, 4, 1).unwrap(),
        NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
    ];

    for (i, expected_date) in expected_dates.iter().enumerate() {
        assert!(
            invoices.get(i).is_some(),
            "Missing invoice {}: expected date {}",
            i,
            expected_date
        );
        assert_eq!(
            invoices[i].billing_period_start, *expected_date,
            "Invoice {} has wrong period: expected {}, got {}",
            i, expected_date, invoices[i].billing_period_start
        );
    }
}

/// Paid plan with FREE trial (90 days).
/// - No invoices during trial
/// - After trial ends (90 days), billing starts
/// - Each cycle after trial generates an invoice
#[rstest]
#[tokio::test]
async fn test_paid_free_trial_90_days_generates_all_invoices(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month, FREE trial
        .start_date(start_date)
        .on_start()
        .trial_days(90)
        .no_auto_charge()
        .create(env.services())
        .await;

    // === Initial state: TrialActive with NO invoice ===
    // Free trial = no billing until trial ends
    let sub = env.get_subscription(sub_id).await;
    sub.assert().with_context("Initial state").is_trial_active(); // a free trial bills nothing until its end
    assert_eq!(env.trial_days(sub_id).await, Some(90));
    assert_eq!(env.billed_cycle(sub_id).await, 0);

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(0); // No invoice during free trial

    // === Process cycle 1: Trial ends (90 days), first invoice created ===
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().with_context("After trial ends").is_active();
    assert_eq!(env.billed_cycle(sub_id).await, 0);

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    // First invoice is for the period starting at trial end (90 days from Jan 1 = Mar 31)
    assert_eq!(
        invoices[0].billing_period_start,
        NaiveDate::from_ymd_opt(2024, 3, 31).unwrap(),
        "First invoice should bill the period starting at trial end"
    );

    // === Process cycle 2: First renewal ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);

    // === Process cycle 3: Second renewal ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);

    // === Process cycle 4: Third renewal ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);

    // Verify invoice dates are consecutive months starting from trial end
    println!("Invoice dates for free trial (should start at trial end Apr 1, 2024):");
    for (i, invoice) in invoices.iter().enumerate() {
        println!("  Invoice {}: {}", i, invoice.invoice_date);
    }

    // 90 days from Jan 1 = Mar 31, then monthly billing anchored to that day
    let expected_dates = [
        NaiveDate::from_ymd_opt(2024, 3, 31).unwrap(), // Trial end (Jan 1 + 90 days)
        NaiveDate::from_ymd_opt(2024, 4, 30).unwrap(), // +1 month (Apr 30 because Apr has 30 days)
        NaiveDate::from_ymd_opt(2024, 5, 31).unwrap(), // +1 month
        NaiveDate::from_ymd_opt(2024, 6, 30).unwrap(), // +1 month (Jun has 30 days)
    ];

    for (i, expected_date) in expected_dates.iter().enumerate() {
        assert_eq!(
            invoices[i].billing_period_start, *expected_date,
            "Invoice {} has wrong period: expected {}, got {}",
            i, expected_date, invoices[i].billing_period_start
        );
    }
}

/// Free plan with trial (edge case).
/// - Free plan = no billing ever
/// - Trial on free plan just delays activation but no invoices regardless
#[rstest]
#[tokio::test]
async fn test_free_plan_with_trial_generates_no_invoices(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_FREE_ID) // Free plan
        .start_date(start_date)
        .on_start()
        .trial_days(90)
        .no_auto_charge()
        .create(env.services())
        .await;

    // === Initial state ===
    let sub = env.get_subscription(sub_id).await;
    sub.assert().with_context("Initial state");
    assert_eq!(env.trial_days(sub_id).await, Some(90));

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(0); // No invoice - free plan

    // === Process cycles ===
    env.process_cycles().await;
    env.process_cycles().await;
    env.process_cycles().await;
    env.process_cycles().await;

    // After 4 cycles, should still have no invoices (free plan)
    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .with_context("Free plan should never generate invoices")
        .has_count(0);

    // Subscription should be active
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();
}

/// 100.00 a month billed in advance, cancelled on Oct 5 of the period [Oct 1, Nov 1): the 27
/// unused days come back, 10000 × 27/31 = 8710, during a paid trial as without one. A free trial
/// billed nothing and gets nothing back.
#[rstest]
#[tokio::test]
async fn a_paid_trial_cancelled_mid_period_is_credited_its_unused_days(
    #[future] test_env: TestEnv,
) {
    use crate::data::plans::{PlanSeed, SeedComp};
    use common_domain::actor::Actor;
    use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum;
    use meteroid_store::repositories::CreditNoteInterface;
    use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;

    let env = test_env.await;
    let start_date = NaiveDate::from_ymd_opt(2024, 10, 1).unwrap();
    let cancel_date = NaiveDate::from_ymd_opt(2024, 10, 5).unwrap();
    let plan = |name: &'static str, is_free: bool| {
        let version = PlanVersionId::new();
        let seed = PlanSeed::new(PlanId::new(), name, version)
            .trial(45, PLAN_ENTERPRISE_ID, is_free)
            .components(vec![SeedComp::rate(
                PriceComponentId::new(),
                "Monthly Rate",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                BillingPeriodEnum::Monthly,
                rust_decimal::Decimal::new(10_000, 2),
            )]);
        (version, seed)
    };
    let (paid_trial, seed) = plan("Paid trial at 100", false);
    seed.seed(&mut env.conn().await)
        .await
        .expect("paid trial plan");
    let (free_trial, seed) = plan("Free trial at 100", true);
    seed.seed(&mut env.conn().await)
        .await
        .expect("free trial plan");

    let credited = |sub_id| {
        let env = &env;
        async move {
            env.services()
                .cancel_subscription(
                    Actor::System,
                    sub_id,
                    TENANT_ID,
                    None,
                    CancellationEffectiveAt::Date(cancel_date),
                )
                .await
                .expect("cancelled");
            env.process_due_events().await;
            env.get_subscription(sub_id)
                .await
                .assert()
                .has_status(SubscriptionStatusEnum::Cancelled);
            let mut totals = Vec::new();
            for invoice in env.get_invoices(sub_id).await {
                for note in env
                    .store()
                    .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
                    .await
                    .expect("notes")
                {
                    totals.push(note.total);
                }
            }
            totals
        }
    };

    let in_paid_trial = subscription()
        .plan_version(paid_trial)
        .start_date(start_date)
        .on_start()
        .trial_days(45)
        .no_auto_charge()
        .create(env.services())
        .await;
    env.get_subscription(in_paid_trial)
        .await
        .assert()
        .is_trial_active();
    let invoices = env.get_invoices(in_paid_trial).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_total(10_000)
        .has_period(start_date, NaiveDate::from_ymd_opt(2024, 11, 1).unwrap());
    assert_eq!(credited(in_paid_trial).await, vec![-8_710]);

    let without_trial = subscription()
        .plan_version(paid_trial)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .no_auto_charge()
        .create(env.services())
        .await;
    assert_eq!(credited(without_trial).await, vec![-8_710]);

    let in_free_trial = subscription()
        .plan_version(free_trial)
        .start_date(start_date)
        .on_start()
        .trial_days(45)
        .no_auto_charge()
        .create(env.services())
        .await;
    env.get_subscription(in_free_trial)
        .await
        .assert()
        .is_trial_active();
    assert!(credited(in_free_trial).await.is_empty());
}

/// A 45-day trial set on the subscription alone, on a plan with no trial of its own: free, as the
/// plan's version says (the default). Cancelled on Oct 5, it billed nothing and records nothing
/// to credit later.
#[rstest]
#[tokio::test]
async fn a_free_trial_set_on_the_subscription_cancelled_records_no_credit(
    #[future] test_env: TestEnv,
) {
    use crate::data::plans::{PlanSeed, SeedComp};
    use common_domain::actor::Actor;
    use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::enums::BillingPeriodEnum;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::subscription_event::dsl as e;
    use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;

    let env = test_env.await;
    let start_date = NaiveDate::from_ymd_opt(2024, 10, 1).unwrap();
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "No trial of its own", version)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Monthly Rate",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            BillingPeriodEnum::Monthly,
            rust_decimal::Decimal::new(10_000, 2),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    let sub_id = subscription()
        .plan_version(version)
        .start_date(start_date)
        .on_start()
        .trial_days(45)
        .no_auto_charge()
        .create(env.services())
        .await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_trial_active();
    assert_eq!(env.trial_days(sub_id).await, Some(45));
    env.get_invoices(sub_id).await.assert().has_count(0);

    env.services()
        .cancel_subscription(
            Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Date(NaiveDate::from_ymd_opt(2024, 10, 5).unwrap()),
        )
        .await
        .expect("cancelled");
    env.process_due_events().await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .has_status(SubscriptionStatusEnum::Cancelled);
    let recorded: Vec<Option<serde_json::Value>> = e::subscription_event
        .filter(e::subscription_id.eq(sub_id.as_uuid()))
        .filter(e::event_type.eq(diesel_models::enums::SubscriptionEventType::Cancelled))
        .select(e::details)
        .load(&mut env.conn().await)
        .await
        .expect("cancellation events");
    assert!(!recorded.is_empty());
    assert!(
        recorded
            .iter()
            .all(|details| details.as_ref().is_none_or(|d| d.get("outgoing").is_none())),
        "nothing recorded to credit: {recorded:?}"
    );
    env.get_invoices(sub_id).await.assert().has_count(0);
}

/// A 45-day free trial from Oct 1 on 100.00 a month, its plan's trial shortened to 30 days on
/// Oct 3: the running trial keeps its terms, as its fact recorded them at the start. Cancelled on
/// Oct 5 it billed nothing and records nothing to credit.
/// Rules: R-100, R-153
#[rstest]
#[tokio::test]
async fn a_trial_keeps_the_freeness_it_started_with(#[future] test_env: TestEnv) {
    use crate::data::plans::{PlanSeed, SeedComp};
    use common_domain::actor::Actor;
    use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum;
    use meteroid_store::repositories::plans::PlansInterfaceAuto;
    use meteroid_store::repositories::subscriptions::{
        CancellationEffectiveAt, SubscriptionInterfaceAuto,
    };

    let env = test_env.await;
    let start_date = day(2024, 10, 1);
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Free trial, then paid", version)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Monthly Rate",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            BillingPeriodEnum::Monthly,
            rust_decimal::Decimal::new(10_000, 2),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    let plan_id = env
        .store()
        .get_plan_by_version_id(version, TENANT_ID)
        .await
        .expect("plan")
        .plan
        .id;
    let trial = |duration_days| {
        Some(meteroid_domain::trials::TrialTerms {
            duration_days,
            free: true,
            trial_plan_id: None,
            card_required: None,
            end_action: None,
            without_card: None,
        })
    };
    env.services()
        .set_plan_start_offer(
            Actor::System,
            TENANT_ID,
            plan_id,
            meteroid_domain::offers::StartOfferChange::Inline {
                trial: meteroid_domain::offers::Keep::Set(trial(45)),
                grants: meteroid_domain::offers::Keep::Keep,
                eligibility: None,
            },
        )
        .await
        .expect("a free trial");
    let sub_id = subscription()
        .plan_version(version)
        .start_date(start_date)
        .on_start()
        .trial_days(45)
        .no_auto_charge()
        .create(env.services())
        .await;
    env.services()
        .set_plan_start_offer(
            Actor::System,
            TENANT_ID,
            plan_id,
            meteroid_domain::offers::StartOfferChange::Inline {
                trial: meteroid_domain::offers::Keep::Set(trial(30)),
                grants: meteroid_domain::offers::Keep::Keep,
                eligibility: None,
            },
        )
        .await
        .expect("the plan's trial shortened");

    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("subscription details");
    let running = details.trial_config.expect("a trial");
    assert!(
        running.is_free && running.duration_days == 45,
        "R-100: the running trial keeps its terms"
    );
    env.get_invoices(sub_id).await.assert().has_count(0);

    env.services()
        .cancel_subscription(
            Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Date(day(2024, 10, 5)),
        )
        .await
        .expect("cancelled");
    env.process_due_events().await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .has_status(SubscriptionStatusEnum::Cancelled);
    env.get_invoices(sub_id).await.assert().has_count(0);
    {
        use diesel::{ExpressionMethods, QueryDsl};
        use diesel_models::run::RunQueryDsl;
        use diesel_models::schema::subscription_event::dsl as e;
        let recorded: Vec<Option<serde_json::Value>> = e::subscription_event
            .filter(e::subscription_id.eq(sub_id.as_uuid()))
            .filter(e::event_type.eq(diesel_models::enums::SubscriptionEventType::Cancelled))
            .select(e::details)
            .load(&mut env.conn().await)
            .await
            .expect("cancellation events");
        assert!(!recorded.is_empty());
        assert!(
            recorded
                .iter()
                .all(|details| details.as_ref().is_none_or(|d| d.get("outgoing").is_none())),
            "nothing recorded to credit: {recorded:?}"
        );
    }
    use meteroid_store::repositories::CreditNoteInterface;
    let customer = env.get_subscription(sub_id).await.customer_id;
    let notes = env
        .store()
        .list_credit_notes_by_customer_id(TENANT_ID, customer)
        .await
        .expect("credit notes");
    assert!(notes.is_empty(), "nothing credited: {notes:?}");

    let next = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(version)
        .start_date(start_date)
        .on_start()
        .no_auto_charge()
        .create(env.services())
        .await;
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, next)
        .await
        .expect("subscription details");
    assert_eq!(
        details.trial_config.expect("a trial").duration_days,
        30,
        "R-100: a subscription starting after the edit takes its terms"
    );
}

/// Lines of the subscription's invoices for its fee, as (start, end, subtotal), by start.
async fn fee_lines(
    env: &TestEnv,
    sub_id: common_domain::ids::SubscriptionId,
) -> Vec<(NaiveDate, NaiveDate, i64)> {
    let mut lines: Vec<(NaiveDate, NaiveDate, i64)> = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .flat_map(|invoice| invoice.line_items)
        .filter(|line| line.amount_subtotal > 0)
        .map(|line| (line.start_date, line.end_date, line.amount_subtotal))
        .collect();
    lines.sort();
    lines
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// Renewing on the 20th, a 14-day free trial from January 20 ends February 3: the first period
/// runs a whole month on to March 20, then every period runs from the 20th (R-084), nothing billed
/// twice nor skipped.
#[rstest]
#[tokio::test]
async fn a_free_trial_ending_before_the_anchor_day_bills_each_period_once(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(day(2024, 1, 20).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(day(2024, 1, 20))
        .billing_day_anchor(20)
        .trial_days(14)
        .on_start()
        .create(env.services())
        .await;
    env.run_until(day(2024, 4, 21)).await;

    let periods: Vec<(NaiveDate, NaiveDate)> = fee_lines(&env, sub_id)
        .await
        .into_iter()
        .map(|(start, end, _)| (start, end))
        .collect();
    assert_eq!(
        periods,
        vec![
            (day(2024, 2, 3), day(2024, 3, 20)),
            (day(2024, 3, 20), day(2024, 4, 20)),
            (day(2024, 4, 20), day(2024, 5, 20)),
        ]
    );
    assert_eq!(
        env.get_subscription(sub_id).await.current_period_end,
        Some(day(2024, 5, 20))
    );
}

/// Quarterly, renewing on the 1st, a 30-day free trial from January 10 ends February 9: the first
/// period runs to May 1, the next to August 1, on the grid from the trial's end (R-084).
#[rstest]
#[tokio::test]
async fn a_quarterly_free_trial_renews_on_the_grid_from_its_end(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(day(2024, 1, 10).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_LEETCODE_QUARTERLY_ID)
        .start_date(day(2024, 1, 10))
        .billing_day_anchor(1)
        .trial_days(30)
        .on_start()
        .create(env.services())
        .await;
    env.run_until(day(2024, 5, 2)).await;

    let periods: Vec<(NaiveDate, NaiveDate)> = fee_lines(&env, sub_id)
        .await
        .into_iter()
        .map(|(start, end, _)| (start, end))
        .collect();
    assert_eq!(
        periods,
        vec![
            (day(2024, 2, 9), day(2024, 5, 1)),
            (day(2024, 5, 1), day(2024, 8, 1)),
        ]
    );
    assert_eq!(
        env.get_subscription(sub_id).await.current_period_end,
        Some(day(2024, 8, 1))
    );
}
