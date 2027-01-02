//! An immediate plan change restarting the billing cycle, as its request or the tenant's default
//! for a change to another billing period asks: the unused days of the period it cuts short are
//! given back, the new plan bills from the change on a grid starting on the chosen day, and the
//! periods before the change are never billed again on the new billing day.
use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{CheckoutSessionId, PlanVersionId, SubscriptionId};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::subscription_changes::{
    BillingCycle, BillingCycleAlignment, ChargedPeriod, PeriodShare, PlanChangeMode,
    PlanChangePreviewExtended, PlanTarget,
};
use meteroid_domain::subscription_phases::SubscriptionTermInput;
use meteroid_store::services::plan_change_settings;
use meteroid_testkit::schedules::ScheduleFixtures;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::TestEnv;
use crate::test_cadence_change::{
    day, documents, fee_plan, period, plan, set_usage, start, usage_env,
};
use common_domain::timezone::UtcDay;

fn asking(version: PlanVersionId, billing_cycle: BillingCycle) -> PlanTarget {
    PlanTarget {
        billing_cycle: Some(billing_cycle),
        ..version.into()
    }
}

async fn change_now(env: &TestEnv, sub_id: SubscriptionId, to: PlanTarget, on: NaiveDate) {
    env.services()
        .apply_plan_change_immediate_at(Actor::System, sub_id, TENANT_ID, to, vec![], on)
        .await
        .expect("an immediate plan change");
}

async fn default_alignment(env: &TestEnv, alignment: BillingCycleAlignment) {
    plan_change_settings::update_settings(env.store(), TENANT_ID, Some(alignment))
        .await
        .expect("the plan change settings");
}

async fn billing_day(env: &TestEnv, sub_id: SubscriptionId) -> i16 {
    env.get_subscription(sub_id).await.billing_day_anchor
}

/// Starter (29.00 fee, 10.00 seats, monthly from Jan 1) to a yearly 290.00 fee on Jan 15, 2024,
/// restarting the cycle there. The old fees give back 17 of January's 31 days: 2900 × 17/31 =
/// 1590, 1000 × 17/31 = 548. The year is billed whole from Jan 15, and renews on Jan 15.
#[tokio::test]
async fn a_change_to_annual_on_the_plan_change_date_bills_the_year_from_the_change() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 1)).await;
    change_now(
        &env,
        sub_id,
        asking(annual, BillingCycle::PlanChangeDate),
        day(2024, 1, 15),
    )
    .await;
    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 15), Some(day(2025, 1, 15)))
    );
    assert_eq!(billing_day(&env, sub_id).await, 15);
    env.process_cycles().await;

    assert_eq!(
        documents(&env, sub_id).await,
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2900",
            "Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 1000",
            "note on Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 -1590",
            "note on Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 -548",
            "Adjustment 2024-01-15: Platform Fee 2024-01-15..2025-01-15 29000",
            "Recurring 2025-01-15: Platform Fee 2025-01-15..2026-01-15 29000",
        ]
    );
}

/// The same change asking nothing, the tenant defaulting changes to another billing period to
/// the plan change date: it bills as if asked.
#[tokio::test]
async fn the_tenant_default_applies_to_a_change_to_another_billing_period() {
    let (env, _) = usage_env().await;
    default_alignment(&env, BillingCycleAlignment::PlanChangeDate).await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 1)).await;
    change_now(&env, sub_id, annual.into(), day(2024, 1, 15)).await;

    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 15), Some(day(2025, 1, 15)))
    );
    assert_eq!(billing_day(&env, sub_id).await, 15);
}

/// The tenant's default leaves a change keeping its billing period alone: Starter to a monthly
/// 49.00 fee on Jan 15 keeps the 1st as billing day and the period to Feb 1.
#[tokio::test]
async fn the_tenant_default_leaves_a_change_keeping_its_billing_period() {
    let (env, _) = usage_env().await;
    default_alignment(&env, BillingCycleAlignment::PlanChangeDate).await;
    let monthly = fee_plan(&env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(49)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 1)).await;
    change_now(&env, sub_id, monthly.into(), day(2024, 1, 15)).await;

    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 1), Some(day(2024, 2, 1)))
    );
    assert_eq!(billing_day(&env, sub_id).await, 1);
}

/// A change keeping its billing period can still ask: Starter to a monthly 49.00 fee on Jan 15,
/// restarting there, bills a whole month from Jan 15 and renews on the 15th.
#[tokio::test]
async fn a_change_keeping_its_billing_period_restarts_when_asked() {
    let (env, _) = usage_env().await;
    let monthly = fee_plan(&env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(49)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 1)).await;
    change_now(
        &env,
        sub_id,
        asking(monthly, BillingCycle::PlanChangeDate),
        day(2024, 1, 15),
    )
    .await;
    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 15), Some(day(2024, 2, 15)))
    );
    env.process_cycles().await;

    assert_eq!(
        documents(&env, sub_id).await,
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2900",
            "Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 1000",
            "note on Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 -1590",
            "note on Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 -548",
            "Adjustment 2024-01-15: Platform Fee 2024-01-15..2024-02-15 4900",
            "Recurring 2024-02-15: Platform Fee 2024-02-15..2024-03-15 4900",
        ]
    );
}

/// Starter billed on the 10th (Jan 10 to Feb 10) to a yearly 290.00 fee on Jan 24, aligned to the
/// 1st. The old fees give back 17 of the period's 31 days: 1590 and 548. The stub to Feb 1 is 8
/// days of the year [2023-02-01, 2024-02-01): 29000 × 8/365 = 636. Feb 1 bills the year.
#[tokio::test]
async fn a_change_aligned_to_the_start_of_month_bills_a_stub_to_the_first() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;
    change_now(
        &env,
        sub_id,
        asking(annual, BillingCycle::StartOfMonth),
        day(2024, 1, 24),
    )
    .await;
    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 10), Some(day(2024, 2, 1)))
    );
    assert_eq!(billing_day(&env, sub_id).await, 1);
    env.process_cycles().await;

    assert_eq!(
        documents(&env, sub_id).await,
        vec![
            "Recurring 2024-01-10: Platform Fee 2024-01-10..2024-02-10 2900",
            "Recurring 2024-01-10: Seats 2024-01-10..2024-02-10 1000",
            "note on Recurring 2024-01-10: Platform Fee 2024-01-10..2024-02-10 -1590",
            "note on Recurring 2024-01-10: Seats 2024-01-10..2024-02-10 -548",
            "Adjustment 2024-01-24: Platform Fee (prorated) 2024-01-24..2024-02-01 636",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2025-02-01 29000",
        ]
    );
}

/// The same change aligned to Mar 10: the stub is 46 days of the year [2023-03-10, 2024-03-10),
/// 366 days: 29000 × 46/366 = 3645. Mar 10 bills the year.
#[tokio::test]
async fn a_change_aligned_to_a_date_bills_a_stub_to_it() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;
    change_now(
        &env,
        sub_id,
        asking(annual, BillingCycle::Date(day(2024, 3, 10))),
        day(2024, 1, 24),
    )
    .await;
    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 10), Some(day(2024, 3, 10)))
    );
    env.process_cycles().await;

    assert_eq!(
        documents(&env, sub_id).await,
        vec![
            "Recurring 2024-01-10: Platform Fee 2024-01-10..2024-02-10 2900",
            "Recurring 2024-01-10: Seats 2024-01-10..2024-02-10 1000",
            "note on Recurring 2024-01-10: Platform Fee 2024-01-10..2024-02-10 -1590",
            "note on Recurring 2024-01-10: Seats 2024-01-10..2024-02-10 -548",
            "Adjustment 2024-01-24: Platform Fee (prorated) 2024-01-24..2024-03-10 3645",
            "Recurring 2024-03-10: Platform Fee 2024-03-10..2025-03-10 29000",
        ]
    );
}

/// A date further than one new billing period from the change is refused, nothing changed.
#[tokio::test]
async fn a_date_beyond_one_new_billing_period_is_refused() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;
    let refused = env
        .services()
        .apply_plan_change_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            asking(annual, BillingCycle::Date(day(2025, 1, 25))),
            vec![],
            day(2024, 1, 24),
        )
        .await;

    assert!(refused.is_err(), "a date past a year is refused");
    assert_eq!(
        period(&env, sub_id).await,
        (day(2024, 1, 10), Some(day(2024, 2, 10)))
    );
}

/// Usage in arrears up to the change is billed once, on the old plan's rate: monthly 29.00 with
/// bandwidth at 0.10 from Jan 1, 100 units over [Jan 1, Jan 15), restarted on Jan 15 on a yearly
/// 290.00 fee with the same bandwidth: 100 × 0.10 = 1000 for the days before the change, on the
/// renewal opening the new cycle.
#[tokio::test]
async fn usage_before_a_restart_is_billed_once() {
    let (env, usage) = usage_env().await;
    let monthly = plan(&env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(29)).await;
    let annual = plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    set_usage(&usage, day(2024, 1, 1), day(2024, 1, 15), 100);
    let sub_id = start(&env, monthly, day(2024, 1, 1)).await;
    change_now(
        &env,
        sub_id,
        asking(annual, BillingCycle::PlanChangeDate),
        day(2024, 1, 15),
    )
    .await;
    env.process_cycles().await;

    let bandwidth: Vec<String> = documents(&env, sub_id)
        .await
        .into_iter()
        .filter(|line| line.contains("Bandwidth"))
        .collect();
    assert_eq!(
        bandwidth,
        vec!["Recurring 2024-01-15: Bandwidth 2024-01-01..2024-01-15 1000"]
    );
}

/// The preview of a restart quotes what the change then bills: the year from Jan 15, 29000, and
/// January's unused days back, 1590 + 548 = 2138.
#[tokio::test]
async fn a_restart_preview_is_what_the_change_bills() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 1)).await;
    env.set_now(day(2024, 1, 15).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    let preview = env
        .services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            asking(annual, BillingCycle::PlanChangeDate),
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview");

    let summary = preview.proration.expect("an immediate change's summary");
    assert_eq!(
        (summary.charges_total_cents, summary.credits_total_cents),
        (29_000, -2_138)
    );
}

/// What the tenant's default does to a change, previewed on Jan 15 asking `to`.
async fn previewed_now(
    env: &TestEnv,
    sub_id: SubscriptionId,
    to: PlanTarget,
) -> PlanChangePreviewExtended {
    env.set_now(day(2024, 1, 15).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    env.services()
        .preview_plan_change(
            sub_id,
            TENANT_ID,
            to,
            vec![],
            Some(PlanChangeMode::Immediate),
        )
        .await
        .expect("the preview")
}

async fn default_previewed(
    env: &TestEnv,
    sub_id: SubscriptionId,
    to: PlanTarget,
) -> Option<BillingCycleAlignment> {
    previewed_now(env, sub_id, to).await.default_billing_cycle
}

/// The preview names the days the charge pays for: up to the period's end when the billing day
/// stays, up to the 1st, or a full year from the change.
#[tokio::test]
async fn a_preview_states_the_period_its_charge_pays_for() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;
    let charged = |until, share| {
        Some(ChargedPeriod {
            from: day(2024, 1, 15),
            until,
            share,
        })
    };

    for (cycle, expected) in [
        (
            BillingCycle::Unchanged,
            charged(day(2024, 2, 10), PeriodShare::Prorated),
        ),
        (
            BillingCycle::StartOfMonth,
            charged(day(2024, 2, 1), PeriodShare::Prorated),
        ),
        (
            BillingCycle::PlanChangeDate,
            charged(day(2025, 1, 15), PeriodShare::Whole),
        ),
    ] {
        let proration = previewed_now(&env, sub_id, asking(annual, cycle))
            .await
            .proration
            .expect("an immediate change's proration");
        assert_eq!(proration.charged_period, expected, "{cycle:?}");
    }
}

/// The preview says what the default does beside what the change asks: to annual, the 1st.
#[tokio::test]
async fn a_preview_states_the_default_beside_the_cycle_asked() {
    let (env, _) = usage_env().await;
    default_alignment(&env, BillingCycleAlignment::StartOfMonth).await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;

    assert_eq!(
        default_previewed(&env, sub_id, asking(annual, BillingCycle::Unchanged)).await,
        Some(BillingCycleAlignment::StartOfMonth)
    );
}

/// A change keeping its billing period keeps the billing day by default, whatever the setting.
#[tokio::test]
async fn a_preview_keeping_the_billing_period_defaults_to_the_billing_day() {
    let (env, _) = usage_env().await;
    default_alignment(&env, BillingCycleAlignment::StartOfMonth).await;
    let monthly = fee_plan(&env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(49)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;

    assert_eq!(
        default_previewed(&env, sub_id, monthly.into()).await,
        Some(BillingCycleAlignment::Unchanged)
    );
}

/// Under a contract term the default keeps the billing day, even to another billing period.
#[tokio::test]
async fn a_preview_under_a_contract_term_defaults_to_the_billing_day() {
    let (env, _) = usage_env().await;
    default_alignment(&env, BillingCycleAlignment::StartOfMonth).await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;
    env.set_now(day(2024, 1, 15).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            sub_id,
            SubscriptionTermInput {
                term_end: day(2025, 1, 10),
                auto_renew: false,
                renewal_months: 12,
                uplift_percent: None,
                notice_days: 0,
                cancellation: None,
            },
        )
        .await
        .expect("the contract term");

    assert_eq!(
        default_previewed(&env, sub_id, annual.into()).await,
        Some(BillingCycleAlignment::Unchanged)
    );
}

/// The same usage on a restart to the 1st: Starter-like monthly from Jan 10, 100 units over
/// [Jan 10, Jan 24), aligned on Jan 24 to the 1st: billed once, on the Feb 1 renewal.
#[tokio::test]
async fn usage_before_a_stub_restart_is_billed_once_on_the_first() {
    let (env, usage) = usage_env().await;
    let monthly = plan(&env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(29)).await;
    let annual = plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    set_usage(&usage, day(2024, 1, 10), day(2024, 1, 24), 100);
    let sub_id = start(&env, monthly, day(2024, 1, 10)).await;
    change_now(
        &env,
        sub_id,
        asking(annual, BillingCycle::StartOfMonth),
        day(2024, 1, 24),
    )
    .await;
    env.process_cycles().await;
    env.process_cycles().await;

    let bandwidth: Vec<String> = documents(&env, sub_id)
        .await
        .into_iter()
        .filter(|line| line.contains("Bandwidth"))
        .collect();
    assert_eq!(
        bandwidth,
        vec!["Recurring 2024-02-01: Bandwidth 2024-01-10..2024-01-24 1000"]
    );
}

/// A monthly 29.00 fee from Jan 1, checked out to a yearly 290.00 fee on Jan 15 and paid with a
/// payment left pending: the subscription and what its payment was quoted.
struct PendingCheckout {
    session: CheckoutSessionId,
    sub_id: SubscriptionId,
    monthly: PlanVersionId,
    annual: PlanVersionId,
    amount: i64,
    transaction: meteroid_domain::PaymentTransaction,
}

async fn pending_checkout_to_annual(env: &TestEnv) -> PendingCheckout {
    use meteroid_domain::checkout_sessions::CheckoutCompletionResult;
    use meteroid_domain::connectors::MockChargeBehavior;

    env.seed_payments().await;
    let monthly = fee_plan(env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(29)).await;
    let annual = fee_plan(env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = crate::harness::subscription()
        .customer(CUST_UBER_ID)
        .plan_version(monthly)
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let change_date = day(2024, 1, 15);
    let quote = env
        .services()
        .compute_plan_change_checkout_invoice(sub_id, TENANT_ID, annual, change_date)
        .await
        .expect("quote");
    let session = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            annual,
            CUST_UBER_ID,
            None,
            change_date,
        )
        .await
        .expect("session");
    let currency = env.get_subscription(sub_id).await.currency;
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    let CheckoutCompletionResult::AwaitingPayment { transaction, .. } = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            quote.amount_due as u64,
            currency,
            None,
        )
        .await
        .expect("checkout")
    else {
        panic!("the payment is pending")
    };
    PendingCheckout {
        session: session.id,
        sub_id,
        monthly,
        annual,
        amount: quote.amount_due,
        transaction,
    }
}

async fn settle(env: &TestEnv, checkout: &PendingCheckout) {
    use common_domain::ids::BaseId;
    use meteroid_domain::connectors::MockChargeBehavior;

    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    let pending = &checkout.transaction;
    let tx = pending.id.as_base62();
    env.deliver_mock_webhook(
        format!(
            r#"{{"id":"evt_ok_{tx}","kind":"payment_succeeded","transaction_id":"{tx}","external_id":"{external}","amount":{amount},"currency":"{currency}"}}"#,
            external = pending
                .provider_transaction_id
                .clone()
                .unwrap_or_else(|| format!("pi_{tx}")),
            amount = checkout.amount,
            currency = pending.currency,
        )
        .as_bytes(),
    )
    .await;
}

/// The account's default `unchanged` quotes the payment for a stub up to the 1st. While it is
/// pending the default moves to `plan_change_date`; the payment settles as quoted, the billing
/// day the 1st.
#[tokio::test]
async fn a_checkout_settles_on_the_default_its_payment_was_quoted_with() {
    let (env, _) = usage_env().await;
    let checkout = pending_checkout_to_annual(&env).await;

    default_alignment(&env, BillingCycleAlignment::PlanChangeDate).await;
    settle(&env, &checkout).await;

    let sub_id = checkout.sub_id;
    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        checkout.annual
    );
    assert_eq!(billing_day(&env, sub_id).await, 1);
}

/// Quoted on a new cycle from the change, the payment settles after a contract term was set,
/// which keeps the billing day: the change is not applied, the payment is kept as credit, the
/// checkout is cancelled and the tenant told.
#[tokio::test]
async fn a_checkout_whose_cycle_can_no_longer_restart_is_kept_as_credit() {
    use meteroid_domain::checkout_sessions::CheckoutSessionStatus;
    use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;

    let (env, _) = usage_env().await;
    default_alignment(&env, BillingCycleAlignment::PlanChangeDate).await;
    let checkout = pending_checkout_to_annual(&env).await;
    let sub_id = checkout.sub_id;
    env.set_now(day(2024, 1, 15).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            sub_id,
            SubscriptionTermInput {
                term_end: day(2025, 1, 1),
                auto_renew: false,
                renewal_months: 12,
                uplift_percent: None,
                notice_days: 0,
                cancellation: None,
            },
        )
        .await
        .expect("the contract term");
    let credit_before = env.invoice_credit_balance_minor(CUST_UBER_ID).await;

    settle(&env, &checkout).await;

    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        checkout.monthly
    );
    assert_eq!(billing_day(&env, sub_id).await, 1);
    assert_eq!(
        env.invoice_credit_balance_minor(CUST_UBER_ID).await - credit_before,
        checkout.amount
    );
    let session = env
        .store()
        .get_checkout_session(TENANT_ID, checkout.session)
        .await
        .expect("the session");
    assert_eq!(session.status, CheckoutSessionStatus::Cancelled);
    let reported = crate::test_resource_attribution::kept_as_credit_events(&env).await;
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].checkout_session_id, checkout.session);
    assert_eq!(reported[0].payment_transaction_id, checkout.transaction.id);
    assert_eq!(reported[0].amount, checkout.amount);
    assert_eq!(
        reported[0].reason,
        "a subscription under a contract term keeps its billing cycle"
    );
}

/// A checkout cancelled while its payment is pending is never applied late: the payment is kept as
/// credit and the tenant told.
#[tokio::test]
async fn a_checkout_cancelled_before_its_payment_settles_is_kept_as_credit() {
    use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;

    let (env, _) = usage_env().await;
    let checkout = pending_checkout_to_annual(&env).await;
    env.store()
        .cancel_checkout_session(TENANT_ID, checkout.session)
        .await
        .expect("cancelled");
    let credit_before = env.invoice_credit_balance_minor(CUST_UBER_ID).await;

    settle(&env, &checkout).await;

    assert_eq!(
        env.get_subscription(checkout.sub_id).await.plan_version_id,
        checkout.monthly
    );
    assert_eq!(
        env.invoice_credit_balance_minor(CUST_UBER_ID).await - credit_before,
        checkout.amount
    );
    let reported = crate::test_resource_attribution::kept_as_credit_events(&env).await;
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].checkout_session_id, checkout.session);
    assert_eq!(
        reported[0].reason,
        "the checkout was cancelled before its payment settled"
    );
}

/// A checkout's request names the cycle it settles on, over the account's default.
#[tokio::test]
async fn a_checkout_settles_on_the_cycle_its_request_names() {
    use meteroid_domain::checkout_sessions::CheckoutCompletionResult;
    use meteroid_domain::connectors::MockChargeBehavior;

    let (env, _) = usage_env().await;
    env.seed_payments().await;
    let monthly = fee_plan(&env, "Monthly", DieselBillingPeriodEnum::Monthly, dec!(29)).await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = crate::harness::subscription()
        .customer(CUST_UBER_ID)
        .plan_version(monthly)
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let change_date = day(2024, 1, 15);
    let to = asking(annual, BillingCycle::PlanChangeDate);
    let quote = env
        .services()
        .compute_plan_change_checkout_invoice(sub_id, TENANT_ID, to.clone(), change_date)
        .await
        .expect("quote");
    let session = env
        .services()
        .create_plan_change_checkout_session(TENANT_ID, sub_id, to, CUST_UBER_ID, None, change_date)
        .await
        .expect("session");
    let currency = env.get_subscription(sub_id).await.currency;
    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    let completed = env
        .services()
        .complete_checkout(
            TENANT_ID,
            session.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            quote.amount_due as u64,
            currency,
            None,
        )
        .await
        .expect("checkout");

    assert!(matches!(
        completed,
        CheckoutCompletionResult::Completed { .. }
    ));
    assert_eq!(env.get_subscription(sub_id).await.plan_version_id, annual);
    assert_eq!(billing_day(&env, sub_id).await, 15);
}

/// A checkout settles a day or more after its quote: a fixed date could pass by then.
#[tokio::test]
async fn a_checkout_refuses_a_cycle_on_a_fixed_date() {
    let (env, _) = usage_env().await;
    let annual = fee_plan(&env, "Annual", DieselBillingPeriodEnum::Annual, dec!(290)).await;
    let sub_id = start(&env, PLAN_VERSION_STARTER_ID, day(2024, 1, 10)).await;

    let refused = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            asking(annual, BillingCycle::Date(day(2024, 2, 1))),
            CUST_UBER_ID,
            None,
            day(2024, 1, 15),
        )
        .await;

    assert!(refused.is_err());
}
