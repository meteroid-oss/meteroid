//! Leaving a plan that bills nothing for one that bills, immediately: billing starts on the change
//! (as Stripe resets the cycle leaving a zero amount, and as a change ending a free trial does).
//! The new plan's first period runs from the change's day, billed whole on the opening invoice;
//! nothing is prorated, credited or adjusted, and the preview says the same.
//!
//! The free subscription starts Jan 15, 2024 on the 1st of the month (calendar-anchored); on Mar 10
//! it moves to Starter (29.00 + one 10.00 seat a month, 3900).
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::checkout_sessions::CheckoutCompletionResult;
use meteroid_domain::subscription_changes::{ChangeDocument, PlanChangeMode};
use meteroid_store::repositories::CreditNoteInterface;
use rstest::rstest;
use rust_decimal::Decimal;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{InvoicesAssertExt, SubscriptionAssertExt, TestEnv, subscription, test_env};

const STARTER_MONTH: i64 = 3_900;

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, m, d).unwrap()
}

fn at(m: u32, d: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, m, d, h, 0, 0).unwrap()
}

async fn run(env: &TestEnv) {
    for _ in 0..10 {
        if env.run_billing_controller().await == 0 {
            return;
        }
    }
    panic!("the controller never settles");
}

/// A plan billing nothing: its platform fee at 0.00 a month, typed Free or a Standard plan priced
/// at nothing (ADR-0028: both bill nothing).
async fn free_plan(env: &TestEnv, name: &'static str, typed_free: bool) -> PlanVersionId {
    free_plan_with(env, name, typed_free, vec![]).await
}

/// [`free_plan`] with `more` charges, each billing nothing.
async fn free_plan_with(
    env: &TestEnv,
    name: &'static str,
    typed_free: bool,
    more: Vec<SeedComp>,
) -> PlanVersionId {
    let version = PlanVersionId::new();
    let seed = PlanSeed::new(PlanId::new(), name, version);
    let seed = if typed_free { seed.free() } else { seed };
    let mut components = vec![SeedComp::rate(
        PriceComponentId::new(),
        "Platform Fee",
        PRODUCT_PLATFORM_FEE_ID,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        Decimal::ZERO,
    )];
    components.extend(more);
    seed.components(components)
        .seed(&mut env.conn().await)
        .await
        .expect("a plan billing nothing");
    version
}

/// A subscription to `plan` from Jan 15 on the 1st of the month, run to Mar 10 noon: in its
/// period [Mar 1, Apr 1), no document written. `auto_charge` for one paying at a checkout.
async fn on_free_plan_until_march_10(
    env: &TestEnv,
    plan: PlanVersionId,
    auto_charge: bool,
) -> SubscriptionId {
    let sub_id = on_free_plan_until(env, plan, auto_charge, day(3, 10)).await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_active()
        .has_period_start(day(3, 1))
        .has_period_end(day(4, 1));
    sub_id
}

/// A subscription to `plan` from Jan 15 on the 1st of the month, run to `until` noon, its
/// documents due settled: none bills anything.
async fn on_free_plan_until(
    env: &TestEnv,
    plan: PlanVersionId,
    auto_charge: bool,
    until: NaiveDate,
) -> SubscriptionId {
    env.set_now(at(1, 15, 12));
    let builder = subscription()
        .plan_version(plan)
        .start_date(day(1, 15))
        .billing_day_anchor(1)
        .on_start()
        .no_trial();
    let builder = if auto_charge {
        builder.auto_charge()
    } else {
        builder
    };
    let sub_id = builder.create(env.services()).await;
    run(env).await;
    env.set_now(until.and_hms_opt(12, 0, 0).unwrap().and_utc());
    run(env).await;
    env.process_due_events().await;
    assert!(
        env.get_invoices(sub_id)
            .await
            .iter()
            .all(|invoice| invoice.total == 0
                && invoice.status != meteroid_domain::enums::InvoiceStatusEnum::Draft),
        "a plan billing nothing bills nothing"
    );
    sub_id
}

async fn credit_notes_of(env: &TestEnv, sub_id: SubscriptionId) -> usize {
    let mut notes = 0;
    for invoice in env.get_invoices(sub_id).await {
        notes += env
            .store()
            .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
            .await
            .expect("credit notes")
            .len();
    }
    notes
}

/// (amount, start, end) of each line, by amount.
fn lines(invoice: &meteroid_domain::Invoice) -> Vec<(i64, NaiveDate, NaiveDate)> {
    let mut lines: Vec<_> = invoice
        .line_items
        .iter()
        .map(|line| (line.amount_subtotal, line.start_date, line.end_date))
        .collect();
    lines.sort();
    lines
}

/// The subscription starts billing on Mar 10: its period [Mar 10, Apr 10) on the 10th, its billing
/// from Mar 10, one opening invoice of Starter's whole month, no credit note.
async fn assert_billing_started_on_march_10(env: &TestEnv, sub_id: SubscriptionId) {
    assert_billing_started_on(env, sub_id, day(3, 10), day(4, 10)).await;
}

/// The subscription on Starter, billing from `on`: its period `[on, end)` anchored on `on`'s day,
/// one opening invoice of Starter's whole month (29.00 and a 10.00 seat, nothing else), no note.
async fn assert_billing_started_on(
    env: &TestEnv,
    sub_id: SubscriptionId,
    on: NaiveDate,
    end: NaiveDate,
) {
    use chrono::Datelike;
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
    sub.assert()
        .is_active()
        .has_cycle_index(0)
        .has_period_start(on)
        .has_period_end(end);
    assert_eq!(
        (sub.billing_start_date, sub.billing_day_anchor),
        (Some(on), on.day() as i16),
        "billing from the change, on its day"
    );

    let (billed, free): (Vec<_>, Vec<_>) = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .partition(|invoice| invoice.total != 0);
    assert!(
        free.iter().all(|invoice| invoice.billing_period_start < on),
        "only the free plan's periods bill nothing"
    );
    billed.assert().has_count(1);
    billed
        .assert()
        .invoice_at(0)
        .with_context("the opening invoice")
        .has_billing_period_start(on)
        .has_subtotal(STARTER_MONTH)
        .has_total(STARTER_MONTH)
        .check_prorated(false);
    assert_eq!(
        lines(&billed[0]),
        vec![(1_000, on, end), (2_900, on, end)],
        "Starter's month alone, no line of the free plan's fees"
    );
    assert_eq!(credit_notes_of(env, sub_id).await, 0, "nothing given back");
}

/// The immediate preview names the opening invoice and charges Starter's whole month: nothing
/// prorated, nothing credited; the subscription it shows renews on Apr 10 at the same 3900.
/// Applying it bills exactly that.
/// Rules: R-011
#[rstest]
#[case::typed_free(true)]
#[case::priced_at_nothing(false)]
#[tokio::test]
async fn leaving_a_free_plan_previews_the_new_plans_whole_first_period(
    #[future] test_env: TestEnv,
    #[case] typed_free: bool,
) {
    let env = test_env.await;
    let free = free_plan(&env, "Free", typed_free).await;
    let sub_id = on_free_plan_until_march_10(&env, free, false).await;

    let previewed = env
        .services()
        .preview_plan_change_in_full(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview");
    let summary = previewed
        .preview
        .proration
        .clone()
        .expect("an immediate change's summary");
    assert_eq!(
        (
            summary.document,
            summary.charges_total_cents,
            summary.credits_total_cents,
            summary.net_amount_cents,
        ),
        (
            ChangeDocument::OpeningInvoice,
            STARTER_MONTH,
            0,
            STARTER_MONTH
        )
    );
    assert_eq!(
        (
            summary.days_remaining,
            summary.days_in_period,
            summary.proration_factor
        ),
        (0, 0, 1.0),
        "no day prorated"
    );
    let due = summary.due_now.expect("what confirming it charges");
    assert_eq!(due.amount_due_cents, STARTER_MONTH);

    let outcome = &previewed.outcome;
    assert_eq!(
        outcome.invoice.as_ref().map(|invoice| invoice.total),
        Some(STARTER_MONTH)
    );
    assert!(outcome.credit_note.is_none(), "nothing given back");
    let after = outcome
        .subscription_after
        .as_ref()
        .expect("the subscription after");
    assert_eq!(
        (
            after.subscription.current_period_start,
            after.subscription.current_period_end,
            after.subscription.billing_day_anchor,
        ),
        (day(3, 10), Some(day(4, 10)), 10)
    );
    assert_eq!(
        outcome.next_invoice.as_ref().map(|invoice| invoice.total),
        Some(STARTER_MONTH),
        "the Apr 10 renewal"
    );

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(3, 10),
        )
        .await
        .expect("the upgrade");
    assert_eq!(applied.adjustment_invoice_id, None);
    assert!(applied.credit_note_ids.is_empty());
    let opening = applied.first_invoice_id.expect("the opening invoice");
    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == opening)
        .expect("the opening invoice written");
    assert_eq!(
        (invoice.subtotal, invoice.amount_due),
        (summary.charges_total_cents, due.amount_due_cents),
        "billed as previewed"
    );
}

/// Applied, the change starts billing on Mar 10: period, billing start and anchor from it, the
/// opening invoice of the whole month, nothing adjusted or credited; the next renewal is Apr 10,
/// a month after the change, at the same 3900.
/// Rules: R-011
#[rstest]
#[case::typed_free(true)]
#[case::priced_at_nothing(false)]
#[tokio::test]
async fn leaving_a_free_plan_starts_billing_on_the_change(
    #[future] test_env: TestEnv,
    #[case] typed_free: bool,
) {
    let env = test_env.await;
    let free = free_plan(&env, "Free", typed_free).await;
    let sub_id = on_free_plan_until_march_10(&env, free, false).await;

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(3, 10),
        )
        .await
        .expect("the upgrade");
    assert_eq!(applied.adjustment_invoice_id, None, "no adjustment");
    assert!(applied.credit_note_ids.is_empty(), "no credit note");
    assert!(applied.first_invoice_id.is_some(), "the opening invoice");
    run(&env).await;
    assert_billing_started_on_march_10(&env, sub_id).await;

    env.set_now(at(4, 10, 13));
    run(&env).await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_active()
        .has_cycle_index(1)
        .has_period_start(day(4, 10))
        .has_period_end(day(5, 10));
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .with_context("the first renewal")
        .has_billing_period_start(day(4, 10))
        .has_period(day(4, 10), day(5, 10))
        .has_total(STARTER_MONTH);
}

/// Sold at a plan-change checkout, the change charges the opening invoice its preview quotes and
/// leaves the subscription as the direct change does.
/// Rules: R-011
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_at_checkout_charges_the_opening_invoice(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until_march_10(&env, free, true).await;
    let customer = env.get_subscription(sub_id).await.customer_id;

    let quoted = env
        .services()
        .compute_plan_change_checkout_invoice(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            day(3, 10),
        )
        .await
        .expect("the checkout's quote");
    assert_eq!(
        (quoted.subtotal, quoted.total),
        (STARTER_MONTH, STARTER_MONTH)
    );

    let session = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            PLAN_VERSION_STARTER_ID,
            customer,
            None,
            day(3, 10),
        )
        .await
        .expect("a plan-change checkout");
    let completed = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            quoted.total as u64,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("the checkout paid");
    assert!(
        matches!(&completed, CheckoutCompletionResult::Completed { subscription_id, .. } if *subscription_id == sub_id),
        "{completed:?}"
    );
    run(&env).await;
    assert_billing_started_on_march_10(&env, sub_id).await;
}

/// Another plan billing nothing changes nothing of billing: the period and its anchor stay, no
/// document is written.
#[rstest]
#[tokio::test]
async fn moving_between_plans_billing_nothing_keeps_the_period(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let free = free_plan(&env, "Free", true).await;
    let hobby = free_plan(&env, "Hobby", false).await;
    let sub_id = on_free_plan_until_march_10(&env, free, false).await;

    let preview = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            hobby,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview");
    assert_eq!(
        preview.proration.map(|summary| summary.document),
        Some(ChangeDocument::Adjustment)
    );
    let applied = env
        .services()
        .apply_plan_change_immediate_at(Actor::System, sub_id, TENANT_ID, hobby, vec![], day(3, 10))
        .await
        .expect("to the other free plan");
    assert_eq!(
        (applied.adjustment_invoice_id, applied.first_invoice_id),
        (None, None)
    );
    run(&env).await;
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, hobby);
    sub.assert()
        .is_active()
        .has_period_start(day(3, 1))
        .has_period_end(day(4, 1));
    assert_eq!(sub.billing_day_anchor, 1);
    assert!(env.get_invoices(sub_id).await.is_empty());
}

/// Regression: a change ending a free trial still starts billing on its day, its preview naming
/// the opening invoice at the new plan's whole month, no day shown prorated.
/// Rules: R-011
#[rstest]
#[tokio::test]
async fn a_change_ending_a_free_trial_still_starts_billing(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;
    run(&env).await;
    env.set_now(at(1, 8, 12));

    let summary = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview")
        .proration
        .expect("an immediate change's summary");
    assert_eq!(
        (
            summary.document,
            summary.charges_total_cents,
            summary.credits_total_cents,
            summary.days_in_period,
        ),
        (ChangeDocument::OpeningInvoice, STARTER_MONTH, 0, 0)
    );

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(1, 8),
        )
        .await
        .expect("the change ending the trial");
    assert_eq!(applied.adjustment_invoice_id, None);
    assert!(applied.first_invoice_id.is_some());
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_period_start(day(1, 8))
        .has_period_end(day(2, 8));
    assert_eq!(sub.billing_day_anchor, 8);
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_billing_period_start(day(1, 8))
        .has_total(STARTER_MONTH);
}

/// Regression: a paid plan's immediate upgrade still prorates over the period it is in, its grid
/// kept: Starter from Mar 1 to Pro on Mar 10, 22 of 31 days, on an adjustment beside the period's
/// invoice, Starter's unused days given back.
#[rstest]
#[tokio::test]
async fn a_paid_plans_upgrade_still_prorates(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(3, 10, 12));
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    run(&env).await;

    let summary = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview")
        .proration
        .expect("an immediate change's summary");
    assert_eq!(summary.document, ChangeDocument::Adjustment);
    assert_eq!((summary.days_remaining, summary.days_in_period), (22, 31));
    assert!(summary.credits_total_cents < 0, "Starter's unused days");

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
            day(3, 10),
        )
        .await
        .expect("the upgrade");
    assert!(applied.adjustment_invoice_id.is_some(), "an adjustment");
    assert_eq!(applied.first_invoice_id, None);
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_period_start(day(3, 1))
        .has_period_end(day(4, 1));
    assert_eq!(
        (sub.billing_start_date, sub.billing_day_anchor),
        (Some(day(3, 1)), 1)
    );
}

/// A mock provider's webhook saying the payment `tx` of `amount` succeeded.
async fn succeeded_payload(
    env: &TestEnv,
    tx: common_domain::ids::PaymentTransactionId,
    amount: i64,
) -> String {
    let mut conn = env.conn().await;
    let external_id =
        diesel_models::payments::PaymentTransactionRow::get_by_id(&mut conn, tx, TENANT_ID)
            .await
            .expect("payment transaction")
            .provider_transaction_id
            .unwrap_or_else(|| format!("pi_{}", tx.as_base62()));
    format!(
        r#"{{"id":"evt_ok_{tx}","kind":"payment_succeeded","transaction_id":"{tx}","external_id":"{external_id}","amount":{amount},"currency":"EUR"}}"#,
        tx = tx.as_base62(),
    )
}

/// The upgrade's payment settles after the checkout returned: the change applies then as it was
/// quoted, billing from Mar 10 on one opening invoice of 3900, paid by that payment.
/// Rules: R-011
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_at_a_checkout_settling_later_applies_as_quoted(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::connectors::MockChargeBehavior;
    let env = test_env.await;
    env.seed_payments().await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until_march_10(&env, free, true).await;
    let customer = env.get_subscription(sub_id).await.customer_id;

    let session = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            PLAN_VERSION_STARTER_ID,
            customer,
            None,
            day(3, 10),
        )
        .await
        .expect("a plan-change checkout");
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    let CheckoutCompletionResult::AwaitingPayment {
        transaction: pending,
        ..
    } = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            STARTER_MONTH as u64,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("the checkout")
    else {
        panic!("the payment is pending")
    };
    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        free,
        "nothing applies before the payment settles"
    );

    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    env.deliver_mock_webhook(
        succeeded_payload(&env, pending.id, STARTER_MONTH)
            .await
            .as_bytes(),
    )
    .await;
    run(&env).await;

    assert_billing_started_on_march_10(&env, sub_id).await;
    let opening = env.get_invoices(sub_id).await.remove(0);
    assert_eq!(
        opening.payment_status,
        meteroid_domain::InvoicePaymentStatus::Paid
    );
    let paid_on = diesel_models::payments::PaymentTransactionRow::get_by_id(
        &mut env.conn().await,
        pending.id,
        TENANT_ID,
    )
    .await
    .expect("the payment")
    .invoice_id;
    assert_eq!(
        paid_on,
        Some(opening.id),
        "the payment is the opening invoice's"
    );
}

/// A subscription invoiced before keeps its grid: Starter from Jan 1, Free from Feb 1, Starter
/// again on Mar 10 is prorated over [Mar 10, Apr 1) on an adjustment, 2900 × 22/31 = 2058 and
/// 1000 × 22/31 = 710, its anchor on the 1st, renewing on Apr 1 at 3900.
/// Rules: R-011
#[rstest]
#[tokio::test]
async fn a_free_plan_invoiced_before_keeps_its_grid(#[future] test_env: TestEnv) {
    use meteroid_domain::enums::InvoiceType;
    let env = test_env.await;
    let free = free_plan(&env, "Free", true).await;
    env.set_now(at(1, 1, 12));
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    run(&env).await;
    env.services()
        .schedule_plan_change(Actor::System, sub_id, TENANT_ID, free, vec![])
        .await
        .expect("Free from Feb 1");
    env.set_now(at(2, 1, 13));
    run(&env).await;
    env.set_now(at(3, 10, 12));
    run(&env).await;
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, free);
    sub.assert()
        .has_period_start(day(3, 1))
        .has_period_end(day(4, 1));

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(3, 10),
        )
        .await
        .expect("back to Starter");
    assert_eq!(applied.first_invoice_id, None, "no opening invoice");
    let adjustment = applied.adjustment_invoice_id.expect("an adjustment");
    run(&env).await;
    let adjustment = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == adjustment)
        .expect("the adjustment written");
    assert_eq!(adjustment.invoice_type, InvoiceType::Adjustment);
    assert_eq!(
        lines(&adjustment),
        vec![(710, day(3, 10), day(4, 1)), (2_058, day(3, 10), day(4, 1))]
    );
    assert_eq!(adjustment.total, 2_768);
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .is_active()
        .has_period_start(day(3, 1))
        .has_period_end(day(4, 1));
    assert_eq!(
        (sub.billing_start_date, sub.billing_day_anchor),
        (Some(day(1, 1)), 1)
    );

    env.set_now(at(4, 1, 13));
    run(&env).await;
    let renewal = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| {
            invoice.invoice_type == InvoiceType::Recurring
                && invoice.billing_period_start == day(4, 1)
        })
        .expect("the Apr 1 renewal");
    assert_eq!(renewal.total, STARTER_MONTH);
}

/// A 0.00 monthly add-on, offered on `plans`.
async fn free_monthly_add_on(
    env: &TestEnv,
    plans: &[PlanVersionId],
) -> common_domain::ids::AddOnId {
    use meteroid_domain::enums::FeeTypeEnum;
    use meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew;
    use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
    use meteroid_domain::prices::{FeeStructure, Pricing};
    use meteroid_store::repositories::add_ons::AddOnInterface;
    use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;
    let add_on = env
        .store()
        .create_add_on_from_ref(
            "Support".to_string(),
            ProductRef::New {
                name: "Support".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            PriceEntry::New(PriceInput {
                cadence: meteroid_domain::BillingPeriodEnum::Monthly,
                currency: "EUR".to_string(),
                pricing: Pricing::Rate {
                    rate: Decimal::ZERO,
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
        .expect("a free add-on")
        .id;
    for plan in plans {
        env.store()
            .attach_add_on_to_plan_version(PlanVersionAddOnNew {
                plan_version_id: *plan,
                add_on_id: add_on,
                price_id: None,
                self_serviceable: None,
                max_instances_per_subscription: None,
                tenant_id: TENANT_ID,
            })
            .await
            .expect("the add-on offered");
    }
    add_on
}

/// A yearly plan at 1200.00.
async fn yearly_plan(env: &TestEnv) -> PlanVersionId {
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Yearly", version)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform Fee",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Annual,
            Decimal::new(1200, 0),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a yearly plan");
    version
}

/// A free subscription with a 0.00 monthly add-on moves on Mar 10 to a yearly plan: billing starts
/// there as created, the year billed whole (120000); it renews monthly when the yearly plan keeps
/// the add-on (Apr 10), yearly when the change closes it (Mar 10, 2025). Preview and apply agree.
/// Rules: R-011, R-084
#[rstest]
#[case::add_on_kept(true, day(4, 10))]
#[case::add_on_closed(false, NaiveDate::from_ymd_opt(2025, 3, 10).unwrap())]
#[tokio::test]
async fn leaving_a_free_plan_for_a_yearly_one_renews_as_created(
    #[future] test_env: TestEnv,
    #[case] kept: bool,
    #[case] renews_on: NaiveDate,
) {
    use meteroid_domain::subscription_add_ons::{
        CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
    };
    use meteroid_domain::subscription_amendment::{
        AddOnChanges, ComponentChanges, SubscriptionAmendment,
    };
    let env = test_env.await;
    // A typed Free plan sells no add-on (ADR-0028): a Standard plan priced at nothing does.
    let free = free_plan(&env, "Free", false).await;
    let yearly = yearly_plan(&env).await;
    let offered: Vec<PlanVersionId> = if kept { vec![free, yearly] } else { vec![free] };
    let add_on = free_monthly_add_on(&env, &offered).await;
    env.set_now(at(1, 15, 12));
    let sub_id = subscription()
        .plan_version(free)
        .start_date(day(1, 15))
        .billing_day_anchor(1)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.services()
        .apply_amendment_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            SubscriptionAmendment {
                apply_mode: PlanChangeMode::Immediate,
                component_changes: ComponentChanges::default(),
                add_on_changes: AddOnChanges {
                    added: vec![CreateSubscriptionAddOn {
                        add_on_id: add_on,
                        customization: SubscriptionAddOnCustomization::None,
                        quantity: 1,
                    }],
                    edited: vec![],
                    removed: vec![],
                },
            },
            day(1, 15),
        )
        .await
        .expect("the free add-on");
    run(&env).await;
    env.set_now(at(3, 10, 12));
    run(&env).await;

    let previewed = env
        .services()
        .preview_plan_change_in_full(
            sub_id,
            TENANT_ID,
            yearly,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview");
    let after = previewed
        .outcome
        .subscription_after
        .as_ref()
        .expect("the subscription after");
    assert_eq!(
        (
            after.subscription.current_period_start,
            after.subscription.current_period_end
        ),
        (day(3, 10), Some(renews_on))
    );
    assert_eq!(
        previewed
            .outcome
            .invoice
            .as_ref()
            .map(|invoice| invoice.total),
        Some(120_000)
    );

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            yearly,
            vec![],
            day(3, 10),
        )
        .await
        .expect("to the yearly plan");
    let opening = applied.first_invoice_id.expect("the opening invoice");
    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .has_period_start(day(3, 10))
        .has_period_end(renews_on);
    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == opening)
        .expect("the opening invoice written");
    assert_eq!(invoice.total, 120_000);
}

/// A free plan's metered fee priced at nothing, 100 units read in any window: leaving it on Mar 10
/// bills Starter's month alone, the fee it closes billing no last arrears.
/// Rules: R-011
#[tokio::test]
async fn leaving_a_free_plan_with_a_metered_fee_bills_none_of_its_usage() {
    use meteroid_domain::{UsagePeriod, UsagePricingModel};
    use meteroid_store::clients::usage::{GroupedUsageData, MutableMockUsageClient, UsageData};
    let usage = MutableMockUsageClient::new();
    let env = crate::harness::test_env_with_seed_and_usage(
        crate::meteroid_it::container::SeedLevel::PLANS,
        std::sync::Arc::new(usage.clone()),
    )
    .await;
    let midnight = day(1, 1).and_time(chrono::NaiveTime::MIN);
    usage.set_usage_for_any_nonempty_window(
        METRIC_BANDWIDTH,
        UsageData {
            data: vec![GroupedUsageData {
                value: Decimal::from(100),
                dimensions: std::collections::HashMap::new(),
            }],
            period: UsagePeriod {
                start: midnight,
                end: midnight,
            },
        },
    );
    let free = free_plan_with(
        &env,
        "Free with usage",
        true,
        vec![SeedComp::usage(
            PriceComponentId::new(),
            "Bandwidth",
            PRODUCT_BANDWIDTH_ID,
            METRIC_BANDWIDTH,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            UsagePricingModel::PerUnit {
                rate: Decimal::ZERO,
            },
        )],
    )
    .await;
    let sub_id = on_free_plan_until_march_10(&env, free, false).await;

    let preview = env
        .services()
        .preview_plan_change_in_full(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview");
    let quoted = preview.outcome.invoice.expect("the opening invoice quoted");
    let mut quoted_lines: Vec<_> = quoted
        .invoice_lines
        .iter()
        .map(|line| (line.amount_subtotal, line.start_date, line.end_date))
        .collect();
    quoted_lines.sort();
    assert_eq!(
        quoted_lines,
        vec![
            (1_000, day(3, 10), day(4, 10)),
            (2_900, day(3, 10), day(4, 10))
        ]
    );

    env.services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(3, 10),
        )
        .await
        .expect("the upgrade");
    run(&env).await;
    assert_billing_started_on_march_10(&env, sub_id).await;
}

/// A free subscription cancelled for its period's end (Apr 1), upgraded on Mar 10: the cancellation
/// keeps its date (R-092). As any document, the opening invoice reads the facts at its date, the
/// later cancellation set aside: Starter's month whole, 3900, as its preview and a checkout quote
/// it. On Apr 1 the ending gives back the days past it on a note, 2900 × 9/31 = 842 and
/// 1000 × 9/31 = 290: 2768 net, the upgrade billed up to the cancellation, as a paid plan's is.
/// Rules: R-011, R-077, R-092
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_cancelled_for_its_period_end_bills_up_to_the_cancellation(
    #[future] test_env: TestEnv,
) {
    use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
    let env = test_env.await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until_march_10(&env, free, false).await;
    env.services()
        .cancel_subscription(
            Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::EndOfBillingPeriod,
        )
        .await
        .expect("cancelled for Apr 1");

    let summary = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview")
        .proration
        .expect("an immediate change's summary");
    assert_eq!(
        (
            summary.document,
            summary.charges_total_cents,
            summary.credits_total_cents,
            summary.days_in_period,
            summary.proration_factor,
        ),
        (ChangeDocument::OpeningInvoice, STARTER_MONTH, 0, 0, 1.0)
    );

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(3, 10),
        )
        .await
        .expect("the upgrade before the cancellation");
    let opening = applied.first_invoice_id.expect("the opening invoice");
    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == opening)
        .expect("the opening invoice written");
    assert_eq!(
        lines(&invoice),
        vec![
            (1_000, day(3, 10), day(4, 10)),
            (2_900, day(3, 10), day(4, 10))
        ],
        "billed as previewed"
    );
    let pending =
        diesel_models::subscription_facts::SubscriptionEndingRow::list_pending_cancellations(
            &mut env.conn().await,
            TENANT_ID,
            &[sub_id],
        )
        .await
        .expect("pending cancellations");
    assert_eq!(
        pending
            .iter()
            .map(|ending| ending.at.date())
            .collect::<Vec<_>>(),
        vec![day(4, 1)],
        "the cancellation keeps its date"
    );

    env.set_now(at(4, 1, 13));
    run(&env).await;
    env.run_outbox_and_orchestration().await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .has_status(diesel_models::enums::SubscriptionStatusEnum::Cancelled);
    let given_back: i64 = env
        .store()
        .list_credit_notes_by_invoice_id(TENANT_ID, opening)
        .await
        .expect("credit notes")
        .iter()
        .map(|note| note.total.abs())
        .sum();
    assert_eq!(given_back, 842 + 290, "the days past the cancellation");
    let billed: i64 = env
        .get_invoices(sub_id)
        .await
        .iter()
        .map(|invoice| invoice.total)
        .sum();
    assert_eq!(billed - given_back, 2_768, "billed up to the cancellation");
}

/// A plan including credit bills (ADR-0028): leaving a free plan for one including 500.00 of
/// credit a month, at no price, starts billing on Mar 10, its opening invoice of 0.00 granting it.
/// Rules: R-011, R-104
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_for_included_credit_starts_billing(#[future] test_env: TestEnv) {
    use meteroid_domain::credit::CreditGrantSource;
    use meteroid_domain::prices::{FeeStructure, Pricing};
    use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
    let env = test_env.await;
    let free = free_plan(&env, "Free", true).await;
    let credits_plan = PlanVersionId::new();
    let mut credits = SeedComp::rate(
        PriceComponentId::new(),
        "Included credits",
        PRODUCT_PLATFORM_FEE_ID,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        Decimal::ZERO,
    )
    .with_structure(FeeStructure::Credit {});
    credits.prices[0].pricing = Pricing::Credit {
        unit_price: Decimal::ZERO,
        quantity: 1,
        credit_amount: Decimal::new(500, 0),
        expiry: None,
        credit_unit_id: None,
        rollover: None,
        once: false,
        pays_for: Vec::new(),
    };
    PlanSeed::new(PlanId::new(), "Credits", credits_plan)
        .components(vec![credits])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan including credit");
    let sub_id = on_free_plan_until_march_10(&env, free, false).await;

    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            credits_plan,
            vec![],
            day(3, 10),
        )
        .await
        .expect("to the plan including credit");
    assert_eq!(applied.adjustment_invoice_id, None);
    assert!(applied.first_invoice_id.is_some(), "the opening invoice");
    run(&env).await;
    env.run_outbox_and_orchestration().await;

    let sub = env.get_subscription(sub_id).await;
    sub.assert()
        .has_period_start(day(3, 10))
        .has_period_end(day(4, 10));
    assert_eq!(sub.billing_day_anchor, 10);
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_billing_period_start(day(3, 10))
        .has_total(0);
    let granted: i64 = env
        .store()
        .customer_credit_wallets(TENANT_ID, CUST_UBER_ID)
        .await
        .expect("wallets")
        .into_iter()
        .flat_map(|wallet| wallet.grants)
        .filter(|grant| grant.source == CreditGrantSource::Included)
        .map(|grant| grant.amount_minor)
        .sum();
    assert_eq!(granted, 50_000, "500.00 for its first month");
}

/// Left on Jan 31, the anchor is the 31st: the first period ends on Feb 29 (2024), the renewal
/// runs to Mar 31, each billing Starter's 3900.
/// Rules: R-011, R-015
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_on_the_31st_clamps_its_anchor(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until(&env, free, false, day(1, 31)).await;
    env.services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(1, 31),
        )
        .await
        .expect("the upgrade");
    run(&env).await;
    assert_billing_started_on(&env, sub_id, day(1, 31), day(2, 29)).await;

    env.set_now(at(2, 29, 13));
    run(&env).await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .has_period_start(day(2, 29))
        .has_period_end(day(3, 31));
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(2);
    invoices
        .assert()
        .invoice_at(1)
        .has_billing_period_start(day(2, 29))
        .has_total(STARTER_MONTH);
}

/// Left on its period's first day (Mar 1), billing starts that day on the same 1st: one opening
/// invoice of Starter's month [Mar 1, Apr 1).
/// Rules: R-011
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_on_its_periods_first_day(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until(&env, free, false, day(3, 1)).await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .has_period_start(day(3, 1))
        .has_period_end(day(4, 1));
    let applied = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![],
            day(3, 1),
        )
        .await
        .expect("the upgrade");
    assert_eq!(applied.adjustment_invoice_id, None);
    run(&env).await;
    assert_billing_started_on(&env, sub_id, day(3, 1), day(4, 1)).await;
}

/// A provisional subscription leaving its free plan on Jan 15, 2025 for one sold at 18.00 EUR and
/// 20.00 USD: in the customer's EUR when set (1800), else in USD as a new subscription would be
/// (2000); fixed, billing from Jan 15 to Feb 15 on the 15th.
/// Rules: R-011, R-212
#[rstest]
#[case::customer_in_eur(Some("EUR"), "EUR", 1_800)]
#[case::customer_without_currency(None, "USD", 2_000)]
#[tokio::test]
async fn leaving_a_provisional_free_subscription_bills_in_the_currency_it_is_fixed_in(
    #[future] test_env: TestEnv,
    #[case] customer_currency: Option<&str>,
    #[case] currency: &str,
    #[case] total: i64,
) {
    use super::free_plan_leaving::{
        customer_without_currency, free_plan as typed_free_plan, paid_plan, set_currency, subscribe,
    };
    let env = test_env.await;
    let on = |m: u32, d: u32| NaiveDate::from_ymd_opt(2025, m, d).unwrap();
    env.set_now(on(1, 1).and_hms_opt(12, 0, 0).unwrap().and_utc());
    let free = typed_free_plan(&env, "Free").await;
    let pro = paid_plan(
        &env,
        &[("EUR", Decimal::new(18, 0)), ("USD", Decimal::new(20, 0))],
    )
    .await;
    let customer = customer_without_currency(&env, "Leaver").await;
    let sub_id = subscribe(&env, customer, free).await;
    if let Some(currency) = customer_currency {
        set_currency(&env, customer, currency).await;
    }
    assert!(env.get_subscription(sub_id).await.currency_provisional);
    env.set_now(on(1, 15).and_hms_opt(12, 0, 0).unwrap().and_utc());

    let summary = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            pro,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview");
    assert_eq!(summary.currency, currency);
    assert_eq!(
        summary
            .proration
            .map(|p| (p.document, p.charges_total_cents)),
        Some((ChangeDocument::OpeningInvoice, total))
    );

    let applied = env
        .services()
        .apply_plan_change_immediate_at(Actor::System, sub_id, TENANT_ID, pro, vec![], on(1, 15))
        .await
        .expect("to the paid plan");
    let opening = applied.first_invoice_id.expect("the opening invoice");
    let sub = env.get_subscription(sub_id).await;
    assert!(!sub.currency_provisional, "fixed by the change");
    sub.assert()
        .has_period_start(on(1, 15))
        .has_period_end(on(2, 15));
    assert_eq!(sub.billing_day_anchor, 15);
    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == opening)
        .expect("the opening invoice written");
    assert_eq!(
        (invoice.currency.as_str(), invoice.total),
        (currency, total)
    );
    assert_eq!(lines(&invoice), vec![(total, on(1, 15), on(2, 15))]);
}

/// The coupons applied to `sub_id`, by their coupon, with the day their discounts start.
async fn applied_coupons_of(
    env: &TestEnv,
    sub_id: SubscriptionId,
) -> Vec<(common_domain::ids::CouponId, Option<NaiveDate>)> {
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

/// A promotion code typed at the checkout leaving a free plan is checked on the plan moved to,
/// discounts the opening invoice as quoted (3900 at 20% off, 3120) and stays on the subscription.
#[rstest]
#[tokio::test]
async fn leaving_a_free_plan_at_checkout_takes_a_promotion_code(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let coupon = env
        .create_plan_restricted_coupon("STARTER20", 20, vec![PLAN_STARTER_ID])
        .await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until_march_10(&env, free, true).await;
    let customer = env.get_subscription(sub_id).await.customer_id;

    let session = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            PLAN_VERSION_STARTER_ID,
            customer,
            None,
            day(3, 10),
        )
        .await
        .expect("a plan-change checkout");
    let quote = env
        .services()
        .compute_plan_change_checkout_quote(
            sub_id,
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            &[],
            day(3, 10),
            Some("STARTER20"),
            Some(session.id),
        )
        .await
        .expect("the checkout's quote");
    assert!(quote.takes_coupon_codes);
    assert_eq!(
        (quote.invoice.subtotal, quote.invoice.total),
        (STARTER_MONTH, 3_120)
    );
    assert_eq!(quote.invoice.applied_coupons.len(), 1);

    let completed = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3_120,
            "EUR".to_string(),
            Some("STARTER20".to_string()),
        )
        .await
        .expect("the checkout paid");
    assert!(
        matches!(&completed, CheckoutCompletionResult::Completed { subscription_id, .. } if *subscription_id == sub_id),
        "{completed:?}"
    );
    run(&env).await;

    assert_eq!(
        applied_coupons_of(&env, sub_id).await,
        vec![(coupon, Some(day(3, 10)))]
    );
    let opening = env.get_invoices(sub_id).await.remove(0);
    assert_eq!((opening.subtotal, opening.total), (STARTER_MONTH, 3_120));
}

/// The code a checkout settling later was priced with is redeemed when its payment settles.
#[rstest]
#[tokio::test]
async fn a_promotion_code_at_a_checkout_settling_later_applies_with_the_change(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::connectors::MockChargeBehavior;
    let env = test_env.await;
    env.seed_payments().await;
    let coupon = env.create_percentage_coupon("LATER20", 20).await;
    let free = free_plan(&env, "Free", true).await;
    let sub_id = on_free_plan_until_march_10(&env, free, true).await;
    let customer = env.get_subscription(sub_id).await.customer_id;

    let session = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            PLAN_VERSION_STARTER_ID,
            customer,
            None,
            day(3, 10),
        )
        .await
        .expect("a plan-change checkout");
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    let CheckoutCompletionResult::AwaitingPayment {
        transaction: pending,
        ..
    } = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3_120,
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
    env.deliver_mock_webhook(succeeded_payload(&env, pending.id, 3_120).await.as_bytes())
        .await;
    run(&env).await;

    let sub = env.get_subscription(sub_id).await;
    assert_eq!(
        (sub.plan_version_id, sub.billing_start_date),
        (PLAN_VERSION_STARTER_ID, Some(day(3, 10)))
    );
    assert_eq!(
        applied_coupons_of(&env, sub_id).await,
        vec![(coupon, Some(day(3, 10)))]
    );
    let opening = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(3, 10))
        .expect("the opening invoice");
    assert_eq!((opening.subtotal, opening.total), (STARTER_MONTH, 3_120));
    assert_eq!(
        opening.payment_status,
        meteroid_domain::InvoicePaymentStatus::Paid
    );
}

/// A change billing within its period, from a paid plan, takes no promotion code.
#[rstest]
#[tokio::test]
async fn a_paid_plans_upgrade_takes_no_promotion_code(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.create_percentage_coupon("PRO20", 20).await;
    env.set_now(at(3, 10, 12));
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    run(&env).await;

    let quote = |code: Option<&'static str>| {
        let services = env.services();
        async move {
            services
                .compute_plan_change_checkout_quote(
                    sub_id,
                    TENANT_ID,
                    PLAN_VERSION_PRO_ID,
                    &[],
                    day(3, 10),
                    code,
                    None,
                )
                .await
        }
    };
    assert!(!quote(None).await.expect("the quote").takes_coupon_codes);
    let refused = quote(Some("PRO20")).await.expect_err("refused");
    assert!(
        refused.to_string().contains("upgrading from a free plan"),
        "{refused:?}"
    );
}
