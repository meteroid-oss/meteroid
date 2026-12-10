//! A promotion code typed at a paid plan's change or at an add-on's checkout discounts that
//! checkout's own charges, never the credit for the old plan, and stays on the subscription
//! (R-089, as Stripe discounts the proration invoice of the change a promotion code comes with).
//!
//! Starter (29.00 + 10.00 a seat) is paid on Jan 1 and moved to Pro (99.00 + 25.00) on Jan 16,
//! 16 of January's 31 days left: Pro's charges are 6400, Starter's unused days 2013.
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use common_domain::ids::{AddOnId, BaseId, CouponId, SubscriptionId};
use meteroid_domain::checkout_sessions::CheckoutCompletionResult;
use meteroid_domain::connectors::MockChargeBehavior;
use meteroid_domain::enums::InvoiceType;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, TestEnv, subscription, test_env};

const PRO_CHARGES: i64 = 6_400;
const STARTER_UNUSED: i64 = 2_013;

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, m, d).unwrap()
}

fn at(m: u32, d: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, m, d, h, 0, 0).unwrap()
}

/// Starter from Jan 1, paid at its checkout, the clock on Jan 16 noon.
async fn starter_paid_on_january_1(env: &TestEnv) -> SubscriptionId {
    env.seed_payments().await;
    env.set_now(at(1, 1, 12));
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    let mut conn = env.conn().await;
    env.services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3900,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("Starter paid at checkout");
    drop(conn);
    env.set_now(at(1, 16, 12));
    sub_id
}

async fn applied_coupons_of(
    env: &TestEnv,
    sub_id: SubscriptionId,
) -> Vec<(CouponId, Option<NaiveDate>)> {
    diesel_models::applied_coupons::AppliedCouponDetailedRow::list_by_subscription_id(
        &mut env.conn().await,
        &sub_id,
    )
    .await
    .expect("applied coupons")
    .into_iter()
    .map(|row| {
        (
            row.applied_coupon.coupon_id,
            row.applied_coupon.discounts_from,
        )
    })
    .collect()
}

async fn adjustments_of(env: &TestEnv, sub_id: SubscriptionId) -> Vec<meteroid_domain::Invoice> {
    env.get_invoices(sub_id)
        .await
        .into_iter()
        .filter(|invoice| invoice.invoice_type == InvoiceType::Adjustment)
        .collect()
}

/// The move to Pro on Jan 16 quoted with `code`, and its checkout session.
async fn quoted_move_to_pro(
    env: &TestEnv,
    sub_id: SubscriptionId,
    code: &str,
) -> (
    meteroid_domain::invoice_lines::ComputedInvoiceContent,
    common_domain::ids::CheckoutSessionId,
) {
    let customer = env.get_subscription(sub_id).await.customer_id;
    let session = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            PLAN_VERSION_PRO_ID,
            customer,
            None,
            day(1, 16),
        )
        .await
        .expect("a plan-change checkout");
    let quote = env
        .services()
        .compute_plan_change_checkout_quote(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            &[],
            day(1, 16),
            Some(code),
            Some(session.id),
        )
        .await
        .expect("the checkout's quote");
    assert!(quote.takes_coupon_codes);
    (quote.invoice, session.id)
}

/// 20 % off typed at the move to Pro: the adjustment bills Pro's 6400 less 1280, Starter's unused
/// days drawn whole after it, 5120 − 2013 = 3107 charged; the code stays and discounts February.
#[rstest]
#[tokio::test]
async fn a_paid_plans_upgrade_takes_a_promotion_code_on_its_charges(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon = env.create_percentage_coupon("PRO20", 20).await;
    let sub_id = starter_paid_on_january_1(&env).await;

    let (quote, session) = quoted_move_to_pro(&env, sub_id, "PRO20").await;
    assert_eq!(
        (quote.subtotal, quote.discount, quote.total),
        (PRO_CHARGES, 1_280, 5_120)
    );
    assert_eq!(
        (quote.applied_credits, quote.amount_due),
        (STARTER_UNUSED, 5_120 - STARTER_UNUSED)
    );
    assert_eq!(quote.applied_coupons.len(), 1);

    let completed = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session,
            CUST_UBER_PAYMENT_METHOD_ID,
            quote.amount_due as u64,
            "EUR".to_string(),
            Some("PRO20".to_string()),
        )
        .await
        .expect("the checkout paid");
    assert!(
        matches!(completed, CheckoutCompletionResult::Completed { .. }),
        "{completed:?}"
    );
    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        PLAN_VERSION_PRO_ID
    );
    assert_eq!(
        applied_coupons_of(&env, sub_id).await,
        vec![(coupon, Some(day(1, 16)))]
    );
    let adjustment = adjustments_of(&env, sub_id).await.remove(0);
    assert_eq!(
        (adjustment.subtotal, adjustment.discount, adjustment.total),
        (PRO_CHARGES, 1_280, 5_120)
    );
    assert_eq!(adjustment.applied_credits, STARTER_UNUSED);
    assert_eq!(adjustment.coupons.len(), 1);

    env.set_now(at(2, 1, 1));
    env.process_cycles().await;
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(2)
        .with_context("Pro's February, 20 % off")
        .has_subtotal(12_400)
        .has_discount(2_480);
}

/// A code for one invoice spends its use on the change's adjustment: February takes none of it.
#[rstest]
#[tokio::test]
async fn a_promotion_code_for_one_invoice_is_spent_on_the_adjustment(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.create_limited_percentage_coupon("ONCE20", 20, Some(1))
        .await;
    let sub_id = starter_paid_on_january_1(&env).await;

    let (quote, session) = quoted_move_to_pro(&env, sub_id, "ONCE20").await;
    env.services()
        .complete_checkout(
            TENANT_ID,
            session,
            CUST_UBER_PAYMENT_METHOD_ID,
            quote.amount_due as u64,
            "EUR".to_string(),
            Some("ONCE20".to_string()),
        )
        .await
        .expect("the checkout paid");
    assert_eq!(adjustments_of(&env, sub_id).await[0].discount, 1_280);

    env.set_now(at(2, 1, 1));
    env.process_cycles().await;
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(2)
        .with_context("Pro's February, the code spent")
        .has_subtotal(12_400)
        .has_discount(0);
}

async fn succeeded_payload(
    env: &TestEnv,
    tx: common_domain::ids::PaymentTransactionId,
    amount: i64,
) -> String {
    let external_id = diesel_models::payments::PaymentTransactionRow::get_by_id(
        &mut env.conn().await,
        tx,
        TENANT_ID,
    )
    .await
    .expect("payment transaction")
    .provider_transaction_id
    .unwrap_or_else(|| format!("pi_{}", tx.as_base62()));
    format!(
        r#"{{"id":"evt_ok_{tx}","kind":"payment_succeeded","transaction_id":"{tx}","external_id":"{external_id}","amount":{amount},"currency":"EUR"}}"#,
        tx = tx.as_base62(),
    )
}

/// The move's payment settles after the checkout returned: the code is redeemed then and the
/// adjustment discounted as quoted.
#[rstest]
#[tokio::test]
async fn a_promotion_code_at_an_upgrade_settling_later_discounts_its_adjustment(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let coupon = env.create_percentage_coupon("LATER20", 20).await;
    let sub_id = starter_paid_on_january_1(&env).await;

    let (quote, session) = quoted_move_to_pro(&env, sub_id, "LATER20").await;
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    let CheckoutCompletionResult::AwaitingPayment {
        transaction: pending,
        ..
    } = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session,
            CUST_UBER_PAYMENT_METHOD_ID,
            quote.amount_due as u64,
            "EUR".to_string(),
            Some("LATER20".to_string()),
        )
        .await
        .expect("the checkout")
    else {
        panic!("the payment is pending")
    };
    assert!(applied_coupons_of(&env, sub_id).await.is_empty());

    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    env.deliver_mock_webhook(
        succeeded_payload(&env, pending.id, quote.amount_due)
            .await
            .as_bytes(),
    )
    .await;
    env.process_due_events().await;

    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        PLAN_VERSION_PRO_ID
    );
    assert_eq!(
        applied_coupons_of(&env, sub_id).await,
        vec![(coupon, Some(day(1, 16)))]
    );
    let adjustment = adjustments_of(&env, sub_id).await.remove(0);
    assert_eq!((adjustment.discount, adjustment.total), (1_280, 5_120));
}

/// A 10.00 a month add-on, as `checkout_with_credit` sells it.
async fn rate_add_on(env: &TestEnv) -> AddOnId {
    use meteroid_domain::BillingPeriodEnum;
    use meteroid_domain::enums::FeeTypeEnum;
    use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
    use meteroid_domain::prices::{FeeStructure, Pricing};
    use meteroid_store::repositories::add_ons::AddOnInterface;
    env.store()
        .create_add_on_from_ref(
            "Priority support".to_string(),
            ProductRef::New {
                name: "Priority support".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_string(),
                pricing: Pricing::Rate {
                    rate: rust_decimal::Decimal::new(1_000, 2),
                },
                credit_unit: None,
            }),
            None,
            true,
            Some(10),
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("add-on")
        .id
}

/// The add-on bought on Jan 16 from Starter, quoted with `code`: 1000 × 16/31 = 516 before it.
async fn quoted_add_on(
    env: &TestEnv,
    sub_id: SubscriptionId,
    code: Option<&str>,
) -> (
    meteroid_domain::invoice_lines::ComputedInvoiceContent,
    common_domain::ids::CheckoutSessionId,
) {
    let add_on = rate_add_on(env).await;
    let customer = env.get_subscription(sub_id).await.customer_id;
    let session = env
        .services()
        .create_addon_purchase_checkout_session(
            TENANT_ID,
            sub_id,
            add_on,
            PLAN_VERSION_STARTER_ID,
            customer,
            None,
        )
        .await
        .expect("add-on checkout session");
    let (quote, _) = env
        .services()
        .compute_addon_purchase_checkout_quote(
            TENANT_ID,
            sub_id,
            &session.add_ons.as_ref().expect("its add-on").add_ons,
            day(1, 16),
            code,
            Some(session.id),
        )
        .await
        .expect("the add-on's quote");
    (quote, session.id)
}

/// 20 % off typed at an add-on's checkout: 516 less 103, charged 413 and billed so, the code kept.
#[rstest]
#[tokio::test]
async fn an_add_on_purchase_takes_a_promotion_code(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon = env.create_percentage_coupon("ADDON20", 20).await;
    let sub_id = starter_paid_on_january_1(&env).await;

    let (quote, session) = quoted_add_on(&env, sub_id, Some("ADDON20")).await;
    assert_eq!(
        (
            quote.subtotal,
            quote.discount,
            quote.total,
            quote.amount_due
        ),
        (516, 103, 413, 413)
    );
    env.services()
        .complete_checkout(
            TENANT_ID,
            session,
            CUST_UBER_PAYMENT_METHOD_ID,
            413,
            "EUR".to_string(),
            Some("ADDON20".to_string()),
        )
        .await
        .expect("the add-on paid");

    assert_eq!(
        applied_coupons_of(&env, sub_id).await,
        vec![(coupon, Some(day(1, 16)))]
    );
    let adjustment = adjustments_of(&env, sub_id).await.remove(0);
    assert_eq!(
        (adjustment.subtotal, adjustment.discount, adjustment.total),
        (516, 103, 413)
    );
    assert_eq!(
        adjustment.payment_status,
        meteroid_domain::InvoicePaymentStatus::Paid
    );
}

/// A code for another plan is refused at the add-on's checkout.
#[rstest]
#[tokio::test]
async fn an_add_on_purchase_refuses_a_code_for_another_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.create_plan_restricted_coupon("PROONLY", 20, vec![PLAN_PRO_ID])
        .await;
    let sub_id = starter_paid_on_january_1(&env).await;
    let add_on = rate_add_on(&env).await;
    let add_ons = vec![
        meteroid_domain::subscription_add_ons::CreateSubscriptionAddOn {
            add_on_id: add_on,
            customization:
                meteroid_domain::subscription_add_ons::SubscriptionAddOnCustomization::None,
            quantity: 1,
        },
    ];
    let _refused = env
        .services()
        .compute_addon_purchase_checkout_quote(
            TENANT_ID,
            sub_id,
            &add_ons,
            day(1, 16),
            Some("PROONLY"),
            None,
        )
        .await
        .expect_err("a code for Pro only");
}

/// The add-on's payment settles later: the code is redeemed then and its invoice discounted.
#[rstest]
#[tokio::test]
async fn a_promotion_code_at_an_add_on_settling_later_discounts_it(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon = env.create_percentage_coupon("LATERADD", 20).await;
    let sub_id = starter_paid_on_january_1(&env).await;

    let (quote, session) = quoted_add_on(&env, sub_id, Some("LATERADD")).await;
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    let CheckoutCompletionResult::AwaitingPayment {
        transaction: pending,
        ..
    } = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session,
            CUST_UBER_PAYMENT_METHOD_ID,
            quote.amount_due as u64,
            "EUR".to_string(),
            Some("LATERADD".to_string()),
        )
        .await
        .expect("the checkout")
    else {
        panic!("the payment is pending")
    };
    assert!(applied_coupons_of(&env, sub_id).await.is_empty());

    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    env.deliver_mock_webhook(
        succeeded_payload(&env, pending.id, quote.amount_due)
            .await
            .as_bytes(),
    )
    .await;
    env.process_due_events().await;

    assert_eq!(
        applied_coupons_of(&env, sub_id).await,
        vec![(coupon, Some(day(1, 16)))]
    );
    let adjustment = adjustments_of(&env, sub_id).await.remove(0);
    assert_eq!((adjustment.discount, adjustment.total), (103, 413));
}
