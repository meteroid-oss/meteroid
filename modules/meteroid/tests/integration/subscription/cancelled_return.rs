//! A product line whose journey takes cancelled customers back starts a customer whose
//! subscription was cancelled on its free sign-up plan, once the subscription ended.
use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use diesel::{ExpressionMethods, JoinOnDsl, QueryDsl};
use diesel_models::enums::{BillingPeriodEnum as DieselBillingPeriodEnum, SubscriptionStatusEnum};
use diesel_models::run::RunQueryDsl;
use meteroid_domain::outbox_event::{OutboxEvent, SubscriptionOrigin};
use meteroid_domain::pgmq::PgmqQueue;
use meteroid_domain::product_family_journeys::ProductFamilyJourney;
use meteroid_store::repositories::ProductFamilyJourneysInterface;
use meteroid_store::repositories::pgmq::PgmqInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{TestEnv, subscription, test_env};
use common_domain::timezone::UtcDay;

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// A free plan of the product line, the sign-up plan; cancelled customers return to it when
/// `returns_cancelled`.
async fn free_signup_plan(env: &TestEnv, returns_cancelled: bool) -> PlanId {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    PlanSeed::new(plan, "Free", version)
        .free()
        .seed(&mut env.conn().await)
        .await
        .expect("a free plan");
    env.store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                signup_plan_id: Some(plan),
                returns_cancelled,
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
        .expect("the journey");
    plan
}

async fn cancel(env: &TestEnv, sub: SubscriptionId, effective_at: CancellationEffectiveAt) {
    env.services()
        .cancel_subscription(Actor::System, sub, TENANT_ID, None, effective_at)
        .await
        .expect("cancel");
}

/// The customer's subscriptions, oldest first, with their plan and status.
async fn subscriptions_of_uber(
    env: &TestEnv,
) -> Vec<(SubscriptionId, PlanId, SubscriptionStatusEnum)> {
    use diesel_models::schema::plan_version::dsl as pv;
    use diesel_models::schema::subscription::dsl as s;
    s::subscription
        .inner_join(pv::plan_version.on(pv::id.eq(s::plan_version_id)))
        .filter(s::tenant_id.eq(TENANT_ID))
        .filter(s::customer_id.eq(CUST_UBER_ID))
        .order(s::created_at.asc())
        .select((s::id, pv::plan_id, s::status))
        .load(&mut env.conn().await)
        .await
        .expect("subscriptions")
}

async fn created_origins(env: &TestEnv) -> Vec<Option<SubscriptionOrigin>> {
    env.store()
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(200),
            MessageReadVtSec(0),
        )
        .await
        .expect("read webhook_out queue")
        .into_iter()
        .filter_map(|m| m.message)
        .filter_map(|m| serde_json::from_value::<OutboxEvent>(m.0).ok())
        .filter_map(|event| match event {
            OutboxEvent::SubscriptionCreated(created) => Some(created.origin),
            _ => None,
        })
        .collect()
}

/// A paid subscription cancelled at the period's end leaves its customer on the free plan from
/// that day; cancelling the free plan itself then leaves it on none.
#[rstest::rstest]
#[tokio::test]
async fn a_cancelled_customer_returns_to_the_free_signup_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;
    // Turned on before the cancellation: only those cancelled since return.
    env.set_now(day(2024, 1, 1).utc_and_hms_opt(10, 0, 0).unwrap().and_utc());
    let free = free_signup_plan(&env, true).await;
    let paid = subscription()
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .no_auto_charge()
        .create(env.services())
        .await;
    env.run_outbox_and_orchestration().await;
    assert_eq!(
        env.services()
            .cancel_returns_to(TENANT_ID, subscriptions_of_uber(&env).await[0].1)
            .await
            .expect("where a cancellation returns"),
        Some("Free".to_owned())
    );

    env.run_until(day(2024, 1, 15)).await;
    cancel(&env, paid, CancellationEffectiveAt::EndOfBillingPeriod).await;
    env.run_until(day(2024, 1, 30)).await;
    assert!(
        subscriptions_of_uber(&env).await.len() == 1,
        "nothing starts before the subscription ends"
    );

    env.run_until(day(2024, 2, 2)).await;
    let subs = subscriptions_of_uber(&env).await;
    assert_eq!(subs.len(), 2, "{subs:?}");
    assert_eq!(subs[0].2, SubscriptionStatusEnum::Cancelled);
    let (returned, plan, status) = subs[1].clone();
    assert_eq!(plan, free);
    assert_eq!(status, SubscriptionStatusEnum::Active);
    assert!(
        created_origins(&env)
            .await
            .contains(&Some(SubscriptionOrigin::CancelledReturn))
    );
    assert_eq!(
        env.services()
            .cancel_returns_to(TENANT_ID, free)
            .await
            .expect("where a cancellation returns"),
        None,
        "the free plan's own cancellation returns nowhere"
    );

    cancel(
        &env,
        returned,
        CancellationEffectiveAt::Date(day(2024, 2, 2)),
    )
    .await;
    env.run_until(day(2024, 2, 5)).await;
    let subs = subscriptions_of_uber(&env).await;
    assert_eq!(subs.len(), 2, "no second return: {subs:?}");
    assert_eq!(subs[1].2, SubscriptionStatusEnum::Cancelled);
}

/// Off, a cancelled customer stays on no plan.
#[rstest::rstest]
#[tokio::test]
async fn off_a_cancelled_customer_stays_on_no_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;
    free_signup_plan(&env, false).await;
    env.set_now(day(2024, 1, 1).utc_and_hms_opt(10, 0, 0).unwrap().and_utc());
    let paid = subscription()
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .no_auto_charge()
        .create(env.services())
        .await;
    cancel(&env, paid, CancellationEffectiveAt::Date(day(2024, 1, 10))).await;
    env.run_until(day(2024, 1, 12)).await;
    let subs = subscriptions_of_uber(&env).await;
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_eq!(subs[0].2, SubscriptionStatusEnum::Cancelled);
}

/// Only a free sign-up plan takes cancelled customers back: one that charges is refused.
#[rstest::rstest]
#[tokio::test]
async fn a_paid_signup_plan_takes_no_cancelled_customer_back(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    PlanSeed::new(plan, "Starter", version)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(10),
        )])
        .trial(14, plan, true)
        .seed(&mut env.conn().await)
        .await
        .expect("a plan with a trial");
    let refused = env
        .store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                signup_plan_id: Some(plan),
                returns_cancelled: true,
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
        .expect_err("a paid plan takes no one back");
    assert!(format!("{refused:?}").contains("Only a free sign-up plan"));
}
