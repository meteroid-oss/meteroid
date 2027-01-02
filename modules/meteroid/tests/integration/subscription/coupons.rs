//! Coupon integration tests.
//!
//! Tests for:
//! - Fixed amount and percentage coupons
//! - Coupon with free and paid trials
//! - recurring_value limiting coupon to N billing cycles
//! - duration_months limiting coupon to the periods starting within N months of the first paid
//!   period, as redeemed
//! - Plan restrictions
//! - Multi-cycle billing with coupons

use std::sync::Arc;

use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::UsagePeriod;
use meteroid_domain::enums::InvoiceType;
use meteroid_domain::price_components::UsagePricingModel;
use meteroid_store::clients::usage::{
    GroupedUsageData, MockUsageDataParams, MutableMockUsageClient, UsageData,
};
use meteroid_store::services::CheckoutPaymentOutcome;
use rstest::rstest;
use rust_decimal::Decimal;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{
    InvoicesAssertExt, SubscriptionAssertExt, TestEnv, subscription, test_env,
    test_env_with_seed_and_usage,
};
use crate::meteroid_it::container::SeedLevel;
use common_domain::timezone::UtcDay;
use meteroid_domain::coupons::{CouponDiscount, CouponNew, CouponOptions};
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

// =============================================================================
// BASIC COUPON TESTS
// =============================================================================

/// Fixed amount coupon applied at subscription start (no trial).
/// €10 off on a €49 plan = €39 invoice.
#[rstest]
#[tokio::test]
async fn test_fixed_coupon_no_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a €10 fixed coupon (amount in main currency unit, not cents)
    let coupon_id = env.create_fixed_coupon("FIXED10", 10, "EUR").await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Should be active immediately (no trial)
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    // Invoice should show discount
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_unpaid()
        .has_subtotal(4900) // $49.00
        .has_discount(1000) // $10.00 discount
        .has_total(3900) // $49 - $10 = $39
        .has_coupons_count(1);
}

/// Percentage coupon applied at subscription start (no trial).
/// 20% off on a $49 plan = $39.20 invoice.
#[rstest]
#[tokio::test]
async fn test_percentage_coupon_no_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a 20% coupon
    let coupon_id = env.create_percentage_coupon("PERCENT20", 20).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_unpaid()
        .has_subtotal(4900) // $49.00
        .has_discount(980) // 20% of $49 = $9.80
        .has_total(3920) // $49 - $9.80 = $39.20
        .has_coupons_count(1);
}

// =============================================================================
// COUPON + FREE TRIAL TESTS
// =============================================================================

/// Coupon with free trial: discount applies only after trial ends.
/// During trial: no invoice.
/// After trial: invoice with coupon discount.
#[rstest]
#[tokio::test]
async fn test_coupon_with_free_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let coupon_id = env.create_percentage_coupon("TRIAL20", 20).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month, free trial
        .on_start()
        .trial_days(14)
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // During trial: TrialActive, no invoices
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // End trial
    env.process_cycles().await;

    // After trial: Active with discounted invoice
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_unpaid()
        .has_subtotal(4900)
        .has_discount(980) // 20% off
        .has_total(3920)
        .has_coupons_count(1);
}

// =============================================================================
// COUPON + PAID TRIAL TESTS
// =============================================================================

/// Coupon with paid trial: discount applies from the start.
/// Paid trials bill immediately, so coupon discount should be on the first invoice.
#[rstest]
#[tokio::test]
async fn test_coupon_with_paid_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let coupon_id = env.create_percentage_coupon("PAID20", 20).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID) // $99/month, paid trial
        .on_start()
        .trial_days(7)
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Paid trial starts as TrialActive but with an invoice
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active();

    // First invoice should already have coupon discount
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_unpaid()
        .has_subtotal(9900) // $99.00
        .has_discount(1980) // 20% off = $19.80
        .has_total(7920) // $99 - $19.80 = $79.20
        .has_coupons_count(1);
}

// =============================================================================
// RECURRING_VALUE TESTS
// =============================================================================

/// Coupon with recurring_value=2: applies for only first 2 billing cycles.
/// Cycle 0: discount applied
/// Cycle 1: discount applied
/// Cycle 2+: no discount (coupon exhausted)
///
/// NOTE: The applied_count is updated during invoice finalization, so we must
/// call run_outbox_and_orchestration() to finalize invoices between cycles.
#[rstest]
#[tokio::test]
async fn test_coupon_recurring_value_limits_cycles(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // Create coupon that only applies for 2 cycles
    let coupon_id = env
        .create_limited_percentage_coupon("LIMITED2", 20, Some(2))
        .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // === Cycle 0 (creation): discount applied ===
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Cycle 0")
        .has_discount(980)
        .has_total(3920)
        .has_coupons_count(1);

    // Finalize invoice to update applied_count
    env.run_outbox_and_orchestration().await;

    // === Cycle 1 (renewal): discount still applied (applied_count=1, limit=2) ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Cycle 1")
        .has_discount(980)
        .has_total(3920)
        .has_coupons_count(1);

    // Finalize invoice to update applied_count
    env.run_outbox_and_orchestration().await;

    // === Cycle 2 (renewal): coupon exhausted (applied_count=2, limit=2) ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(3);
    invoices
        .assert()
        .invoice_at(2)
        .with_context("Cycle 2 - coupon exhausted")
        .has_discount(0)
        .has_total(4900) // Full price
        .has_coupons_count(0);

    // === Cycle 3: still no discount ===
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);
    invoices
        .assert()
        .invoice_at(3)
        .with_context("Cycle 3")
        .has_discount(0)
        .has_total(4900);
}

/// Coupon with recurring_value=None (unlimited): applies forever.
#[rstest]
#[tokio::test]
async fn test_coupon_no_recurring_limit_applies_forever(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // Create coupon with no recurring limit
    let coupon_id = env
        .create_limited_percentage_coupon("UNLIMITED", 20, None)
        .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Process 4 cycles
    for _ in 0..4 {
        env.process_cycles().await;
    }

    // All 5 invoices should have discount
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(5);

    for i in 0..5 {
        invoices
            .assert()
            .invoice_at(i)
            .with_context(format!("Cycle {}", i))
            .has_discount(980)
            .has_total(3920)
            .has_coupons_count(1);
    }
}

/// "20% off for 12 months" on a monthly plan: the twelve invoices of periods starting within the
/// year after its redemption, never the thirteenth. Rules: R-089
#[rstest]
#[tokio::test]
async fn test_coupon_lasting_months_discounts_the_periods_within_them(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let coupon_id = env
        .store()
        .create_coupon_with_terms(
            common_domain::actor::Actor::System,
            CouponNew {
                code: "YEAR20".to_string(),
                description: "20% off for 12 months".to_string(),
                tenant_id: TENANT_ID,
                terms: CouponDiscount::Percentage(Decimal::from(20)).into(),
                expires_at: None,
                redemption_limit: None,
                recurring_value: None,
                reusable: false,
                plan_ids: vec![],
            },
            CouponOptions {
                duration_months: Some(12),
                ..Default::default()
            },
        )
        .await
        .expect("coupon")
        .id;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    env.run_outbox_and_orchestration().await;
    for _ in 0..13 {
        env.process_cycles().await;
        env.run_outbox_and_orchestration().await;
    }

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(14);
    for i in 0..14 {
        let (discount, total, coupons) = if i < 12 { (980, 3920, 1) } else { (0, 4900, 0) };
        invoices
            .assert()
            .invoice_at(i)
            .with_context(format!("R-089: month {i}"))
            .has_discount(discount)
            .has_total(total)
            .has_coupons_count(coupons);
    }
}

/// Scale sold Monthly (12.00 a month) or Annual (120.00 a year), and "50% off Scale for 3
/// months": Monthly takes 6.00 off its first invoices; Annual takes 50% of the 91 days of
/// January to March in its year, 14.92 of 120.00, then nothing off its renewal. Rules: R-089
#[rstest]
#[tokio::test]
async fn a_coupon_lasting_months_is_worth_its_months_on_every_option(#[future] test_env: TestEnv) {
    use crate::data::plans::SeedPrice;
    use meteroid_domain::prices::Pricing;

    let env = test_env.await;
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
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
    PlanSeed::new(plan, "Scale", version)
        .options(&[
            ("Monthly", DieselBillingPeriodEnum::Monthly),
            ("Annual", DieselBillingPeriodEnum::Annual),
        ])
        .components(vec![platform])
        .seed(&mut env.conn().await)
        .await
        .expect("Scale sold Monthly or Annual");

    let coupon_id = env
        .store()
        .create_coupon_with_terms(
            Actor::System,
            CouponNew {
                code: "WINTER".to_string(),
                description: "50% off for 3 months".to_string(),
                tenant_id: TENANT_ID,
                terms: CouponDiscount::Percentage(Decimal::from(50)).into(),
                expires_at: None,
                redemption_limit: None,
                recurring_value: None,
                reusable: true,
                plan_ids: vec![plan],
            },
            CouponOptions {
                duration_months: Some(3),
                ..Default::default()
            },
        )
        .await
        .expect("coupon")
        .id;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let mut subscriptions = Vec::new();
    for option in ["monthly", "annual"] {
        let sub_id = subscription()
            .plan_version(version)
            .option(option)
            .start_date(start_date)
            .on_start()
            .no_trial()
            .coupon(coupon_id)
            .create(env.services())
            .await;
        subscriptions.push(sub_id);
    }
    env.run_outbox_and_orchestration().await;
    env.process_cycles().await;
    env.run_outbox_and_orchestration().await;

    let expected = [
        ("monthly", [(1200, 600), (1200, 600)]),
        ("annual", [(12000, 1492), (12000, 0)]),
    ];
    for (sub_id, (option, invoices)) in subscriptions.into_iter().zip(expected) {
        let mut issued = env.get_invoices(sub_id).await;
        issued.sort_by_key(|invoice| invoice.invoice_date);
        assert!(issued.len() >= 2, "{option}: {} invoices", issued.len());
        for (n, (subtotal, discount)) in invoices.into_iter().enumerate() {
            let invoice = &issued[n];
            assert_eq!(
                (invoice.subtotal, invoice.discount),
                (subtotal, discount),
                "R-089: {option} invoice {} of {}",
                n + 1,
                invoice.invoice_date
            );
        }
    }
}

/// Each invoice billing something, as the service period its lines charge (the earliest start)
/// and what its coupons took off, in date order.
async fn charged_periods(env: &TestEnv, sub_id: SubscriptionId) -> Vec<(NaiveDate, i64)> {
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.retain(|invoice| invoice.subtotal > 0);
    invoices.sort_by_key(|invoice| invoice.invoice_date);
    invoices
        .iter()
        .map(|invoice| {
            let start = invoice.line_items.iter().map(|line| line.start_date).min();
            (start.expect("a line"), invoice.discount)
        })
        .collect()
}

/// Asserts the periods starting before `until` alone are discounted `discount`, `count` of them,
/// from `first` on.
fn assert_discounted_until(
    periods: &[(NaiveDate, i64)],
    first: NaiveDate,
    until: NaiveDate,
    discount: i64,
    count: usize,
) {
    assert_eq!(periods.first().map(|p| p.0), Some(first), "{periods:?}");
    assert!(periods.iter().any(|p| p.0 >= until), "{periods:?}");
    for (start, taken) in periods {
        let expected = if *start < until { discount } else { 0 };
        assert_eq!(*taken, expected, "R-089: the period from {start}");
    }
    let discounted = periods.iter().filter(|p| p.1 > 0).count();
    assert_eq!(discounted, count, "R-089: {periods:?}");
}

/// "20% off for 12 months" on usage billed in arrears alone: each invoice is dated a month after
/// the period it charges, and the twelve periods of 2024 are discounted, never the thirteenth.
/// Rules: R-089
#[tokio::test]
async fn test_coupon_lasting_months_on_arrears_usage_discounts_twelve_periods() {
    let usage = MutableMockUsageClient::new();
    let env = test_env_with_seed_and_usage(SeedLevel::PLANS, Arc::new(usage.clone())).await;
    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    for month in 0..18 {
        let from = start_date + chrono::Months::new(month);
        let (start, end) = (
            from.utc_and_time(NaiveTime::MIN),
            (from + chrono::Months::new(1)).utc_and_time(NaiveTime::MIN),
        );
        // 1000 units at 0.01: 10.00 a month.
        usage.set_usage(
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: start,
                period_end: end,
            },
            UsageData {
                data: vec![GroupedUsageData {
                    value: Decimal::from(1_000),
                    dimensions: std::collections::HashMap::new(),
                }],
                period: UsagePeriod { start, end },
            },
        );
    }
    let plan = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Pay as you go", plan)
        .components(vec![SeedComp::usage(
            PriceComponentId::new(),
            "Bandwidth",
            PRODUCT_BANDWIDTH_ID,
            METRIC_BANDWIDTH,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            UsagePricingModel::PerUnit {
                rate: Decimal::new(1, 2),
            },
        )])
        .seed(&mut env.conn().await)
        .await
        .unwrap();
    let coupon_id = env.create_months_coupon("USAGE20", 20, 12).await;

    let sub_id = subscription()
        .plan_version(plan)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;
    for _ in 0..15 {
        env.process_cycles().await;
        env.run_outbox_and_orchestration().await;
    }

    assert_discounted_until(
        &charged_periods(&env, sub_id).await,
        start_date,
        NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
        200,
        12,
    );
}

/// A one-month free trial, then "20% off for 12 months": the trial counts none of the months, so
/// the twelve paid periods from February are discounted, not February 2025's.
/// Rules: R-089
#[rstest]
#[tokio::test]
async fn test_coupon_lasting_months_counts_from_the_first_paid_period(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon_id = env.create_months_coupon("TRIAL12", 20, 12).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month, free trial
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .trial_days(31)
        .coupon(coupon_id)
        .create(env.services())
        .await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_trial_active();
    for _ in 0..14 {
        env.process_cycles().await;
        env.run_outbox_and_orchestration().await;
    }

    assert_discounted_until(
        &charged_periods(&env, sub_id).await,
        NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
        NaiveDate::from_ymd_opt(2025, 2, 1).unwrap(),
        980,
        12,
    );
}

/// A 14-day free trial from May 1st billing on the 6th, then "10% off for 3 months": the first
/// paid period, May 15th to June 6th, counts as the first month, so May's, June's and July's
/// periods are discounted, never August's. Rules: R-089
#[rstest]
#[tokio::test]
async fn test_coupon_lasting_months_after_a_trial_off_the_billing_day(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon_id = env.create_months_coupon("STUB3", 10, 3).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month, free trial
        .start_date(NaiveDate::from_ymd_opt(2024, 5, 1).unwrap())
        .on_start()
        .trial_days(14)
        .billing_day_anchor(6)
        .coupon(coupon_id)
        .create(env.services())
        .await;
    for _ in 0..8 {
        env.process_cycles().await;
        env.run_outbox_and_orchestration().await;
    }

    let periods = charged_periods(&env, sub_id).await;
    let discounted: Vec<NaiveDate> = periods
        .iter()
        .filter(|(_, discount)| *discount > 0)
        .map(|(start, _)| *start)
        .collect();
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    assert_eq!(
        discounted,
        vec![day(5, 15), day(6, 6), day(7, 6)],
        "R-089: {periods:?}"
    );
    assert!(
        periods.iter().any(|(start, _)| *start == day(8, 6)),
        "{periods:?}"
    );
}

/// "20% off for 3 months" redeemed on June 15th on a subscription billing since January: its
/// months count from June's period, so July's and August's invoices are discounted (June's was
/// billed before), September's not. Rules: R-089
#[rstest]
#[tokio::test]
async fn test_coupon_redeemed_mid_way_counts_from_its_first_period(#[future] test_env: TestEnv) {
    use chrono::TimeZone;

    let env = test_env.await;
    env.set_now(chrono::Utc.with_ymd_and_hms(2024, 6, 15, 12, 0, 0).unwrap());
    let coupon_id = env.create_months_coupon("MIDWAY3", 20, 3).await;

    // Billing since January, brought in mid-June with the coupon.
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .skip_past_invoices()
        .coupon(coupon_id)
        .create(env.services())
        .await;
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("subscription details");
    assert_eq!(
        details.applied_coupons[0].applied_coupon.effective_from,
        NaiveDate::from_ymd_opt(2024, 6, 1).unwrap(),
        "R-089: counted from the period it was redeemed in"
    );

    env.run_until(NaiveDate::from_ymd_opt(2024, 10, 15).unwrap())
        .await;

    assert_discounted_until(
        &charged_periods(&env, sub_id).await,
        NaiveDate::from_ymd_opt(2024, 7, 1).unwrap(),
        NaiveDate::from_ymd_opt(2024, 9, 1).unwrap(),
        980,
        2,
    );
}

/// "20% off for 3 months" made 12 after a redemption: that redemption keeps its 3 invoices; one
/// made after the edit lasts 12, and making the coupon last forever changes neither.
/// Rules: R-089
#[rstest]
#[tokio::test]
async fn test_editing_a_coupons_months_leaves_its_redemptions_as_they_are(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let coupon_id = env.create_months_coupon("EDIT3", 20, 3).await;
    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let first = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;
    env.set_coupon_months(coupon_id, Some(12)).await;
    // The coupon is single-use per customer: the second redemption is another customer's.
    let second = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;
    env.set_coupon_months(coupon_id, None).await;

    for _ in 0..5 {
        env.process_cycles().await;
        env.run_outbox_and_orchestration().await;
    }

    let april = NaiveDate::from_ymd_opt(2024, 4, 1).unwrap();
    assert_discounted_until(
        &charged_periods(&env, first).await,
        start_date,
        april,
        980,
        3,
    );
    let second_periods = charged_periods(&env, second).await;
    assert_eq!(second_periods.len(), 6, "{second_periods:?}");
    assert!(
        second_periods.iter().all(|p| p.1 == 980),
        "R-089: {second_periods:?}"
    );
    for (sub_id, months) in [(first, 3), (second, 12)] {
        let details = env
            .store()
            .get_subscription_details(TENANT_ID, sub_id)
            .await
            .expect("subscription details");
        assert_eq!(
            details.applied_coupons[0].coupon.duration_months,
            Some(months),
            "R-089: as redeemed"
        );
    }
}

/// A €10 fixed coupon lasting 2 invoices takes €10 off each of them, never one €10 spread
/// over both; the third bills in full.
/// Rules: R-089
#[rstest]
#[tokio::test]
async fn test_fixed_coupon_gives_its_amount_on_each_invoice_it_lasts(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let coupon_id = env
        .create_coupon(CouponNew {
            code: "FIXED10X2".to_string(),
            description: "€10 off two invoices".to_string(),
            tenant_id: TENANT_ID,
            terms: CouponDiscount::Fixed {
                amount: Decimal::from(10),
                currency: "EUR".to_string(),
            }
            .into(),
            expires_at: None,
            redemption_limit: None,
            recurring_value: Some(2),
            reusable: false,
            plan_ids: vec![],
        })
        .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // €49/month
        .start_date(start_date)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    for cycle in 0..3 {
        if cycle > 0 {
            env.process_cycles().await;
        }
        let (discount, total, coupons) = if cycle < 2 {
            (1000, 3900, 1)
        } else {
            (0, 4900, 0)
        };
        let invoices = env.get_invoices(sub_id).await;
        invoices.assert().has_count(cycle + 1);
        invoices
            .assert()
            .invoice_at(cycle)
            .with_context(format!("R-089: invoice {cycle}"))
            .has_subtotal(4900)
            .has_discount(discount)
            .has_total(total)
            .has_coupons_count(coupons);
        env.run_outbox_and_orchestration().await;
    }

    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("subscription details");
    let applied = &details.applied_coupons[0].applied_coupon;
    assert_eq!(applied.applied_count, Some(2), "R-089: two invoices");
    assert_eq!(
        applied.applied_amount,
        Some(Decimal::from(20)),
        "R-089: the amount given is reported in full"
    );
}

// =============================================================================
// PLAN RESTRICTION TESTS
// =============================================================================

/// Coupon restricted to specific plan: should work when plan matches.
#[rstest]
#[tokio::test]
async fn test_plan_restricted_coupon_allowed(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create coupon restricted to PLAN_PAID_FREE_TRIAL_ID
    let coupon_id = env
        .create_plan_restricted_coupon("PLANONLY", 20, vec![PLAN_PAID_FREE_TRIAL_ID])
        .await;

    // This should succeed - coupon is allowed for this plan
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_discount(980) // 20% of $49
        .has_coupons_count(1);
}

/// Coupon restricted to wrong plan: should fail to create subscription.
#[rstest]
#[tokio::test]
async fn test_plan_restricted_coupon_rejected(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create coupon restricted to a different plan
    let coupon_id = env
        .create_plan_restricted_coupon("WRONGPLAN", 20, vec![PLAN_PAID_TRIAL_ID]) // Wrong plan
        .await;

    // Try to use on PLAN_PAID_FREE_TRIAL_ID - should fail
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID, // Not in allowed list
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    // Should fail with validation error
    assert!(
        result.is_err(),
        "Expected error when using coupon on wrong plan"
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("cannot be applied") || err.contains("plan"),
        "Error should mention plan restriction: {}",
        err
    );
}

// =============================================================================
// MULTIPLE COUPONS TESTS
// =============================================================================

/// Multiple coupons can be stacked on a subscription.
#[rstest]
#[tokio::test]
async fn test_multiple_coupons_stack(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create two coupons - fixed must match plan currency (EUR)
    let coupon1_id = env.create_fixed_coupon("FIXED5", 5, "EUR").await; // €5 off
    let coupon2_id = env.create_percentage_coupon("PERCENT10", 10).await; // 10% off

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_start()
        .no_trial()
        .coupons(vec![coupon1_id, coupon2_id])
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);

    // Both coupons should be applied
    // Order: percentage first ($49 * 10% = $4.90), then fixed ($5)
    // Or: fixed first ($5), then percentage on remainder ($44 * 10% = $4.40)
    // Either way, total discount should be significant
    let invoice = &invoices[0];
    assert_eq!(invoice.coupons.len(), 2, "Both coupons should be applied");
    assert!(
        invoice.discount > 0,
        "Total discount should be positive: {}",
        invoice.discount
    );
}

// =============================================================================
// COUPON + CHECKOUT FLOW TESTS
// =============================================================================

/// OnCheckout + coupon + free trial: coupon applies after checkout completes.
#[rstest]
#[tokio::test]
async fn test_coupon_with_checkout_and_free_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let coupon_id = env.create_percentage_coupon("CHECKOUT20", 20).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID) // Has payment method seeded
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_checkout()
        .trial_days(14)
        .auto_charge()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Start: TrialActive with pending checkout
    // Note: seed_payments() already created payment methods for the customer,
    // but subscription doesn't have one linked yet until checkout completes
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active().has_pending_checkout(true);

    // No invoices during trial with pending checkout
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Complete checkout (free trial = no charge)
    let mut conn = env.conn().await;
    let (transaction, _) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // Free trial - no charge
            "USD".to_string(),
            None,
        )
        .await
        .expect("Checkout should complete");

    assert!(
        transaction.is_none(),
        "No payment during free trial checkout"
    );

    // After checkout: still in trial but payment method attached
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_trial_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // End trial → Active: its checkout settled the start during the trial
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Active at the trial end, its first invoice collected")
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // Invoice created with coupon discount
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_discount(980)
        .has_total(3920)
        .has_coupons_count(1);

    // Payment settles → Active
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Active after payment")
        .is_active();
}

// =============================================================================
// COUPON EXPIRATION TESTS
// =============================================================================

/// Coupon with expiry date: cannot be applied after expiration.
#[rstest]
#[tokio::test]
async fn test_expired_coupon_rejected(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a coupon that already expired
    let coupon_id = env
        .create_coupon(CouponNew {
            code: "EXPIRED".to_string(),
            description: "Already expired coupon".to_string(),
            tenant_id: TENANT_ID,
            terms: CouponDiscount::Percentage(Decimal::from(20)).into(),
            expires_at: Some(
                chrono::NaiveDateTime::parse_from_str("2020-01-01 00:00:00", "%Y-%m-%d %H:%M:%S")
                    .unwrap(),
            ),
            redemption_limit: None,
            recurring_value: None,
            reusable: false,
            plan_ids: vec![],
        })
        .await;

    // Try to use expired coupon - should fail
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    // Should fail with validation error about expiration
    assert!(result.is_err(), "Expected error when using expired coupon");
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("expired") || err.contains("Expired"),
        "Error should mention expiration: {}",
        err
    );
}

// =============================================================================
// DISABLED & ARCHIVED COUPON TESTS
// =============================================================================

/// Disabled coupon: cannot be applied to new subscriptions.
#[rstest]
#[tokio::test]
async fn test_disabled_coupon_rejected(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create and then disable a coupon
    let coupon_id = env.create_percentage_coupon("DISABLED", 20).await;
    env.disable_coupon(coupon_id).await;

    // Try to use disabled coupon - should fail
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    assert!(result.is_err(), "Expected error when using disabled coupon");
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("disabled"),
        "Error should mention disabled: {}",
        err
    );
}

/// Archived coupon: cannot be applied to new subscriptions.
#[rstest]
#[tokio::test]
async fn test_archived_coupon_rejected(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create and then archive a coupon
    let coupon_id = env.create_percentage_coupon("ARCHIVED", 20).await;
    env.archive_coupon(coupon_id).await;

    // Try to use archived coupon - should fail
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    assert!(result.is_err(), "Expected error when using archived coupon");
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("archived"),
        "Error should mention archived: {}",
        err
    );
}

// =============================================================================
// REUSABLE FLAG TESTS
// =============================================================================

/// Non-reusable coupon: same customer cannot use it twice.
#[rstest]
#[tokio::test]
async fn test_non_reusable_coupon_same_customer_rejected(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a non-reusable coupon (default)
    let coupon_id = env.create_percentage_coupon("ONETIME", 20).await;

    // First subscription with this coupon - should succeed
    let _sub1 = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Second subscription with same coupon and same customer - should fail
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,                   // Same customer
                    plan_version_id: PLAN_VERSION_PAID_TRIAL_ID, // Different plan
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    assert!(
        result.is_err(),
        "Expected error when same customer reuses non-reusable coupon"
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("reusable") || err.contains("already been used"),
        "Error should mention reusability: {}",
        err
    );
}

/// Reusable coupon: same customer can use it multiple times.
#[rstest]
#[tokio::test]
async fn test_reusable_coupon_same_customer_allowed(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a reusable coupon
    let coupon_id = env.create_reusable_coupon("REUSABLE", 20).await;

    // First subscription
    let sub1 = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub1_row = env.get_subscription(sub1).await;
    sub1_row.assert().is_active();

    // Second subscription with same coupon and same customer - should succeed
    let sub2 = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub2_row = env.get_subscription(sub2).await;
    sub2_row.assert().is_active();

    // Both subscriptions should have the coupon applied
    let invoices1 = env.get_invoices(sub1).await;
    let invoices2 = env.get_invoices(sub2).await;

    assert_eq!(invoices1.len(), 1);
    assert_eq!(invoices2.len(), 1);
    assert!(
        invoices1[0].discount > 0,
        "First subscription should have discount"
    );
    assert!(
        invoices2[0].discount > 0,
        "Second subscription should have discount"
    );
}

/// Non-reusable coupon: different customers can use it.
#[rstest]
#[tokio::test]
async fn test_non_reusable_coupon_different_customers_allowed(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a non-reusable coupon
    let coupon_id = env.create_percentage_coupon("DIFFCUST", 20).await;

    // First customer uses coupon
    let sub1 = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Different customer uses same coupon - should succeed
    let sub2 = subscription()
        .customer(CUST_SPOTIFY_ID) // Different customer
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub1_row = env.get_subscription(sub1).await;
    let sub2_row = env.get_subscription(sub2).await;

    sub1_row.assert().is_active();
    sub2_row.assert().is_active();
}

// =============================================================================
// REDEMPTION LIMIT TESTS
// =============================================================================

/// Coupon with redemption_limit=2: can only be applied to 2 subscriptions total.
#[rstest]
#[tokio::test]
async fn test_redemption_limit_reached(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create coupon with limit of 2 redemptions
    let coupon_id = env.create_limited_redemption_coupon("LIMIT2", 20, 2).await;

    // First subscription - should succeed
    let _sub1 = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Second subscription - should succeed (limit not yet reached)
    let _sub2 = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Third subscription - should fail (limit reached)
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_COMODO_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    assert!(
        result.is_err(),
        "Expected error when redemption limit is reached"
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("redemption") || err.contains("maximum"),
        "Error should mention redemption limit: {}",
        err
    );
}

// =============================================================================
// CURRENCY MISMATCH TESTS
// =============================================================================

/// Fixed coupon with wrong currency: cannot be applied.
#[rstest]
#[tokio::test]
async fn test_currency_mismatch_rejected(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a USD fixed coupon
    let coupon_id = env.create_fixed_coupon("USD10", 10, "USD").await;

    // Try to apply to EUR plan - should fail
    // Note: PLAN_VERSION_PAID_FREE_TRIAL_ID uses EUR currency
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![meteroid_domain::CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    assert!(
        result.is_err(),
        "Expected error when coupon currency doesn't match subscription"
    );
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("currency"),
        "Error should mention currency mismatch: {}",
        err
    );
}

// =============================================================================
// ADVANCED PLAN RESTRICTION TESTS
// =============================================================================

/// Coupon restricted to multiple plans: should work on any of the allowed plans.
#[rstest]
#[tokio::test]
async fn test_plan_restricted_coupon_multiple_plans(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create coupon restricted to TWO plans
    let coupon_id = env
        .create_plan_restricted_coupon(
            "MULTIPLAN",
            20,
            vec![PLAN_PAID_FREE_TRIAL_ID, PLAN_PAID_TRIAL_ID],
        )
        .await;

    // Should work on first allowed plan
    let sub1 = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub1_row = env.get_subscription(sub1).await;
    sub1_row.assert().is_active();

    // Should work on second allowed plan (different customer to avoid reusable check)
    let sub2 = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub2_row = env.get_subscription(sub2).await;
    sub2_row.assert().is_active();
}

/// Coupon with empty plan_ids should work on ANY plan (no restriction).
#[rstest]
#[tokio::test]
async fn test_empty_plan_restriction_allows_all_plans(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create coupon with empty plan_ids (applies to all plans)
    let coupon_id = env.create_percentage_coupon("ALLPLANS", 20).await;

    // Should work on PLAN_PAID_FREE_TRIAL
    let sub1 = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub1_row = env.get_subscription(sub1).await;
    sub1_row.assert().is_active();

    // Should also work on PLAN_PAID_TRIAL (different customer, different plan)
    let sub2 = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub2_row = env.get_subscription(sub2).await;
    sub2_row.assert().is_active();

    // Both subscriptions on different plans should have coupon applied,
    // demonstrating that empty plan_ids means "all plans"
    let invoices1 = env.get_invoices(sub1).await;
    let invoices2 = env.get_invoices(sub2).await;

    assert_eq!(
        invoices1[0].coupons.len(),
        1,
        "Coupon should apply to first plan"
    );
    assert_eq!(
        invoices2[0].coupons.len(),
        1,
        "Coupon should apply to second plan"
    );
}

// =============================================================================
// MULTIPLE COUPONS WITH PLAN RESTRICTIONS
// =============================================================================

/// Multiple coupons where some have plan restrictions.
#[rstest]
#[tokio::test]
async fn test_multiple_coupons_with_plan_restrictions(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create one coupon restricted to the plan
    let restricted_coupon = env
        .create_plan_restricted_coupon("RESTRICTED", 10, vec![PLAN_PAID_FREE_TRIAL_ID])
        .await;

    // Create one coupon with no restrictions
    let unrestricted_coupon = env.create_percentage_coupon("UNRESTRICTED", 5).await;

    // Both should apply to PLAN_PAID_FREE_TRIAL
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupons(vec![restricted_coupon, unrestricted_coupon])
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(
        invoices[0].coupons.len(),
        2,
        "Both coupons should be applied"
    );
}

/// Multiple coupons where one fails plan restriction should fail entire subscription.
#[rstest]
#[tokio::test]
async fn test_multiple_coupons_one_fails_plan_restriction(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create one coupon that WILL work
    let working_coupon = env.create_percentage_coupon("WORKS", 10).await;

    // Create one coupon restricted to a DIFFERENT plan
    let failing_coupon = env
        .create_plan_restricted_coupon("FAILS", 5, vec![PLAN_PAID_TRIAL_ID]) // Wrong plan!
        .await;

    // Try to apply both - should fail because one doesn't match
    let result = env
        .services()
        .insert_subscription(
            common_domain::actor::Actor::System,
            meteroid_domain::CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: meteroid_domain::SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID, // Not PLAN_PAID_TRIAL_ID!
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: None,
                    activation_condition: meteroid_domain::SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: meteroid_domain::trials::TrialRequest::None,
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(meteroid_domain::CreateSubscriptionCoupons {
                    coupons: vec![
                        meteroid_domain::CreateSubscriptionCoupon {
                            coupon_id: working_coupon,
                        },
                        meteroid_domain::CreateSubscriptionCoupon {
                            coupon_id: failing_coupon,
                        },
                    ],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await;

    assert!(
        result.is_err(),
        "Expected error when one coupon fails plan restriction"
    );
}

// =============================================================================
// DUPLICATE COUPON TESTS
// =============================================================================

/// Same coupon applied twice in one request should be deduplicated.
#[rstest]
#[tokio::test]
async fn test_duplicate_coupon_deduplicated(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let coupon_id = env.create_percentage_coupon("DEDUP", 20).await;

    // Apply same coupon twice
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupons(vec![coupon_id, coupon_id]) // Duplicate!
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    // Should only have 1 coupon applied (deduplicated)
    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(
        invoices[0].coupons.len(),
        1,
        "Duplicate coupon should be deduplicated"
    );
}

// =============================================================================
// 100% DISCOUNT COUPON TESTS (ZERO AMOUNT CHECKOUT)
// =============================================================================

/// OnCheckout + 100% coupon: checkout with zero amount should succeed.
/// Invoice created with 0 total, subscription activated, no payment transaction.
#[rstest]
#[tokio::test]
async fn test_100_percent_coupon_checkout_succeeds(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    // Create a 100% discount coupon
    let coupon_id = env.create_percentage_coupon("FULL100", 100).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_checkout()
        .no_trial()
        .auto_charge()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Start: PendingActivation with pending checkout
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_pending_activation()
        .has_pending_checkout(true);

    // No invoices yet
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Complete checkout with zero amount (100% discount)
    let mut conn = env.conn().await;
    let (transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // Zero amount due to 100% coupon
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout with 100% coupon should succeed");

    // No payment transaction for zero amount
    assert!(
        transaction.is_none(),
        "No payment transaction for zero amount checkout"
    );
    assert_eq!(payment_outcome, CheckoutPaymentOutcome::Settled);

    // After checkout: Active with invoice
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // Invoice should exist with 0 total
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(4900) // $49.00 base
        .has_discount(4900) // 100% discount
        .has_total(0) // $0 total
        .has_coupons_count(1);
}

/// OnCheckout + 100% coupon + paid trial: checkout with zero amount should work.
/// Even with paid trial, if coupon makes it free, no payment needed.
#[rstest]
#[tokio::test]
async fn test_100_percent_coupon_with_paid_trial_checkout(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    // Create a 100% discount coupon
    let coupon_id = env.create_percentage_coupon("PAIDTRIAL100", 100).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID) // $99/month, paid trial
        .on_checkout()
        .trial_days(7)
        .auto_charge()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Start: PendingActivation
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_pending_activation()
        .has_pending_checkout(true);

    // Complete checkout with zero amount
    let mut conn = env.conn().await;
    let (transaction, payment_outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // Zero amount due to 100% coupon
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout with 100% coupon should succeed");

    assert!(transaction.is_none(), "No payment for zero amount");
    assert_eq!(payment_outcome, CheckoutPaymentOutcome::Settled);

    // After checkout: TrialActive (paid trial goes to TrialActive)
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_trial_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;
    assert_eq!(env.trial_days(sub_id).await, Some(7));

    // Invoice with 0 total
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(9900) // $99.00 base
        .has_discount(9900) // 100% discount
        .has_total(0)
        .has_coupons_count(1);
}

/// 100% coupon limited to 1 cycle: first invoice free, second invoice full price.
#[rstest]
#[tokio::test]
async fn test_100_percent_coupon_limited_cycles(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    // Create 100% coupon limited to 1 cycle
    let coupon_id = env
        .create_limited_percentage_coupon("ONEFREE", 100, Some(1))
        .await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .start_date(start_date)
        .on_checkout()
        .no_trial()
        .auto_charge()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Complete checkout with zero amount
    let mut conn = env.conn().await;
    let (transaction, _) = env
        .services()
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

    assert!(transaction.is_none(), "No payment for zero amount");

    // First invoice: 100% discount
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice 1: 100% discount")
        .has_total(0)
        .has_coupons_count(1);

    // Finalize to update coupon applied_count
    env.run_outbox_and_orchestration().await;

    // Process renewal - coupon exhausted
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("Invoice 2: coupon exhausted")
        .has_total(4900) // Full price
        .has_coupons_count(0);
}

/// OnCheckout + 100% coupon + free trial: coupon attaches during checkout.
/// During free trial, no invoice. After trial ends, invoice with 100% discount.
#[rstest]
#[tokio::test]
async fn test_100_percent_coupon_with_free_trial_checkout(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    // Create a 100% discount coupon
    let coupon_id = env.create_percentage_coupon("FREETRIAL100", 100).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month, free trial plan
        .on_checkout()
        .trial_days(14) // 14-day free trial
        .auto_charge()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    // Start: TrialActive with pending checkout
    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_trial_active().has_pending_checkout(true);

    // No invoices during trial
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Complete checkout (free trial = no charge, but coupon attached)
    let mut conn = env.conn().await;
    let (transaction, _) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            0, // Free trial - no charge
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Checkout should complete");

    assert!(
        transaction.is_none(),
        "No payment during free trial checkout"
    );

    // After checkout: still in trial, payment method attached
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_trial_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;
    assert_eq!(env.trial_days(sub_id).await, Some(14));

    // Still no invoices during trial
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().assert_empty();

    // Process trial end → Active: its checkout settled the start during the trial
    env.process_cycles().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Active at the trial end, its first invoice collected")
        .is_active()
        .has_pending_checkout(false)
        .has_resolved_payment_method(&env, true)
        .await;

    // Invoice should have 100% discount applied
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .with_context("Invoice after trial with 100% coupon")
        .has_subtotal(4900) // $49.00 base
        .has_discount(4900) // 100% discount
        .has_total(0) // $0 total
        .has_coupons_count(1);

    // Payment settles (no-op for $0 invoice) → Active
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .with_context("Active after payment")
        .is_active();
}

/// Multiple coupons are applied sequentially (each on remaining amount).
/// Two 60% coupons: 60% of $49 = $29.40 off → $19.60, then 60% of $19.60 = $11.76 off → $7.84.
#[rstest]
#[tokio::test]
async fn test_multiple_coupons_sequential_application(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create two 60% coupons
    let coupon1_id = env.create_percentage_coupon("SIXTY1", 60).await;
    let coupon2_id = env.create_percentage_coupon("SIXTY2", 60).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_start()
        .no_trial()
        .coupons(vec![coupon1_id, coupon2_id])
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);

    // Both coupons applied sequentially
    let invoice = &invoices[0];
    assert_eq!(invoice.coupons.len(), 2, "Both coupons should be applied");

    // Sequential application: 60% of 4900 = 2940, remaining 1960
    // Then 60% of 1960 = 1176, remaining 784
    // Total discount = 2940 + 1176 = 4116
    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(4900) // $49.00 base
        .has_discount(4116) // Sequential: 2940 + 1176
        .has_total(784); // $7.84 remaining
}

/// Multiple 100% coupons: total discount capped at subtotal.
/// Two 100% coupons should result in 100% total discount, not 200%.
#[rstest]
#[tokio::test]
async fn test_multiple_100_percent_coupons_capped(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create two coupons, going over 100% total
    let coupon1_id = env.create_percentage_coupon("P1", 90).await;
    let coupon2_id = env.create_fixed_coupon("FULL2", 10, "EUR").await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_start()
        .no_trial()
        .coupons(vec![coupon1_id, coupon2_id])
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);

    let invoice = &invoices[0];

    println!("coupons applied: {:#?}", invoice.coupons);
    assert_eq!(invoice.coupons.len(), 2, "Both coupons should be applied");

    // First 100% coupon takes full discount, second applies to $0 remaining
    // Total discount should equal subtotal (capped)
    assert!(
        invoice.discount <= invoice.subtotal,
        "Discount ({}) should not exceed subtotal ({})",
        invoice.discount,
        invoice.subtotal
    );

    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(4900) // $49.00 base
        .has_discount(4900) // Capped at subtotal
        .has_total(0); // $0 - fully discounted
}

/// Fixed coupon exceeding invoice amount: discount capped at subtotal.
/// A $100 fixed coupon on a $49 plan should only discount $49.
#[rstest]
#[tokio::test]
async fn test_fixed_coupon_exceeds_subtotal_capped(#[future] test_env: TestEnv) {
    let env = test_env.await;

    // Create a €100 fixed coupon (exceeds plan price of €49)
    let coupon_id = env.create_fixed_coupon("BIGFIXED", 100, "EUR").await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/month
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert().is_active();

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);

    let invoice = &invoices[0];

    // Discount should be capped at subtotal, not the full $100
    assert!(
        invoice.discount <= invoice.subtotal,
        "Discount ({}) should not exceed subtotal ({})",
        invoice.discount,
        invoice.subtotal
    );

    assert!(
        invoice.total >= 0,
        "Total ({}) should not be negative",
        invoice.total
    );

    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(4900) // $49.00 base
        .has_discount(4900) // Capped at subtotal (not $100)
        .has_total(0); // $0 - fully discounted
}

/// What a finalized invoice's header says it discounted, from its lines: subtotal, discount,
/// total, and the subtotal less the lines' taxable amounts.
fn discounted(invoice: &meteroid_domain::Invoice) -> (i64, i64, i64, i64) {
    let taxable: i64 = invoice.line_items.iter().map(|l| l.taxable_amount).sum();
    (
        invoice.subtotal,
        invoice.discount,
        invoice.total,
        invoice.subtotal - taxable,
    )
}

/// A 50.00 monthly fee and bandwidth at 0.10 a unit, January's usage as `usage` reads it.
async fn fee_and_usage_env() -> (
    TestEnv,
    meteroid_store::clients::usage::MutableMockUsageClient,
    common_domain::ids::PlanVersionId,
) {
    fee_and_usage_env_of(PlanId::new()).await
}

/// [`fee_and_usage_env`], its plan `plan_id`.
async fn fee_and_usage_env_of(
    plan_id: common_domain::ids::PlanId,
) -> (
    TestEnv,
    meteroid_store::clients::usage::MutableMockUsageClient,
    common_domain::ids::PlanVersionId,
) {
    use common_domain::ids::{BaseId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
    use meteroid_domain::UsagePricingModel;

    let usage = meteroid_store::clients::usage::MutableMockUsageClient::new();
    let env = crate::harness::test_env_with_seed_and_usage(
        crate::meteroid_it::container::SeedLevel::PLANS,
        std::sync::Arc::new(usage.clone()),
    )
    .await;
    env.set_consolidate_and_grace(false, 0).await;
    let plan = PlanVersionId::new();
    crate::data::plans::PlanSeed::new(plan_id, "Fee and usage", plan)
        .components(vec![
            crate::data::plans::SeedComp::rate(
                PriceComponentId::new(),
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::from(50),
            ),
            crate::data::plans::SeedComp::usage(
                PriceComponentId::new(),
                "Bandwidth",
                PRODUCT_BANDWIDTH_ID,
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
        .unwrap();
    (env, usage, plan)
}

/// 400 bandwidth units over January 2024.
fn january_usage(usage: &meteroid_store::clients::usage::MutableMockUsageClient) {
    use meteroid_store::clients::usage::{GroupedUsageData, MockUsageDataParams, UsageData};
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let (start, end) = (
        day(1, 1).utc_and_time(chrono::NaiveTime::MIN),
        day(2, 1).utc_and_time(chrono::NaiveTime::MIN),
    );
    usage.set_usage(
        MockUsageDataParams {
            metric_id: METRIC_BANDWIDTH,
            period_start: start,
            period_end: end,
        },
        UsageData {
            data: vec![GroupedUsageData {
                value: Decimal::from(400),
                dimensions: std::collections::HashMap::new(),
            }],
            period: meteroid_domain::UsagePeriod { start, end },
        },
    );
}

async fn february_of(
    env: &TestEnv,
    sub_id: common_domain::ids::SubscriptionId,
) -> meteroid_domain::Invoice {
    env.get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| {
            invoice.billing_period_start == NaiveDate::from_ymd_opt(2024, 2, 1).unwrap()
        })
        .expect("the Feb 1 invoice")
}

/// A 20 % coupon on the 50.00 fee and its usage: February's draft is written before January's
/// 400 units are read, then refreshed and finalized with them. Its header discounts what its lines
/// do, 20 % of 9000 = 1800, never the draft's 1000.
/// Rules: R-076, R-070
#[tokio::test]
async fn a_draft_finalized_with_more_usage_discounts_its_header_as_its_lines() {
    let (env, usage, plan) = fee_and_usage_env().await;
    let coupon = env.create_percentage_coupon("TWENTYOFF", 20).await;
    let sub_id = subscription()
        .plan_version(plan)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .coupon(coupon)
        .create(env.services())
        .await;
    env.set_consolidate_and_grace(false, 24).await;
    env.process_cycle_transitions().await;
    january_usage(&usage);
    let draft = february_of(&env, sub_id).await;
    env.services()
        .refresh_invoice_data(draft.id, TENANT_ID)
        .await
        .expect("refresh the draft");
    assert_eq!(
        discounted(&february_of(&env, sub_id).await),
        (9_000, 1_800, 7_200, 1_800),
        "refreshed"
    );
    env.set_consolidate_and_grace(false, 0).await;
    env.manual_finalize_invoice(draft.id)
        .await
        .expect("finalize the draft");

    let february = february_of(&env, sub_id).await;
    assert_eq!(
        february.status,
        meteroid_domain::enums::InvoiceStatusEnum::Finalized
    );
    assert_eq!(discounted(&february), (9_000, 1_800, 7_200, 1_800));
}

/// A 10 % coupon for one invoice, taken by January's: February is drafted undiscounted, then
/// January is voided, which frees the coupon (R-089). February is finalized discounted, 900 off
/// 9000, in its header as in its lines.
/// Rules: R-076, R-089
#[tokio::test]
async fn a_draft_finalized_after_a_void_frees_its_coupon_discounts_its_header() {
    let (env, usage, plan) = fee_and_usage_env().await;
    january_usage(&usage);
    let coupon = env
        .create_limited_percentage_coupon("TENONCE", 10, Some(1))
        .await;
    let sub_id = subscription()
        .plan_version(plan)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .coupon(coupon)
        .create(env.services())
        .await;
    env.run_outbox_and_orchestration().await;
    let january = env.get_invoices(sub_id).await[0].clone();
    assert_eq!(january.discount, 500);
    env.process_cycle_transitions().await;
    assert_eq!(
        discounted(&february_of(&env, sub_id).await).1,
        0,
        "drafted undiscounted"
    );
    env.try_void_invoice(january.id)
        .await
        .expect("void January");
    env.process_due_events().await;

    let february = february_of(&env, sub_id).await;
    assert_eq!(
        february.status,
        meteroid_domain::enums::InvoiceStatusEnum::Finalized
    );
    assert_eq!(discounted(&february), (9_000, 900, 8_100, 900));
}

/// A 25 % coupon for one invoice, January's and February's drafts open: February, finalized
/// first, goes out at 9000, lines undiscounted; January takes 1250 (February took 2250 before).
/// Rules: R-089, R-076, R-070
#[tokio::test]
async fn the_draft_finalized_first_under_a_one_invoice_coupon_leaves_it_to_the_older_one() {
    let (env, usage, plan) = fee_and_usage_env().await;
    january_usage(&usage);
    let coupon = env
        .create_limited_percentage_coupon("QUARTERONCE", 25, Some(1))
        .await;
    let sub_id = subscription()
        .plan_version(plan)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .no_auto_advance()
        .coupon(coupon)
        .create(env.services())
        .await;
    env.process_cycle_transitions().await;
    let january = env.get_invoices(sub_id).await[0].clone();
    assert_eq!(
        january.status,
        meteroid_domain::enums::InvoiceStatusEnum::Draft
    );
    let february = february_of(&env, sub_id).await;
    env.manual_finalize_invoice(february.id)
        .await
        .expect("finalize February");
    env.manual_finalize_invoice(january.id)
        .await
        .expect("finalize January");

    let invoices = env.get_invoices(sub_id).await;
    let of = |id| {
        discounted(
            invoices
                .iter()
                .find(|invoice| invoice.id == id)
                .expect("the invoice"),
        )
    };
    assert_eq!(of(february.id), (9_000, 0, 9_000, 0));
    assert_eq!(of(january.id), (5_000, 1_250, 3_750, 1_250));
}

// =============================================================================
// PLAN RESTRICTIONS ACROSS A PLAN CHANGE
// =============================================================================

/// Starter from Jan 1 with a 20% coupon restricted to Starter and a 10% one allowed on both
/// Starter and Pro: both discount January.
async fn starter_with_restricted_coupons(env: &TestEnv) -> SubscriptionId {
    env.set_now(Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap());
    let starter_only = env
        .create_plan_restricted_coupon("STARTERONLY", 20, vec![PLAN_STARTER_ID])
        .await;
    let both = env
        .create_plan_restricted_coupon("BOTHPLANS", 10, vec![PLAN_STARTER_ID, PLAN_PRO_ID])
        .await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .coupon(starter_only)
        .coupon(both)
        .create(env.services())
        .await;
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .with_context("Starter January")
        .has_coupons_count(2);
    sub_id
}

/// The recurring invoice of February 2024.
async fn february(env: &TestEnv, sub_id: SubscriptionId) -> Vec<meteroid_domain::Invoice> {
    env.get_invoices(sub_id)
        .await
        .into_iter()
        .filter(|invoice| {
            invoice.invoice_type == InvoiceType::Recurring
                && invoice.billing_period_start == NaiveDate::from_ymd_opt(2024, 2, 1).unwrap()
        })
        .collect()
}

/// Pro's February, 9900 + 2500: only the coupon Pro allows discounts it, 10%.
async fn assert_pro_february_keeps_only_the_allowed_coupon(env: &TestEnv, sub_id: SubscriptionId) {
    february(env, sub_id)
        .await
        .assert()
        .has_count(1)
        .invoice_at(0)
        .with_context("Pro February")
        .has_subtotal(12_400)
        .has_discount(1_240)
        .has_coupons_count(1);
}

/// A coupon restricted to Starter stops discounting once an immediate change moves the
/// subscription to Pro, as it would be refused on a new Pro subscription.
#[rstest]
#[tokio::test]
async fn test_plan_restricted_coupon_ends_on_immediate_plan_change(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let sub_id = starter_with_restricted_coupons(&env).await;

    env.set_now(Utc.with_ymd_and_hms(2024, 1, 16, 12, 0, 0).unwrap());
    env.services()
        .apply_plan_change_immediate(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("Pro from Jan 16");

    env.set_now(Utc.with_ymd_and_hms(2024, 2, 1, 1, 0, 0).unwrap());
    env.process_cycles().await;
    assert_pro_february_keeps_only_the_allowed_coupon(&env, sub_id).await;
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("details");
    let starter_only = details
        .applied_coupons
        .iter()
        .find(|applied| applied.coupon.code == "STARTERONLY")
        .expect("still redeemed");
    assert!(
        starter_only.applied_coupon.is_active,
        "kept for Starter's lines"
    );
    assert_eq!(
        starter_only.discount_ends_on(),
        NaiveDate::from_ymd_opt(2024, 1, 16),
        "shown as ended on the switch day"
    );
}

/// A coupon restricted to Starter stops discounting from the renewal a scheduled change to Pro
/// applies on.
#[rstest]
#[tokio::test]
async fn test_plan_restricted_coupon_ends_on_scheduled_plan_change(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let sub_id = starter_with_restricted_coupons(&env).await;

    env.set_now(Utc.with_ymd_and_hms(2024, 1, 15, 12, 0, 0).unwrap());
    env.services()
        .schedule_plan_change(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("Pro at the period end");

    env.set_now(Utc.with_ymd_and_hms(2024, 2, 1, 1, 0, 0).unwrap());
    env.process_cycles().await;
    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        PLAN_VERSION_PRO_ID
    );
    assert_pro_february_keeps_only_the_allowed_coupon(&env, sub_id).await;
}

/// "20% off" the fee-and-usage plan, moved to Pro on Feb 1 by a scheduled change: the Feb 1
/// invoice bills January's 400 units of the old plan, 4000, which keep 800 off; Pro's February,
/// 9900 + 2500, takes none of it.
/// Rules: B13
#[tokio::test]
async fn a_plan_restricted_coupon_keeps_discounting_the_old_plans_arrears() {
    let plan_id = PlanId::new();
    let (env, usage, plan) = fee_and_usage_env_of(plan_id).await;
    january_usage(&usage);
    env.set_now(Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap());
    let coupon = env
        .create_plan_restricted_coupon("OLDPLANONLY", 20, vec![plan_id])
        .await;
    let sub_id = subscription()
        .plan_version(plan)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .coupon(coupon)
        .create(env.services())
        .await;

    env.set_now(Utc.with_ymd_and_hms(2024, 1, 15, 12, 0, 0).unwrap());
    env.services()
        .schedule_plan_change(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("Pro at the period end");
    env.set_now(Utc.with_ymd_and_hms(2024, 2, 1, 1, 0, 0).unwrap());
    env.process_cycles().await;

    february(&env, sub_id)
        .await
        .assert()
        .has_count(1)
        .invoice_at(0)
        .with_context("Feb 1: January's arrears and Pro's February")
        .has_subtotal(16_400)
        .has_discount(800)
        .has_coupons_count(1);
}

/// "20% off Starter, or Priority on any plan", redeemed on Starter with Priority (€20/mo in
/// advance): it discounts the whole invoice. Moved to Pro, it discounts Priority alone, as it
/// would redeemed on Pro: 20% of 2000 on Pro's February of 12400 + 2000.
#[rstest]
#[tokio::test]
async fn test_plan_or_add_on_coupon_narrows_to_its_add_on_on_plan_change(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::CreateSubscriptionAddOns;
    use meteroid_domain::enums::{BillingPeriodEnum, BillingType, FeeTypeEnum};
    use meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew;
    use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
    use meteroid_domain::prices::{FeeStructure, Pricing};
    use meteroid_domain::subscription_add_ons::{
        CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
    };
    use meteroid_store::repositories::add_ons::AddOnInterface;
    use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;

    let env = test_env.await;
    env.set_now(Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap());
    let priority = env
        .store()
        .create_add_on_from_ref(
            "Priority".to_string(),
            ProductRef::New {
                name: "Priority Product".to_string(),
                fee_type: FeeTypeEnum::ExtraRecurring,
                fee_structure: FeeStructure::ExtraRecurring {
                    billing_type: BillingType::Advance,
                },
            },
            PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_string(),
                pricing: Pricing::ExtraRecurring {
                    unit_price: Decimal::new(2000, 2),
                    quantity: 1,
                    model: None,
                },
                credit_unit: None,
            }),
            None,
            true,
            None,
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("an advance add-on")
        .id;
    for plan_version_id in [PLAN_VERSION_STARTER_ID, PLAN_VERSION_PRO_ID] {
        env.store()
            .attach_add_on_to_plan_version(PlanVersionAddOnNew {
                plan_version_id,
                add_on_id: priority,
                price_id: None,
                self_serviceable: None,
                max_instances_per_subscription: None,
                tenant_id: TENANT_ID,
            })
            .await
            .expect("Priority offered");
    }
    let coupon_id = env
        .store()
        .create_coupon_with_terms(
            Actor::System,
            CouponNew {
                code: "STARTERORPRIORITY".to_string(),
                description: "20% off Starter, or Priority".to_string(),
                tenant_id: TENANT_ID,
                terms: CouponDiscount::Percentage(Decimal::from(20)).into(),
                expires_at: None,
                redemption_limit: None,
                recurring_value: None,
                reusable: true,
                plan_ids: vec![PLAN_STARTER_ID],
            },
            CouponOptions {
                add_on_ids: vec![priority],
                ..CouponOptions::default()
            },
        )
        .await
        .expect("a coupon on Starter or Priority")
        .id;

    let mut request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .request();
    request.add_ons = Some(CreateSubscriptionAddOns {
        add_ons: vec![CreateSubscriptionAddOn {
            add_on_id: priority,
            customization: SubscriptionAddOnCustomization::None,
            quantity: 1,
        }],
    });
    let sub_id = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect("Starter with Priority")
        .id;
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .with_context("Starter January, the whole invoice")
        .has_subtotal(5_900)
        .has_discount(1_180);

    env.set_now(Utc.with_ymd_and_hms(2024, 1, 16, 12, 0, 0).unwrap());
    env.services()
        .apply_plan_change_immediate(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("Pro from Jan 16");

    env.set_now(Utc.with_ymd_and_hms(2024, 2, 1, 1, 0, 0).unwrap());
    env.process_cycles().await;
    february(&env, sub_id)
        .await
        .assert()
        .has_count(1)
        .invoice_at(0)
        .with_context("Pro February, Priority alone")
        .has_subtotal(14_400)
        .has_discount(400)
        .has_coupons_count(1);
}
