//! Checkout completion tests.
//!
//! Tests for completing checkout flow:
//! - PendingActivation → Active
//! - During free trial (saves payment method)
//! - After trial expires (reactivation)
//! - Payment failures

use chrono::NaiveDate;
use meteroid_store::services::CheckoutPaymentOutcome;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, SubscriptionAssertExt, TestEnv, subscription, test_env};
use common_domain::timezone::UtcDay;
use meteroid_domain::connectors::MockChargeBehavior;
use meteroid_domain::enums::{InvoiceStatusEnum, PaymentStatusEnum};

// =============================================================================
// CHECKOUT FROM PENDING ACTIVATION
// =============================================================================

/// Complete checkout for PendingActivation → Active with invoice
#[rstest]
#[tokio::test]
async fn test_checkout_from_pending_activates_subscription(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID) // $35/month
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    // Verify pending state
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_pending_activation()
        .has_pending_checkout(true);

    // Complete checkout
    let mut conn = env.conn().await;
    let (transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500, // $35.00
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    assert!(transaction.is_some(), "Should have payment transaction");
    assert_eq!(
        payment_outcome,
        CheckoutPaymentOutcome::Settled,
        "Card payment should settle inline"
    );

    // Verify Active state
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices.assert().invoice_at(0).has_total(3500);
}

// =============================================================================
// CHECKOUT DURING FREE TRIAL
// =============================================================================

/// Checkout during free trial: saves payment method, no charge, trial continues
#[rstest]
#[tokio::test]
async fn test_checkout_during_free_trial_saves_payment_method(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .auto_charge()
        .create(env.services())
        .await;

    // Verify trial state
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active().has_pending_checkout(true);

    // Complete checkout during trial (no charge)
    let mut conn = env.conn().await;
    let (transaction, _) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // No charge for free trial
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    assert!(transaction.is_none(), "No payment during free trial");

    // Verify trial continues with payment method saved
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_trial_active() // Still in trial
        .has_pending_checkout(false) // Checkout completed
        .has_resolved_payment_method(&env, true)
        .await; // PM saved

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty(); // No invoice yet
}

/// Free trial with checkout completed: trial ends → Active with auto-charge
#[rstest]
#[tokio::test]
async fn test_free_trial_with_checkout_auto_charges_at_trial_end(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .auto_charge()
        .create(env.services())
        .await;

    // Complete checkout during trial
    let mut conn = env.conn().await;
    env.services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    // Verify checkout completed
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_trial_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // Process trial end → Active: its checkout settled the start during the trial
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active().has_pending_checkout(false);

    // Invoice created, now process payment
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);

    // Payment settles → Active
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_resolved_payment_method(&env, true)
        .await;

    invoices.assert().invoice_at(0).has_total(4900); // $49.00
}

// =============================================================================
// CHECKOUT AFTER TRIAL EXPIRED
// =============================================================================

/// Checkout after TrialExpired reactivates subscription
#[rstest]
#[tokio::test]
async fn test_checkout_after_trial_expired_reactivates(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .no_auto_charge() // Ensure trial expires
        .create(env.services())
        .await;

    // Let trial expire
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_expired().has_pending_checkout(true);

    // Complete checkout after expiry
    let mut conn = env.conn().await;
    let (transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            4900, // Now we charge
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    assert!(transaction.is_some(), "Should have payment");
    assert_eq!(payment_outcome, CheckoutPaymentOutcome::Settled);

    // Verify reactivated
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
}

// =============================================================================
// PAID TRIAL CHECKOUT
// =============================================================================

/// OnCheckout + Paid Trial: checkout with full payment → TrialActive → Active
///
/// With paid trials, billing is decoupled from trial status:
/// - Checkout creates invoice 1 (trial active, bills immediately)
/// - First process_cycles fires both trial end AND month-1 renewal → invoice 2
///
/// The trial end event (day 7) does NOT create an invoice.
/// The renewal (day 31) creates invoice 2.
#[rstest]
#[tokio::test]
async fn test_oncheckout_paid_trial_full_flow(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID) // $99/month
        .start_date(start_date)
        .on_checkout()
        .trial_days(7)
        .auto_charge()
        .create(env.services())
        .await;

    // === Phase 1: PendingActivation ===
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Phase 1: PendingActivation")
        .is_pending_activation()
        .has_pending_checkout(true);

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // === Phase 2: Complete checkout with full payment ===
    let mut conn = env.conn().await;
    let (transaction, _) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            9900, // Full $99 - NOT prorated
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    assert!(transaction.is_some(), "Should have payment for paid trial");

    // After checkout → TrialActive with 1 invoice
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Phase 2: After checkout")
        .is_trial_active()
        .has_pending_checkout(false)
        .has_cycle_index(0);
    assert_eq!(env.trial_days(sub_id).await, Some(7));
    sub.assert().has_resolved_payment_method(&env, true).await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice 1: at checkout")
        .has_total(9900)
        .has_billing_period_start(start_date)
        .check_prorated(false);

    // === Phase 3: process_cycles - trial ends AND renewal fires ===
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Phase 3: After process_cycles")
        .is_active()
        .has_cycle_index(1); // Cycle advanced due to renewal

    // 2 invoices: checkout + first renewal
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);

    // Invoice 2 is at Feb 1 (billing cycle end), NOT at Jan 8 (trial end)
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Invoice 2: first renewal, not trial end")
        .has_total(9900)
        .has_billing_period_start(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap());

    // Verify: no invoice on Jan 8 (trial end date)
    let trial_end_date = NaiveDate::from_ymd_opt(2024, 1, 8).unwrap();
    for invoice in invoices.iter() {
        assert_ne!(
            invoice.billing_period_start, trial_end_date,
            "No invoice should be dated at trial end"
        );
    }
}

// =============================================================================
// PAYMENT FAILURE TESTS
// =============================================================================

/// Failed payment keeps subscription in pending state
#[rstest]
#[tokio::test]
async fn test_checkout_failed_payment_stays_pending(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_mock_payment_provider(true).await; // Payments will FAIL
    env.seed_customer_payment_methods().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_pending_activation();

    // Attempt checkout - should fail
    let mut conn = env.conn().await;
    let result = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await;

    assert!(result.is_err(), "Checkout should fail");
    env.run_outbox_and_orchestration().await;
    env.process_cycles().await;

    // Subscription should still be pending
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_pending_activation()
        .has_pending_checkout(true)
        .has_resolved_payment_method(&env, true)
        .await;
}

// =============================================================================
// CHECKOUT AFTER FREE TRIAL EXPIRY
// =============================================================================

/// OnCheckout + Free Trial: checkout after trial expires reactivates with payment
/// Scenario: TrialActive → (no checkout, trial expires) → TrialExpired → (checkout) → Active
#[rstest]
#[tokio::test]
async fn test_oncheckout_free_trial_checkout_after_expiry(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month with 14-day free trial
        .on_checkout()
        .trial_days(14)
        .no_auto_charge() // No auto-charge to ensure expiry
        .create(env.services())
        .await;

    // Process trial end to get to TrialExpired
    env.process_cycles().await;
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_expired().has_pending_checkout(true);

    // Complete checkout after expiry
    let mut conn = env.conn().await;
    let (transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            4900, // Now we charge
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    assert!(transaction.is_some(), "Should have payment transaction");
    assert_eq!(
        payment_outcome,
        CheckoutPaymentOutcome::Settled,
        "Card payment should settle inline"
    );

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active().has_pending_checkout(false);
    assert_eq!(env.trial_days(sub_id).await, Some(14));
    sub.assert().has_resolved_payment_method(&env, true).await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_unpaid()
        .has_total(4900)
        .check_prorated(false);

    env.run_outbox_and_orchestration().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_paid()
        .has_total(4900)
        .check_prorated(false);
}

// =============================================================================
// PAYMENT FAILURE - DETAILED ASSERTIONS
// =============================================================================

/// OnCheckout + payment fails at checkout: subscription stays PendingActivation
/// Verifies that failed checkout doesn't activate subscription and no paid invoices exist
#[rstest]
#[tokio::test]
async fn test_oncheckout_payment_failure_at_checkout(#[future] test_env: TestEnv) {
    use meteroid_domain::enums::InvoicePaymentStatus;

    let env = test_env.await;
    env.seed_mock_payment_provider(true).await; // Payments will FAIL
    env.seed_customer_payment_methods().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID) // $35/month
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_pending_activation();

    // Attempt checkout - should fail
    let mut conn = env.conn().await;
    let result = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await;

    assert!(result.is_err(), "Checkout should fail with payment failure");

    env.run_outbox_and_orchestration().await;

    // Subscription should still be PendingActivation
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_pending_activation()
        .has_pending_checkout(true);
    assert_eq!(env.trial_days(sub_id).await, None);
    sub.assert().has_resolved_payment_method(&env, true).await;

    // No completed invoice - may have draft from failed attempt
    let invoices = env.get_invoices(sub_id).await;
    for invoice in invoices.iter() {
        assert_ne!(
            invoice.payment_status,
            InvoicePaymentStatus::Paid,
            "No invoice should be paid after failed checkout"
        );
    }
}

// =============================================================================
// ASYNC RAILS (SEPA/ACH/BACS DIRECT DEBIT)
// =============================================================================

/// A direct debit accepted by the provider is a completed sale even though the funds
/// take days to arrive: the invoice becomes a real document and the customer gets
/// access immediately, with the money marked as in flight.
#[rstest]
#[tokio::test]
async fn test_checkout_with_accepted_direct_debit_finalizes_and_activates(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    // Direct debit never settles inline.
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID) // $35/month
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    let mut conn = env.conn().await;
    let (transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_SEPA_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed on an accepted debit");
    drop(conn);

    assert_eq!(
        payment_outcome,
        CheckoutPaymentOutcome::AcceptedInFlight,
        "An accepted debit is neither settled nor awaiting customer action"
    );
    let transaction = transaction.expect("Should have payment transaction");
    assert_eq!(transaction.status, PaymentStatusEnum::Pending);

    // The document is contractual now — not held hostage to the bank's clearing time.
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_processing()
        .has_total(3500);

    // And the customer has what they paid for.
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_active()
        .has_pending_checkout(false);
}

/// Card 3DS must be untouched by the async-rail change: an unauthenticated charge is
/// not an accepted one, so nothing is finalized or activated.
#[rstest]
#[tokio::test]
async fn test_checkout_with_card_requiring_action_stays_draft(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    env.set_mock_charge_behavior(MockChargeBehavior::RequiresAction)
        .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    let mut conn = env.conn().await;
    let (_transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should return awaiting-action rather than failing");
    drop(conn);

    assert_eq!(
        payment_outcome,
        CheckoutPaymentOutcome::AwaitingCustomerAction,
        "3DS is not acceptance"
    );

    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .invoice_at(0)
        .has_status(InvoiceStatusEnum::Draft);

    env.get_subscription(sub_id)
        .await
        .assert()
        .is_pending_activation();
}

/// Created Jan 1, 2024 awaiting its checkout, paid on Mar 10: it bills from its start, as the
/// previous release did. The checkout bills January, 3500, and the renewals then catch up February
/// and March, 3500 each: the months it waited through are billed.
/// Rules: R-102
#[rstest]
#[tokio::test]
async fn a_checkout_paid_late_bills_from_the_start(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let at = |m: u32, d: u32| {
        NaiveDate::from_ymd_opt(2024, m, d)
            .unwrap()
            .utc_and_hms_opt(9, 0, 0)
            .unwrap()
            .and_utc()
    };
    env.set_now(at(1, 1));
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID) // 35.00 a month
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    env.process_cycles().await;

    env.set_now(at(3, 10));
    let mut conn = env.conn().await;
    let (_, outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("the checkout");
    drop(conn);
    assert_eq!(outcome, CheckoutPaymentOutcome::Settled);
    for _ in 0..3 {
        env.process_cycles().await;
    }

    let mut billed: Vec<(NaiveDate, NaiveDate, NaiveDate, i64)> = env
        .get_invoices(sub_id)
        .await
        .iter()
        .flat_map(|invoice| {
            invoice.line_items.iter().map(move |line| {
                (
                    invoice.billing_period_start,
                    line.start_date,
                    line.end_date,
                    line.amount_subtotal,
                )
            })
        })
        .collect();
    billed.sort();
    let day = |m: u32| NaiveDate::from_ymd_opt(2024, m, 1).unwrap();
    assert_eq!(
        billed,
        vec![
            (day(1), day(1), day(2), 3500),
            (day(2), day(2), day(3), 3500),
            (day(3), day(3), day(4), 3500),
        ]
    );
}

/// The same late checkout with a 20% coupon code: the coupon is priced into the checkout charge, so
/// January and the catch-up months each carry it.
#[rstest]
#[tokio::test]
async fn a_coupon_entered_at_a_late_checkout_discounts_from_the_start(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let at = |m: u32, d: u32| {
        NaiveDate::from_ymd_opt(2024, m, d)
            .unwrap()
            .utc_and_hms_opt(9, 0, 0)
            .unwrap()
            .and_utc()
    };
    env.set_now(at(1, 1));
    env.create_percentage_coupon("LATE20", 20).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID) // 35.00 a month
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    env.process_cycles().await;

    env.set_now(at(3, 10));
    let mut conn = env.conn().await;
    let (_, outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            2800,
            "EUR".to_string(),
            Some("LATE20".to_string()),
        )
        .await
        .expect("the checkout");
    drop(conn);
    assert_eq!(outcome, CheckoutPaymentOutcome::Settled);
    for _ in 0..3 {
        env.process_cycles().await;
    }

    let mut billed: Vec<(NaiveDate, i64, i64)> = env
        .get_invoices(sub_id)
        .await
        .iter()
        .map(|invoice| {
            (
                invoice.billing_period_start,
                invoice.subtotal,
                invoice.discount,
            )
        })
        .collect();
    billed.sort();
    let day = |m: u32| NaiveDate::from_ymd_opt(2024, m, 1).unwrap();
    assert_eq!(
        billed,
        vec![
            (day(1), 3500, 700),
            (day(2), 3500, 700),
            (day(3), 3500, 700),
        ]
    );
}

/// A subscription awaiting its checkout links its hosted checkout through one token, handed out
/// again while valid; a subscription awaiting none has no link.
#[rstest]
#[tokio::test]
async fn test_pending_checkout_url_reuses_its_token(#[future] test_env: TestEnv) {
    use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
    use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

    let env = test_env.await;
    env.seed_payments().await;
    let pending = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    let started = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let details = env
        .store()
        .get_subscription_details(TENANT_ID, pending)
        .await
        .expect("details of the pending subscription");
    let first = env
        .store()
        .pending_checkout_url(&details.subscription)
        .await
        .expect("checkout url")
        .expect("a pending checkout has a link");
    assert!(first.contains("/checkout?token="), "{first}");
    let again = env
        .store()
        .pending_checkout_url(&details.subscription)
        .await
        .expect("checkout url");
    assert_eq!(again, Some(first));

    let details = env
        .store()
        .get_subscription_details(TENANT_ID, started)
        .await
        .expect("details of the started subscription");
    assert_eq!(
        env.store()
            .pending_checkout_url(&details.subscription)
            .await
            .expect("checkout url"),
        None
    );
}
