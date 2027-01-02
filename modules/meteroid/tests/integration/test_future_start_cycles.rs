//! A subscription the lifecycle activates on a later start date is first invoiced then, on its
//! start date (FOLLOWUPS 74), and bills its periods in order: activation opens cycle 0 and its first
//! renewal is cycle 1, billing the first period's arrears and never its one-time fee again. Rows
//! activated before that fix heal at their renewal; rows an earlier release invoiced at creation
//! are not invoiced again. Manual activation opens cycle 0 the same way (FOLLOWUPS 73).

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Utc};
use common_domain::ids::{
    BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use diesel_async::SimpleAsyncConnection;
use diesel_models::enums::{BillingPeriodEnum as DieselBillingPeriodEnum, SubscriptionStatusEnum};
use meteroid_domain::{UsagePeriod, UsagePricingModel};
use meteroid_store::clients::usage::{
    GroupedUsageData, MockUsageClient, MockUsageDataParams, UsageData,
};
use rust_decimal::Decimal;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{TestEnv, derived_cycle_index, subscription, test_env_with_seed_and_usage};
use crate::meteroid_it::container::SeedLevel;
use common_domain::timezone::{UtcDay, UtcDayOf};

const RATE_CENTS: i64 = 2_000;
const SETUP_CENTS: i64 = 5_000;
/// 100 units at 0.10.
const USAGE_CENTS: i64 = 1_000;

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// 100 bandwidth units in each of the first two monthly periods of 2024.
async fn env() -> TestEnv {
    let mut data = HashMap::new();
    for (start, end) in [
        (day(2024, 1, 1), day(2024, 2, 1)),
        (day(2024, 2, 1), day(2024, 3, 1)),
    ] {
        let period = UsagePeriod {
            start: start.utc_and_time(NaiveTime::MIN),
            end: end.utc_and_time(NaiveTime::MIN),
        };
        data.insert(
            MockUsageDataParams {
                metric_id: METRIC_BANDWIDTH,
                period_start: period.start,
                period_end: period.end,
            },
            UsageData {
                data: vec![GroupedUsageData {
                    value: Decimal::from(100),
                    dimensions: HashMap::new(),
                }],
                period,
            },
        );
    }
    test_env_with_seed_and_usage(SeedLevel::PLANS, Arc::new(MockUsageClient { data })).await
}

/// 20.00 a month in advance, 0.10 a bandwidth unit in arrears and a 50.00 setup fee.
async fn plan(env: &TestEnv) -> PlanVersionId {
    let version_id = PlanVersionId::new();
    let mut conn = env.conn().await;
    PlanSeed::new(PlanId::new(), "Setup and usage", version_id)
        .components(vec![
            SeedComp::rate(
                PriceComponentId::new(),
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::new(RATE_CENTS, 2),
            ),
            SeedComp::usage(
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
            SeedComp::one_time(
                PriceComponentId::new(),
                "Setup Fee",
                PRODUCT_ONETIME_SETUP_ID,
                PriceId::new(),
                Decimal::new(SETUP_CENTS, 2),
                1,
            ),
        ])
        .seed(&mut conn)
        .await
        .expect("seeding the plan");
    version_id
}

async fn sql(env: &TestEnv, statements: &str) {
    env.conn()
        .await
        .batch_execute(statements)
        .await
        .unwrap_or_else(|e| panic!("{e:?}\n{statements}"));
}

async fn totals(env: &TestEnv, id: SubscriptionId) -> Vec<i64> {
    env.get_invoices(id).await.iter().map(|i| i.total).collect()
}

async fn invoice_cycles(env: &TestEnv, id: SubscriptionId) -> Vec<Option<i32>> {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::invoice::dsl as i;
    i::invoice
        .filter(i::subscription_id.eq(id.as_uuid()))
        .order(i::invoice_date.asc())
        .select(i::cycle_index)
        .load(&mut env.conn().await)
        .await
        .unwrap()
}

/// 1:00 on that day, when the daily workers have run.
fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
    day(y, m, d).utc_and_hms_opt(1, 0, 0).unwrap().and_utc()
}

/// Created on Dec 20, 2023 to start on Jan 1, 2024, so the lifecycle activates it.
async fn lifecycle_activated(env: &TestEnv, version: PlanVersionId) -> SubscriptionId {
    env.set_now(
        day(2023, 12, 20)
            .utc_and_hms_opt(9, 0, 0)
            .unwrap()
            .and_utc(),
    );
    let id = subscription()
        .plan_version(version)
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let created = env.get_subscription(id).await;
    assert_eq!(created.status, SubscriptionStatusEnum::PendingActivation);
    assert!(
        env.get_invoices(id).await.is_empty(),
        "nothing is invoiced before the start date"
    );
    id
}

/// Moves a subscription starting later, its invoices and its components' effective dates to
/// 2024-01-01, so the lifecycle activates it.
async fn move_start_back(env: &TestEnv, id: SubscriptionId) {
    sql(
        env,
        &format!(
            "UPDATE subscription SET start_date = '2024-01-01', billing_start_date = '2024-01-01',
                current_period_start = '2024-01-01', current_period_end = '2024-01-01',
                billing_day_anchor = 1, activated_at = '2024-01-01 00:00:00',
                created_at = '2023-12-20 09:00:00'
             WHERE id = '{id}';
             UPDATE invoice SET invoice_date = '2024-01-01', billing_period_start = '2024-01-01'
             WHERE subscription_id = '{id}';
             UPDATE subscription_component SET effective_from = '2024-01-01'
             WHERE subscription_id = '{id}';",
            id = id.as_uuid()
        ),
    )
    .await;
}

#[tokio::test]
async fn a_lifecycle_activated_subscription_renews_into_cycle_one() {
    let env = env().await;
    let version = plan(&env).await;
    let id = lifecycle_activated(&env, version).await;

    env.set_now(at(2024, 1, 1));
    env.process_cycles().await;
    assert_eq!(
        derived_cycle_index(&env.get_subscription(id).await),
        Some(0)
    );
    assert_eq!(totals(&env, id).await, vec![RATE_CENTS + SETUP_CENTS]);

    env.run_until(day(2024, 2, 1)).await;
    assert_eq!(
        derived_cycle_index(&env.get_subscription(id).await),
        Some(1)
    );
    assert_eq!(
        totals(&env, id).await,
        vec![RATE_CENTS + SETUP_CENTS, RATE_CENTS + USAGE_CENTS],
        "the renewal bills the first period's usage, and the setup fee only once"
    );
    assert_eq!(invoice_cycles(&env, id).await.last(), Some(&Some(1)));
}

/// A paid trial starting later bills like any period once the lifecycle starts it: its first
/// period is the one already invoiced (99.00, never twice), the trial's end only makes it Active,
/// and the renewal is cycle 1.
#[tokio::test]
async fn a_paid_trial_starting_later_bills_its_period_and_ends_on_schedule() {
    let env = env().await;
    env.set_now(
        day(2023, 12, 20)
            .utc_and_hms_opt(9, 0, 0)
            .unwrap()
            .and_utc(),
    );
    let id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .start_date(day(2024, 1, 1))
        .on_start()
        .trial_days(7)
        .no_auto_charge()
        .create(env.services())
        .await;
    assert_eq!(
        env.get_subscription(id).await.status,
        SubscriptionStatusEnum::PendingActivation
    );
    assert!(env.get_invoices(id).await.is_empty());

    env.run_until(day(2024, 1, 9)).await;
    let started = env.get_subscription(id).await;
    assert_eq!(
        (
            started.status.clone(),
            derived_cycle_index(&started),
            started.current_period_end
        ),
        (
            SubscriptionStatusEnum::Active,
            Some(0),
            Some(day(2024, 2, 1))
        ),
        "billed for its period, the trial ended on Jan 8 by its scheduled event"
    );
    assert_eq!(totals(&env, id).await, vec![9_900]);

    env.run_until(day(2024, 2, 1)).await;
    assert_eq!(
        derived_cycle_index(&env.get_subscription(id).await),
        Some(1)
    );
    assert_eq!(totals(&env, id).await, vec![9_900, 9_900]);
}

/// A subscription starting later that an earlier release (or an old pod during the deploy)
/// invoiced at creation: its start finds the period invoiced and bills it no second time.
#[tokio::test]
async fn a_future_start_invoiced_at_creation_is_not_invoiced_again_at_its_start() {
    let env = env().await;
    let version = plan(&env).await;
    let id = subscription()
        .plan_version(version)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    assert_eq!(totals(&env, id).await, vec![RATE_CENTS + SETUP_CENTS]);
    sql(
        &env,
        &format!(
            "UPDATE subscription SET status = 'PENDING_ACTIVATION' WHERE id = '{id}';
             UPDATE invoice SET cycle_index = NULL WHERE subscription_id = '{id}';",
            id = id.as_uuid()
        ),
    )
    .await;
    move_start_back(&env, id).await;

    env.process_cycles().await;
    let started = env.get_subscription(id).await;
    assert_eq!(
        (started.status.clone(), derived_cycle_index(&started)),
        (SubscriptionStatusEnum::Active, Some(0))
    );
    assert_eq!(totals(&env, id).await, vec![RATE_CENTS + SETUP_CENTS]);

    env.process_cycles().await;
    assert_eq!(
        totals(&env, id).await,
        vec![RATE_CENTS + SETUP_CENTS, RATE_CENTS + USAGE_CENTS]
    );
}

/// Manual activation starts the subscription as the lifecycle would: cycle 0 is billed at once,
/// its setup fee included, and the first renewal is cycle 1.
#[tokio::test]
async fn a_manually_activated_subscription_bills_its_first_period() {
    let env = env().await;
    let version = plan(&env).await;
    let id = subscription()
        .plan_version(version)
        .start_date(day(2024, 1, 1))
        .manual()
        .no_trial()
        .create(env.services())
        .await;
    assert!(env.get_invoices(id).await.is_empty());

    env.services()
        .activate_subscription_manual(TENANT_ID, id)
        .await
        .expect("activated");
    let activated = env.get_subscription(id).await;
    assert_eq!(
        (activated.status.clone(), derived_cycle_index(&activated)),
        (SubscriptionStatusEnum::Active, Some(0))
    );
    assert_eq!(totals(&env, id).await, vec![RATE_CENTS + SETUP_CENTS]);

    env.process_cycles().await;
    assert_eq!(
        derived_cycle_index(&env.get_subscription(id).await),
        Some(1)
    );
    assert_eq!(
        totals(&env, id).await,
        vec![RATE_CENTS + SETUP_CENTS, RATE_CENTS + USAGE_CENTS],
        "the renewal bills the first period's usage, and the setup fee only once"
    );
}

/// An old pod invoiced the subscription at creation and left the invoice a draft: its start
/// issues that draft, once, and creates no other.
#[tokio::test]
async fn a_draft_invoiced_at_creation_is_issued_once_at_the_start() {
    let env = env().await;
    let version = plan(&env).await;
    let id = subscription()
        .plan_version(version)
        .on_start()
        .no_trial()
        .no_auto_advance()
        .create(env.services())
        .await;
    let draft = env.get_invoices(id).await;
    assert_eq!(draft.len(), 1);
    assert_eq!(
        draft[0].status,
        meteroid_domain::enums::InvoiceStatusEnum::Draft
    );
    sql(
        &env,
        &format!(
            "UPDATE subscription SET status = 'PENDING_ACTIVATION', auto_advance_invoices = true
             WHERE id = '{id}';
             UPDATE invoice SET cycle_index = NULL, auto_advance = true
             WHERE subscription_id = '{id}';",
            id = id.as_uuid()
        ),
    )
    .await;
    move_start_back(&env, id).await;

    env.process_cycles().await;
    env.process_due_events().await;
    let invoices = env.get_invoices(id).await;
    assert_eq!(
        invoices
            .iter()
            .map(|i| (i.id, i.status, i.total))
            .collect::<Vec<_>>(),
        vec![(
            draft[0].id,
            meteroid_domain::enums::InvoiceStatusEnum::Finalized,
            RATE_CENTS + SETUP_CENTS
        )]
    );
}

/// Cancelled before its start date, a subscription starting later is never invoiced and books no
/// MRR.
#[tokio::test]
async fn a_future_start_cancelled_before_its_start_is_never_invoiced() {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::bi_mrr_movement_log::dsl as m;
    use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;

    let env = env().await;
    let version = plan(&env).await;
    let id = subscription()
        .plan_version(version)
        .start_date(Utc::now().utc_day() + Duration::days(10))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.services()
        .cancel_subscription(
            common_domain::actor::Actor::System,
            id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Immediate,
        )
        .await
        .expect("cancel before the start");
    env.process_cycles().await;

    let cancelled = env.get_subscription(id).await;
    assert!(cancelled.status.is_terminal(), "{:?}", cancelled.status);
    assert!(env.get_invoices(id).await.is_empty());
    assert_eq!(cancelled.mrr_cents, 0);
    let movements: i64 = m::bi_mrr_movement_log
        .filter(m::tenant_id.eq(TENANT_ID))
        .count()
        .get_result(&mut env.conn().await)
        .await
        .expect("MRR movements");
    assert_eq!(movements, 0);
}

/// A usage-only subscription under a minimum issues no invoice at its start, yet the lifecycle
/// starting it books the floor as New Business on its start date; nothing before.
#[tokio::test]
async fn a_usage_only_minimum_starting_later_is_booked_at_its_start() {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::enums::MrrMovementType;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::bi_mrr_movement_log::dsl as m;

    let env = env().await;
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Usage under a floor", version)
        .components(vec![SeedComp::usage(
            PriceComponentId::new(),
            "Bandwidth",
            PRODUCT_BANDWIDTH_ID,
            METRIC_BANDWIDTH,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            UsagePricingModel::PerUnit {
                rate: Decimal::new(10, 2),
            },
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("seeding the plan");
    diesel::insert_into(diesel_models::schema::plan_version_adjustment::table)
        .values(
            &diesel_models::plan_version_adjustments::PlanVersionAdjustmentRowNew {
                kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
                plan_version_id: version,
                amount_subunit: 9_000,
                includes_all_components: true,
            },
        )
        .execute(&mut env.conn().await)
        .await
        .unwrap();

    let id = lifecycle_activated(&env, version).await;
    assert_eq!(env.get_subscription(id).await.mrr_cents, 0);

    env.set_now(at(2024, 1, 1));
    env.process_cycles().await;
    assert_eq!(
        derived_cycle_index(&env.get_subscription(id).await),
        Some(0)
    );
    assert!(env.get_invoices(id).await.is_empty());
    assert_eq!(env.get_subscription(id).await.mrr_cents, 9_000);
    let movements: Vec<(MrrMovementType, i64, NaiveDate)> = m::bi_mrr_movement_log
        .filter(m::subscription_id.eq(id))
        .select((m::movement_type, m::net_mrr_change, m::applies_to))
        .load(&mut env.conn().await)
        .await
        .unwrap();
    assert_eq!(
        movements,
        vec![(MrrMovementType::NewBusiness, 9_000, day(2024, 1, 1))]
    );
}

/// A paid trial manually activated bills its first period at once and ends on schedule, even when
/// the trial is set on the subscription and not on its plan version (FOLLOWUPS 73).
#[tokio::test]
async fn a_manually_activated_paid_trial_bills_its_first_period() {
    let env = env().await;
    // Billed as the plan's trial stored before trials v2: a billed trial is no longer asked.
    let id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .start_date(day(2024, 1, 1))
        .manual()
        .trial(meteroid_domain::trials::TrialRequest::Custom {
            length: meteroid_domain::trials::TrialLength::Days(7),
            free: None,
            trial_plan: Some(None),
            at_end: None,
            without_card: None,
        })
        .no_auto_charge()
        .create(env.services())
        .await;
    assert!(env.get_invoices(id).await.is_empty());

    // Activated on its start date, as the lifecycle would.
    env.set_now(at(2024, 1, 1) + Duration::hours(9));
    env.services()
        .activate_subscription_manual(TENANT_ID, id)
        .await
        .expect("activated");
    let activated = env.get_subscription(id).await;
    assert_eq!(
        (
            activated.status.clone(),
            derived_cycle_index(&activated),
            activated.current_period_end
        ),
        (
            SubscriptionStatusEnum::TrialActive,
            Some(0),
            Some(day(2024, 2, 1))
        )
    );
    assert_eq!(totals(&env, id).await, vec![9_900]);

    // The trial's end is the subscription's step, inside the period.
    env.set_now(at(2024, 1, 10));
    env.process_cycles().await;
    assert_eq!(
        env.get_subscription(id).await.status,
        SubscriptionStatusEnum::Active,
        "the trial ended on January 8"
    );
    assert_eq!(totals(&env, id).await, vec![9_900]);
}

/// The subscription's `Activated` webhooks on the `webhook_out` queue.
async fn activated_webhooks(env: &TestEnv, id: SubscriptionId) -> usize {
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

/// The New Business booked for the subscription: its date, and whether an invoice carries it.
async fn new_business(env: &TestEnv, id: SubscriptionId) -> Vec<(NaiveDate, bool)> {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::enums::MrrMovementType;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::bi_mrr_movement_log::dsl as m;

    m::bi_mrr_movement_log
        .filter(m::subscription_id.eq(id))
        .filter(m::movement_type.eq(MrrMovementType::NewBusiness))
        .select((m::applies_to, m::invoice_id))
        .load::<(NaiveDate, Option<uuid::Uuid>)>(&mut env.conn().await)
        .await
        .unwrap()
        .into_iter()
        .map(|(on, invoice)| (on, invoice.is_some()))
        .collect()
}

/// A subscription the lifecycle starts on its date sends its one `Activated` webhook then.
#[tokio::test]
async fn a_subscription_starting_on_its_date_sends_activated_once() {
    let env = env().await;
    let version = plan(&env).await;
    let id = lifecycle_activated(&env, version).await;
    assert_eq!(activated_webhooks(&env, id).await, 0);

    env.run_until(day(2024, 1, 2)).await;
    assert_eq!(
        env.get_subscription(id).await.status,
        SubscriptionStatusEnum::Active
    );
    assert_eq!(activated_webhooks(&env, id).await, 1);
    assert_eq!(
        new_business(&env, id).await,
        vec![(day(2024, 1, 1), true)],
        "booked by its first invoice"
    );

    env.run_until(day(2024, 2, 2)).await;
    assert_eq!(
        activated_webhooks(&env, id).await,
        1,
        "a renewal is no start"
    );
}

/// A subscription created on its start date sends its one `Activated` webhook at creation, as one
/// starting later sends it at its start.
#[tokio::test]
async fn a_subscription_started_at_creation_sends_activated_once() {
    let env = env().await;
    let version = plan(&env).await;
    env.set_now(at(2024, 1, 1));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    assert_eq!(
        env.get_subscription(id).await.status,
        SubscriptionStatusEnum::Active
    );
    assert_eq!(activated_webhooks(&env, id).await, 1);

    env.run_until(day(2024, 2, 2)).await;
    assert_eq!(
        activated_webhooks(&env, id).await,
        1,
        "a renewal is no start"
    );
}

/// A paid trial activated before its start date is billed at once and stays pending until that
/// date, when the lifecycle starts it and sends its `Activated` webhook. Its New Business is booked
/// once, by the invoice of its first period, dated on its start.
/// Rules: R-219
#[tokio::test]
async fn a_paid_trial_activated_before_its_start_date_starts_on_that_date() {
    let env = env().await;
    env.set_now(
        day(2023, 12, 20)
            .utc_and_hms_opt(9, 0, 0)
            .unwrap()
            .and_utc(),
    );
    let id = subscription()
        .plan_version(PLAN_VERSION_PAID_TRIAL_ID)
        .start_date(day(2024, 1, 1))
        .manual()
        .trial(meteroid_domain::trials::TrialRequest::Custom {
            length: meteroid_domain::trials::TrialLength::Days(7),
            free: None,
            trial_plan: Some(None),
            at_end: None,
            without_card: None,
        })
        .no_auto_charge()
        .create(env.services())
        .await;

    env.services()
        .activate_subscription_manual(TENANT_ID, id)
        .await
        .expect("activated");
    let paid = env.get_subscription(id).await;
    assert_eq!(
        (paid.status.clone(), paid.current_period_end),
        (
            SubscriptionStatusEnum::PendingActivation,
            Some(day(2024, 2, 1))
        ),
        "pending until its date, holding the month it paid for, not the trial's week"
    );
    assert_eq!(totals(&env, id).await, vec![9_900]);
    assert_eq!(new_business(&env, id).await, vec![(day(2024, 1, 1), true)]);
    assert_eq!(activated_webhooks(&env, id).await, 0);

    env.run_until(day(2024, 1, 2)).await;
    assert_eq!(
        env.get_subscription(id).await.status,
        SubscriptionStatusEnum::TrialActive
    );
    assert_eq!(totals(&env, id).await, vec![9_900]);
    assert_eq!(new_business(&env, id).await, vec![(day(2024, 1, 1), true)]);
    assert_eq!(activated_webhooks(&env, id).await, 1);

    env.run_until(day(2024, 1, 10)).await;
    assert_eq!(
        env.get_subscription(id).await.status,
        SubscriptionStatusEnum::Active,
        "the trial ended on January 8"
    );
    assert_eq!(new_business(&env, id).await, vec![(day(2024, 1, 1), true)]);
    assert_eq!(
        activated_webhooks(&env, id).await,
        1,
        "a trial's end is no start"
    );
}

/// The replay's entry points rewrite a sandbox's past only.
#[tokio::test]
async fn replay_entry_points_refuse_a_tenant_that_is_not_a_sandbox() {
    use common_domain::actor::Actor;
    use meteroid_domain::coupons::{CouponDiscount, CouponNew};
    use meteroid_domain::enums::SubscriptionActivationCondition;
    use meteroid_domain::{CreateSubscription, SubscriptionNew};
    use meteroid_store::services::InvoiceDelivery;
    use meteroid_store::services::sandbox_replay::SandboxReplayInterface;

    let env = env().await;
    let services = env.services();
    let at = Utc::now() - Duration::days(30);
    let refused = |result: Result<(), String>| {
        let error = result.expect_err("refused outside a sandbox");
        assert!(error.contains("only a sandbox"), "{error}");
    };
    let subscription = CreateSubscription {
        currency: None,
        portal: None,
        option: None,
        subscription: SubscriptionNew {
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_USAGE_ID,
            net_terms: None,
            invoice_memo: None,
            start_date: at.utc_day(),
            end_date: None,
            billing_start_date: None,
            activation_condition: SubscriptionActivationCondition::OnStart,
            offer: Default::default(),
            trial: Default::default(),
            billing_day_anchor: None,
            payment_methods_config: None,
            auto_advance_invoices: true,
            charge_automatically: false,
            purchase_order: None,
            backdate_invoices: true,
            skip_checkout_session: false,
            skip_past_invoices: false,
            resource_id: None,
            custom_properties: serde_json::Value::Null,
            external_id: None,
        },
        price_components: None,
        add_ons: None,
        coupons: None,
        entitlements: vec![],
        minimum_override: None,
        drop_minimum: false,
        phases: None,
        term: Default::default(),
    };
    refused(
        services
            .insert_subscription_started_at(
                Actor::System,
                subscription,
                TENANT_ID,
                at,
                InvoiceDelivery::Suppressed,
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:?}")),
    );
    refused(
        services
            .charge_invoice_at(
                TENANT_ID,
                common_domain::ids::InvoiceId::new(),
                CUST_UBER_PAYMENT_METHOD_ID,
                at,
                InvoiceDelivery::Suppressed,
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:?}")),
    );
    refused(
        services
            .redeem_coupon_credit_code_at(TENANT_ID, CUST_UBER_ID, "LAUNCH", at)
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:?}")),
    );
    refused(
        services
            .replay_automatic_top_up_at(
                TENANT_ID,
                common_domain::ids::WalletId::new(),
                1_000,
                at,
                InvoiceDelivery::Suppressed,
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:?}")),
    );
    refused(
        services
            .create_coupon_at(
                Actor::System,
                CouponNew {
                    code: "LAUNCH".to_owned(),
                    description: "Launch".to_owned(),
                    tenant_id: TENANT_ID,
                    terms: CouponDiscount::Credit {
                        currency: "EUR".to_owned(),
                        amount: Decimal::from(10),
                        expires_in_days: None,
                        scope: Default::default(),
                    }
                    .into(),
                    expires_at: None,
                    redemption_limit: None,
                    recurring_value: None,
                    reusable: false,
                    plan_ids: vec![],
                },
                at,
            )
            .await
            .map(|_| ())
            .map_err(|e| format!("{e:?}")),
    );
}
