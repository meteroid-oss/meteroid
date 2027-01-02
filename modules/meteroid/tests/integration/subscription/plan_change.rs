//! Plan change integration tests.
//!
//! Tests for scheduling, previewing, canceling, and executing plan changes.
//! Uses product-backed plans (Starter & Pro) where components match by product_id.

use chrono::{NaiveDate, NaiveTime};
use common_domain::ids::*;
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use rstest::rstest;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::uuid;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp, SeedPrice, default_option_id, option_id};
use crate::harness::{
    InvoicesAssertExt, SubscriptionAssertExt, TestEnv, subscription, test_env, test_env_with_usage,
};
use common_domain::timezone::UtcDay;
use meteroid_domain::prices::Pricing;
use meteroid_domain::subscription_components::{ComponentParameterization, ComponentParameters};
use meteroid_domain::{BillingType, SlotUpgradeBillingMode, UsagePeriod, UsagePricingModel};
use meteroid_store::clients::usage::{
    GroupedUsageData, MockUsageClient, MockUsageDataParams, UsageData,
};
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;
use meteroid_store::repositories::subscriptions::{
    CancellationEffectiveAt, SubscriptionInterfaceAuto,
};
use rust_decimal::Decimal;

/// What the change's credit notes credited on the subscription's invoices, tax included.
async fn credited_by_notes(env: &TestEnv, sub_id: SubscriptionId) -> i64 {
    let mut credited = 0;
    for invoice in env.get_invoices(sub_id).await {
        for note in env
            .store()
            .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
            .await
            .expect("credit notes")
        {
            credited += note.total.abs();
        }
    }
    credited
}

// =============================================================================
// PREVIEW
// =============================================================================

/// Preview returns matched, added, and removed components.
/// Starter→Pro: both share Platform Fee and Seats products, so all matched, none added/removed.
#[rstest]
#[tokio::test]
async fn test_preview_plan_change(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let result = env
        .services()
        .preview_plan_change(sub_id, TENANT_ID, PLAN_VERSION_PRO_ID, vec![], None)
        .await
        .expect("preview_plan_change failed");

    let preview = &result.preview;

    // Both plans share the same 2 products → 2 matched, 0 added, 0 removed
    assert_eq!(preview.matched.len(), 2, "expected 2 matched components");
    assert!(preview.added.is_empty(), "expected no added components");
    assert!(preview.removed.is_empty(), "expected no removed components");

    // Effective date should be the subscription's current_period_end
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        preview.effective_date,
        sub.current_period_end.unwrap(),
        "effective_date should match current_period_end"
    );
}

// =============================================================================
// SCHEDULE & CANCEL
// =============================================================================

/// Schedule creates a pending event at period end.
#[rstest]
#[tokio::test]
async fn test_schedule_plan_change(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let event = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");

    assert_eq!(event.subscription_id, sub_id);

    let sub = env.get_subscription(sub_id).await;
    let expected_time = sub
        .current_period_end
        .unwrap()
        .utc_and_hms_opt(0, 0, 0)
        .unwrap();
    assert_eq!(event.scheduled_time, expected_time);
}

/// Cancel removes the pending event.
#[rstest]
#[tokio::test]
async fn test_cancel_plan_change(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Schedule then cancel
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");

    env.services()
        .cancel_plan_change(common_domain::actor::Actor::System, sub_id, TENANT_ID)
        .await
        .expect("cancel_plan_change failed");

    // Scheduling again should succeed (no duplicate)
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("re-scheduling after cancel should succeed");
}

// =============================================================================
// EXECUTION
// =============================================================================

/// Full lifecycle: Starter invoice → schedule change → process_cycles → Pro invoice.
/// Validates that the first invoice is at Starter prices and the second at Pro prices.
/// Also verifies component details (price_component_id, name) after plan change.
///
/// Starter: Platform Fee €29 + Seats €10×1 = €39/mo (3900 cents)
/// Pro:     Platform Fee €99 + Seats €25×1 = €124/mo (12400 cents)
#[rstest]
#[tokio::test]
async fn test_plan_change_executes_at_period_end(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // --- Cycle 0: Starter ---

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(start_date)
        .has_period_end(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap());

    // First invoice: Starter prices
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - Starter invoice")
        .is_finalized_unpaid()
        .has_total(3900)
        .has_period(
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
        );

    // --- Schedule plan change to Pro ---

    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");

    // --- Cycle 1: process_cycles applies plan change AND renews in one pass ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_PRO_ID,
        "plan change should have been applied"
    );
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap())
        .has_period_end(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap());

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - first Pro invoice")
        .is_finalized_unpaid()
        .has_total(12400)
        .has_period(
            NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        );

    // --- Cycle 2: verify continued Pro pricing ---
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    invoices
        .assert()
        .invoice_at(2)
        .with_context("cycle 2 - continued Pro pricing")
        .is_finalized_unpaid()
        .has_total(12400)
        .has_period(
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 4, 1).unwrap(),
        );

    // --- Verify component details point to Pro plan ---
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2, "should have 2 components on Pro plan");

    // Verify each component references the correct Pro price_component_id
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(
        comp_ids.contains(&COMP_PRO_PLATFORM_FEE_ID),
        "should have Pro Platform Fee component (got {:?})",
        comp_ids
    );
    assert!(
        comp_ids.contains(&COMP_PRO_SEATS_ID),
        "should have Pro Seats component (got {:?})",
        comp_ids
    );

    for comp in &components {
        assert!(
            comp.product_id.is_some(),
            "component '{}' should have product_id set",
            comp.name
        );
    }
}

// =============================================================================
// REJECTION TESTS
// =============================================================================

/// Cannot schedule change to a draft plan version.
#[rstest]
#[tokio::test]
async fn test_plan_change_rejects_draft_target(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let result = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_DRAFT_ID,
            vec![],
        )
        .await;

    assert!(result.is_err(), "should reject draft plan version");
}

/// Cannot change to a plan billing in a different currency (one billing nothing fits every
/// currency, ADR-0028).
#[rstest]
#[tokio::test]
async fn test_plan_change_rejects_currency_mismatch(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let usd_version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "USD Pro", usd_version)
        .currency("USD")
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(2000, 2),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a USD plan that bills");

    // Sub is on EUR plan (Starter)
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Try to change to USD plan
    let result = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            usd_version,
            vec![],
        )
        .await;

    assert!(result.is_err(), "should reject currency mismatch");
}

/// Scheduling a second plan change replaces (cancels) the first one,
/// and the replacement target is what actually executes at period end.
#[rstest]
#[tokio::test]
async fn test_plan_change_replaces_existing(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // Start on LeetCode so we can schedule to both Starter and Pro
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // First schedule: LeetCode → Starter
    let first_event = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
        )
        .await
        .expect("first schedule should succeed");

    // Second schedule: LeetCode → Pro (replaces Starter change)
    let second_event = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("second schedule should succeed (replaces first)");

    assert_ne!(first_event.id, second_event.id, "should be a new event");

    // Only one pending plan change should exist
    let mut conn = env.conn().await;
    let pending = diesel_models::subscription_changes::SubscriptionChangeRow::list_pending(
        &mut conn,
        &TENANT_ID,
        sub_id,
        &[
            diesel_models::enums::SubscriptionChangeKindEnum::PlanChange,
            diesel_models::enums::SubscriptionChangeKindEnum::Amendment,
        ],
    )
    .await
    .expect("query pending changes");

    assert_eq!(pending.len(), 1, "should have exactly one pending event");
    assert_eq!(
        pending[0].id, second_event.id,
        "pending event should be the second one"
    );

    // Execute: process_cycles should apply Pro (the replacement), not Starter
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_PRO_ID,
        "subscription should be on Pro (the replacement), not Starter"
    );
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap())
        .has_period_end(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap());

    // Should have: initial LeetCode invoice + Pro renewal invoice
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - Pro invoice after replacement")
        .is_finalized_unpaid()
        .has_total(12400)
        .has_period(
            NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        );

    // Components should reference Pro price_component_ids
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2, "should have 2 Pro components");
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(
        comp_ids.contains(&COMP_PRO_PLATFORM_FEE_ID),
        "should have Pro Platform Fee component (got {:?})",
        comp_ids
    );
    assert!(
        comp_ids.contains(&COMP_PRO_SEATS_ID),
        "should have Pro Seats component (got {:?})",
        comp_ids
    );
}

/// Cannot schedule on a pending subscription.
#[rstest]
#[tokio::test]
async fn test_plan_change_rejects_inactive_subscription(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a PendingActivation subscription (Manual, not yet activated)
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .manual()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_pending_activation();

    let result = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await;

    assert!(
        result.is_err(),
        "should reject plan change on pending subscription"
    );
}

/// Cannot schedule a change to the current plan version.
#[rstest]
#[tokio::test]
async fn test_plan_change_rejects_same_plan_version(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Schedule change to the same plan version
    let result = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
        )
        .await;

    assert!(
        result.is_err(),
        "should reject plan change to current plan version"
    );

    // Also test immediate path
    let result = env
        .services()
        .apply_plan_change_immediate(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
        )
        .await;

    assert!(
        result.is_err(),
        "should reject immediate change to current plan version"
    );
}

// =============================================================================
// IMMEDIATE PLAN CHANGE
// =============================================================================

/// Immediate mid-period upgrade: Starter→Pro with deterministic proration.
///
/// Fixed dates: start Jan 1, period [Jan 1, Feb 1] = 31 days, change on Jan 16 → 16 days remaining.
/// factor = 16/31
///
/// Starter: Platform Fee €29 + Seats €10×1 = €39/mo (3900 cents)
/// Pro:     Platform Fee €99 + Seats €25×1 = €124/mo (12400 cents)
///
/// Expected adjustment (per-component rounding):
///   Credit Platform: -(2900 × 16/31).round() = -1497
///   Credit Seats:    -(1000 × 16/31).round() = -516
///   Charge Platform:  (9900 × 16/31).round() = 5110
///   Charge Seats:     (2500 × 16/31).round() = 1290
///   Net: -1497 + -516 + 5110 + 1290 = 4387
#[rstest]
#[tokio::test]
async fn test_immediate_plan_change_upgrade(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(start_date)
        .has_period_end(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap());

    // Apply immediate upgrade at Jan 16
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            change_date,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice for non-zero proration"
    );

    // Subscription should now be on Pro plan
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_PRO_ID,
        "plan_version_id should be Pro"
    );
    sub.assert().is_active().has_cycle_index(0);

    // Components should be Pro components with correct IDs
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2, "should have 2 Pro components");
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(
        comp_ids.contains(&COMP_PRO_PLATFORM_FEE_ID),
        "should have Pro Platform Fee component"
    );
    assert!(
        comp_ids.contains(&COMP_PRO_SEATS_ID),
        "should have Pro Seats component"
    );

    // Verify temporal bounds on all components (active + closed)
    let all_components = env
        .get_all_subscription_components(
            sub_id,
            start_date,
            change_date + chrono::Duration::days(1),
        )
        .await;
    assert_eq!(
        all_components.len(),
        4,
        "should have 4 total components (2 closed Starter + 2 active Pro)"
    );

    let closed: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_some())
        .collect();
    for c in &closed {
        assert_eq!(
            c.effective_to,
            Some(change_date),
            "closed component '{}' should have effective_to = change_date",
            c.name
        );
    }

    let active: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_none())
        .collect();
    for c in &active {
        assert_eq!(
            c.effective_from, change_date,
            "new component '{}' should have effective_from = change_date",
            c.name
        );
    }

    // Should have: initial Starter invoice + adjustment invoice
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);

    // Adjustment invoice should be finalized and prorated
    invoices
        .assert()
        .invoice_at(1)
        .with_context("adjustment invoice")
        .has_status(meteroid_domain::enums::InvoiceStatusEnum::Finalized)
        .check_prorated(true);

    // Hardcoded expected proration: 16 days remaining out of 31-day period (Jan 1→Feb 1)
    // Credit Platform: -(2900 × 16/31).round() = -1497 } on a note cancelling that much of the
    // Credit Seats:    -(1000 × 16/31).round() = -516  } unpaid Starter invoice
    // Charge Platform:  (9900 × 16/31).round() = 5110
    // Charge Seats:     (2500 × 16/31).round() = 1290
    // Net: 6400 - 2013 = 4387
    assert_eq!(credited_by_notes(&env, sub_id).await, 2013);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("upgrade adjustment")
        .has_total(6400)
        .has_amount_due(6400)
        .has_payment_status(meteroid_domain::InvoicePaymentStatus::Unpaid);

    // Customer balance should be unchanged (no credit for upgrades)
    let sub = env.get_subscription(sub_id).await;
    let balance = env.invoice_credit_balance_minor(sub.customer_id).await;
    assert_eq!(balance, 0, "customer balance should remain 0 after upgrade");
}

/// Immediate upgrade from Starter (1 seat) to Pro asking for 5 seats on Jan 16: the 5 are held
/// from then and billed, Pro's seats 5 × 2500 × 16/31 = 6452 beside its fee's 5110 (11562); the
/// Starter days given back on notes, 2013, as without a count.
/// Rules: R-108, R-137
#[rstest]
#[tokio::test]
async fn an_immediate_upgrade_bills_the_seats_it_asks_for(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    env.services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![ComponentParameterization {
                component_id: COMP_PRO_SEATS_ID,
                parameters: ComponentParameters {
                    initial_slot_count: Some(5),
                    billing_period: None,
                    committed_capacity: None,
                },
            }],
            change_date,
        )
        .await
        .expect("an immediate upgrade to 5 seats");

    let seats = env
        .store()
        .get_active_slots_value(
            TENANT_ID,
            sub_id,
            QUANTITY_SEATS_ID,
            Some(change_date.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("seats on Jan 16");
    assert_eq!(seats, 5);
    assert_eq!(credited_by_notes(&env, sub_id).await, 2013);
    env.get_invoices(sub_id)
        .await
        .assert()
        .has_count(2)
        .invoice_at(1)
        .with_context("the upgrade's adjustment")
        .has_total(5_110 + 6_452);
}

/// Immediate downgrade: Pro→Starter produces a negative adjustment (credit).
///
/// Fixed dates: start Jan 1, period [Jan 1, Feb 1] = 31 days, change on Jan 16 → 16 days remaining.
/// factor = 16/31
///
/// Pro:     Platform Fee €99 (9900) + Seats €25×1 (2500) = €124/mo (12400 cents)
/// Starter: Platform Fee €29 (2900) + Seats €10×1 (1000) = €39/mo (3900 cents)
///
/// Expected adjustment:
///   Credit Platform: -(9900 × 16/31).round() = -5110
///   Credit Seats:    -(2500 × 16/31).round() = -1290
///   Charge Platform:  (2900 × 16/31).round() = 1497
///   Charge Seats:     (1000 × 16/31).round() = 516
///   Net: -5110 + -1290 + 1497 + 516 = -4387
#[rstest]
#[tokio::test]
async fn test_immediate_plan_change_downgrade(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();

    // Start on the more expensive Pro plan
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PRO_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            change_date,
        )
        .await
        .expect("immediate downgrade should succeed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice for downgrade"
    );

    // Subscription should now be on Starter
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);

    // Adjustment should be negative (credit)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);

    // Pro's unused 6400 cancels that much of its unpaid invoice; Starter's 2013 is billed.
    invoices
        .assert()
        .invoice_at(1)
        .with_context("downgrade adjustment")
        .has_total(2013)
        .has_amount_due(2013)
        .has_payment_status(meteroid_domain::InvoicePaymentStatus::Unpaid);
    assert_eq!(credited_by_notes(&env, sub_id).await, 6400);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Pro invoice, its unused part cancelled")
        .has_amount_due(12400 - 6400);

    // Owed in all: 6000 + 2013 = 12400 - 4387, as the netted proration was; no balance credit.
    let sub = env.get_subscription(sub_id).await;
    let balance = env.invoice_credit_balance_minor(sub.customer_id).await;
    assert_eq!(
        balance, 0,
        "an unpaid invoice's debt is cancelled, not credited"
    );
}

/// Starter → Pro on Jan 16, 16 of January's 31 days left, each document line read from the
/// facts the change wrote:
///   adjustment, Jan 16..Feb 1: Platform Fee (prorated) 9900 × 16/31 = 5109.68 → 5110
///                              Seats (prorated)        2500 × 16/31 = 1290.32 → 1290
///   note on January's invoice, Jan 1..Feb 1, by unused time:
///                              Platform Fee −(2900 × 16/31 = 1496.77 → 1497)
///                              Seats        −(1000 × 16/31 =  516.13 →  516)
/// Rules: R-077, R-079, R-080
#[rstest]
#[tokio::test]
async fn an_immediate_upgrade_bills_and_gives_back_each_line_from_the_facts(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            change_date,
        )
        .await
        .expect("immediate upgrade");

    let invoices = env.get_invoices(sub_id).await;
    let adjustment = invoices
        .iter()
        .find(|invoice| Some(invoice.id) == result.adjustment_invoice_id)
        .expect("adjustment invoice");
    let mut billed: Vec<(String, NaiveDate, NaiveDate, i64)> = adjustment
        .line_items
        .iter()
        .map(|line| {
            (
                line.name.clone(),
                line.start_date,
                line.end_date,
                line.amount_subtotal,
            )
        })
        .collect();
    billed.sort();
    assert_eq!(
        billed,
        vec![
            (
                "Platform Fee (prorated)".to_owned(),
                change_date,
                feb1,
                5_110
            ),
            ("Seats (prorated)".to_owned(), change_date, feb1, 1_290),
        ]
    );

    let january = &invoices[0];
    assert_eq!(january.billing_period_start, start_date);
    let notes = env
        .store()
        .list_credit_notes_by_invoice_id(TENANT_ID, january.id)
        .await
        .expect("credit notes");
    assert_eq!(notes.len(), 1, "one note on January's invoice");
    let mut credited: Vec<(String, NaiveDate, NaiveDate, i64)> = notes[0]
        .line_items
        .iter()
        .map(|line| {
            (
                line.name.clone(),
                line.start_date,
                line.end_date,
                line.amount_subtotal,
            )
        })
        .collect();
    credited.sort();
    assert_eq!(
        credited,
        vec![
            ("Platform Fee".to_owned(), start_date, feb1, -1_497),
            ("Seats".to_owned(), start_date, feb1, -516),
        ]
    );
    assert_eq!(result.credit_note_ids, vec![notes[0].id]);
}

/// Immediate change cancels any pending scheduled plan change.
#[rstest]
#[tokio::test]
async fn test_immediate_plan_change_cancels_pending_scheduled(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Schedule an end-of-period change first
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule should succeed");

    // Now apply immediate change (same target)
    env.services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            change_date,
        )
        .await
        .expect("immediate should succeed even with pending scheduled");

    // Pending scheduled events should be cancelled
    let mut conn = env.conn().await;
    let pending = diesel_models::subscription_changes::SubscriptionChangeRow::list_pending(
        &mut conn,
        &TENANT_ID,
        sub_id,
        &[
            diesel_models::enums::SubscriptionChangeKindEnum::PlanChange,
            diesel_models::enums::SubscriptionChangeKindEnum::Amendment,
        ],
    )
    .await
    .expect("query pending changes");

    assert!(
        pending.is_empty(),
        "pending scheduled events should be cancelled after immediate change"
    );
}

/// Preview with Immediate mode returns proration summary and change direction.
#[rstest]
#[tokio::test]
async fn test_preview_immediate_plan_change(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // An immediate preview is dated on the billing clock's today: the subscription starts that
    // day, pinned mid-month so the result does not depend on the date the test runs.
    let today = NaiveDate::from_ymd_opt(2027, 3, 16).unwrap();
    env.set_now(today.utc_and_hms_opt(10, 0, 0).unwrap().and_utc());

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(today)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let result = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            Some(meteroid_domain::subscription_changes::PlanChangeMode::Immediate),
        )
        .await
        .expect("preview failed");

    // Should detect upgrade direction
    assert_eq!(
        result.change_direction,
        meteroid_domain::subscription_changes::ChangeDirection::Upgrade,
        "Starter→Pro should be detected as Upgrade"
    );

    // Should include proration summary for Immediate mode
    let proration = result
        .proration
        .expect("proration should be present for Immediate mode");
    assert!(
        proration.charges_total_cents > 0,
        "charges should be positive"
    );
    assert!(
        proration.credits_total_cents < 0,
        "credits should be negative"
    );
    assert!(
        proration.net_amount_cents > 0,
        "net should be positive for upgrade"
    );
    assert!(proration.days_remaining > 0, "days_remaining should be > 0");
    assert!(proration.days_in_period > 0, "days_in_period should be > 0");
}

/// End-of-period plan change: verifies temporal component rotation.
/// Checks that old components are closed and new ones are created with correct dates.
#[rstest]
#[tokio::test]
async fn test_end_of_period_change_with_temporal_rotation(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let apply_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Verify initial Starter components
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2, "Starter should have 2 components");
    let starter_comp_ids: Vec<_> = components.iter().map(|c| c.id).collect();

    // Schedule end-of-period change
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");

    // Process cycles to apply the change
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_PRO_ID);
    sub.assert().is_active().has_cycle_index(1);

    // Query ALL components (active + closed) to verify temporal rotation
    let all_components = env
        .get_all_subscription_components(sub_id, start_date, apply_date + chrono::Duration::days(1))
        .await;

    // Should have 4 total: 2 closed Starter + 2 active Pro
    assert_eq!(
        all_components.len(),
        4,
        "should have 4 total components (2 closed Starter + 2 active Pro)"
    );

    // Verify old Starter components are closed with effective_to = apply_date
    let closed: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_some())
        .collect();
    assert_eq!(closed.len(), 2, "should have 2 closed Starter components");
    for c in &closed {
        assert_eq!(
            c.effective_from, start_date,
            "closed component '{}' should have effective_from = start_date",
            c.name
        );
        assert_eq!(
            c.effective_to,
            Some(apply_date),
            "closed component '{}' should have effective_to = apply_date",
            c.name
        );
        assert!(
            starter_comp_ids.contains(&c.id),
            "closed component should be one of the original Starter components"
        );
    }

    // Verify new Pro components are active with effective_from = apply_date
    let active: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_none())
        .collect();
    assert_eq!(active.len(), 2, "should have 2 active Pro components");
    for c in &active {
        assert_eq!(
            c.effective_from, apply_date,
            "active component '{}' should have effective_from = apply_date",
            c.name
        );
        assert!(
            c.product_id.is_some(),
            "active component '{}' should have product_id",
            c.name
        );
    }

    // Renewal should bill at Pro prices
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Pro renewal after end-of-period change")
        .is_finalized_unpaid()
        .has_total(12400);
}

// =============================================================================
// SLOT PRESERVATION
// =============================================================================

/// Slot count is preserved across end-of-period plan changes.
/// Also verifies MRR is updated correctly after the change.
///
/// Starter: Platform Fee €29 + Seats €10×10 = €129/mo (12900 cents)
/// Pro:     Platform Fee €99 + Seats €25×10 = €349/mo (34900 cents)
#[rstest]
#[tokio::test]
async fn test_plan_change_preserves_slot_count(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // --- Create Starter subscription (default 1 seat) ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active().has_cycle_index(0);

    // Verify initial slot count = 1 (min_slots default)
    let slots = env
        .store()
        .get_active_slots_value(TENANT_ID, sub_id, QUANTITY_SEATS_ID, None)
        .await
        .expect("get initial slots");
    assert_eq!(slots, 1, "should start with 1 seat (min_slots default)");

    // --- Add 9 more seats (total 10) ---
    env.services()
        .update_subscription_slots_for_test(
            TENANT_ID,
            sub_id,
            COMP_STARTER_SEATS_ID,
            9,
            SlotUpgradeBillingMode::Optimistic,
            NaiveDate::from_ymd_opt(2024, 1, 2).map(|t| t.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("add 9 seats");

    let slots = env
        .store()
        .get_active_slots_value(TENANT_ID, sub_id, QUANTITY_SEATS_ID, None)
        .await
        .expect("get slots after upgrade");
    assert_eq!(slots, 10, "should have 10 seats after upgrade");

    // --- Schedule plan change to Pro ---
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");

    // --- Process cycles: applies plan change and renews at Pro pricing ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_PRO_ID,
        "should be on Pro plan"
    );
    sub.assert().is_active().has_cycle_index(1);

    // --- Verify slot count is still 10 after plan change ---
    let slots = env
        .store()
        .get_active_slots_value(
            TENANT_ID,
            sub_id,
            QUANTITY_SEATS_ID,
            NaiveDate::from_ymd_opt(2024, 2, 1).map(|t| t.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("get slots after plan change");
    assert_eq!(
        slots, 10,
        "slot count should be preserved across plan change"
    );

    // --- Verify Pro invoice bills for 10 seats ---
    // Pro: Platform Fee €99 (9900) + Seats €25×10 (25000) = €349 (34900)
    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .invoice_at(invoices.len() - 1)
        .with_context("Pro invoice should bill for 10 seats")
        .is_finalized_unpaid()
        .has_total(34900);

    // --- Verify MRR reflects 10 seats at Pro pricing ---
    // MRR = Platform Fee €99 (9900) + Seats €25×10 (25000) = €349 (34900)
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("MRR after plan change with 10 seats")
        .has_mrr(34900);
}

/// Seats bought after a plan change was scheduled carry over: Starter with 10 seats, a change to
/// Pro scheduled on Feb 1 for Mar 1, 3 seats bought on Feb 10. Pro starts Mar 1 with 13 seats,
/// billed at its price: Platform Fee 9900 + Seats 2500 × 13 = 42400.
/// Rules: R-108
#[rstest]
#[tokio::test]
async fn seats_bought_after_a_plan_change_is_scheduled_carry_over(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let target = PLAN_VERSION_PRO_ID;
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let add = |seats: i32, on: NaiveDate| {
        let env = &env;
        async move {
            env.services()
                .update_subscription_slots_for_test(
                    TENANT_ID,
                    sub_id,
                    COMP_STARTER_SEATS_ID,
                    seats,
                    SlotUpgradeBillingMode::Optimistic,
                    Some(on.utc_and_time(NaiveTime::MIN)),
                )
                .await
                .expect("add seats");
        }
    };
    add(9, day(1, 2)).await;
    env.process_cycles().await;
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            target,
            vec![],
        )
        .await
        .expect("schedule the change for Mar 1");
    add(3, day(2, 10)).await;
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, target);
    let seats = env
        .store()
        .get_active_slots_value(
            TENANT_ID,
            sub_id,
            QUANTITY_SEATS_ID,
            Some(day(3, 1).utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("seats on Mar 1");
    assert_eq!(seats, 13);
    let march = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(3, 1))
        .expect("the Mar 1 invoice");
    assert_eq!(march.total, 42_400, "{:?}", march.line_items);
}

/// A change setting its seats explicitly starts from them, plus the seats bought or removed since
/// it was scheduled: Starter with 10 seats, a change to Pro with 5 scheduled on Feb 1 for Mar 1,
/// 3 seats bought on Feb 10. Pro starts with 8 seats: 9900 + 2500 × 8 = 29900. Also removing 2
/// on Feb 15, 6 seats: 24900; 2 removed before the change was scheduled are its count's, 5: 22400.
/// Rules: R-108
#[rstest]
#[case::bought(&[(3, (2, 10))], &[], 8)]
#[case::bought_and_removed(&[(3, (2, 10)), (-2, (2, 15))], &[], 6)]
#[case::removed_before(&[], &[(-2, (1, 20))], 5)]
#[tokio::test]
async fn a_change_setting_its_seats_adds_those_changed_since_it_was_scheduled(
    #[future] test_env: TestEnv,
    #[case] after: &[(i32, (u32, u32))],
    #[case] before: &[(i32, (u32, u32))],
    #[case] expected: i32,
) {
    let env = test_env.await;
    let target = PLAN_VERSION_PRO_ID;
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let add = |seats: i32, on: NaiveDate| {
        let env = &env;
        async move {
            env.services()
                .update_subscription_slots_for_test(
                    TENANT_ID,
                    sub_id,
                    COMP_STARTER_SEATS_ID,
                    seats,
                    SlotUpgradeBillingMode::Optimistic,
                    Some(on.utc_and_time(NaiveTime::MIN)),
                )
                .await
                .expect("change seats");
        }
    };
    add(9, day(1, 2)).await;
    for (seats, (m, d)) in before {
        add(*seats, day(*m, *d)).await;
    }
    env.process_cycles().await;
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            target,
            vec![ComponentParameterization {
                component_id: COMP_PRO_SEATS_ID,
                parameters: ComponentParameters {
                    initial_slot_count: Some(5),
                    billing_period: None,
                    committed_capacity: None,
                },
            }],
        )
        .await
        .expect("schedule the change for Mar 1");
    for (seats, (m, d)) in after {
        add(*seats, day(*m, *d)).await;
    }
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, target);
    let seats = env
        .store()
        .get_active_slots_value(
            TENANT_ID,
            sub_id,
            QUANTITY_SEATS_ID,
            Some(day(3, 1).utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("seats on Mar 1");
    assert_eq!(seats, expected as u32);
    let march = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(3, 1))
        .expect("the Mar 1 invoice");
    assert_eq!(
        march.total,
        9_900 + 2_500 * i64::from(expected),
        "{:?}",
        march.line_items
    );
}

/// Starter previewing Pro at 5 seats, then at 2: the MRR after counts the seats asked for, Pro's
/// seat at 25.00, so the two previews differ by 3 × 2500, not by nothing (the seats held).
/// Rules: R-108, R-137
#[rstest]
#[tokio::test]
async fn a_plan_change_preview_books_the_seats_it_sets(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let mrr_after = |seats: u32| {
        let env = &env;
        async move {
            env.services()
                .preview_plan_change_in_full(
                    sub_id,
                    TENANT_ID,
                    PLAN_VERSION_PRO_ID,
                    vec![ComponentParameterization {
                        component_id: COMP_PRO_SEATS_ID,
                        parameters: ComponentParameters {
                            initial_slot_count: Some(seats),
                            billing_period: None,
                            committed_capacity: None,
                        },
                    }],
                    None,
                )
                .await
                .expect("the preview")
                .outcome
                .mrr_after_cents
                .expect("its MRR after")
        }
    };
    let five = mrr_after(5).await;
    let two = mrr_after(2).await;
    assert_eq!(five - two, 3 * 2_500);
}

/// A plan change to Team, selling its seats under a product of its own counting `quantity`,
/// scheduled on Feb 1 for Mar 1 from Starter with 10 seats; 3 seats bought on Feb 10 on
/// Starter's. Returns the subscription and Team's version.
async fn starter_to_team_counting(
    env: &TestEnv,
    quantity: common_domain::ids::ManagedQuantityId,
) -> (SubscriptionId, PlanVersionId) {
    use diesel_models::run::RunQueryDsl;
    use meteroid_domain::price_components::{DowngradePolicy, UpgradePolicy};
    use meteroid_domain::prices::FeeStructure;
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let product = ProductId::new();
    diesel::insert_into(diesel_models::schema::product::table)
        .values(&diesel_models::products::ProductRowNew {
            id: product,
            name: "Team seats".to_string(),
            description: None,
            tenant_id: TENANT_ID,
            product_family_id: PRODUCT_FAMILY_ID,
            catalog: true,
            tax_category_id: None,
            icon: None,
            color: None,
        })
        .execute(&mut env.conn().await)
        .await
        .expect("a seat product of the target plan");
    let team = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Team", team)
        .components(vec![
            SeedComp::rate(
                PriceComponentId::new(),
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::new(99, 0),
            ),
            SeedComp::slot(
                PriceComponentId::new(),
                "Seats",
                product,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::new(25, 0),
            )
            .with_structure(FeeStructure::Slot {
                unit_name: "Seats".to_string(),
                quantity_id: Some(quantity),
                upgrade_policy: UpgradePolicy::Prorated,
                downgrade_policy: DowngradePolicy::RemoveAtEndOfPeriod,
            }),
        ])
        .seed(&mut env.conn().await)
        .await
        .unwrap();
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let add = |seats: i32, on: NaiveDate| async move {
        env.services()
            .update_subscription_slots_for_test(
                TENANT_ID,
                sub_id,
                COMP_STARTER_SEATS_ID,
                seats,
                SlotUpgradeBillingMode::Optimistic,
                Some(on.utc_and_time(NaiveTime::MIN)),
            )
            .await
            .expect("add seats");
    };
    add(9, day(1, 2)).await;
    env.process_cycles().await;
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            team,
            vec![],
        )
        .await
        .expect("schedule the change for Mar 1");
    add(3, day(2, 10)).await;
    (sub_id, team)
}

/// The seats of `quantity` the subscription holds on `at`.
async fn seats_of(
    env: &TestEnv,
    sub_id: SubscriptionId,
    quantity: common_domain::ids::ManagedQuantityId,
    at: NaiveDate,
) -> u32 {
    env.store()
        .get_active_slots_value(
            TENANT_ID,
            sub_id,
            quantity,
            Some(at.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("seats")
}

/// Seats of another quantity are another count: the change scheduled from Starter (10 seats, 3
/// bought on Feb 10) to Team, whose seat charge counts a quantity of its own. Team starts Mar 1
/// at its minimum, 1 seat: 9900 + 2500 = 12400; Starter's seats stay 13.
/// Rules: R-108, R-137
#[rstest]
#[tokio::test]
async fn seats_of_another_quantity_do_not_carry_over(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let team_seats = common_domain::ids::ManagedQuantityId::new();
    diesel_models::managed_quantities::ManagedQuantityRow::insert(
        &mut env.conn().await,
        &diesel_models::managed_quantities::ManagedQuantityRowNew {
            id: team_seats,
            tenant_id: TENANT_ID,
            code: "team-seats".to_string(),
            name: "Team seats".to_string(),
        },
    )
    .await
    .expect("Team's quantity");
    let (sub_id, team) = starter_to_team_counting(&env, team_seats).await;
    assert_eq!(
        seats_of(&env, sub_id, QUANTITY_SEATS_ID, day(2, 20)).await,
        13,
        "bought on Starter's seats"
    );
    env.process_cycles().await;

    assert_eq!(env.get_subscription(sub_id).await.plan_version_id, team);
    assert_eq!(seats_of(&env, sub_id, team_seats, day(3, 1)).await, 1);
    let march = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(3, 1))
        .expect("the Mar 1 invoice");
    assert_eq!(march.total, 12_400, "{:?}", march.line_items);
}

/// Seats carry by the quantity they count, whatever product charges them: the same change, to a
/// Team whose seat product counts Starter's quantity, keeps the 13 seats, those bought after the
/// change was scheduled included: 9900 + 2500 × 13 = 42400. Before quantities were named on
/// charges, a seat fee of another product started anew at its minimum.
/// Rules: R-108, R-137
#[rstest]
#[tokio::test]
async fn seats_of_the_same_quantity_carry_over_across_products(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let (sub_id, team) = starter_to_team_counting(&env, QUANTITY_SEATS_ID).await;
    env.process_cycles().await;

    assert_eq!(env.get_subscription(sub_id).await.plan_version_id, team);
    assert_eq!(
        seats_of(&env, sub_id, QUANTITY_SEATS_ID, day(3, 1)).await,
        13
    );
    let march = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(3, 1))
        .expect("the Mar 1 invoice");
    assert_eq!(march.total, 42_400, "{:?}", march.line_items);
}

/// Slot count is preserved across immediate plan changes,
/// and the adjustment invoice prorates based on the actual slot count.
///
/// Fixed dates: start Jan 1, period [Jan 1, Feb 1] = 31 days, change on Jan 16 → 16 days remaining.
/// factor = 16/31
///
/// Starter with 5 seats: Platform Fee €29 (2900) + Seats €10×5 (5000) = €79/mo (7900 cents)
/// Pro with 5 seats:     Platform Fee €99 (9900) + Seats €25×5 (12500) = €224/mo (22400 cents)
///
/// Expected adjustment (per-component rounding):
///   Credit Platform: -(2900 × 16/31).round() = -1497
///   Credit Seats:    -(5000 × 16/31).round() = -2581
///   Charge Platform:  (9900 × 16/31).round() = 5110
///   Charge Seats:    (12500 × 16/31).round() = 6452
///   Net: -1497 + -2581 + 5110 + 6452 = 7484
#[rstest]
#[tokio::test]
async fn test_immediate_plan_change_preserves_slot_count(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();

    // --- Create Starter subscription and add seats ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Add 4 more seats (1 default + 4 = 5 total)
    env.services()
        .update_subscription_slots_for_test(
            TENANT_ID,
            sub_id,
            COMP_STARTER_SEATS_ID,
            4,
            SlotUpgradeBillingMode::Optimistic,
            Some(start_date.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("add 4 seats");

    let slots = env
        .store()
        .get_active_slots_value(TENANT_ID, sub_id, QUANTITY_SEATS_ID, None)
        .await
        .expect("get slots");
    assert_eq!(slots, 5, "should have 5 seats");

    // --- Immediate upgrade to Pro at Jan 16 ---
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            change_date,
        )
        .await
        .expect("immediate plan change failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice"
    );

    // --- Verify slot count still 5 after plan change ---
    let slots = env
        .store()
        .get_active_slots_value(TENANT_ID, sub_id, QUANTITY_SEATS_ID, None)
        .await
        .expect("get slots after immediate change");
    assert_eq!(
        slots, 5,
        "slot count should be preserved across immediate plan change"
    );

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_PRO_ID);

    // --- Verify MRR reflects 5 seats at Pro pricing ---
    // MRR = Platform Fee €99 (9900) + Seats €25×5 (12500) = €224 (22400)
    sub.assert()
        .with_context("MRR after immediate plan change with 5 seats")
        .has_mrr(22400);

    // --- Verify adjustment invoice prorates based on 5 seats ---
    // Hardcoded: 16 days remaining out of 31-day period (Jan 1→Feb 1), factor = 16/31
    // Credit Platform: -(2900 × 16/31).round() = -1497
    // Credit Seats:    -(5000 × 16/31).round() = -2581
    // Charge Platform:  (9900 × 16/31).round() = 5110
    // Charge Seats:    (12500 × 16/31).round() = 6452
    // Net: 7484
    let invoices = env.get_invoices(sub_id).await;
    let adj = &invoices[invoices.len() - 1];
    assert_eq!(adj.total, 11562, "Pro's 5110 + 6452");
    assert_eq!(
        credited_by_notes(&env, sub_id).await,
        4078,
        "Starter's 1497 + 2581 for 5 seats, across the lines that billed them: net 7484"
    );
}

// =============================================================================
// PLAN CHANGE: RATE-ONLY TO PLAN WITH SLOTS
// =============================================================================

/// Plan change from a rate-only plan (LeetCode) to a plan with slots (Starter),
/// providing initial_slot_count via ComponentParameterization.
///
/// LeetCode: €35/mo (rate only, no slots)
/// Starter: €29/mo platform fee + €10/seat (slots, min_slots=1)
///
/// Verifies:
/// - Adjustment invoice prorates correctly with added slot component
/// - Slot transactions are seeded with the provided initial_slot_count
/// - Next recurring invoice bills at the correct slot count
#[rstest]
#[tokio::test]
async fn test_plan_change_rate_only_to_plan_with_slots(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // 1. Subscribe to LeetCode (rate-only plan, €35/mo)
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // 2. Verify initial invoice (€35.00 = 3500 cents)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("LeetCode initial invoice")
        .is_finalized_unpaid()
        .has_total(3500);

    // 3. Schedule plan change to Starter with initial_slot_count = 5
    //    LeetCode products don't match Starter products, so:
    //    - Removed: LeetCode Rate (PRODUCT_LEETCODE_RATE_ID)
    //    - Added: Starter Platform Fee (PRODUCT_PLATFORM_FEE_ID)
    //    - Added: Starter Seats (PRODUCT_SEATS_ID) with 5 initial slots
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![ComponentParameterization {
                component_id: COMP_STARTER_SEATS_ID,
                parameters: ComponentParameters {
                    initial_slot_count: Some(5),
                    billing_period: None,
                    committed_capacity: None,
                },
            }],
        )
        .await
        .expect("schedule_plan_change failed");

    // 4. Process cycle → applies plan change at period boundary, then renews at Starter pricing
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_STARTER_ID,
        "plan should have changed to Starter"
    );
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap())
        .has_period_end(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap());

    // 5. Verify slot count = 5 (seeded from initial_slot_count on the Added component)
    let slots = env
        .store()
        .get_active_slots_value(
            TENANT_ID,
            sub_id,
            QUANTITY_SEATS_ID,
            NaiveDate::from_ymd_opt(2024, 2, 1).map(|d| d.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("get slots after plan change");
    assert_eq!(slots, 5, "slot count should be 5 from initial_slot_count");

    // 6. Verify first Starter invoice bills at 5 seats
    //    Platform Fee: 2900 + Seats: 5 × 1000 = 7900
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("first Starter invoice with 5 seats")
        .is_finalized_unpaid()
        .has_total(7900)
        .has_period(
            NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        );
}

/// Immediate plan change from rate-only plan (LeetCode) to plan with slots (Starter),
/// providing initial_slot_count = 5 via ComponentParameterization.
///
/// Fixed dates: start Jan 1, period [Jan 1, Feb 1] = 31 days, change on Jan 16 → 16 days remaining.
/// factor = 16/31
///
/// LeetCode: €35/mo (rate only) → Starter: €29/mo platform fee + €10/seat
/// All components are added/removed (no product match), so:
///   Credit: -(3500 × 16/31).round() = -1806
///   Charge Platform: +(2900 × 16/31).round() = 1497
///   Charge Seats 5×€10: +(5000 × 16/31).round() = 2581
///   Net: -1806 + 1497 + 2581 = 2272
#[rstest]
#[tokio::test]
async fn test_immediate_plan_change_rate_only_to_plan_with_slots(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();

    // 1. Subscribe to LeetCode (rate-only plan, €35/mo)
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // 2. Verify initial invoice
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("LeetCode initial invoice")
        .is_finalized_unpaid()
        .has_total(3500);

    // 3. Immediate plan change to Starter with initial_slot_count = 5 at Jan 16
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![ComponentParameterization {
                component_id: COMP_STARTER_SEATS_ID,
                parameters: ComponentParameters {
                    initial_slot_count: Some(5),
                    billing_period: None,
                    committed_capacity: None,
                },
            }],
            change_date,
        )
        .await
        .expect("immediate plan change failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice"
    );

    // 5. Verify slot count = 5
    let slots = env
        .store()
        .get_active_slots_value(TENANT_ID, sub_id, QUANTITY_SEATS_ID, None)
        .await
        .expect("get slots after plan change");
    assert_eq!(slots, 5, "slot count should be 5 from initial_slot_count");

    // 6. Verify adjustment invoice proration
    // Hardcoded: 16 days remaining out of 31-day period (Jan 1→Feb 1), factor = 16/31
    //   Credit LeetCode Rate: -(3500 × 16/31).round() = -1806
    //   Charge Starter Platform: (2900 × 16/31).round() = 1497
    //   Charge Starter Seats 5×€10: (5000 × 16/31).round() = 2581
    //   Net: 2272
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    assert_eq!(invoices[1].total, 4078, "Starter's 1497 + 2581");
    assert_eq!(
        credited_by_notes(&env, sub_id).await,
        1806,
        "LeetCode's rate credited on a note: net 2272"
    );

    // 7. Verify subscription is now on Starter
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
}

// =============================================================================
// USAGE TEMPORAL SPLIT
// =============================================================================

/// Helper to build a MockUsageClient with entries keyed on (metric_id, period_start, period_end).
fn build_usage_mock(entries: Vec<(MockUsageDataParams, Decimal)>) -> Arc<MockUsageClient> {
    let mut data = HashMap::new();
    for (params, value) in entries {
        let period = UsagePeriod {
            start: params.period_start,
            end: params.period_end,
        };
        data.insert(
            params,
            UsageData {
                data: vec![GroupedUsageData {
                    value,
                    dimensions: HashMap::new(),
                }],
                period,
            },
        );
    }
    Arc::new(MockUsageClient { data })
}

/// Mid-period plan change with Usage components verifies temporal split billing.
///
/// Timeline (all fixed past dates):
/// Jan 1 2025:  Create sub on Usage Alpha. Period [Jan 1, Feb 1].
///              Invoice 0: Rate €10 advance only (no usage on cycle 0).
/// Feb 1:       process_cycles → Period [Feb 1, Mar 1].
///              Invoice 1: Rate €10 advance + Usage arrear [Jan 1, Feb 1].
/// Feb 15:      apply_plan_change_immediate_at(change_date = Feb 15)
///              Adjustment invoice: prorated Rate only, NO usage.
///              Old components closed at Feb 15, new from Feb 15.
/// Mar 1:       process_cycles → Period [Mar 1, Apr 1].
///              Invoice 2: Rate €20 advance + temporal split:
///                - Old "API Calls": [Feb 1, Feb 15] at €0.10/unit
///                - New "API Calls": [Feb 15, Mar 1] at €0.20/unit
///                - New "DB Storage": [Feb 15, Mar 1] at €0.50/unit
///
/// Usage Alpha: Rate €10/mo + Usage "API Calls" on METRIC_BANDWIDTH at €0.10/unit
/// Usage Beta:  Rate €20/mo + Usage "API Calls" on METRIC_BANDWIDTH at €0.20/unit
///                          + Usage "DB Storage" on METRIC_DATABASE_SIZE at €0.50/unit
#[tokio::test]
async fn test_immediate_plan_change_usage_temporal_split() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let feb15 = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    let usage_client = build_usage_mock(vec![
        // Cycle 1 arrear: full period Jan 1 → Feb 1
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: jan1.utc_and_time(NaiveTime::MIN),
                period_end: feb1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(1000, 0), // 1000 units
        ),
        // Old API Calls: temporal split Feb 1 → Feb 15
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: feb1.utc_and_time(NaiveTime::MIN),
                period_end: feb15.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(50, 0), // 50 units
        ),
        // New API Calls: temporal split Feb 15 → Mar 1
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: feb15.utc_and_time(NaiveTime::MIN),
                period_end: mar1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(200, 0), // 200 units
        ),
        // New DB Storage: only active after change, Feb 15 → Mar 1
        (
            MockUsageDataParams {
                metric_id: METRIC_DATABASE_SIZE,
                period_start: feb15.utc_and_time(NaiveTime::MIN),
                period_end: mar1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(100, 0), // 100 units
        ),
    ]);

    let env = test_env_with_usage(usage_client).await;

    // --- Cycle 0: Subscribe on Usage Alpha at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(jan1)
        .has_period_end(feb1);

    // Invoice 0: Rate €10 advance only (no usage on cycle 0)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - Alpha initial invoice")
        .is_finalized_unpaid()
        .has_total(1000); // €10 = 1000 cents

    // --- Cycle 1: process_cycles → Period [Feb 1, Mar 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(feb1)
        .has_period_end(mar1);

    // Invoice 1: Rate €10 advance + Usage arrear 1000 × €0.10 = €100
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - Alpha invoice (rate + usage arrear)")
        .is_finalized_unpaid()
        .has_total(1000 + 10000); // €10 rate + €100 usage = €110 = 11000 cents

    // --- Feb 15: Immediate plan change Usage Alpha → Usage Beta ---
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_USAGE_BETA_ID,
            vec![],
            feb15,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice for rate proration"
    );

    // Verify adjustment invoice has NO usage line items (usage excluded from proration)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    let adj = &invoices[2];
    for line in &adj.line_items {
        assert!(
            line.metric_id.is_none(),
            "adjustment invoice should not have usage lines, found: {}",
            line.name
        );
    }

    // Verify adjustment: prorated Rate only
    // 14 days remaining out of 28 days (Feb 1→Mar 1), factor = 14/28 = 0.5
    //   Credit old rate €10: -(1000 × 0.5) = -500
    //   Charge new rate €20: +(2000 × 0.5) = 1000
    //   Net: 500
    assert_eq!(adj.total, 1000, "the new rate's half period");
    assert_eq!(
        credited_by_notes(&env, sub_id).await,
        500,
        "the old rate's half period on a note: net 500"
    );

    // --- Verify component temporal bounds after Feb 15 change ---
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_USAGE_BETA_ID);

    let all_components = env
        .get_all_subscription_components(sub_id, jan1, mar1)
        .await;

    // Old Alpha: Platform Fee + API Calls (closed)
    // New Beta: Platform Fee + API Calls + DB Storage (active)
    assert_eq!(
        all_components.len(),
        5,
        "should have 5 total components (2 closed Alpha + 3 active Beta)"
    );

    let closed: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_some())
        .collect();
    assert_eq!(closed.len(), 2, "should have 2 closed Alpha components");
    for c in &closed {
        assert_eq!(
            c.effective_from, jan1,
            "closed component '{}' should have effective_from = Jan 1",
            c.name
        );
        assert_eq!(
            c.effective_to,
            Some(feb15),
            "closed component '{}' should have effective_to = Feb 15",
            c.name
        );
    }

    let active: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_none())
        .collect();
    assert_eq!(active.len(), 3, "should have 3 active Beta components");
    for c in &active {
        assert_eq!(
            c.effective_from, feb15,
            "active component '{}' should have effective_from = Feb 15",
            c.name
        );
    }

    // --- Cycle 2: process_cycles → Period [Mar 1, Apr 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(2)
        .has_period_start(mar1);

    // Invoice 3: Rate €20 advance + temporal split usage
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);

    let inv = &invoices[3];

    // Expected line items:
    // 1. Rate €20/mo advance = 2000 cents
    // 2. Old "API Calls" arrear [Feb 1, Feb 15]: 50 × €0.10 = 500 cents
    // 3. New "API Calls" arrear [Feb 15, Mar 1]: 200 × €0.20 = 4000 cents
    // 4. "DB Storage" arrear [Feb 15, Mar 1]: 100 × €0.50 = 5000 cents
    // Total: 2000 + 500 + 4000 + 5000 = 11500 cents
    assert_eq!(
        inv.total, 11500,
        "invoice 3 total should be 11500 (rate 2000 + old API 500 + new API 4000 + DB 5000)"
    );

    // Verify individual line items
    let rate_lines: Vec<_> = inv
        .line_items
        .iter()
        .filter(|l| l.metric_id.is_none())
        .collect();
    assert_eq!(rate_lines.len(), 1, "should have 1 rate line item");
    assert_eq!(
        rate_lines[0].amount_subtotal, 2000,
        "rate advance should be €20"
    );

    let usage_lines: Vec<_> = inv
        .line_items
        .iter()
        .filter(|l| l.metric_id.is_some())
        .collect();
    assert_eq!(
        usage_lines.len(),
        3,
        "should have 3 usage line items (temporal split)"
    );

    // Check bandwidth (API Calls) lines have temporal split naming
    let bandwidth_lines: Vec<_> = usage_lines
        .iter()
        .filter(|l| l.metric_id == Some(METRIC_BANDWIDTH))
        .collect();
    assert_eq!(
        bandwidth_lines.len(),
        2,
        "should have 2 bandwidth lines (old + new API Calls)"
    );

    let db_lines: Vec<_> = usage_lines
        .iter()
        .filter(|l| l.metric_id == Some(METRIC_DATABASE_SIZE))
        .collect();
    assert_eq!(db_lines.len(), 1, "should have 1 DB Storage line");
    assert_eq!(
        db_lines[0].amount_subtotal, 5000,
        "DB Storage: 100 × €0.50 = 5000"
    );

    // Check the two bandwidth usage amounts sum to expected
    let bandwidth_total: i64 = bandwidth_lines.iter().map(|l| l.amount_subtotal).sum();
    assert_eq!(
        bandwidth_total, 4500,
        "bandwidth total should be 500 + 4000 = 4500"
    );
}

/// Complementary test: compute_upcoming_invoice after a mid-period usage plan change.
///
/// Same setup as the temporal split test but uses `compute_upcoming_invoice` to preview
/// the Mar 1 invoice without going through the full cycle pipeline.
#[tokio::test]
async fn test_immediate_plan_change_usage_upcoming_invoice() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let feb15 = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    let usage_client = build_usage_mock(vec![
        // Cycle 1 arrear (not relevant for upcoming, but needed for cycle 1 invoice)
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: jan1.utc_and_time(NaiveTime::MIN),
                period_end: feb1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(1000, 0),
        ),
        // Old API Calls: temporal split Feb 1 → Feb 15
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: feb1.utc_and_time(NaiveTime::MIN),
                period_end: feb15.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(50, 0),
        ),
        // New API Calls: temporal split Feb 15 → Mar 1
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: feb15.utc_and_time(NaiveTime::MIN),
                period_end: mar1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(200, 0),
        ),
        // New DB Storage: Feb 15 → Mar 1
        (
            MockUsageDataParams {
                metric_id: METRIC_DATABASE_SIZE,
                period_start: feb15.utc_and_time(NaiveTime::MIN),
                period_end: mar1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(100, 0),
        ),
    ]);

    let env = test_env_with_usage(usage_client).await;

    // --- Cycle 0: Subscribe on Usage Alpha at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // --- Cycle 1: process_cycles → Period [Feb 1, Mar 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .has_cycle_index(1)
        .has_period_start(feb1)
        .has_period_end(mar1);

    // --- Feb 15: Immediate plan change Usage Alpha → Usage Beta ---
    env.services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_USAGE_BETA_ID,
            vec![],
            feb15,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    // --- Compute upcoming invoice (preview for Mar 1) ---
    let sub_details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("get_subscription_details failed");

    let upcoming = env
        .services()
        .compute_upcoming_invoice(&sub_details)
        .await
        .expect("compute_upcoming_invoice failed");

    // Expected: same totals as the pipeline test
    // Rate €20/mo advance = 2000
    // Old API Calls [Feb 1, Feb 15]: 50 × €0.10 = 500
    // New API Calls [Feb 15, Mar 1]: 200 × €0.20 = 4000
    // DB Storage [Feb 15, Mar 1]: 100 × €0.50 = 5000
    // Total: 11500
    let total: i64 = upcoming
        .invoice_lines
        .iter()
        .map(|l| l.amount_subtotal)
        .sum();
    assert_eq!(
        total, 11500,
        "upcoming invoice total should be 11500 (rate 2000 + old API 500 + new API 4000 + DB 5000)"
    );

    // Verify line item count: 1 rate + 3 usage (temporal split)
    let rate_lines: Vec<_> = upcoming
        .invoice_lines
        .iter()
        .filter(|l| l.metric_id.is_none())
        .collect();
    assert_eq!(rate_lines.len(), 1, "should have 1 rate line item");

    let usage_lines: Vec<_> = upcoming
        .invoice_lines
        .iter()
        .filter(|l| l.metric_id.is_some())
        .collect();
    assert_eq!(
        usage_lines.len(),
        3,
        "should have 3 usage line items (temporal split)"
    );

    let bandwidth_lines: Vec<_> = usage_lines
        .iter()
        .filter(|l| l.metric_id == Some(METRIC_BANDWIDTH))
        .collect();
    assert_eq!(bandwidth_lines.len(), 2, "should have 2 bandwidth lines");

    let db_lines: Vec<_> = usage_lines
        .iter()
        .filter(|l| l.metric_id == Some(METRIC_DATABASE_SIZE))
        .collect();
    assert_eq!(db_lines.len(), 1, "should have 1 DB Storage line");
}

// =============================================================================
// MIXED FEE TYPE PLAN CHANGE
// =============================================================================
//
// Tests for plan changes involving Capacity, ExtraRecurring/Arrears, OneTime,
// and ExtraRecurring/Advance fee types. These exercise `is_pure_arrears()` for
// all non-Usage fee types.

// ── Test-local plan IDs (not in ids.rs since plans are created inline) ───────

// Mixed Alpha: Capacity + Rec/Arrears + OneTime + ExtraRec/Advance
const PLAN_MIXED_ALPHA_ID: PlanId =
    PlanId::from_const(uuid!("019438e0-0100-7000-8000-000000000001"));
const PLAN_VERSION_MIXED_ALPHA_ID: PlanVersionId =
    PlanVersionId::from_const(uuid!("019438e0-0101-7000-8000-000000000001"));
const COMP_ALPHA_CAPACITY_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0102-7000-8000-000000000001"));
const COMP_ALPHA_REC_ARREARS_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0103-7000-8000-000000000001"));
const COMP_ALPHA_ONETIME_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0104-7000-8000-000000000001"));
const COMP_ALPHA_EXTRA_ADVANCE_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0105-7000-8000-000000000001"));
const PRICE_ALPHA_CAPACITY_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0106-7000-8000-000000000001"));
const PRICE_ALPHA_REC_ARREARS_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0107-7000-8000-000000000001"));
const PRICE_ALPHA_ONETIME_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0108-7000-8000-000000000001"));
const PRICE_ALPHA_EXTRA_ADVANCE_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0109-7000-8000-000000000001"));

// Mixed Beta: Capacity + Rec/Arrears + ExtraRec/Advance (no OneTime)
const PLAN_MIXED_BETA_ID: PlanId =
    PlanId::from_const(uuid!("019438e0-0110-7000-8000-000000000001"));
const PLAN_VERSION_MIXED_BETA_ID: PlanVersionId =
    PlanVersionId::from_const(uuid!("019438e0-0111-7000-8000-000000000001"));
const COMP_BETA_CAPACITY_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0112-7000-8000-000000000001"));
const COMP_BETA_REC_ARREARS_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0113-7000-8000-000000000001"));
const COMP_BETA_EXTRA_ADVANCE_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0114-7000-8000-000000000001"));
const PRICE_BETA_CAPACITY_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0115-7000-8000-000000000001"));
const PRICE_BETA_REC_ARREARS_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0116-7000-8000-000000000001"));
const PRICE_BETA_EXTRA_ADVANCE_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0117-7000-8000-000000000001"));

// Mixed Capacity Upgraded: same structure as Alpha, different Capacity config
const PLAN_MIXED_CAP_UPG_ID: PlanId =
    PlanId::from_const(uuid!("019438e0-0120-7000-8000-000000000001"));
const PLAN_VERSION_MIXED_CAP_UPG_ID: PlanVersionId =
    PlanVersionId::from_const(uuid!("019438e0-0121-7000-8000-000000000001"));
const COMP_CAP_UPG_CAPACITY_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0122-7000-8000-000000000001"));
const COMP_CAP_UPG_REC_ARREARS_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0123-7000-8000-000000000001"));
const COMP_CAP_UPG_ONETIME_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0124-7000-8000-000000000001"));
const COMP_CAP_UPG_EXTRA_ADVANCE_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0125-7000-8000-000000000001"));
const PRICE_CAP_UPG_CAPACITY_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0126-7000-8000-000000000001"));
const PRICE_CAP_UPG_REC_ARREARS_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0127-7000-8000-000000000001"));
const PRICE_CAP_UPG_ONETIME_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0128-7000-8000-000000000001"));
const PRICE_CAP_UPG_EXTRA_ADVANCE_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0129-7000-8000-000000000001"));

// ── Inline plan builders ─────────────────────────────────────────────────────

fn mixed_alpha_plan() -> PlanSeed {
    PlanSeed::new(
        PLAN_MIXED_ALPHA_ID,
        "Mixed Alpha",
        PLAN_VERSION_MIXED_ALPHA_ID,
    )
    .components(vec![
        SeedComp::capacity(
            COMP_ALPHA_CAPACITY_ID,
            "Capacity Bandwidth",
            PRODUCT_CAPACITY_ID,
            METRIC_BANDWIDTH,
            PRICE_ALPHA_CAPACITY_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(5000, 2), // €50 base
            100,                   // 100 included
            Decimal::new(5, 2),    // €0.05 overage
        ),
        SeedComp::extra_recurring(
            COMP_ALPHA_REC_ARREARS_ID,
            "Recurring Arrears",
            PRODUCT_RECURRING_ARREARS_ID,
            PRICE_ALPHA_REC_ARREARS_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(1500, 2), // €15
            2,
            BillingType::Arrears,
        ),
        SeedComp::one_time(
            COMP_ALPHA_ONETIME_ID,
            "Setup Fee",
            PRODUCT_ONETIME_SETUP_ID,
            PRICE_ALPHA_ONETIME_ID,
            Decimal::new(20000, 2), // €200
            1,
        ),
        SeedComp::extra_recurring(
            COMP_ALPHA_EXTRA_ADVANCE_ID,
            "Extra Advance",
            PRODUCT_EXTRA_ADVANCE_ID,
            PRICE_ALPHA_EXTRA_ADVANCE_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(3000, 2), // €30
            1,
            BillingType::Advance,
        ),
    ])
}

fn mixed_beta_plan() -> PlanSeed {
    PlanSeed::new(PLAN_MIXED_BETA_ID, "Mixed Beta", PLAN_VERSION_MIXED_BETA_ID).components(vec![
        SeedComp::capacity(
            COMP_BETA_CAPACITY_ID,
            "Capacity Bandwidth",
            PRODUCT_CAPACITY_ID,
            METRIC_BANDWIDTH,
            PRICE_BETA_CAPACITY_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(8000, 2), // €80 base
            200,                   // 200 included
            Decimal::new(10, 2),   // €0.10 overage
        ),
        SeedComp::extra_recurring(
            COMP_BETA_REC_ARREARS_ID,
            "Recurring Arrears",
            PRODUCT_RECURRING_ARREARS_ID,
            PRICE_BETA_REC_ARREARS_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(2500, 2), // €25
            2,
            BillingType::Arrears,
        ),
        SeedComp::extra_recurring(
            COMP_BETA_EXTRA_ADVANCE_ID,
            "Extra Advance",
            PRODUCT_EXTRA_ADVANCE_ID,
            PRICE_BETA_EXTRA_ADVANCE_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(5000, 2), // €50
            1,
            BillingType::Advance,
        ),
    ])
}

fn mixed_cap_upgraded_plan() -> PlanSeed {
    PlanSeed::new(
        PLAN_MIXED_CAP_UPG_ID,
        "Mixed Cap Upgraded",
        PLAN_VERSION_MIXED_CAP_UPG_ID,
    )
    .components(vec![
        SeedComp::capacity(
            COMP_CAP_UPG_CAPACITY_ID,
            "Capacity Bandwidth",
            PRODUCT_CAPACITY_ID,
            METRIC_BANDWIDTH,
            PRICE_CAP_UPG_CAPACITY_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(12000, 2), // €120 base
            500,                    // 500 included
            Decimal::new(2, 2),     // €0.02 overage
        ),
        SeedComp::extra_recurring(
            COMP_CAP_UPG_REC_ARREARS_ID,
            "Recurring Arrears",
            PRODUCT_RECURRING_ARREARS_ID,
            PRICE_CAP_UPG_REC_ARREARS_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(1500, 2), // €15 (same as Alpha)
            2,
            BillingType::Arrears,
        ),
        SeedComp::one_time(
            COMP_CAP_UPG_ONETIME_ID,
            "Setup Fee",
            PRODUCT_ONETIME_SETUP_ID,
            PRICE_CAP_UPG_ONETIME_ID,
            Decimal::new(20000, 2), // €200 (same as Alpha)
            1,
        ),
        SeedComp::extra_recurring(
            COMP_CAP_UPG_EXTRA_ADVANCE_ID,
            "Extra Advance",
            PRODUCT_EXTRA_ADVANCE_ID,
            PRICE_CAP_UPG_EXTRA_ADVANCE_ID,
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(3000, 2), // €30 (same as Alpha)
            1,
            BillingType::Advance,
        ),
    ])
}

// ── Test 1: Alpha → Beta (upgrade, mixed fee types) ─────────────────────────

/// Mid-period plan change from Mixed Alpha (4 components) to Mixed Beta (3 components).
///
/// Verifies:
/// - Adjustment invoice prorates only advance-billed components (Capacity base, ExtraRec/Advance)
/// - Rec/Arrears is excluded from adjustment (is_pure_arrears) and gets temporal split
/// - OneTime is excluded from adjustment (advance_amount = 0) and not re-charged
/// - Component temporal bounds are correct after plan change
#[tokio::test]
async fn test_immediate_plan_change_mixed_alpha_to_beta() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let feb15 = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    let env = test_env_with_usage(build_usage_mock(vec![])).await;

    // Seed inline plans
    let mut conn = env.conn().await;
    mixed_alpha_plan().seed(&mut conn).await.unwrap();
    mixed_beta_plan().seed(&mut conn).await.unwrap();
    drop(conn);

    // --- Cycle 0: Subscribe on Mixed Alpha at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_MIXED_ALPHA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(jan1)
        .has_period_end(feb1);

    // Invoice 0: Capacity base €50 + ExtraRec/Advance €30 + OneTime €200 = €280
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - Alpha initial invoice")
        .is_finalized_unpaid()
        .has_total(5000 + 3000 + 20000);

    // --- Cycle 1: process_cycles → Period [Feb 1, Mar 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(feb1)
        .has_period_end(mar1);

    // Invoice 1: Capacity base €50 + ExtraRec/Advance €30 + Rec/Arrears €30 = €110
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - Alpha (advance + arrears from cycle 0)")
        .is_finalized_unpaid()
        .has_total(5000 + 3000 + 3000);

    // --- Feb 15: Immediate plan change Alpha → Beta ---
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_MIXED_BETA_ID,
            vec![],
            feb15,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice"
    );

    // Adjustment invoice: prorate advance-only components
    // Period [Feb 1, Mar 1] = 28 days, remaining after Feb 15 = 14 days, factor = 0.5
    //   Credit Capacity:       -(5000 × 0.5) = -2500
    //   Charge Capacity:        (8000 × 0.5) = 4000
    //   Credit ExtraRec/Adv:   -(3000 × 0.5) = -1500
    //   Charge ExtraRec/Adv:    (5000 × 0.5) = 2500
    //   Rec/Arrears: excluded (is_pure_arrears)
    //   OneTime: excluded (advance_amount = 0)
    //   Net: -2500 + 4000 + -1500 + 2500 = 2500
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    assert_eq!(invoices[2].total, 6500, "4000 + 2500 charged");
    assert_eq!(
        credited_by_notes(&env, sub_id).await,
        4000,
        "2500 + 1500 credited on a note: net 2500"
    );

    // Verify subscription switched to Beta
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_MIXED_BETA_ID);

    // Verify component temporal bounds
    let all_components = env
        .get_all_subscription_components(sub_id, jan1, mar1)
        .await;

    // Old Alpha: 4 closed, New Beta: 3 active = 7 total
    assert_eq!(
        all_components.len(),
        7,
        "should have 7 total components (4 closed Alpha + 3 active Beta)"
    );

    let closed: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_some())
        .collect();
    assert_eq!(closed.len(), 4, "should have 4 closed Alpha components");
    for c in &closed {
        assert_eq!(
            c.effective_to,
            Some(feb15),
            "closed component '{}' effective_to",
            c.name
        );
    }

    let active: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_none())
        .collect();
    assert_eq!(active.len(), 3, "should have 3 active Beta components");
    for c in &active {
        assert_eq!(
            c.effective_from, feb15,
            "active component '{}' effective_from",
            c.name
        );
    }

    // --- Cycle 2: process_cycles → verify temporal split for Rec/Arrears ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(2)
        .has_period_start(mar1);

    // Invoice 3: Beta advance + Rec/Arrears temporal split (each segment prorated to
    // the fraction of the [Feb 1, Mar 1] period it was active — 14 of 28 days).
    // Capacity base €80 = 8000 + ExtraRec/Advance €50 = 5000
    // + Old Rec/Arrears [Feb 1, Feb 15] €30 × 14/28 = 1500
    // + New Rec/Arrears [Feb 15, Mar 1] €50 × 14/28 = 2500
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);
    assert_eq!(
        invoices[3].total,
        8000 + 5000 + 1500 + 2500,
        "cycle 2 invoice: Beta advance + prorated temporal-split Rec/Arrears"
    );
}

// ── Test 2: Beta → Alpha (end-of-period downgrade with OneTime) ──────────────

/// End-of-period plan change from Mixed Beta (3 components) to Mixed Alpha (4 components).
/// Immediate downgrades are rejected, so this uses `schedule_plan_change`.
///
/// Verifies:
/// - Scheduled downgrade applies at period boundary (no mid-period proration)
/// - OneTime NOT charged (subscription cycle_index > 0, so OneTime period is skipped)
/// - Rec/Arrears from old plan is billed as arrear on the transition invoice
/// - Component rotation: old components closed, new components start at boundary
#[tokio::test]
async fn test_scheduled_plan_change_mixed_beta_to_alpha() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    let env = test_env_with_usage(build_usage_mock(vec![])).await;

    // Seed inline plans
    let mut conn = env.conn().await;
    mixed_beta_plan().seed(&mut conn).await.unwrap();
    mixed_alpha_plan().seed(&mut conn).await.unwrap();
    drop(conn);

    // --- Cycle 0: Subscribe on Mixed Beta at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_MIXED_BETA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(jan1)
        .has_period_end(feb1);

    // Invoice 0: Capacity base €80 + ExtraRec/Advance €50 = €130 (no OneTime on Beta)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - Beta initial invoice")
        .is_finalized_unpaid()
        .has_total(8000 + 5000);

    // --- Schedule downgrade to Alpha (end-of-period) ---
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_MIXED_ALPHA_ID,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");

    // --- Cycle 1: process_cycles applies scheduled change + renews ---
    // Plan change applied at Feb 1 boundary, new period starts on Alpha
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(feb1)
        .has_period_end(mar1);
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_MIXED_ALPHA_ID,
        "subscription should be on Alpha after scheduled change"
    );

    // Invoice 1 (transition): Beta arrears + Alpha advance, NO OneTime
    // Beta Rec/Arrears €50 (arrear from cycle 0) = 5000
    // Alpha Capacity base €50 (advance) = 5000
    // Alpha ExtraRec/Advance €30 (advance) = 3000
    // OneTime NOT charged (subscription cycle_index=1, OneTime billing period already past)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - transition (Beta arrear + Alpha advance, no OneTime)")
        .is_finalized_unpaid()
        .has_total(5000 + 5000 + 3000);

    // Verify OneTime is NOT charged (subscription is past cycle 0)
    let onetime_lines: Vec<_> = invoices[1]
        .line_items
        .iter()
        .filter(|l| l.name.contains("Setup Fee"))
        .collect();
    assert!(
        onetime_lines.is_empty(),
        "OneTime should NOT be charged (subscription cycle_index > 0)"
    );

    // Verify component rotation: Beta closed at Feb 1, Alpha active from Feb 1
    let all_components = env
        .get_all_subscription_components(sub_id, jan1, mar1)
        .await;
    assert_eq!(all_components.len(), 7, "3 closed Beta + 4 active Alpha");

    let closed: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_some())
        .collect();
    assert_eq!(closed.len(), 3, "3 closed Beta components");
    for c in &closed {
        assert_eq!(
            c.effective_to,
            Some(feb1),
            "closed component '{}' effective_to = Feb 1",
            c.name
        );
    }

    let active: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_none())
        .collect();
    assert_eq!(active.len(), 4, "4 active Alpha components");
    for c in &active {
        assert_eq!(
            c.effective_from, feb1,
            "active component '{}' effective_from = Feb 1",
            c.name
        );
    }

    // --- Cycle 2: verify no duplicate OneTime ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(2)
        .has_period_start(mar1);

    // Invoice 2: Alpha advance + Rec/Arrears arrear, NO OneTime
    // Capacity base €50 = 5000 + ExtraRec/Advance €30 = 3000 + Rec/Arrears €30 = 3000
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    invoices
        .assert()
        .invoice_at(2)
        .with_context("cycle 2 - Alpha steady state, no OneTime")
        .is_finalized_unpaid()
        .has_total(5000 + 3000 + 3000);

    // Confirm no OneTime on cycle 2
    let onetime_lines: Vec<_> = invoices[2]
        .line_items
        .iter()
        .filter(|l| l.name.contains("Setup Fee"))
        .collect();
    assert!(
        onetime_lines.is_empty(),
        "OneTime should NOT appear on cycle 2 (not first period)"
    );
}

// ── Test 2b: Beta → Alpha immediate downgrade (currently rejected) ────────────

/// Immediate downgrade from Mixed Beta to Mixed Alpha.
/// Lower total advance amount → negative adjustment invoice (credit > charge).
///
/// Verifies:
/// - Negative adjustment invoice (credit > charge)
/// - Rec/Arrears temporal split works in downgrade direction
/// - OneTime added but NOT charged (is_first_period = false, since arrear period exists)
#[tokio::test]
async fn test_immediate_plan_change_mixed_beta_to_alpha_downgrade() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let feb15 = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    let env = test_env_with_usage(build_usage_mock(vec![])).await;

    // Seed inline plans
    let mut conn = env.conn().await;
    mixed_beta_plan().seed(&mut conn).await.unwrap();
    mixed_alpha_plan().seed(&mut conn).await.unwrap();
    drop(conn);

    // --- Cycle 0: Subscribe on Mixed Beta at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_MIXED_BETA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(jan1)
        .has_period_end(feb1);

    // Invoice 0: Capacity base €80 + ExtraRec/Advance €50 = €130 (no OneTime on Beta)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - Beta initial invoice")
        .is_finalized_unpaid()
        .has_total(8000 + 5000);

    // --- Cycle 1: process_cycles → Period [Feb 1, Mar 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(feb1)
        .has_period_end(mar1);

    // Invoice 1: Capacity base €80 + ExtraRec/Advance €50 + Rec/Arrears €50 = €180
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - Beta (advance + arrears from cycle 0)")
        .is_finalized_unpaid()
        .has_total(8000 + 5000 + 5000);

    // --- Feb 15: Immediate plan change Beta → Alpha (downgrade) ---
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_MIXED_ALPHA_ID,
            vec![],
            feb15,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice for downgrade"
    );

    // Adjustment: negative (downgrade)
    // Period [Feb 1, Mar 1] = 28 days, remaining after Feb 15 = 14 days, factor = 0.5
    //   Credit Capacity:       -(8000 × 0.5) = -4000
    //   Charge Capacity:        (5000 × 0.5) = 2500
    //   Credit ExtraRec/Adv:   -(5000 × 0.5) = -2500
    //   Charge ExtraRec/Adv:    (3000 × 0.5) = 1500
    //   OneTime: added but advance_amount = 0 → no charge
    //   Net: -4000 + 2500 + -2500 + 1500 = -2500
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    assert_eq!(invoices[2].total, 4000, "2500 + 1500 charged");
    assert_eq!(
        credited_by_notes(&env, sub_id).await,
        6500,
        "4000 + 2500 credited on a note: net -2500"
    );

    // Verify subscription switched to Alpha
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_MIXED_ALPHA_ID);

    // Verify component counts: 3 closed Beta + 4 active Alpha = 7
    let all_components = env
        .get_all_subscription_components(sub_id, jan1, mar1)
        .await;
    assert_eq!(all_components.len(), 7, "3 closed Beta + 4 active Alpha");

    let active: Vec<_> = all_components
        .iter()
        .filter(|c| c.effective_to.is_none())
        .collect();
    assert_eq!(
        active.len(),
        4,
        "4 active Alpha components (including OneTime)"
    );

    // --- Cycle 2: process_cycles ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(2)
        .has_period_start(mar1);

    // Invoice 3: Alpha advance + temporal split Rec/Arrears (each segment prorated to
    // 14 of 28 days) + NO OneTime
    // Capacity base €50 = 5000 + ExtraRec/Advance €30 = 3000
    // + Old Beta Rec/Arrears [Feb 1, Feb 15] €50 × 14/28 = 2500
    // + New Alpha Rec/Arrears [Feb 15, Mar 1] €30 × 14/28 = 1500
    // OneTime NOT charged (plan-change component, not amendment-added)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);
    assert_eq!(
        invoices[3].total,
        5000 + 3000 + 2500 + 1500,
        "cycle 2: Alpha advance + prorated temporal Rec/Arrears, OneTime NOT charged"
    );

    // Verify no OneTime line item on cycle 2 invoice
    let onetime_lines: Vec<_> = invoices[3]
        .line_items
        .iter()
        .filter(|l| l.name.contains("Setup Fee"))
        .collect();
    assert!(
        onetime_lines.is_empty(),
        "OneTime should NOT appear on cycle 2 invoice (is_first_period=false)"
    );
}

// ── Test 3: Alpha → Capacity Upgraded (same products, different config) ──────

/// Mid-period plan change from Mixed Alpha to Mixed Capacity Upgraded.
/// Same products in both plans, only Capacity config differs.
///
/// Verifies:
/// - Capacity base rate is prorated (different rates)
/// - Matched non-Capacity components with same prices produce zero net proration
/// - New Capacity overage uses updated included/overage_rate
#[tokio::test]
async fn test_immediate_plan_change_capacity_tier_upgrade() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let _feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let feb15 = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    // Mock usage: 600 bandwidth units in [Feb 15, Mar 1] for new Capacity overage
    let usage_client = build_usage_mock(vec![(
        MockUsageDataParams {
            metric_id: METRIC_BANDWIDTH,
            period_start: feb15.utc_and_time(NaiveTime::MIN),
            period_end: mar1.utc_and_time(NaiveTime::MIN),
        },
        Decimal::new(600, 0),
    )]);

    let env = test_env_with_usage(usage_client).await;

    // Seed inline plans
    let mut conn = env.conn().await;
    mixed_alpha_plan().seed(&mut conn).await.unwrap();
    mixed_cap_upgraded_plan().seed(&mut conn).await.unwrap();
    drop(conn);

    // --- Cycle 0: Subscribe on Mixed Alpha at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_MIXED_ALPHA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Invoice 0: Capacity €50 + ExtraRec/Advance €30 + OneTime €200 = €280
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - Alpha initial")
        .is_finalized_unpaid()
        .has_total(5000 + 3000 + 20000);

    // --- Cycle 1: process_cycles → Period [Feb 1, Mar 1] ---
    env.process_cycles().await;

    // --- Feb 15: Immediate plan change Alpha → Capacity Upgraded ---
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_MIXED_CAP_UPG_ID,
            vec![],
            feb15,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice for capacity upgrade"
    );

    // Adjustment: only Capacity base rate differs
    // Period [Feb 1, Mar 1] = 28 days, remaining after Feb 15 = 14 days, factor = 0.5
    //   Credit Capacity:       -(5000 × 0.5) = -2500, on a credit note
    //   Charge Capacity:       (12000 × 0.5) = 6000
    //   ExtraRec/Adv:          3000 both sides, carried over: neither credited nor charged
    //   OneTime: 0 (both plans have it, advance_amount = 0)
    //   Rec/Arrears: 0 (is_pure_arrears, excluded)
    //   Net: -2500 + 6000 + -1500 + 1500 = 3500
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    assert_eq!(
        invoices[2].total, 6000,
        "the new capacity base; the unchanged ExtraRec/Advance is carried over"
    );
    assert_eq!(
        credited_by_notes(&env, sub_id).await,
        2500,
        "the old capacity base on a note: net 3500"
    );

    // Verify subscription switched
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_MIXED_CAP_UPG_ID);

    // Verify all 4 products matched: 4 closed + 4 active = 8 components
    let all_components = env
        .get_all_subscription_components(sub_id, jan1, mar1)
        .await;
    assert_eq!(
        all_components.len(),
        8,
        "4 closed Alpha + 4 active Upgraded"
    );

    // --- Cycle 2: process_cycles → verify overage with new config ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(2)
        .has_period_start(mar1);

    // Invoice 3:
    // Capacity base €120 = 12000
    // Capacity overage: its fee started Feb 15, prorated 14/28, so 500 × 14/28 = 250 included:
    // 600 - 250 = 350 units × €0.02 = 700 (R-002)
    // ExtraRec/Advance €30 = 3000
    // Old Rec/Arrears [Feb 1, Feb 15] €30 × 14/28 = 1500 (prorated to its active window)
    // New Rec/Arrears [Feb 15, Mar 1] €30 × 14/28 = 1500
    // OneTime NOT charged
    // Total = 12000 + 700 + 3000 + 1500 + 1500 = 18700
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);
    assert_eq!(
        invoices[3].total, 18700,
        "cycle 2: upgraded capacity (base + overage) + advance + prorated temporal Rec/Arrears"
    );

    // Verify overage line uses new config, its allowance prorated with its fee
    let overage_lines: Vec<_> = invoices[3]
        .line_items
        .iter()
        .filter(|l| l.metric_id.is_some())
        .collect();
    assert_eq!(overage_lines.len(), 1, "should have 1 overage line item");
    assert_eq!(
        overage_lines[0].amount_subtotal, 700,
        "overage: (600 - 250) × €0.02 = €7.00 = 700¢"
    );
}

// =============================================================================
// SAME PLAN VERSION UPGRADE (usage price change only)
// =============================================================================

// Usage Alpha v2: same plan, same components, only usage price changes (€0.10 → €0.11/unit)
const PLAN_VERSION_USAGE_ALPHA_V2_ID: PlanVersionId =
    PlanVersionId::from_const(uuid!("019438e0-0200-7000-8000-000000000001"));
const COMP_USAGE_ALPHA_V2_RATE_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0201-7000-8000-000000000001"));
const COMP_USAGE_ALPHA_V2_API_CALLS_ID: PriceComponentId =
    PriceComponentId::from_const(uuid!("019438e0-0202-7000-8000-000000000001"));
const PRICE_USAGE_ALPHA_V2_RATE_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0203-7000-8000-000000000001"));
const PRICE_USAGE_ALPHA_V2_API_CALLS_ID: PriceId =
    PriceId::from_const(uuid!("019438e0-0204-7000-8000-000000000001"));

/// Immediate plan change within the same plan: Usage Alpha v1 → v2.
/// Only the usage unit price changes (€0.10 → €0.11/unit). Rate stays €10/mo.
///
/// Timeline:
/// Jan 1 2025:  Subscribe on Usage Alpha v1. Period [Jan 1, Feb 1].
///              Invoice 0: Rate €10 advance (no usage on cycle 0).
/// Feb 1:       process_cycles → Period [Feb 1, Mar 1].
///              Invoice 1: Rate €10 advance + Usage arrear [Jan 1, Feb 1].
/// Feb 15:      apply_plan_change_immediate_at(change_date = Feb 15)
///              No adjustment invoice (rate unchanged, usage is arrears-only).
/// Mar 1:       process_cycles → Period [Mar 1, Apr 1].
///              Invoice 2: Rate €10 advance + temporal split usage:
///                - Old API Calls [Feb 1, Feb 15]: 500 × €0.10 = €50
///                - New API Calls [Feb 15, Mar 1]: 800 × €0.11 = €88
///              Total: 1000 + 5000 + 8800 = 14800 cents
#[tokio::test]
async fn test_immediate_plan_change_usage_price_only() {
    let jan1 = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    let feb15 = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
    let mar1 = NaiveDate::from_ymd_opt(2025, 3, 1).unwrap();

    let usage_client = build_usage_mock(vec![
        // Cycle 1 arrear: full period Jan 1 → Feb 1
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: jan1.utc_and_time(NaiveTime::MIN),
                period_end: feb1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(1000, 0), // 1000 units
        ),
        // Old API Calls: temporal split Feb 1 → Feb 15
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: feb1.utc_and_time(NaiveTime::MIN),
                period_end: feb15.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(500, 0), // 500 units
        ),
        // New API Calls: temporal split Feb 15 → Mar 1
        (
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: feb15.utc_and_time(NaiveTime::MIN),
                period_end: mar1.utc_and_time(NaiveTime::MIN),
            },
            Decimal::new(800, 0), // 800 units
        ),
    ]);

    let env = test_env_with_usage(usage_client).await;

    // Seed Usage Alpha v2 inline: same Rate €10/mo, but API Calls at €0.11/unit
    let mut conn = env.conn().await;
    PlanSeed::seed_version(
        &mut conn,
        PLAN_USAGE_ALPHA_ID,
        PLAN_VERSION_USAGE_ALPHA_V2_ID,
        2,
        "EUR",
        &[
            SeedComp::rate(
                COMP_USAGE_ALPHA_V2_RATE_ID,
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                PRICE_USAGE_ALPHA_V2_RATE_ID,
                DieselBillingPeriodEnum::Monthly,
                Decimal::new(1000, 2), // €10 (unchanged)
            ),
            SeedComp::usage(
                COMP_USAGE_ALPHA_V2_API_CALLS_ID,
                "API Calls",
                PRODUCT_API_CALLS_ID,
                METRIC_BANDWIDTH,
                PRICE_USAGE_ALPHA_V2_API_CALLS_ID,
                DieselBillingPeriodEnum::Monthly,
                UsagePricingModel::PerUnit {
                    rate: Decimal::new(11, 2), // €0.11 (was €0.10)
                },
            ),
        ],
    )
    .await
    .unwrap();
    drop(conn);

    // --- Cycle 0: Subscribe on Usage Alpha v1 at Jan 1 ---
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(jan1)
        .has_period_end(feb1);

    // Invoice 0: Rate €10 advance only
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("cycle 0 - v1 initial invoice")
        .is_finalized_unpaid()
        .has_total(1000);

    // --- Cycle 1: process_cycles → Period [Feb 1, Mar 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(feb1)
        .has_period_end(mar1);

    // Invoice 1: Rate €10 advance + Usage arrear 1000 × €0.10 = €100
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("cycle 1 - v1 rate + usage arrear")
        .is_finalized_unpaid()
        .has_total(1000 + 10000); // €10 rate + €100 usage = 11000 cents

    // --- Feb 15: Immediate plan change v1 → v2 (usage price only) ---
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_USAGE_ALPHA_V2_ID,
            vec![],
            feb15,
        )
        .await
        .expect("apply_plan_change_immediate_at failed");

    // No adjustment invoice: rate is identical (€10 both versions), usage is arrears-only
    assert!(
        result.adjustment_invoice_id.is_none(),
        "should NOT create adjustment invoice when only usage pricing changes"
    );

    // Invoice count unchanged (no adjustment created)
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);

    // Verify subscription switched to v2
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_USAGE_ALPHA_V2_ID);

    // --- Cycle 2: process_cycles → Period [Mar 1, Apr 1] ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(2)
        .has_period_start(mar1);

    // Invoice 2: Rate €10 advance + temporal split usage
    //   Old API Calls [Feb 1, Feb 15]: 500 × €0.10 = 5000 cents
    //   New API Calls [Feb 15, Mar 1]: 800 × €0.11 = 8800 cents
    //   Total: 1000 + 5000 + 8800 = 14800 cents
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);

    let inv = &invoices[2];
    assert_eq!(
        inv.total, 14800,
        "invoice 2 total should be 14800 (rate 1000 + old usage 5000 + new usage 8800)"
    );

    // Verify rate line
    let rate_lines: Vec<_> = inv
        .line_items
        .iter()
        .filter(|l| l.metric_id.is_none())
        .collect();
    assert_eq!(rate_lines.len(), 1, "should have 1 rate line item");
    assert_eq!(
        rate_lines[0].amount_subtotal, 1000,
        "rate advance should be €10"
    );

    // Verify usage temporal split: 2 lines for the same metric (old price + new price)
    let usage_lines: Vec<_> = inv
        .line_items
        .iter()
        .filter(|l| l.metric_id.is_some())
        .collect();
    assert_eq!(
        usage_lines.len(),
        2,
        "should have 2 usage line items (temporal split: old + new price)"
    );

    // Both lines are for METRIC_BANDWIDTH
    for line in &usage_lines {
        assert_eq!(
            line.metric_id,
            Some(METRIC_BANDWIDTH),
            "both usage lines should be for METRIC_BANDWIDTH"
        );
    }

    // Verify the two usage amounts: 5000 + 8800
    let usage_total: i64 = usage_lines.iter().map(|l| l.amount_subtotal).sum();
    assert_eq!(
        usage_total, 13800,
        "usage total should be 5000 (old) + 8800 (new) = 13800"
    );

    // Verify individual amounts exist (order may vary)
    let mut usage_amounts: Vec<i64> = usage_lines.iter().map(|l| l.amount_subtotal).collect();
    usage_amounts.sort();
    assert_eq!(
        usage_amounts,
        vec![5000, 8800],
        "usage line amounts should be 5000 (500 × €0.10) and 8800 (800 × €0.11)"
    );
}

// =============================================================================
// TRIAL PERIOD PLAN CHANGE
// =============================================================================

/// Plan change during free trial: TrialActive subscription changes plan immediately.
/// Paid with Free Trial (€49/mo, 14d free trial) → Starter (€29 + €10 seats).
/// Trial ends immediately, subscription becomes Active, first invoice created.
#[rstest]
#[tokio::test]
async fn test_plan_change_during_free_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let mid_trial = NaiveDate::from_ymd_opt(2024, 1, 8).unwrap(); // day 7 of 14

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(start_date)
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // No invoice during free trial
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Immediate plan change mid-trial: Paid Free Trial → Starter
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            mid_trial,
        )
        .await
        .expect("plan change during trial should succeed");

    // No adjustment invoice during free trial (no charges to prorate)
    assert!(
        result.adjustment_invoice_id.is_none(),
        "should not create adjustment invoice during free trial"
    );

    // First invoice created at new plan rate
    assert!(
        result.first_invoice_id.is_some(),
        "should create first invoice when ending free trial"
    );

    // Sub should now be on Starter and Active (trial ended)
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
    sub.assert().is_active();

    // Components should reference Starter plan
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2, "Starter has 2 components");
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(comp_ids.contains(&COMP_STARTER_PLATFORM_FEE_ID));
    assert!(comp_ids.contains(&COMP_STARTER_SEATS_ID));
}

/// Schedule plan change during trial: TrialActive subscription schedules for end-of-period.
#[rstest]
#[tokio::test]
async fn test_schedule_plan_change_during_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(start_date)
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // Schedule plan change to Starter at period end
    let event = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
        )
        .await
        .expect("schedule during trial should succeed");

    assert_eq!(event.subscription_id, sub_id);
}

// =============================================================================
// CANCELLING SUBSCRIPTION + PLAN CHANGE
// =============================================================================

/// A plan change never undoes a scheduled cancellation (R-092): one dated on or after it is
/// refused, the cancellation stays and applies.
#[rstest]
#[tokio::test]
async fn a_plan_change_after_a_scheduled_cancellation_is_refused(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Inside the period, so the cancellation at its end is still to come.
    env.set_now(
        NaiveDate::from_ymd_opt(2024, 1, 15)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );
    env.services()
        .cancel_subscription(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            Some("want to cancel".to_string()),
            CancellationEffectiveAt::EndOfBillingPeriod,
        )
        .await
        .expect("cancel_subscription failed");

    let refused = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await;
    assert!(
        refused.is_err(),
        "a plan change taking effect once cancelled is refused"
    );

    let mut conn = env.conn().await;
    let pending =
        diesel_models::subscription_facts::SubscriptionEndingRow::list_pending_cancellations(
            &mut conn,
            TENANT_ID,
            &[sub_id],
        )
        .await
        .expect("query pending cancellations");
    assert_eq!(pending.len(), 1, "the cancellation is still pending");

    env.set_now(
        NaiveDate::from_ymd_opt(2024, 2, 1)
            .unwrap()
            .utc_and_hms_opt(1, 0, 0)
            .unwrap()
            .and_utc(),
    );
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
    sub.assert()
        .has_status(diesel_models::enums::SubscriptionStatusEnum::Cancelled);
}

/// An immediate plan change before a scheduled cancellation keeps the cancellation (R-092).
#[rstest]
#[tokio::test]
async fn an_immediate_plan_change_keeps_a_scheduled_cancellation(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Inside the period, so the cancellation at its end is still to come.
    env.set_now(
        NaiveDate::from_ymd_opt(2024, 1, 15)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );
    env.services()
        .cancel_subscription(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::EndOfBillingPeriod,
        )
        .await
        .expect("cancel_subscription failed");

    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            change_date,
        )
        .await
        .expect("immediate plan change should succeed before the cancellation");
    assert!(result.adjustment_invoice_id.is_some());

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_PRO_ID);

    let mut conn = env.conn().await;
    let pending =
        diesel_models::subscription_facts::SubscriptionEndingRow::list_pending_cancellations(
            &mut conn,
            TENANT_ID,
            &[sub_id],
        )
        .await
        .expect("query pending cancellations");
    assert_eq!(pending.len(), 1, "the cancellation is still pending");
    assert_eq!(pending[0].subscription_id, sub_id);
}

/// An immediate change dated after the subscription's cancellation is refused (R-092).
#[rstest]
#[tokio::test]
async fn an_immediate_change_dated_after_the_cancellation_is_refused(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    env.services()
        .cancel_subscription(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Date(NaiveDate::from_ymd_opt(2024, 1, 20).unwrap()),
        )
        .await
        .expect("cancel_subscription failed");

    let refused = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            NaiveDate::from_ymd_opt(2024, 1, 25).unwrap(),
        )
        .await;
    assert!(
        refused.is_err(),
        "a change dated after the cancellation is refused"
    );
    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        PLAN_VERSION_STARTER_ID
    );
}

/// A plan change ending a paid trial keeps a scheduled cancellation, its trial end alone goes
/// (R-092).
#[rstest]
#[tokio::test]
async fn an_immediate_change_during_a_paid_trial_keeps_a_scheduled_cancellation(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_trial_active();

    // Inside the period, so the cancellation at its end is still to come.
    env.set_now(
        NaiveDate::from_ymd_opt(2024, 1, 5)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );
    env.services()
        .cancel_subscription(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::EndOfBillingPeriod,
        )
        .await
        .expect("cancel_subscription failed");

    env.services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            NaiveDate::from_ymd_opt(2024, 1, 5).unwrap(),
        )
        .await
        .expect("an immediate change before the cancellation goes through");

    let mut conn = env.conn().await;
    let pending =
        diesel_models::subscription_facts::SubscriptionEndingRow::list_pending_cancellations(
            &mut conn,
            TENANT_ID,
            &[sub_id],
        )
        .await
        .expect("query pending cancellations");
    assert_eq!(
        pending.len(),
        1,
        "the cancellation is still pending: {pending:?}"
    );
}

// =============================================================================
// MULTIPLE SEQUENTIAL PLAN CHANGES
// =============================================================================

/// Starter → Pro → Starter: Two immediate plan changes in the same billing period.
/// Verifies component rotation doesn't stack or leave stale data.
///
/// Timeline: Jan 1 start, Jan 10 upgrade to Pro, Jan 20 downgrade back to Starter.
/// Starter: €29 + €10 seats = €39/mo (3900c)
/// Pro: €99 + €25 seats = €124/mo (12400c)
#[rstest]
#[tokio::test]
async fn test_sequential_immediate_plan_changes(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let jan1 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let jan10 = NaiveDate::from_ymd_opt(2024, 1, 10).unwrap();
    let jan20 = NaiveDate::from_ymd_opt(2024, 1, 20).unwrap();
    let feb1 = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(jan1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active().has_cycle_index(0);

    // Initial invoice: Starter €39
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices.assert().invoice_at(0).has_total(3900);

    // --- Jan 10: Starter → Pro (upgrade) ---
    let result1 = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            jan10,
        )
        .await
        .expect("first plan change (Starter→Pro) failed");

    assert!(
        result1.adjustment_invoice_id.is_some(),
        "upgrade should produce adjustment invoice"
    );

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_PRO_ID);
    sub.assert().is_active().has_cycle_index(0);

    // Components should be Pro
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2);
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(comp_ids.contains(&COMP_PRO_PLATFORM_FEE_ID));
    assert!(comp_ids.contains(&COMP_PRO_SEATS_ID));

    // --- Jan 20: Pro → Starter (downgrade) ---
    let _result2 = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            jan20,
        )
        .await
        .expect("second plan change (Pro→Starter) failed");

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
    sub.assert().is_active().has_cycle_index(0);

    // Components should be back to Starter
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2);
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(comp_ids.contains(&COMP_STARTER_PLATFORM_FEE_ID));
    assert!(comp_ids.contains(&COMP_STARTER_SEATS_ID));

    // --- Cycle 1: verify renewal at Starter prices ---
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(feb1);

    // Renewal invoice should be at Starter price (€39)
    let invoices = env.get_invoices(sub_id).await;
    let renewal = invoices.last().unwrap();
    assert_eq!(
        renewal.total, 3900,
        "renewal after Starter→Pro→Starter should be at Starter price (3900c)"
    );
}

/// Three sequential scheduled plan changes: each replaces the previous.
/// LeetCode → Starter → Pro → back to Starter. Only the last should execute.
#[rstest]
#[tokio::test]
async fn test_sequential_scheduled_plan_changes(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Schedule 1: LeetCode → Starter
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
        )
        .await
        .expect("schedule 1 failed");

    // Schedule 2: replaces with → Pro
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("schedule 2 failed");

    // Schedule 3: replaces with → Starter
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
        )
        .await
        .expect("schedule 3 failed");

    // Only 1 pending event
    let mut conn = env.conn().await;
    let pending = diesel_models::subscription_changes::SubscriptionChangeRow::list_pending(
        &mut conn,
        &TENANT_ID,
        sub_id,
        &[
            diesel_models::enums::SubscriptionChangeKindEnum::PlanChange,
            diesel_models::enums::SubscriptionChangeKindEnum::Amendment,
        ],
    )
    .await
    .expect("query pending changes");
    assert_eq!(pending.len(), 1, "only the last schedule should be pending");

    // Execute
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        sub.plan_version_id, PLAN_VERSION_STARTER_ID,
        "should be on Starter (the last scheduled change)"
    );
    sub.assert().is_active().has_cycle_index(1);

    // Invoice should be at Starter price
    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Starter invoice after 3 sequential schedules")
        .is_finalized_unpaid()
        .has_total(3900);
}

// =============================================================================
// CADENCE CHANGE (MONTHLY → ANNUAL)
// =============================================================================

/// Monthly → Annual plan change. Uses inline-seeded annual rate plan.
/// Starter Monthly (€29/mo Platform Fee + €10/mo Seats) →
/// "Annual Rate" plan (€290/yr Platform Fee, same product).
///
/// Since the products match, this tests that the component matching resolves
/// the annual price for the target plan and creates the correct invoice.
#[rstest]
#[tokio::test]
async fn test_plan_change_monthly_to_annual(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Inline-seed an annual plan with a single Rate component on PRODUCT_PLATFORM_FEE_ID
    let annual_plan_id = PlanId::from(uuid!("019500a0-0001-7000-8000-000000000001"));
    let annual_plan_version_id = PlanVersionId::from(uuid!("019500a0-0002-7000-8000-000000000001"));
    let annual_comp_rate_id = PriceComponentId::from(uuid!("019500a0-0003-7000-8000-000000000001"));
    let annual_price_rate_id = PriceId::from(uuid!("019500a0-0004-7000-8000-000000000001"));

    {
        let mut conn = env.conn().await;
        use diesel_async::AsyncConnection;
        conn.transaction(async |tx| {
            use diesel_models::errors::DatabaseErrorContainer;
            use diesel_models::plan_versions::PlanVersionRowNew;
            use diesel_models::plans::{PlanRowNew, PlanRowPatch};

            PlanRowNew {
                id: annual_plan_id,
                name: "Annual Rate".to_string(),
                description: None,
                tenant_id: TENANT_ID,
                product_family_id: PRODUCT_FAMILY_ID,
                plan_type: diesel_models::enums::PlanTypeEnum::Standard,
                status: diesel_models::enums::PlanStatusEnum::Active,
            }
            .insert(tx)
            .await?;

            PlanVersionRowNew {
                id: annual_plan_version_id,
                is_draft_version: false,
                plan_id: annual_plan_id,
                version: 1,
                tenant_id: TENANT_ID,
                period_start_day: None,
                net_terms: 0,
                currency: "EUR".to_string(),
                billing_cycles: None,
                uses_product_pricing: true,
                tax_inclusive: false,
                credit_exhausted_rule: None,
                credit_exhausted_caps: serde_json::json!({}),
            }
            .insert(tx)
            .await?;

            PlanRowPatch {
                id: annual_plan_id,
                tenant_id: TENANT_ID,
                name: None,
                description: None,
                active_version_id: Some(Some(annual_plan_version_id)),
                draft_version_id: None,
                self_service_rank: None,
                issues_license: None,
            }
            .update(tx)
            .await?;

            PlanSeed::seed_components(
                tx,
                annual_plan_version_id,
                &[SeedComp::rate(
                    annual_comp_rate_id,
                    "Platform Fee",
                    PRODUCT_PLATFORM_FEE_ID,
                    annual_price_rate_id,
                    DieselBillingPeriodEnum::Annual,
                    Decimal::new(29000, 2), // €290/year
                )],
                "EUR",
            )
            .await?;

            Ok::<(), DatabaseErrorContainer>(())
        })
        .await
        .expect("seed annual plan");
    }

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();

    // Start on Starter (monthly, €29 Platform Fee + €10 Seats)
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    // Immediate plan change: Monthly Starter → Annual Rate
    let _result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            annual_plan_version_id,
            vec![],
            change_date,
        )
        .await
        .expect("monthly→annual plan change failed");

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, annual_plan_version_id);
    sub.assert().is_active();

    // Components should reference the annual plan
    let components = env.get_subscription_components(sub_id).await;
    // Only 1 matched component (Platform Fee); Seats was removed (no matching product in target)
    let active_comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(
        active_comp_ids.contains(&annual_comp_rate_id),
        "should have annual rate component"
    );

    // Process cycles to get to next period and verify annual billing
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();
    assert_eq!(env.billed_cycle(sub_id).await, 1);

    // The renewal period should be annual (1 year from the billing anchor)
    let period_start = sub.current_period_start;
    let period_end = sub.current_period_end.unwrap();
    let period_days = (period_end - period_start).num_days();
    assert!(
        period_days > 300,
        "annual period should be > 300 days, got {} ({}→{})",
        period_days,
        period_start,
        period_end
    );
    assert_eq!(
        (period_start, period_end),
        (
            NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 2, 1).unwrap()
        )
    );

    // January gives back 17 of its 31 days: 2900 × 17/31 = 1590, 1000 × 17/31 = 548. The year
    // runs from Feb 1, the next monthly renewal (R-084): the stub is 17 of the 365 days of
    // [2023-02-01, 2024-02-01), 29000 × 17/365 = 1351 (R-079); Feb 1 bills the year once.
    let mut documents = Vec::new();
    for invoice in env.get_invoices(sub_id).await {
        for line in &invoice.line_items {
            documents.push(format!(
                "{:?} {}: {} {}..{} {}",
                invoice.invoice_type,
                invoice.billing_period_start,
                line.name,
                line.start_date,
                line.end_date,
                line.amount_subtotal
            ));
        }
        for note in env
            .store()
            .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
            .await
            .expect("credit notes")
        {
            for line in &note.line_items {
                documents.push(format!(
                    "note: {} {}..{} {}",
                    line.name, line.start_date, line.end_date, line.amount_subtotal
                ));
            }
        }
    }
    assert_eq!(
        documents,
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2900",
            "Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 1000",
            "note: Platform Fee 2024-01-01..2024-02-01 -1590",
            "note: Seats 2024-01-01..2024-02-01 -548",
            "Adjustment 2024-01-15: Platform Fee (prorated) 2024-01-15..2024-02-01 1351",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2025-02-01 29000",
        ]
    );
}

// =============================================================================
// TARGET OPTION
// =============================================================================

/// Basic, €60 a year in its one option Standard, and Pro selling its platform fee Monthly
/// (€12 a month) or Annual (€120 a year).
struct AnnualToOptions {
    basic: PlanVersionId,
    pro: PlanVersionId,
    pro_annual_price: PriceId,
}

async fn annual_basic_and_pro_by_option(env: &TestEnv) -> AnnualToOptions {
    let seeded = AnnualToOptions {
        basic: PlanVersionId::new(),
        pro: PlanVersionId::new(),
        pro_annual_price: PriceId::new(),
    };
    PlanSeed::new(PlanId::new(), "Annual Basic", seeded.basic)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform Fee",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Annual,
            Decimal::new(6000, 2),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("an annual plan in one option");

    let mut platform = SeedComp::rate(
        PriceComponentId::new(),
        "Platform Fee",
        PRODUCT_PLATFORM_FEE_ID,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        Decimal::new(1200, 2),
    );
    platform.prices.push(SeedPrice {
        id: seeded.pro_annual_price,
        cadence: DieselBillingPeriodEnum::Annual,
        pricing: Pricing::Rate {
            rate: Decimal::new(12000, 2),
        },
    });
    PlanSeed::new(PlanId::new(), "Pro by option", seeded.pro)
        .options(&[
            ("Monthly", DieselBillingPeriodEnum::Monthly),
            ("Annual", DieselBillingPeriodEnum::Annual),
        ])
        .components(vec![platform])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan sold Monthly or Annual");
    seeded
}

/// Switching from Annual to Monthly on the same plan version leaves no pending change
/// once the first monthly invoice has been paid.
/// Rules: R-217
#[rstest]
#[tokio::test]
async fn applied_option_change_leaves_no_pending_event(#[future] test_env: TestEnv) {
    use common_domain::actor::Actor;
    use meteroid_domain::enums::BillingPeriodEnum;
    use meteroid_domain::plan_options::PlanOptionRef;
    use meteroid_domain::subscription_changes::PlanTarget;

    let env = test_env.await;
    env.seed_payments().await;
    env.set_consolidate_and_grace(false, 0).await;
    let start = NaiveDate::from_ymd_opt(2027, 5, 17).unwrap();
    let renewal = NaiveDate::from_ymd_opt(2028, 5, 17).unwrap();
    let next_renewal = NaiveDate::from_ymd_opt(2028, 6, 17).unwrap();
    env.set_now(start.utc_and_hms_opt(12, 0, 0).unwrap().and_utc());

    let version = annual_basic_and_pro_by_option(&env).await.pro;
    let sub_id = subscription()
        .plan_version(version)
        .option("annual")
        .start_date(start)
        .on_start()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    env.run_outbox_and_orchestration().await;
    env.get_invoices(sub_id)
        .await
        .assert()
        .has_count(1)
        .invoice_at(0)
        .has_period(start, renewal)
        .has_total(12000)
        .is_finalized_paid();

    let monthly = PlanTarget {
        version,
        option: Some(PlanOptionRef::Alias("monthly".into())),
        prices: vec![],
        billing_cycle: None,
    };
    let change = env
        .services()
        .schedule_plan_change(Actor::System, sub_id, TENANT_ID, monthly, vec![])
        .await
        .expect("schedule monthly billing at renewal");
    assert_eq!(change.scheduled_time, renewal.utc_and_time(NaiveTime::MIN));

    let before = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .unwrap();
    assert_eq!(before.subscription.period, BillingPeriodEnum::Annual);
    assert_eq!(before.pending_events.len(), 1);
    assert_eq!(before.pending_events[0].id, change.id);

    // Skip the paid year, then let the workers process renewal and the following day.
    env.set_now(change.scheduled_time.and_utc() - chrono::Duration::hours(1));
    env.run_until(renewal.succ_opt().unwrap()).await;

    let after = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .unwrap();
    assert_eq!(after.subscription.plan_version_id, version);
    assert_eq!(after.subscription.period, BillingPeriodEnum::Monthly);
    assert_eq!(after.subscription.current_period_end, Some(next_renewal));
    env.get_invoices(sub_id)
        .await
        .assert()
        .has_count(2)
        .invoice_at(1)
        .has_period(renewal, next_renewal)
        .has_total(1200)
        .is_finalized_paid();

    assert_eq!(
        env.get_subscription(sub_id).await.plan_option_id,
        Some(option_id(version, "monthly"))
    );
    assert!(
        after.pending_events.is_empty(),
        "the switch to monthly billing should no longer be pending after renewal"
    );
}

/// Pro, sold Annual, switched to its Monthly option at the renewal of a paid year: the year from
/// May 17, 2027, the switch on May 17, 2028, the month after it billed and paid.
struct SwitchedToMonthly {
    sub_id: SubscriptionId,
    version: PlanVersionId,
    change_id: ScheduledEventId,
}

const SWITCH_START: (i32, u32, u32) = (2027, 5, 17);

fn switch_day(months: u32) -> NaiveDate {
    let (year, month, day) = SWITCH_START;
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .checked_add_months(chrono::Months::new(months))
        .unwrap()
}

async fn annual_pro_switched_to_monthly(env: &TestEnv) -> SwitchedToMonthly {
    use common_domain::actor::Actor;
    use meteroid_domain::plan_options::PlanOptionRef;
    use meteroid_domain::subscription_changes::PlanTarget;

    env.seed_payments().await;
    env.set_consolidate_and_grace(false, 0).await;
    let (start, renewal) = (switch_day(0), switch_day(12));
    env.set_now(start.utc_and_hms_opt(12, 0, 0).unwrap().and_utc());

    let version = annual_basic_and_pro_by_option(env).await.pro;
    let sub_id = subscription()
        .plan_version(version)
        .option("annual")
        .start_date(start)
        .on_start()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    env.run_outbox_and_orchestration().await;

    let change = env
        .services()
        .schedule_plan_change(
            Actor::System,
            sub_id,
            TENANT_ID,
            PlanTarget {
                version,
                option: Some(PlanOptionRef::Alias("monthly".into())),
                prices: vec![],
                billing_cycle: None,
            },
            vec![],
        )
        .await
        .expect("monthly billing from the renewal");
    assert_eq!(change.scheduled_time, renewal.utc_and_time(NaiveTime::MIN));

    env.set_now(change.scheduled_time.and_utc() - chrono::Duration::hours(1));
    env.run_until(renewal.succ_opt().unwrap()).await;
    SwitchedToMonthly {
        sub_id,
        version,
        change_id: change.id,
    }
}

async fn pending_event_ids(env: &TestEnv, sub_id: SubscriptionId) -> Vec<ScheduledEventId> {
    env.store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .unwrap()
        .pending_events
        .iter()
        .map(|event| event.id)
        .collect()
}

/// Deletes the Switch row naming `change_id`, as a release before it was recorded left it.
async fn as_left_unrecorded(env: &TestEnv, sub_id: SubscriptionId, change_id: ScheduledEventId) {
    use diesel_models::run::RunQueryDsl;
    let deleted = diesel::sql_query(
        "DELETE FROM subscription_event
         WHERE subscription_id = $1 AND event_type = 'SWITCH' AND details ->> 'event' = $2",
    )
    .bind::<diesel::sql_types::Uuid, _>(sub_id.as_uuid())
    .bind::<diesel::sql_types::Text, _>(change_id.as_uuid().to_string())
    .execute(&mut env.conn().await)
    .await
    .expect("the switch row deleted");
    assert_eq!(deleted, 1, "one switch row named the change");
}

/// An option change the renewal applied is never withdrawn, by its own cancellation or by the
/// plan change after it, even left unrecorded by an earlier release: its month stays billed as
/// it was, and the next step records it.
/// Rules: R-217
#[rstest]
#[tokio::test]
async fn an_applied_option_change_is_never_withdrawn(#[future] test_env: TestEnv) {
    use common_domain::actor::Actor;
    use meteroid_domain::enums::BillingPeriodEnum;
    use meteroid_domain::plan_options::PlanOptionRef;
    use meteroid_domain::subscription_changes::PlanTarget;

    let env = test_env.await;
    let switched = annual_pro_switched_to_monthly(&env).await;
    let sub_id = switched.sub_id;
    let (renewal, next_renewal) = (switch_day(12), switch_day(13));

    assert!(
        env.services()
            .cancel_scheduled_event(Actor::System, switched.change_id, sub_id, TENANT_ID)
            .await
            .is_err(),
        "a recorded change is not pending"
    );

    as_left_unrecorded(&env, sub_id, switched.change_id).await;
    assert_eq!(
        pending_event_ids(&env, sub_id).await,
        vec![switched.change_id]
    );
    assert!(
        env.services()
            .cancel_scheduled_event(Actor::System, switched.change_id, sub_id, TENANT_ID)
            .await
            .is_err(),
        "the period it started is billed"
    );
    let back_to_annual = env
        .services()
        .schedule_plan_change(
            Actor::System,
            sub_id,
            TENANT_ID,
            PlanTarget {
                version: switched.version,
                option: Some(PlanOptionRef::Alias("annual".into())),
                prices: vec![],
                billing_cycle: None,
            },
            vec![],
        )
        .await
        .expect("annual billing again from the next renewal");
    assert_eq!(
        back_to_annual.scheduled_time,
        next_renewal.utc_and_time(NaiveTime::MIN)
    );

    let sub = env.get_subscription(sub_id).await;
    assert!(matches!(sub.period, DieselBillingPeriodEnum::Monthly));
    assert_eq!(sub.current_period_start, renewal);
    assert_eq!(
        pending_event_ids(&env, sub_id).await,
        vec![back_to_annual.id],
        "recorded by the step of the change scheduled after it, not withdrawn"
    );

    env.run_until(next_renewal.succ_opt().unwrap()).await;
    let after = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .unwrap();
    assert_eq!(after.subscription.period, BillingPeriodEnum::Annual);
    assert!(after.pending_events.is_empty());
    assert_eq!(
        env.get_subscription(sub_id).await.plan_option_id,
        Some(option_id(switched.version, "annual"))
    );
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    invoices
        .assert()
        .invoice_at(1)
        .has_period(renewal, next_renewal)
        .has_total(1200)
        .is_finalized_paid();
    invoices
        .assert()
        .invoice_at(2)
        .has_period(next_renewal, switch_day(25))
        .has_total(12000);
    assert_eq!(credited_by_notes(&env, sub_id).await, 0);
}

/// Pro sold Annual beside a monthly support fee renews monthly; its Monthly option scheduled for
/// the period's end, Feb 1, ends the year billed in advance there, which gives back its unused
/// days, 12000 × 334/365 = 10981, once, as a change to another plan does.
/// Rules: R-077, R-217
#[rstest]
#[tokio::test]
async fn an_option_change_at_a_monthly_end_gives_back_the_rest_of_the_year(
    #[future] test_env: TestEnv,
) {
    use common_domain::actor::Actor;
    use meteroid_domain::plan_options::PlanOptionRef;
    use meteroid_domain::subscription_changes::PlanTarget;

    let env = test_env.await;
    env.set_consolidate_and_grace(false, 0).await;
    let start = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let switch = NaiveDate::from_ymd_opt(2025, 2, 1).unwrap();
    env.set_now(start.utc_and_hms_opt(12, 0, 0).unwrap().and_utc());

    let version = PlanVersionId::new();
    let mut platform = SeedComp::rate(
        PriceComponentId::new(),
        "Platform Fee",
        PRODUCT_PLATFORM_FEE_ID,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        Decimal::new(1200, 2),
    );
    platform.prices.push(SeedPrice {
        id: PriceId::new(),
        cadence: DieselBillingPeriodEnum::Annual,
        pricing: Pricing::Rate {
            rate: Decimal::new(12000, 2),
        },
    });
    PlanSeed::new(PlanId::new(), "Pro with support", version)
        .options(&[
            ("Monthly", DieselBillingPeriodEnum::Monthly),
            ("Annual", DieselBillingPeriodEnum::Annual),
        ])
        .components(vec![
            platform,
            SeedComp::extra_recurring(
                PriceComponentId::new(),
                "Support",
                PRODUCT_EXTRA_ADVANCE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::new(500, 2),
                1,
                BillingType::Advance,
            ),
        ])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan sold Monthly or Annual, with monthly support");

    let sub_id = subscription()
        .plan_version(version)
        .option("annual")
        .start_date(start)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.run_outbox_and_orchestration().await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .has_period_start(start)
        .has_period_end(switch);

    let change = env
        .services()
        .schedule_plan_change(
            Actor::System,
            sub_id,
            TENANT_ID,
            PlanTarget {
                version,
                option: Some(PlanOptionRef::Alias("monthly".into())),
                prices: vec![],
                billing_cycle: None,
            },
            vec![],
        )
        .await
        .expect("monthly billing from the period's end");
    assert_eq!(change.scheduled_time, switch.utc_and_time(NaiveTime::MIN));

    env.run_until(NaiveDate::from_ymd_opt(2025, 3, 2).unwrap())
        .await;

    assert_eq!(
        env.get_subscription(sub_id).await.plan_option_id,
        Some(option_id(version, "monthly"))
    );
    assert!(pending_event_ids(&env, sub_id).await.is_empty());
    assert_eq!(credited_by_notes(&env, sub_id).await, 10981);

    // Left unrecorded by an earlier release, recorded by the next renewal without its give-back.
    as_left_unrecorded(&env, sub_id, change.id).await;
    env.run_until(NaiveDate::from_ymd_opt(2025, 4, 2).unwrap())
        .await;
    assert!(pending_event_ids(&env, sub_id).await.is_empty());
    assert_eq!(credited_by_notes(&env, sub_id).await, 10981);
    let invoices = env.get_invoices(sub_id).await;
    let billed: Vec<(NaiveDate, i64)> = invoices
        .iter()
        .map(|invoice| (invoice.billing_period_start, invoice.total))
        .collect();
    assert_eq!(
        billed,
        vec![
            (start, 12500),
            (switch, 1700),
            (NaiveDate::from_ymd_opt(2025, 3, 1).unwrap(), 1700),
            (NaiveDate::from_ymd_opt(2025, 4, 1).unwrap(), 1700),
        ]
    );
}

/// A change naming no option, to a version without the subscription's alias, lands on the option
/// billing on the subscription's period: an annual subscriber stays annual, not on the first
/// option sold.
#[rstest]
#[tokio::test]
async fn an_immediate_change_naming_no_option_keeps_the_annual_period(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let plans = annual_basic_and_pro_by_option(&env).await;
    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let sub_id = subscription()
        .plan_version(plans.basic)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let sub = env.get_subscription(sub_id).await;
    assert!(matches!(sub.period, DieselBillingPeriodEnum::Annual));
    assert_eq!(sub.plan_option_id, Some(default_option_id(plans.basic)));

    env.services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            plans.pro,
            vec![],
            NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
        )
        .await
        .expect("an immediate change naming no option");

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, plans.pro);
    assert_eq!(sub.plan_option_id, Some(option_id(plans.pro, "annual")));
    assert!(matches!(sub.period, DieselBillingPeriodEnum::Annual));
    sub.assert()
        .has_period_start(start_date)
        .has_period_end(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap());
    let prices: Vec<_> = env
        .get_subscription_components(sub_id)
        .await
        .iter()
        .map(|c| c.price_id)
        .collect();
    assert_eq!(prices, vec![Some(plans.pro_annual_price)]);
}

/// The same at the period's end: the renewal bills Pro's year.
#[rstest]
#[tokio::test]
async fn a_change_at_period_end_naming_no_option_keeps_the_annual_period(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let plans = annual_basic_and_pro_by_option(&env).await;
    let sub_id = subscription()
        .plan_version(plans.basic)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            plans.pro,
            vec![],
        )
        .await
        .expect("a change at period end naming no option");
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, plans.pro);
    assert_eq!(sub.plan_option_id, Some(option_id(plans.pro, "annual")));
    assert!(matches!(sub.period, DieselBillingPeriodEnum::Annual));
    sub.assert()
        .has_period_start(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap())
        .has_period_end(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
    let prices: Vec<_> = env
        .get_subscription_components(sub_id)
        .await
        .iter()
        .map(|c| c.price_id)
        .collect();
    assert_eq!(prices, vec![Some(plans.pro_annual_price)]);
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Pro's first year")
        .has_total(12000)
        .has_period(
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
        );
}

/// Strips the option from the plan changes written ahead for `sub_id`, as main wrote them.
pub(super) async fn as_written_by_main(env: &TestEnv, sub_id: SubscriptionId) {
    use diesel_models::run::RunQueryDsl;
    let stripped = diesel::sql_query(
        "UPDATE subscription_change
         SET change = change #- '{ApplyPlanChange,new_plan_option_id}'
         WHERE subscription_id = $1 AND change -> 'ApplyPlanChange' IS NOT NULL",
    )
    .bind::<diesel::sql_types::Uuid, _>(sub_id.as_uuid())
    .execute(&mut env.conn().await)
    .await
    .expect("the change as main wrote it");
    assert_eq!(stripped, 1, "one plan change written ahead");
}

/// A change written ahead by main names no option: once it applies, the subscription lands on the
/// option a change naming none picks (Pro's annual one, its period), not left on Basic's.
#[rstest]
#[tokio::test]
async fn a_change_written_by_main_lands_on_the_option_of_the_subscriptions_period(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let plans = annual_basic_and_pro_by_option(&env).await;
    let sub_id = subscription()
        .plan_version(plans.basic)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            plans.pro,
            vec![],
        )
        .await
        .expect("a change at period end");
    as_written_by_main(&env, sub_id).await;
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, plans.pro);
    assert_eq!(sub.plan_option_id, Some(option_id(plans.pro, "annual")));
}

/// An annual platform fee beside monthly usage, on a plan of one option: the subscription's period
/// is the shortest of its fees, monthly, but its fixed fee is annual. A change naming no option to
/// a plan sold Monthly or Annual lands on Annual.
#[rstest]
#[tokio::test]
async fn a_change_naming_no_option_reads_the_cadence_of_the_fixed_fees(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let plans = annual_basic_and_pro_by_option(&env).await;
    let basic_with_usage = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Annual Basic with usage", basic_with_usage)
        .components(vec![
            SeedComp::rate(
                PriceComponentId::new(),
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Annual,
                Decimal::new(6000, 2),
            ),
            SeedComp::usage(
                PriceComponentId::new(),
                "API Calls",
                PRODUCT_API_CALLS_ID,
                METRIC_BANDWIDTH,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                UsagePricingModel::PerUnit {
                    rate: Decimal::new(10, 2),
                },
            ),
        ])
        .seed(&mut env.conn().await)
        .await
        .expect("an annual fee and monthly usage in one option");
    let sub_id = subscription()
        .plan_version(basic_with_usage)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    env.services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            plans.pro,
            vec![],
            NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
        )
        .await
        .expect("an immediate change naming no option");

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, plans.pro);
    assert_eq!(sub.plan_option_id, Some(option_id(plans.pro, "annual")));
}

// =============================================================================
// PLAN CHANGE DURING TRIAL
// =============================================================================

/// Case 1: Immediate plan change during free trial (admin path).
///
/// Start on "Paid with Free Trial" (14-day free trial, Rate €49/mo).
/// Immediate plan change to Starter (Platform Fee €29 + Seats €10 = €39/mo).
///
/// Expected:
///   - Trial ends immediately, subscription becomes Active
///   - Billing period resets to start from change_date
///   - No adjustment invoice (nothing was charged during free trial)
///   - First invoice created at Starter prices (€39 = 3900 cents)
#[rstest]
#[tokio::test]
async fn test_plan_change_during_free_trial_immediate(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 8).unwrap(); // Day 7 of 14-day trial

    // Create subscription with free trial
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(start_date)
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_trial_active()
        .has_period_start(start_date)
        .has_period_end(NaiveDate::from_ymd_opt(2024, 1, 15).unwrap()); // 14 days from start

    // No invoices during free trial
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(0);

    // Apply immediate plan change to Starter
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            change_date,
        )
        .await
        .expect("plan change during free trial should succeed");

    // No adjustment invoice (free trial = nothing to prorate)
    assert!(
        result.adjustment_invoice_id.is_none(),
        "should not create adjustment invoice during free trial"
    );

    // First invoice should be created
    assert!(
        result.first_invoice_id.is_some(),
        "should create first invoice at new plan rate"
    );

    // Subscription should now be Active on Starter plan
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
    sub.assert()
        .is_active() // Active + RenewSubscription
        .has_cycle_index(0)
        .has_period_start(change_date);

    // Billing restarts from change_date with new anchor = change_date day (8th).
    // First full period: [Jan 8, Feb 8].
    let period_end = sub.current_period_end.unwrap();
    assert_eq!(
        period_end,
        NaiveDate::from_ymd_opt(2024, 2, 8).unwrap(),
        "period should be monthly from change_date"
    );

    // First invoice at Starter prices
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("first invoice after trial plan change")
        .has_total(3900) // Platform Fee €29 + Seats €10
        .has_period(change_date, period_end);

    // Components should be Starter components
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 2, "should have 2 Starter components");
    let comp_ids: Vec<_> = components
        .iter()
        .filter_map(|c| c.price_component_id)
        .collect();
    assert!(comp_ids.contains(&COMP_STARTER_PLATFORM_FEE_ID));
    assert!(comp_ids.contains(&COMP_STARTER_SEATS_ID));

    // Verify subscription continues to renew normally
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(NaiveDate::from_ymd_opt(2024, 2, 8).unwrap())
        .has_period_end(NaiveDate::from_ymd_opt(2024, 3, 8).unwrap());

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("second invoice - continued Starter pricing")
        .has_total(3900);
}

/// Case 2: Plan change TO a plan that has trial config — no trial applied.
///
/// Start on Starter (no trial, Platform Fee €29 + Seats €10 = €39/mo).
/// Immediate plan change to "Paid with Free Trial" (which has 14-day trial config, Rate €49/mo).
///
/// Expected:
///   - Subscription stays Active (no trial started)
///   - Components change to the new plan's Rate
///   - Normal proration applies
///   - Trials only apply at initial subscription creation
#[rstest]
#[tokio::test]
async fn test_plan_change_to_trial_plan_no_trial_applied(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let change_date = NaiveDate::from_ymd_opt(2024, 1, 16).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    // Apply immediate plan change to "Paid with Free Trial" plan
    let result = env
        .services()
        .apply_plan_change_immediate_at(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PAID_FREE_TRIAL_ID,
            vec![],
            change_date,
        )
        .await
        .expect("plan change to trial plan should succeed");

    // Subscription should remain Active (no trial started)
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_PAID_FREE_TRIAL_ID);
    sub.assert()
        .is_active() // NOT TrialActive
        .has_cycle_index(0);

    // No first invoice (not a trial transition)
    assert!(
        result.first_invoice_id.is_none(),
        "should not create first_invoice (not a trial)"
    );

    // Should have adjustment invoice (proration from Starter→PaidFreeTrial)
    // Starter: 3900/mo, PaidFreeTrial: 4900/mo → upgrade proration
    assert!(
        result.adjustment_invoice_id.is_some(),
        "should create adjustment invoice for proration"
    );

    // Components should be the new plan's Rate component
    let components = env.get_subscription_components(sub_id).await;
    assert_eq!(components.len(), 1, "PaidFreeTrial has 1 Rate component");
    assert_eq!(
        components[0].price_component_id,
        Some(COMP_PAID_FREE_TRIAL_RATE_ID)
    );

    // Verify subscription continues to renew normally at new price
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active().has_cycle_index(1);

    let invoices = env.get_invoices(sub_id).await;
    // Initial Starter + adjustment + renewal at new rate = 3 invoices
    invoices.assert().has_count(3);
    invoices
        .assert()
        .invoice_at(2)
        .with_context("renewal at PaidFreeTrial rate")
        .has_total(4900);
}

// =============================================================================
// VERSION MOVE AMOUNTS
// =============================================================================

/// A plan of one monthly fee, priced `v1` cents on its version 1 and `v2` on its version 2.
async fn seed_two_versions(env: &TestEnv, v1: i64, v2: i64) -> (PlanVersionId, PlanVersionId) {
    let (plan, v1_id, v2_id) = (PlanId::new(), PlanVersionId::new(), PlanVersionId::new());
    let fee = |cents: i64| {
        SeedComp::rate(
            PriceComponentId::new(),
            "Platform Fee",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            Decimal::new(cents, 2),
        )
    };
    let mut conn = env.conn().await;
    PlanSeed::new(plan, "Basic", v1_id)
        .components(vec![fee(v1)])
        .seed(&mut conn)
        .await
        .unwrap();
    PlanSeed::seed_version(&mut conn, plan, v2_id, 2, "EUR", &[fee(v2)])
        .await
        .unwrap();
    (v1_id, v2_id)
}

/// A move to v2 scheduled by hand at renewal carries a month's amount on v1 and on v2,
/// coupons taken off.
#[rstest]
#[case::list_prices(None, 1000, 1200)]
#[case::with_a_coupon(Some(20), 800, 960)]
#[tokio::test]
async fn a_version_move_carries_its_amounts_before_and_after(
    #[future] test_env: TestEnv,
    #[case] percent_off: Option<u32>,
    #[case] current: i64,
    #[case] new: i64,
) {
    let env = test_env.await;
    let (v1, v2) = seed_two_versions(&env, 1000, 1200).await;
    let mut builder = subscription()
        .plan_version(v1)
        .start_date(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap())
        .on_start()
        .no_trial();
    if let Some(percent) = percent_off {
        builder = builder.coupon(env.create_percentage_coupon("MOVE20", percent).await);
    }
    let sub_id = builder.create(env.services()).await;

    let event = env
        .services()
        .schedule_plan_change(
            common_domain::actor::Actor::System,
            sub_id,
            TENANT_ID,
            v2,
            vec![],
        )
        .await
        .expect("schedule_plan_change failed");
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("subscription details");
    let amounts = env
        .services()
        .version_move_amounts(&details)
        .await
        .expect("version move amounts");

    assert_eq!(
        amounts,
        vec![(
            event.id,
            meteroid_domain::timeline::VersionMoveAmounts {
                current,
                new,
                period_months: 1,
            }
        )]
    );
}
