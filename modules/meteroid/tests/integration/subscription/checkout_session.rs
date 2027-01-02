//! Checkout session flow tests.
//!
//! Tests for the full checkout session lifecycle:
//! - Create checkout session
//! - Complete checkout with payment
//! - Verify invoices (first and second billing cycles)
//!
//! These tests cover the SelfServe checkout type where both subscription
//! and invoice are created during checkout completion.

use chrono::NaiveDate;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, SubscriptionAssertExt, TestEnv, test_env};
use common_domain::timezone::UtcDay;
use diesel_models::enums::PaymentStatusEnum;
use meteroid_domain::CreateCheckoutSession;
use meteroid_domain::checkout_sessions::{CheckoutCompletionResult, CheckoutType};
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;

/// The present, where every period since the checkout's start is due.
fn back_to_the_present(env: &TestEnv) {
    env.set_now(chrono::Utc::now());
}

// =============================================================================
// CHECKOUT SESSION WITH PAID TRIAL
// =============================================================================

/// Full checkout session flow with paid trial.
///
/// With paid trials, billing is decoupled from trial status:
/// - Checkout creates invoice 1 (billing starts immediately)
/// - First process_cycles fires both trial end AND renewal → invoice 2
/// - Each subsequent process_cycles creates renewal invoices
///
/// Flow:
/// 1. Create checkout session with 7-day paid trial
/// 2. Complete checkout with payment → invoice 1
/// 3. process_cycles → trial ends + renewal → invoice 2
/// 4. process_cycles → renewal → invoice 3
#[rstest]
#[tokio::test]
async fn test_checkout_session_paid_trial_invoice_dates(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());

    // Create checkout session for paid trial plan
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_PAID_TRIAL_ID, // $99/month, paid trial
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(15), // Bill on the 15th
            net_terms: None,
            offer: Default::default(),
            trial: meteroid_domain::trials::TrialRequest::from_days(Some(7), None), // 7-day paid trial
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("Failed to create checkout session");

    // Complete checkout with payment
    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            9900, // $99.00
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    let subscription_id = match result {
        CheckoutCompletionResult::TopUpCompleted { .. } => {
            panic!("subscription checkout returned a top-up")
        }
        CheckoutCompletionResult::Completed {
            subscription_id,
            transaction,
        } => {
            assert!(
                transaction.is_some(),
                "Should have payment transaction for paid trial"
            );
            subscription_id
        }
        CheckoutCompletionResult::AwaitingPayment { .. } => {
            panic!("Payment should not be pending for mock provider")
        }
    };

    // === Phase 1: After checkout - TrialActive with first invoice ===
    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 1: After checkout")
        .is_trial_active()
        .has_pending_checkout(false)
        .has_cycle_index(0)
        .has_resolved_payment_method(&env, true)
        .await;
    assert_eq!(env.trial_days(subscription_id).await, Some(7));

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);

    // First invoice: covers the first billing period (15th to 15th)
    let expected_period_start = start_date; // 2024-01-15
    let expected_period_end = NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(); // 2024-02-15

    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice 1: at checkout")
        .has_total(9900) // Full $99 - NOT prorated for paid trial
        .has_billing_period_start(start_date)
        .has_period(expected_period_start, expected_period_end)
        .check_prorated(false);

    // === Phase 2: process_cycles - trial ends AND renewal fires ===
    back_to_the_present(&env);
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 2: After first process_cycles")
        .is_active()
        .has_pending_checkout(false)
        .has_cycle_index(1) // Cycle advanced due to renewal
        .has_resolved_payment_method(&env, true)
        .await;

    // 2 invoices: checkout + first renewal
    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(2);

    // Invoice 2: at billing period end (Feb 15), NOT at trial end (Jan 22)
    let expected_period_2_start = NaiveDate::from_ymd_opt(2024, 2, 15).unwrap();
    let expected_period_2_end = NaiveDate::from_ymd_opt(2024, 3, 15).unwrap();

    invoices
        .assert()
        .invoice_at(1)
        .with_context("Invoice 2: first renewal")
        .has_total(9900)
        .has_billing_period_start(expected_period_2_start)
        .has_period(expected_period_2_start, expected_period_2_end)
        .check_prorated(false);

    // Verify: no invoice on Jan 22 (trial end date = Jan 15 + 7 days)
    let trial_end_date = NaiveDate::from_ymd_opt(2024, 1, 22).unwrap();
    for invoice in invoices.iter() {
        assert_ne!(
            invoice.billing_period_start, trial_end_date,
            "No invoice should be dated at trial end"
        );
    }

    // === Phase 3: Second renewal → third invoice ===
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 3: Second renewal")
        .is_active()
        .has_cycle_index(2);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(3);

    let expected_period_3_start = NaiveDate::from_ymd_opt(2024, 3, 15).unwrap();
    let expected_period_3_end = NaiveDate::from_ymd_opt(2024, 4, 15).unwrap();

    invoices
        .assert()
        .invoice_at(2)
        .with_context("Invoice 3: second renewal")
        .has_total(9900)
        .has_billing_period_start(expected_period_3_start)
        .has_period(expected_period_3_start, expected_period_3_end)
        .check_prorated(false);
}

// =============================================================================
// CHECKOUT SESSION WITH FREE TRIAL
// =============================================================================

/// Full checkout session flow with free trial.
///
/// Flow:
/// 1. Create checkout session with 14-day free trial
/// 2. Complete checkout (no payment, just saves payment method)
/// 3. Verify NO invoice created during trial
/// 4. Process trial end → Active with first invoice
/// 5. Process renewal → second invoice
/// 6. Verify both invoices have correct dates and amounts
#[rstest]
#[tokio::test]
async fn test_checkout_session_free_trial_invoice_dates(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());

    // Create checkout session for free trial plan
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID, // $49/month, free trial
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(1), // Bill on the 1st
            net_terms: None,
            offer: Default::default(),
            trial: meteroid_domain::trials::TrialRequest::from_days(Some(14), None), // 14-day free trial
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("Failed to create checkout session");

    // Complete checkout - no payment for free trial, just saves payment method
    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // No charge for free trial
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    let subscription_id = match result {
        CheckoutCompletionResult::TopUpCompleted { .. } => {
            panic!("subscription checkout returned a top-up")
        }
        CheckoutCompletionResult::Completed {
            subscription_id,
            transaction,
        } => {
            assert!(
                transaction.is_none(),
                "Should NOT have payment transaction for free trial"
            );
            subscription_id
        }
        CheckoutCompletionResult::AwaitingPayment { .. } => {
            panic!("Free trial should not have pending payment")
        }
    };

    // === Phase 1: After checkout - TrialActive with NO invoice ===
    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .is_trial_active()
        .has_pending_checkout(false)
        .has_cycle_index(0)
        .has_resolved_payment_method(&env, true)
        .await;
    assert_eq!(env.trial_days(subscription_id).await, Some(14));

    // No invoices during free trial
    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().assert_empty();

    // Trial period: 2024-02-01 to 2024-02-15 (14 days)
    let expected_trial_end = NaiveDate::from_ymd_opt(2024, 2, 15).unwrap();
    assert_eq!(sub.current_period_start, start_date);
    assert_eq!(sub.current_period_end, Some(expected_trial_end));

    // === Phase 2: Process trial end → Active: its checkout settled the start during the trial ===
    back_to_the_present(&env);
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 2a: Active at the trial end")
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // Invoice created, verify it exists before payment
    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);

    // First invoice: starts after trial ends
    // Since billing_day_anchor=1 and trial ends on 2024-02-15,
    // the first billing period is PRORATED: 2024-02-15 to 2024-03-01 (~14 days)
    // This aligns future billing with the anchor date (1st of month)
    let expected_period_1_start = NaiveDate::from_ymd_opt(2024, 2, 15).unwrap();
    let expected_period_1_end = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();

    invoices
        .assert()
        .invoice_at(0)
        .has_billing_period_start(expected_period_1_start)
        .has_period(expected_period_1_start, expected_period_1_end)
        .check_prorated(true); // First invoice IS prorated due to anchor alignment

    // Prorated amount: ~14/29 days of February * $49 ≈ $25.34
    // The exact amount depends on the proration calculation
    let first_invoice = &invoices[0];
    assert!(
        first_invoice.total < 4900,
        "First invoice should be prorated (less than $49), got {}",
        first_invoice.total
    );
    assert!(
        first_invoice.total > 2000,
        "First invoice should be reasonable (more than $20), got {}",
        first_invoice.total
    );

    // Payment settles → Active
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 2b: Active after payment")
        .is_active()
        .has_pending_checkout(false)
        .has_cycle_index(0)
        .has_resolved_payment_method(&env, true)
        .await;

    let period_end_after_trial = sub.current_period_end;

    // === Phase 3: Process first renewal → second invoice (FULL billing cycle) ===
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert().is_active().has_cycle_index(1);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(2);

    // Second invoice: full month starting from anchor (1st)
    let expected_period_2_start = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    let expected_period_2_end = NaiveDate::from_ymd_opt(2024, 4, 1).unwrap();

    invoices
        .assert()
        .invoice_at(1)
        .has_total(4900) // Full $49.00 - no proration
        .has_billing_period_start(expected_period_2_start)
        .has_period(expected_period_2_start, expected_period_2_end)
        .check_prorated(false);

    // Verify period continuity
    assert_eq!(
        Some(sub.current_period_start),
        period_end_after_trial,
        "Second period should start where first ended"
    );
}

/// Free trial WITHOUT billing anchor - billing starts naturally from trial end.
///
/// This shows the difference when no billing_day_anchor is set:
/// - Trial ends on a specific date
/// - First invoice covers a full month from that date (no proration)
#[rstest]
#[tokio::test]
async fn test_checkout_session_free_trial_no_anchor(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());

    // Create checkout session for free trial plan WITHOUT billing anchor
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID, // $49/month, free trial
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: None, // NO anchor - billing follows trial end naturally
            net_terms: None,
            offer: Default::default(),
            trial: meteroid_domain::trials::TrialRequest::from_days(Some(14), None), // 14-day free trial
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("Failed to create checkout session");

    // Complete checkout - no payment for free trial
    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    let subscription_id = match result {
        CheckoutCompletionResult::TopUpCompleted { .. } => {
            panic!("subscription checkout returned a top-up")
        }
        CheckoutCompletionResult::Completed {
            subscription_id,
            transaction,
        } => {
            assert!(transaction.is_none(), "No payment for free trial");
            subscription_id
        }
        CheckoutCompletionResult::AwaitingPayment { .. } => {
            panic!("Free trial should not have pending payment")
        }
    };

    // === Phase 1: After checkout - TrialActive with NO invoice ===
    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .is_trial_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;
    assert_eq!(env.trial_days(subscription_id).await, Some(14));
    assert_eq!(env.billed_cycle(subscription_id).await, 0);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().assert_empty();

    // Trial period: 2024-02-01 to 2024-02-15
    let expected_trial_end = NaiveDate::from_ymd_opt(2024, 2, 15).unwrap();
    assert_eq!(sub.current_period_start, start_date);
    assert_eq!(sub.current_period_end, Some(expected_trial_end));

    // === Phase 2: Process trial end → Active: its checkout settled the start during the trial ===
    back_to_the_present(&env);
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 2a: Active at the trial end")
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // Invoice created, verify it exists before payment
    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);

    // Without billing anchor, first invoice should be a FULL month from trial end
    // Period: 2024-02-15 to 2024-03-15 (full month, no proration)
    let expected_period_1_start = NaiveDate::from_ymd_opt(2024, 2, 15).unwrap();
    let expected_period_1_end = NaiveDate::from_ymd_opt(2024, 3, 15).unwrap();

    invoices
        .assert()
        .invoice_at(0)
        .has_total(4900) // Full $49.00 - NO proration
        .has_billing_period_start(expected_period_1_start)
        .has_period(expected_period_1_start, expected_period_1_end)
        .check_prorated(false);

    // Payment settles → Active
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .with_context("Phase 2b: Active after payment")
        .is_active();
    assert_eq!(env.billed_cycle(subscription_id).await, 0);

    let period_end_after_trial = sub.current_period_end;

    // === Phase 3: Process renewal → second invoice ===
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert().is_active();
    assert_eq!(env.billed_cycle(subscription_id).await, 1);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(2);

    // Second invoice: another full month from 15th to 15th
    let expected_period_2_start = NaiveDate::from_ymd_opt(2024, 3, 15).unwrap();
    let expected_period_2_end = NaiveDate::from_ymd_opt(2024, 4, 15).unwrap();

    invoices
        .assert()
        .invoice_at(1)
        .has_total(4900)
        .has_billing_period_start(expected_period_2_start)
        .has_period(expected_period_2_start, expected_period_2_end)
        .check_prorated(false);

    // Verify period continuity
    assert_eq!(
        Some(sub.current_period_start),
        period_end_after_trial,
        "Second period should start where first ended"
    );
}

// =============================================================================
// CHECKOUT SESSION WITHOUT TRIAL
// =============================================================================

/// Full checkout session flow without trial.
///
/// Flow:
/// 1. Create checkout session without trial
/// 2. Complete checkout with payment
/// 3. Verify first invoice
/// 4. Process renewal → second invoice
/// 5. Verify both invoices have correct dates and amounts
#[rstest]
#[tokio::test]
async fn test_checkout_session_no_trial_invoice_dates(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());

    // Create checkout session without trial
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_1_LEETCODE_ID, // $35/month, no trial
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(1), // Bill on the 1st
            net_terms: None,
            offer: Default::default(),
            trial: Default::default(), // No trial
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("Failed to create checkout session");

    // Complete checkout with payment
    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500, // $35.00
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");

    let subscription_id = match result {
        CheckoutCompletionResult::TopUpCompleted { .. } => {
            panic!("subscription checkout returned a top-up")
        }
        CheckoutCompletionResult::Completed {
            subscription_id,
            transaction,
        } => {
            assert!(
                transaction.is_some(),
                "Should have payment transaction for paid subscription"
            );
            subscription_id
        }
        CheckoutCompletionResult::AwaitingPayment { .. } => {
            panic!("Payment should not be pending for mock provider")
        }
    };

    // === Phase 1: After checkout - Active with first invoice ===
    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .is_active()
        .has_pending_checkout(false)
        .has_cycle_index(0)
        .has_resolved_payment_method(&env, true)
        .await;
    assert_eq!(env.trial_days(subscription_id).await, None);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);

    // First invoice: covers the first billing period (1st to 1st)
    let expected_period_start = start_date; // 2024-03-01
    let expected_period_end = NaiveDate::from_ymd_opt(2024, 4, 1).unwrap(); // 2024-04-01

    invoices
        .assert()
        .invoice_at(0)
        .has_total(3500)
        .has_billing_period_start(start_date)
        .has_period(expected_period_start, expected_period_end)
        .check_prorated(false);

    // === Phase 2: Process first renewal → second invoice ===
    back_to_the_present(&env);
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert().is_active().has_cycle_index(1);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(2);

    // Second invoice: covers next billing period (1st to 1st)
    let expected_period_2_start = NaiveDate::from_ymd_opt(2024, 4, 1).unwrap();
    let expected_period_2_end = NaiveDate::from_ymd_opt(2024, 5, 1).unwrap();

    invoices
        .assert()
        .invoice_at(1)
        .has_total(3500)
        .has_billing_period_start(expected_period_2_start)
        .has_period(expected_period_2_start, expected_period_2_end)
        .check_prorated(false);

    // Verify subscription period dates match
    assert_eq!(
        sub.current_period_start, expected_period_2_start,
        "Subscription period start should match invoice period"
    );
    assert_eq!(
        sub.current_period_end,
        Some(expected_period_2_end),
        "Subscription period end should match invoice period"
    );
}

/// A session whose start passed while it stayed open starts its subscription on the day it is
/// paid and bills from then; a new session cannot start before today.
#[rstest]
#[tokio::test]
async fn a_checkout_paid_after_its_start_starts_on_the_day_it_is_paid(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let opened = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    let paid = opened + chrono::Days::new(5);
    let session_from = |start: NaiveDate| CreateCheckoutSession {
        tenant_id: TENANT_ID,
        customer_id: CUST_UBER_ID,
        plan_version_id: PLAN_VERSION_1_LEETCODE_ID, // $35/month, no trial
        option: None,
        billing_start_date: Some(start),
        billing_day_anchor: None,
        net_terms: None,
        offer: Default::default(),
        trial: Default::default(),
        end_date: None,
        auto_advance_invoices: true,
        charge_automatically: true,
        invoice_memo: None,
        purchase_order: None,
        payment_methods_config: None,
        components: None,
        add_ons: None,
        coupon_code: None,
        coupon_ids: vec![],
        expires_in_hours: Some(24 * 30),
        metadata: None,
        checkout_type: CheckoutType::SelfServe,
        subscription_id: None,
        change_date: None,
        billing_cycle: None,
        success_url: None,
        cancel_url: None,
        resource_id: None,
    };

    env.set_now(opened.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    let session = env
        .store()
        .create_checkout_session(session_from(opened))
        .await
        .expect("a checkout starting today");

    env.set_now(paid.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    let refused = env
        .store()
        .create_checkout_session(session_from(opened))
        .await
        .expect_err("a checkout starting before today");
    assert!(
        matches!(
            refused.current_context(),
            meteroid_domain::errors::StoreError::InvalidArgument(message)
                if message.contains("A checkout starts today")
        ),
        "{refused:?}"
    );

    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should succeed");
    let subscription_id = match result {
        CheckoutCompletionResult::Completed {
            subscription_id, ..
        } => subscription_id,
        other => panic!("the mock provider settles at once: {other:?}"),
    };

    let sub = env.get_subscription(subscription_id).await;
    sub.assert().is_active();
    assert_eq!(sub.start_date, paid);
    assert_eq!(sub.billing_start_date.unwrap_or(sub.start_date), paid);
    assert_eq!(sub.current_period_start, paid);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_total(3500)
        .has_billing_period_start(paid)
        .has_period(paid, NaiveDate::from_ymd_opt(2024, 4, 6).unwrap())
        .check_prorated(false);
}

// =============================================================================
// CHECKOUT SESSION WITH 100% COUPON (ZERO AMOUNT)
// =============================================================================

/// Checkout session with 100% coupon: zero amount checkout should succeed.
/// Creates invoice with 0 total, activates subscription, no payment transaction.
#[rstest]
#[tokio::test]
async fn test_checkout_session_100_percent_coupon(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());

    // Create a 100% discount coupon
    let coupon_id = env.create_percentage_coupon("SESSION100", 100).await;

    // Create checkout session with coupon - use plan without trial
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_1_LEETCODE_ID, // $35/month, no trial
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(15),
            net_terms: None,
            offer: Default::default(),
            trial: meteroid_domain::trials::TrialRequest::None, // Explicitly no trial
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![coupon_id],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("Failed to create checkout session");

    // Complete checkout with zero amount (100% discount)
    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // Zero amount due to 100% coupon
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout with 100% coupon should succeed");

    let subscription_id = match result {
        CheckoutCompletionResult::TopUpCompleted { .. } => {
            panic!("subscription checkout returned a top-up")
        }
        CheckoutCompletionResult::Completed {
            subscription_id,
            transaction,
        } => {
            assert!(
                transaction.is_none(),
                "Should NOT have payment transaction for zero amount"
            );
            subscription_id
        }
        CheckoutCompletionResult::AwaitingPayment { .. } => {
            panic!("Zero amount checkout should not be awaiting payment")
        }
    };

    // === Verify subscription is active ===
    let sub = env.get_subscription(subscription_id).await;
    sub.assert()
        .is_active()
        .has_pending_checkout(false)
        .has_cycle_index(0)
        .has_resolved_payment_method(&env, true)
        .await;

    // === Verify invoice exists with 0 total ===
    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);

    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice with 100% coupon")
        .has_subtotal(3500) // $35.00 base
        .has_discount(3500) // 100% discount
        .has_total(0) // $0 after 100% discount
        .has_coupons_count(1);

    // === Process renewal - coupon still active (no recurring_value limit) ===
    back_to_the_present(&env);
    env.process_cycles().await;

    let sub = env.get_subscription(subscription_id).await;
    sub.assert().is_active().has_cycle_index(1);

    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(2);

    // Second invoice also has 100% discount (coupon has no cycle limit)
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Second invoice with 100% coupon")
        .has_total(0)
        .has_coupons_count(1);
}

/// A declined charge during checkout must NOT create a subscription, but MUST
/// leave one committed `Failed` transaction linked to the session (audit + webhook
/// target) — and must return promptly rather than deadlock on the session lock.
#[rstest]
#[tokio::test]
async fn test_checkout_declined_charge_persists_failed_transaction(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.set_mock_payment_failure(true).await; // charge is declined

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());

    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_PAID_TRIAL_ID, // $99/month, charges at checkout
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(15),
            net_terms: None,
            offer: Default::default(),
            trial: meteroid_domain::trials::TrialRequest::from_days(Some(7), None),
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("Failed to create checkout session");

    // Bound the call: a hang here is the FOR UPDATE/FK deadlock regression.
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        env.services().complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            9900,
            "EUR".to_string(),
            None,
        ),
    )
    .await
    .expect("complete_checkout must return, not hang (deadlock regression)");

    assert!(result.is_err(), "declined charge must fail the checkout");

    let txs = env.get_transactions_by_checkout_session(session.id).await;
    assert_eq!(txs.len(), 1, "exactly one failed transaction recorded");
    let tx = &txs[0];
    assert_eq!(tx.status, PaymentStatusEnum::Failed);
    assert_eq!(tx.amount, 9900);
    assert_eq!(tx.currency, "EUR");
    assert_eq!(tx.checkout_session_id, Some(session.id));
    assert!(tx.error_type.is_some(), "decline reason recorded");
}

/// A checkout previewed today for a subscription billing from March 1 previews its fees living
/// from March 1, as completing it inserts them (R-084).
#[rstest]
#[tokio::test]
async fn a_checkout_preview_s_fees_live_from_its_billing_start(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let start_date = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            resource_id: None,
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(1),
            net_terms: None,
            offer: Default::default(),
            trial: Default::default(),
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
        })
        .await
        .expect("checkout session");

    let details = env
        .services()
        .build_preview_subscription_details(&session, TENANT_ID, None)
        .await
        .expect("preview");
    assert!(!details.price_components.is_empty());
    assert!(
        details
            .price_components
            .iter()
            .all(|component| component.effective_from == start_date)
    );
    assert!(
        details
            .add_ons
            .iter()
            .all(|add_on| add_on.effective_from == start_date)
    );
}

/// A checkout charges the first invoice creation bills: with an annual fee listed before a
/// monthly one, the subscription bills monthly, its shortest cadence, and so does the checkout.
#[rstest]
#[tokio::test]
async fn a_mixed_cadence_checkout_charges_the_first_invoice_creation_bills(
    #[future] test_env: TestEnv,
) {
    use crate::data::plans::{PlanSeed, SeedComp};
    use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
    use meteroid_domain::{BillingPeriodEnum, BillingType, SubscriptionFeeBillingPeriod};
    use rust_decimal_macros::dec;

    let env = test_env.await;
    env.seed_payments().await;
    let plan_version_id = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Annual and monthly", plan_version_id)
        .components(vec![
            SeedComp::rate(
                PriceComponentId::new(),
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Annual,
                dec!(1200),
            ),
            SeedComp::extra_recurring(
                PriceComponentId::new(),
                "Support",
                PRODUCT_EXTRA_ADVANCE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                dec!(50),
                1,
                BillingType::Advance,
            ),
        ])
        .seed(&mut env.conn().await)
        .await
        .unwrap();

    let start_date = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    env.set_now(start_date.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    let session = env
        .store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id,
            option: None,
            billing_start_date: Some(start_date),
            billing_day_anchor: Some(1),
            net_terms: None,
            offer: Default::default(),
            trial: Default::default(),
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("checkout session");

    let preview = env
        .services()
        .build_preview_subscription_details(&session, TENANT_ID, None)
        .await
        .expect("preview");
    assert_eq!(
        preview.price_components[0].period,
        SubscriptionFeeBillingPeriod::Annual,
        "the annual fee comes first"
    );
    assert_eq!(preview.subscription.period, BillingPeriodEnum::Monthly);

    // The year's platform fee and the first month of support, both in advance.
    let charged = 125_000;
    let result = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            charged,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("the checkout charges what the first invoice bills");
    let CheckoutCompletionResult::Completed {
        subscription_id, ..
    } = result
    else {
        panic!("the checkout completes");
    };

    let sub = env.get_subscription(subscription_id).await;
    assert!(matches!(sub.period, DieselBillingPeriodEnum::Monthly));
    let invoices = env.get_invoices(subscription_id).await;
    invoices.assert().has_count(1);
    invoices.assert().invoice_at(0).has_total(charged as i64);
}
