//! Trial offers: a catalog offer's trial named at creation sets the subscription's trial and
//! writes its end (R-153). Starter is 29.00 + Seats 10.00 a month in advance.

use common_domain::actor::Actor;
use common_domain::ids::OfferId;
use meteroid_domain::offers::{OfferNew, OfferPatch, OfferTrial, StartOfferChange};
use meteroid_domain::trials::{TrialEligibility, TrialEndAction, TrialWithoutCard};
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use meteroid_testkit::schedules::ScheduleFixtures;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day, documents, seed_annual_platform};
use common_domain::timezone::UtcDay;

/// Two weeks free, a card asked, without one awaiting payment.
fn two_weeks(end_action: TrialEndAction) -> OfferTrial {
    OfferTrial {
        days: 14,
        free: true,
        trial_plan_id: None,
        card_required: true,
        end_action,
        without_card: TrialWithoutCard::AwaitPayment,
    }
}

/// A catalog offer giving `trial` only.
async fn trial_offer(
    env: &TestEnv,
    name: &str,
    trial: OfferTrial,
    eligibility: TrialEligibility,
) -> OfferId {
    env.services()
        .create_offer(
            TENANT_ID,
            OfferNew {
                name: name.to_string(),
                description: None,
                trial: Some(trial),
                grants: vec![],
                eligibility,
            },
        )
        .await
        .expect("an offer")
        .id
}

async fn offer(
    env: &TestEnv,
    end_action: TrialEndAction,
    eligibility: TrialEligibility,
) -> OfferId {
    trial_offer(env, "Two weeks free", two_weeks(end_action), eligibility).await
}

/// The offer's trial edited, for subscriptions to come.
async fn edit_trial(env: &TestEnv, id: OfferId, trial: OfferTrial) {
    env.services()
        .update_offer(
            TENANT_ID,
            id,
            OfferPatch {
                trial: Some(Some(trial)),
                ..OfferPatch::default()
            },
        )
        .await
        .expect("the offer edited");
}

async fn starter_start_offer(env: &TestEnv, offer: OfferId) {
    env.services()
        .set_plan_start_offer(
            Actor::System,
            TENANT_ID,
            PLAN_STARTER_ID,
            StartOfferChange::Catalog(offer),
        )
        .await
        .expect("Starter's trial");
}

async fn redeem(
    env: &TestEnv,
    offer: common_domain::ids::OfferId,
) -> meteroid_domain::StoreResult<meteroid_domain::CreatedSubscription> {
    env.services()
        .insert_subscription(
            Actor::System,
            subscription()
                .plan_version(PLAN_VERSION_STARTER_ID)
                .start_date(day(1, 1))
                .on_start()
                .trial_offer(offer)
                .request(),
            TENANT_ID,
        )
        .await
}

/// Two weeks free, then billed from January 15. Once the customer had a trial on the plan, an
/// offer given once per plan is refused; one given once per offer is given once.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn a_free_trial_offer_bills_from_its_end_once_per_customer(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let by_offer = offer(&env, TrialEndAction::Convert, TrialEligibility::Offer).await;
    let by_plan = offer(&env, TrialEndAction::Convert, TrialEligibility::Plan).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(by_plan)
        .create(env.services())
        .await;
    let again = redeem(&env, by_plan).await;
    assert!(format!("{:?}", again.expect_err("plan redeemed")).contains("already had"));
    redeem(&env, by_offer).await.expect("the offer, once");
    let again = redeem(&env, by_offer).await;
    assert!(format!("{:?}", again.expect_err("offer redeemed")).contains("already had"));

    env.run_until(day(2, 16)).await;
    assert_eq!(
        documents(&env, sub_id)
            .await
            .into_iter()
            .filter(|line| !line.ends_with(" 0"))
            .collect::<Vec<_>>(),
        vec![
            "Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 2900",
            "Recurring 2024-01-15: Seats 2024-01-15..2024-02-15 1000",
            "Recurring 2024-02-15: Platform Fee 2024-02-15..2024-03-15 2900",
            "Recurring 2024-02-15: Seats 2024-02-15..2024-03-15 1000",
        ]
    );
}

/// The subscription starts paying with its trial's conversion: the store writes a second
/// ACTIVATED on January 15, marked with the outcome, which analytics counts from. A trial ending
/// with the subscription writes none.
#[rstest]
#[tokio::test]
async fn a_trials_conversion_is_the_subscriptions_paying_start(#[future] test_env: TestEnv) {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::enums::SubscriptionEventType;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::subscription_event::dsl as e;

    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let converts = offer(&env, TrialEndAction::Convert, TrialEligibility::Offer).await;
    let ends = offer(&env, TrialEndAction::Cancel, TrialEligibility::Offer).await;
    let converted = redeem(&env, converts).await.expect("a converting trial").id;
    let lost = redeem(&env, ends).await.expect("a cancelling trial").id;
    env.run_until(day(2, 16)).await;

    let activations = |id: common_domain::ids::SubscriptionId| {
        let env = &env;
        async move {
            e::subscription_event
                .filter(e::subscription_id.eq(id))
                .filter(e::event_type.eq(SubscriptionEventType::Activated))
                .order((e::applies_to, e::created_at))
                .select((e::applies_to, e::details))
                .load::<(chrono::NaiveDate, Option<serde_json::Value>)>(&mut env.conn().await)
                .await
                .expect("activations")
                .into_iter()
                .map(|(on, details)| {
                    let outcome = details.and_then(|d| {
                        d.get("trial_outcome")
                            .and_then(|o| o.as_str().map(str::to_owned))
                    });
                    (on, outcome)
                })
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        activations(converted).await,
        vec![
            (day(1, 1), None),
            (day(1, 15), Some("CONVERTED".to_owned()))
        ]
    );
    assert_eq!(activations(lost).await, vec![(day(1, 1), None)]);
}

/// A trial cancelling at its end bills nothing and completes on January 15: its end date, no term.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn a_trial_offer_cancelling_ends_with_its_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let ends = offer(&env, TrialEndAction::Cancel, TrialEligibility::Offer).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(ends)
        .create(env.services())
        .await;
    env.run_until(day(2, 16)).await;
    assert!(
        documents(&env, sub_id)
            .await
            .iter()
            .all(|line| line.ends_with(" 0")),
        "{:?}",
        documents(&env, sub_id).await
    );
    assert_eq!(
        env.get_subscription(sub_id).await.status,
        diesel_models::enums::SubscriptionStatusEnum::Completed
    );
}

/// A trial cancelling at its end keeps that ending from a contract term written over it (an
/// auto-renewing term ending on the trial's end); an operator clearing the end date makes the trial
/// go on, converted on January 15.
/// Rules: R-153, R-152, R-140
#[rstest]
#[tokio::test]
async fn a_cancelling_trial_keeps_its_ending_from_a_term_not_from_an_operator(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::subscription_phases::SubscriptionTermInput;
    use meteroid_domain::trials::TrialOutcome;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let ends = offer(&env, TrialEndAction::Cancel, TrialEligibility::None).await;
    let termed = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(ends)
        .create(env.services())
        .await;
    let cleared = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(ends)
        .create(env.services())
        .await;
    env.set_now(at(1, 5, 12));
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            termed,
            SubscriptionTermInput {
                term_end: day(1, 15),
                auto_renew: true,
                renewal_months: 1,
                uplift_percent: None,
                notice_days: 0,
                cancellation: None,
            },
        )
        .await
        .expect("a renewing term from the trial's end");
    assert_eq!(
        env.get_subscription(termed).await.end_date,
        Some(day(1, 15))
    );
    env.services()
        .change_subscription_end_date(Actor::System, TENANT_ID, cleared, None)
        .await
        .expect("the end date cleared");
    assert_eq!(env.get_subscription(cleared).await.end_date, None);

    env.run_until(day(1, 17)).await;
    assert_eq!(
        env.get_subscription(termed).await.status,
        diesel_models::enums::SubscriptionStatusEnum::Completed
    );
    assert_eq!(
        trial_of(&env, cleared).await.outcome,
        Some(TrialOutcome::Converted)
    );
    assert_eq!(
        env.get_subscription(cleared).await.status,
        diesel_models::enums::SubscriptionStatusEnum::Active
    );
}

/// An operator clearing a cancelling trial's end date makes the trial go on; a term set after does
/// not bring its ending back: converted on January 15, the subscription stays Active.
/// Rules: R-153, R-152, R-140
#[rstest]
#[tokio::test]
async fn a_term_after_an_operator_cleared_a_cancelling_trial_keeps_it_going(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::subscription_phases::SubscriptionTermInput;
    use meteroid_domain::trials::TrialOutcome;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let ends = offer(&env, TrialEndAction::Cancel, TrialEligibility::None).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(ends)
        .create(env.services())
        .await;
    env.set_now(at(1, 5, 12));
    env.services()
        .change_subscription_end_date(Actor::System, TENANT_ID, sub_id, None)
        .await
        .expect("the end date cleared");
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            sub_id,
            SubscriptionTermInput {
                term_end: day(1, 15),
                auto_renew: true,
                renewal_months: 1,
                uplift_percent: None,
                notice_days: 0,
                cancellation: None,
            },
        )
        .await
        .expect("a renewing term");
    assert_eq!(
        env.get_subscription(sub_id).await.end_date,
        None,
        "the trial's ending stays cleared"
    );

    env.run_until(day(1, 17)).await;
    assert_eq!(
        trial_of(&env, sub_id).await.outcome,
        Some(TrialOutcome::Converted)
    );
    assert_eq!(
        env.get_subscription(sub_id).await.status,
        diesel_models::enums::SubscriptionStatusEnum::Active
    );
}

/// A trial given before the upgrade names no offer; the migration links it, and its redemption,
/// to its plan's trial offer (B16): with that offer given once per offer, the customer's next
/// subscription on the plan gets no trial again.
/// Rules: R-159
#[rstest]
#[tokio::test]
async fn a_trial_given_before_the_upgrade_counts_once_per_offer(#[future] test_env: TestEnv) {
    use common_domain::ids::BaseId;
    use diesel_async::SimpleAsyncConnection;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let before = offer(&env, TrialEndAction::Convert, TrialEligibility::None).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(before)
        .create(env.services())
        .await;
    let (sub, plan, tenant) = (
        sub_id.as_uuid(),
        PLAN_STARTER_ID.as_uuid(),
        TENANT_ID.as_uuid(),
    );
    let up = meteroid_testkit::release::migration_part(
        include_str!("../../../migrations/diesel/2026-11-29-191852_subscription_lifecycle/up.sql"),
        "subscription_phases_and_trials",
    );
    let start = up
        .find("-- A trial before is its plan")
        .expect("the redemptions' backfill");
    let end = up[start..]
        .find("AND t.trial_offer_id IS NULL;")
        .map(|at| start + at + "AND t.trial_offer_id IS NULL;".len())
        .expect("its end");
    let backfill = &up[start..end];
    // As the release finds it: no redemption, no offer named, the plan's trial an offer of its id.
    let seeded = format!(
        "DELETE FROM trial_redemption;
         UPDATE subscription_trial SET trial_offer_id = NULL;
         INSERT INTO trial_offer (id, tenant_id, name, duration_days, free, created_at, updated_at)
         VALUES (md5(QQplan-trial:QQ || QQ{plan}QQ)::uuid, QQ{tenant}QQ, QQStarter trialQQ, 14, true,
                 now(), now());
         CREATE TEMP TABLE moved_trial AS
         SELECT p.id AS plan_id, p.tenant_id, md5(QQplan-trial:QQ || p.id::text)::uuid AS offer_id
         FROM plan p WHERE p.id = QQ{plan}QQ;
         CREATE TEMP TABLE trial_start_version AS
         SELECT DISTINCT ON (w.subscription_id) w.subscription_id, w.plan_version_id
         FROM subscription_plan_window w
         ORDER BY w.subscription_id, w.from_date, w.id;
         {backfill}
         DO $$ BEGIN
             IF (SELECT count(*) FROM trial_redemption r JOIN subscription_trial t
                     ON t.subscription_id = r.subscription_id
                 WHERE r.subscription_id = QQ{sub}QQ
                   AND r.trial_offer_id = md5(QQplan-trial:QQ || QQ{plan}QQ)::uuid
                   AND t.trial_offer_id = r.trial_offer_id) <> 1 THEN
                 RAISE EXCEPTION QQthe trial is not linked to its plan offerQQ;
             END IF;
         END $$;
         UPDATE trial_offer SET eligibility_scope = QQOFFERQQ
         WHERE id = md5(QQplan-trial:QQ || QQ{plan}QQ)::uuid;
         UPDATE plan SET trial_offer_id = md5(QQplan-trial:QQ || QQ{plan}QQ)::uuid
         WHERE id = QQ{plan}QQ;"
    )
    .replace("QQ", "'");
    env.conn()
        .await
        .batch_execute(&seeded)
        .await
        .expect("the release backfill replayed");

    let again = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .create(env.services())
        .await;
    assert!(
        env.services()
            .subscription_trial(TENANT_ID, again)
            .await
            .expect("its trial read")
            .is_none(),
        "the plan's trial was given before the upgrade"
    );
}

/// A trial falling back to the annual plan switches to it on January 15: 290.00 a year from then.
/// Rules: R-153, R-150
#[rstest]
#[tokio::test]
async fn a_trial_offer_falling_back_switches_plan_at_its_end(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let (annual, _) = seed_annual_platform(&env).await;
    let falls_back = offer(
        &env,
        TrialEndAction::Fallback {
            plan_version_id: annual,
            option: None,
        },
        TrialEligibility::Offer,
    )
    .await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(falls_back)
        .create(env.services())
        .await;
    env.run_until(day(1, 16)).await;
    assert_eq!(
        documents(&env, sub_id)
            .await
            .into_iter()
            .filter(|line| !line.ends_with(" 0"))
            .collect::<Vec<_>>(),
        vec!["Recurring 2024-01-15: Platform Fee 2024-01-15..2025-01-15 29000"]
    );
    assert_eq!(env.get_subscription(sub_id).await.plan_version_id, annual);
}

/// "Pro" sold Monthly at 20.00 or Annual at 200.00, in EUR.
async fn pro_monthly_or_annual(env: &TestEnv) -> common_domain::ids::PlanVersionId {
    use crate::data::plans::{PlanSeed, SeedComp, SeedPrice};
    use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum as Cadence;
    use meteroid_domain::prices::Pricing;
    use rust_decimal_macros::dec;
    let version = PlanVersionId::new();
    let rate = |cadence: Cadence, rate| SeedPrice {
        id: PriceId::new(),
        cadence,
        pricing: Pricing::Rate { rate },
    };
    let mut platform = SeedComp::rate(
        PriceComponentId::new(),
        "Platform",
        PRODUCT_PLATFORM_FEE_ID,
        PriceId::new(),
        Cadence::Monthly,
        dec!(20),
    );
    platform.prices = vec![
        rate(Cadence::Monthly, dec!(20)),
        rate(Cadence::Annual, dec!(200)),
    ];
    PlanSeed::new(PlanId::new(), "Pro", version)
        .options(&[("Monthly", Cadence::Monthly), ("Annual", Cadence::Annual)])
        .components(vec![platform])
        .seed(&mut env.conn().await)
        .await
        .expect("Pro");
    version
}

/// A trial falling back in an option it names switches to it: Annual, where a switch naming none
/// takes Monthly, as Starter bills monthly. An option the plan lacks is refused on save.
/// Rules: R-153, R-150
#[rstest]
#[tokio::test]
async fn a_trial_falling_back_in_an_option_switches_to_it(#[future] test_env: TestEnv) {
    use meteroid_domain::errors::StoreError;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let pro = pro_monthly_or_annual(&env).await;
    let fallback = |option: &str| TrialEndAction::Fallback {
        plan_version_id: pro,
        option: Some(option.to_string()),
    };

    let refused = env
        .services()
        .create_offer(
            TENANT_ID,
            OfferNew {
                name: "Two weeks, then weekly".to_string(),
                description: None,
                trial: Some(two_weeks(fallback("weekly"))),
                grants: vec![],
                eligibility: TrialEligibility::None,
            },
        )
        .await
        .expect_err("Pro has no Weekly");
    assert!(
        matches!(refused.current_context(), StoreError::InvalidArgument(message) if message.contains("weekly")),
        "{refused:?}"
    );

    let falls_back = offer(&env, fallback(" Annual"), TrialEligibility::None).await;
    let stored = env
        .services()
        .find_offer(TENANT_ID, falls_back)
        .await
        .expect("the offer");
    assert_eq!(
        stored.trial.map(|trial| trial.end_action),
        Some(fallback("annual")),
        "kept as the option editor writes it"
    );
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(falls_back)
        .create(env.services())
        .await;
    env.run_until(day(1, 16)).await;
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("details");
    assert_eq!(details.subscription.plan_version_id, pro);
    assert_eq!(
        details.plan_option.map(|option| option.alias).as_deref(),
        Some("annual")
    );
    assert!(
        documents(&env, sub_id)
            .await
            .iter()
            .any(|line| line.starts_with("Recurring 2024-01-15:")
                && line.contains("2024-01-15..2025-01-15 20000")),
        "a year of Pro from the trial's end"
    );
}

/// "Global": a platform fee of 10.00 a month in EUR, 11.00 in USD.
async fn sold_in_eur_and_usd(env: &TestEnv) -> common_domain::ids::PlanId {
    use crate::data::plans::{PlanSeed, SeedComp, default_option_id};
    use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum as Cadence;
    use diesel_models::plan_component_prices::PlanComponentPriceRowNew;
    use diesel_models::prices::PriceRowNew;
    use meteroid_domain::prices::Pricing;
    use rust_decimal_macros::dec;
    let (plan, version, component) = (PlanId::new(), PlanVersionId::new(), PriceComponentId::new());
    let mut conn = env.conn().await;
    PlanSeed::new(plan, "Global", version)
        .components(vec![SeedComp::rate(
            component,
            "Platform",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            Cadence::Monthly,
            dec!(10),
        )])
        .seed(&mut conn)
        .await
        .expect("Global");
    let usd = PriceId::new();
    PriceRowNew {
        id: usd,
        product_id: PRODUCT_PLATFORM_FEE_ID,
        cadence: Cadence::Monthly,
        currency: "USD".to_string(),
        pricing: serde_json::to_value(Pricing::Rate { rate: dec!(11) }).expect("pricing"),
        tenant_id: TENANT_ID,
        catalog: true,
        credit_unit_id: None,
        credit_unit_rate: None,
    }
    .insert(&mut conn)
    .await
    .expect("its USD price");
    PlanComponentPriceRowNew::insert_batch(
        &mut conn,
        &[PlanComponentPriceRowNew {
            plan_component_id: component,
            price_id: usd,
            option_id: default_option_id(version),
        }],
    )
    .await
    .expect("its USD cell");
    plan
}

/// A plan's trial switches in an option sold in every currency the plan is sold in: Pro's
/// Annual, sold in EUR only, is refused as the trial of a plan also sold in USD.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn a_trial_switch_option_is_sold_in_every_currency_of_its_plan(#[future] test_env: TestEnv) {
    use meteroid_domain::errors::StoreError;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let pro = pro_monthly_or_annual(&env).await;
    let global = sold_in_eur_and_usd(&env).await;
    let falls_back = offer(
        &env,
        TrialEndAction::Fallback {
            plan_version_id: pro,
            option: Some("annual".to_string()),
        },
        TrialEligibility::None,
    )
    .await;
    let refused = env
        .services()
        .set_plan_start_offer(
            Actor::System,
            TENANT_ID,
            global,
            StartOfferChange::Catalog(falls_back),
        )
        .await
        .expect_err("Annual is not sold in USD");
    assert!(
        matches!(
            refused.current_context(),
            StoreError::InvalidArgument(message)
                if message == "Annual of Pro is not sold in USD, which Global is sold in"
        ),
        "{refused:?}"
    );
}

/// A trial of its own naming its switch's option reads it back as written on the trial's end,
/// with no offer to read it from.
/// Rules: R-153, R-150
#[rstest]
#[tokio::test]
async fn a_trial_of_its_own_reads_back_its_switch_option(#[future] test_env: TestEnv) {
    use meteroid_domain::trials::{TrialEnd, TrialLength, TrialRequest};
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let pro = pro_monthly_or_annual(&env).await;
    let annual = TrialEndAction::Fallback {
        plan_version_id: pro,
        option: Some("annual".to_string()),
    };
    let sub = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial(TrialRequest::Custom {
            length: TrialLength::Days(14),
            free: Some(true),
            trial_plan: None,
            at_end: Some(annual.clone()),
            without_card: None,
        })
        .create(env.services())
        .await;
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details");
    let switch = details
        .pending_events
        .iter()
        .find(|event| event.new_plan_version_id == Some(pro))
        .expect("the switch on the trial's end");
    assert_eq!(switch.new_plan_option.as_deref(), Some("annual"));
    assert_eq!(
        meteroid_domain::trials::recorded_end_action(
            TrialEnd::Fallback,
            switch.scheduled_date,
            &details.pending_events,
            None,
        ),
        annual
    );
}

fn starter_platform_at(
    price: rust_decimal::Decimal,
) -> meteroid_domain::subscription_phases::PhaseComponent {
    meteroid_domain::subscription_phases::PhaseComponent {
        plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
        price: Some(price),
        ..Default::default()
    }
}

/// Starter's template: 19.00 for its first three months, then 29.00. A later phase leaving the
/// intro price out bills the list price again, as a share of 1 of it.
/// Rules: R-154, R-146
#[rstest]
#[tokio::test]
async fn a_plan_template_prices_a_subscription_from_its_start(#[future] test_env: TestEnv) {
    use meteroid_domain::subscription_phases::PhaseTerms;
    use meteroid_domain::trial_offers::PlanPhaseTemplate;
    use rust_decimal_macros::dec;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let template = |list: Option<rust_decimal::Decimal>| {
        vec![
            PlanPhaseTemplate {
                offset_months: 0,
                label: Some("Intro".into()),
                terms: PhaseTerms {
                    components: vec![starter_platform_at(dec!(19.00))],
                    ..PhaseTerms::default()
                },
            },
            PlanPhaseTemplate {
                offset_months: 3,
                label: Some("List".into()),
                terms: PhaseTerms {
                    components: list.map(starter_platform_at).into_iter().collect(),
                    ..PhaseTerms::default()
                },
            },
        ]
    };
    env.services()
        .set_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID, template(None))
        .await
        .expect("a later phase back at list price");
    let stored = env
        .services()
        .list_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID)
        .await
        .expect("the template");
    assert_eq!(
        stored[1]
            .terms
            .components
            .iter()
            .map(|c| c.list_rate)
            .collect::<Vec<_>>(),
        vec![Some(rust_decimal::Decimal::ONE)]
    );
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            template(Some(dec!(29.00))),
        )
        .await
        .expect("an intro price");
    let request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    let (preview, _) = env
        .services()
        .preview_create_subscription(&request, TENANT_ID)
        .await
        .expect("a preview");
    let sub_id = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect("created")
        .id;
    env.run_until(day(4, 2)).await;
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    assert_eq!(
        preview.subtotal, invoices[0].subtotal,
        "the preview a checkout charges bills the template's start"
    );
    assert_eq!(
        documents(&env, sub_id)
            .await
            .into_iter()
            .filter(|line| line.contains("Platform Fee"))
            .collect::<Vec<_>>(),
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 1900",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 1900",
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 1900",
            "Recurring 2024-04-01: Platform Fee 2024-04-01..2024-05-01 2900",
        ]
    );
}

/// Editing a published version copies its template into the new draft, each phase pricing the
/// draft's own platform fee, so publishing the draft keeps the intro price.
/// Rules: R-154
#[rstest]
#[tokio::test]
async fn a_new_draft_keeps_its_versions_template(#[future] test_env: TestEnv) {
    use meteroid_domain::subscription_phases::PhaseTerms;
    use meteroid_domain::trial_offers::PlanPhaseTemplate;
    use meteroid_store::repositories::PlansInterface;
    use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;
    use rust_decimal_macros::dec;
    let env = test_env.await;
    let phase = |offset_months, price| PlanPhaseTemplate {
        offset_months,
        label: None,
        terms: PhaseTerms {
            components: vec![starter_platform_at(price)],
            ..PhaseTerms::default()
        },
    };
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![phase(0, dec!(19.00)), phase(3, dec!(29.00))],
        )
        .await
        .expect("an intro price");

    let draft = env
        .store()
        .copy_plan_version_to_draft(PLAN_VERSION_STARTER_ID, TENANT_ID)
        .await
        .expect("a draft");
    let platform = env
        .store()
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("the draft's components")
        .into_iter()
        .find(|component| component.name == "Platform Fee")
        .expect("the draft's platform fee")
        .id;
    assert_ne!(platform, COMP_STARTER_PLATFORM_FEE_ID);
    let template: Vec<_> = env
        .services()
        .list_plan_version_phases(TENANT_ID, draft.id)
        .await
        .expect("the draft's template")
        .into_iter()
        .map(|phase| {
            let component = &phase.terms.components[0];
            (
                phase.offset_months,
                component.plan_component,
                component.price,
            )
        })
        .collect();
    assert_eq!(
        template,
        vec![
            (0, Some(platform), Some(dec!(19.00))),
            (3, Some(platform), Some(dec!(29.00)))
        ]
    );
}

/// An accepted quote on Starter selling its platform fee alone, with `phases`, converted.
async fn converted_quote(
    env: &TestEnv,
    phases: Vec<meteroid_domain::trial_offers::PlanPhaseTemplate>,
) -> common_domain::ids::SubscriptionId {
    converted_quote_with(
        env,
        phases,
        Some(0),
        meteroid_domain::enums::SubscriptionFeeBillingPeriod::Monthly,
    )
    .await
}

async fn converted_quote_with(
    env: &TestEnv,
    phases: Vec<meteroid_domain::trial_offers::PlanPhaseTemplate>,
    trial_duration_days: Option<i32>,
    period: meteroid_domain::enums::SubscriptionFeeBillingPeriod,
) -> common_domain::ids::SubscriptionId {
    use meteroid_store::repositories::quotes::QuotesInterface;
    let quote_id = draft_quote(env, trial_duration_days, period).await;
    env.services()
        .set_quote_phases(TENANT_ID, quote_id, phases)
        .await
        .expect("the quote's phases");
    env.store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("published");
    let sent = env
        .services()
        .set_quote_phases(TENANT_ID, quote_id, vec![])
        .await;
    assert!(format!("{:?}", sent.expect_err("sent")).contains("draft"));
    env.store()
        .accept_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("accepted");
    let sub_id = env
        .services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;
    let late = env
        .services()
        .set_quote_phases(TENANT_ID, quote_id, vec![])
        .await;
    assert!(format!("{:?}", late.expect_err("converted")).contains("draft"));
    sub_id
}

/// A draft quote on Starter for Uber, selling its platform fee alone at 29.00 every `period`.
pub(super) async fn draft_quote(
    env: &TestEnv,
    trial_duration_days: Option<i32>,
    period: meteroid_domain::enums::SubscriptionFeeBillingPeriod,
) -> common_domain::ids::QuoteId {
    use common_domain::ids::{BaseId, QuoteId};
    use meteroid_domain::SubscriptionActivationCondition;
    use meteroid_domain::enums::QuoteStatusEnum;
    use meteroid_domain::quotes::{QuoteNew, QuotePriceComponentNew};
    use meteroid_domain::subscription_components::SubscriptionFee;
    use meteroid_store::repositories::quotes::QuotesInterface;
    let quote_id = QuoteId::new();
    env.store()
        .insert_quote_with_details(
            QuoteNew {
                id: quote_id,
                status: QuoteStatusEnum::Draft,
                tenant_id: TENANT_ID,
                customer_id: CUST_UBER_ID,
                plan_version_id: PLAN_VERSION_STARTER_ID,
                currency: "EUR".to_string(),
                quote_number: format!("Q-{}", quote_id.as_base62()),
                trial_duration_days,
                trial_free: None,
                trial_plan_id: None,
                trial_end_action: Default::default(),
                resource_id: None,
                billing_start_date: Some(day(1, 1)),
                billing_end_date: None,
                billing_day_anchor: None,
                activation_condition: SubscriptionActivationCondition::OnStart,
                valid_until: None,
                expires_at: None,
                internal_notes: None,
                cover_image: None,
                overview: None,
                terms_and_services: None,
                net_terms: 0,
                attachments: vec![],
                pdf_document_id: None,
                sharing_key: None,
                recipients: vec![meteroid_domain::quotes::RecipientDetails {
                    name: "Uber Buyer".to_string(),
                    email: "buyer@uber.example".to_string(),
                }],
                auto_advance_invoices: true,
                charge_automatically: false,
                invoice_memo: None,
                create_subscription_on_acceptance: false,
                payment_methods_config: None,
                custom_properties: serde_json::Value::Null,
                entitlements: vec![],
                owner_id: None,
                template_id: None,
                display_options: Default::default(),
                sections: vec![],
                signature_level: Default::default(),
                consent_text: None,
                countersigners: vec![],
                hubspot_deal_id: None,
                max_discount_percent: None,
                allow_questions: true,
                allow_change_requests: true,
                allow_decline: true,
                plan_option: None,
                offer: None,
            },
            vec![QuotePriceComponentNew {
                name: "Platform Fee".to_string(),
                quote_id,
                price_component_id: Some(COMP_STARTER_PLATFORM_FEE_ID),
                product_id: None,
                period,
                fee: SubscriptionFee::Rate {
                    rate: rust_decimal::Decimal::new(2900, 2),
                },
                is_override: false,
                price_id: None,
                example_usage_quantity: None,
                description: None,
                sort_order: 0,
                discount_percent: None,
                list_fee: None,
            }],
            vec![],
            vec![],
            vec![],
            None,
            None,
            Actor::System,
        )
        .await
        .expect("a quote");
    quote_id
}

fn platform_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .filter(|line| line.contains("Platform Fee"))
        .collect()
}

/// A quote's escalator, 10 % every two months twice: 29.00, then 31.90 from March, 35.09 from May.
/// Rules: R-155, R-154
#[rstest]
#[tokio::test]
async fn a_quote_escalator_bills_each_step(#[future] test_env: TestEnv) {
    use rust_decimal_macros::dec;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let phases = meteroid_domain::trial_offers::escalator(
        &[(COMP_STARTER_PLATFORM_FEE_ID, dec!(29.00))],
        dec!(10),
        2,
        2,
        Some(2),
        &[],
    );
    let sub_id = converted_quote(&env, phases).await;
    env.run_until(day(5, 2)).await;
    assert_eq!(
        platform_lines(documents(&env, sub_id).await),
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2900",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 2900",
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 3190",
            "Recurring 2024-04-01: Platform Fee 2024-04-01..2024-05-01 3190",
            "Recurring 2024-05-01: Platform Fee 2024-05-01..2024-06-01 3509",
        ]
    );
}

/// Two months free on a quote: nothing billed for January and February, 29.00 from March.
/// Rules: R-155
#[rstest]
#[tokio::test]
async fn a_quote_with_free_months_bills_from_their_end(#[future] test_env: TestEnv) {
    use rust_decimal_macros::dec;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let phases = meteroid_domain::trial_offers::free_months(
        &[(COMP_STARTER_PLATFORM_FEE_ID, dec!(29.00))],
        2,
    );
    let sub_id = converted_quote(&env, phases).await;
    env.run_until(day(3, 2)).await;
    assert_eq!(
        platform_lines(documents(&env, sub_id).await),
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 0",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 0",
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 2900",
        ]
    );
}

/// A quote's phases start on renewals of the fees they change: six months into a fee billed
/// yearly is refused when they are saved, and when the quote is sent.
/// Rules: R-155
#[rstest]
#[tokio::test]
async fn a_quote_phase_inside_a_yearly_period_is_refused(#[future] test_env: TestEnv) {
    use meteroid_domain::enums::SubscriptionFeeBillingPeriod;
    use rust_decimal_macros::dec;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let quote_id = draft_quote(&env, Some(0), SubscriptionFeeBillingPeriod::Annual).await;
    let refused = env
        .services()
        .set_quote_phases(
            TENANT_ID,
            quote_id,
            meteroid_domain::trial_offers::free_months(
                &[(COMP_STARTER_PLATFORM_FEE_ID, dec!(29.00))],
                6,
            ),
        )
        .await;
    let message = format!("{:?}", refused.expect_err("inside a year"));
    assert!(
        message.contains("billed every 12 months") && message.contains("6 months"),
        "{message}"
    );
    env.services()
        .set_quote_phases(
            TENANT_ID,
            quote_id,
            meteroid_domain::trial_offers::free_months(
                &[(COMP_STARTER_PLATFORM_FEE_ID, dec!(29.00))],
                12,
            ),
        )
        .await
        .expect("a year free is on its renewal");
}

/// A quote's two free months with a 14-day free trial count from the billing start the trial
/// moves: billed from January 15, free until March 15, 29.00 from then. The schedule it signs
/// names no day, as the months count from there.
/// Rules: R-155, R-153
#[rstest]
#[tokio::test]
async fn a_quote_ramp_counts_from_the_billing_start_after_its_trial(#[future] test_env: TestEnv) {
    use meteroid_domain::enums::SubscriptionFeeBillingPeriod;
    use rust_decimal_macros::dec;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let phases = meteroid_domain::trial_offers::free_months(
        &[(COMP_STARTER_PLATFORM_FEE_ID, dec!(29.00))],
        2,
    );
    let sub_id = converted_quote_with(
        &env,
        phases,
        Some(14),
        SubscriptionFeeBillingPeriod::Monthly,
    )
    .await;
    env.run_until(day(3, 16)).await;
    assert_eq!(
        platform_lines(documents(&env, sub_id).await)
            .into_iter()
            .filter(|line| !line.ends_with(" 0") || line.contains("2024-01-15"))
            .collect::<Vec<_>>(),
        vec![
            "Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 0",
            "Recurring 2024-03-15: Platform Fee 2024-03-15..2024-04-15 2900",
        ]
    );
}

/// Starter's trial, two weeks free without limit: every subscription created on it asking no trial
/// gets one, the same customer's second too; one asking for no trial bills from its start.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn a_plans_trial_offer_gives_every_subscription_its_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let plan_trial = offer(&env, TrialEndAction::Convert, TrialEligibility::None).await;
    starter_start_offer(&env, plan_trial).await;
    let starter = || {
        subscription()
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(day(1, 1))
            .on_start()
    };
    let first = starter().create(env.services()).await;
    let second = starter().create(env.services()).await;
    let untrialed = starter().no_trial().create(env.services()).await;
    env.run_until(day(1, 16)).await;
    let first_invoice = |lines: Vec<String>| {
        lines
            .into_iter()
            .find(|line| line.contains("Platform Fee") && !line.ends_with(" 0"))
    };
    for sub in [first, second] {
        assert_eq!(
            first_invoice(documents(&env, sub).await).as_deref(),
            Some("Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 2900")
        );
    }
    assert_eq!(
        first_invoice(documents(&env, untrialed).await).as_deref(),
        Some("Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2900")
    );
}

/// A reverse trial: two weeks of Pro on a Starter subscription, through the trial plan entitlements
/// resolve (ADR 0011 §3.9): Pro's feature is on during the trial and off after it. The trial plan is
/// the trial fact's: the offer edited since gives none, yet the running trial keeps Pro.
/// Rules: R-153, R-100
#[rstest]
#[tokio::test]
async fn a_reverse_trial_gives_the_offers_plan_and_only_it(#[future] test_env: TestEnv) {
    use common_domain::ids::{AliasOr, EntitlementEntityId};
    use meteroid_domain::entitlement_checks::CheckRequest;
    use meteroid_domain::entitlement_fold::GrantValue;
    use meteroid_domain::entitlements::{EntitlementNew, EntitlementSpec, FeatureKind, FeatureNew};
    use meteroid_domain::subscription_trial::EffectivePlanSource;
    use meteroid_store::repositories::entitlements::EntitlementsInterface;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let feature = env
        .store()
        .create_feature(
            Actor::System,
            FeatureNew {
                group: None,
                tenant_id: TENANT_ID,
                product_id: None,
                name: "Audit log".into(),
                code: "audit_log".into(),
                description: None,
                kind: FeatureKind::Boolean,
                unit: None,
                level_type_id: None,
                policy: None,
                default: None,
                custom_properties: serde_json::Value::Null,
            },
        )
        .await
        .expect("a feature no plan gives but Pro");
    env.store()
        .create_entitlement(
            &Actor::System,
            EntitlementNew {
                tenant_id: TENANT_ID,
                entity: EntitlementEntityId::Plan(PLAN_PRO_ID),
                resource_id: None,
                spec: EntitlementSpec::new(feature.id, GrantValue::Boolean(true)),
            },
        )
        .await
        .expect("Pro turns it on");
    let reverse = trial_offer(
        &env,
        "Two weeks of Pro",
        OfferTrial {
            trial_plan_id: Some(PLAN_PRO_ID),
            ..two_weeks(TrialEndAction::Convert)
        },
        TrialEligibility::None,
    )
    .await;
    let reversed = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(reverse)
        .create(env.services())
        .await;
    let enabled = |customer| {
        let env = &env;
        async move {
            env.store()
                .check_entitlement(
                    TENANT_ID,
                    customer,
                    AliasOr::Id(feature.id),
                    CheckRequest::default(),
                )
                .await
                .expect("checked")
                .allowed
        }
    };
    let effective = |sub| {
        let env = &env;
        async move {
            let mut conn = env.conn().await;
            env.services()
                .get_subscription_effective_plan(&mut conn, TENANT_ID, sub)
                .await
                .expect("the plan in effect")
        }
    };

    let pro = effective(reversed).await;
    assert_eq!(
        (pro.plan_id, pro.source),
        (PLAN_PRO_ID, EffectivePlanSource::TrialingPlan)
    );
    assert!(
        enabled(CUST_UBER_ID).await,
        "Pro's feature during the trial"
    );
    edit_trial(&env, reverse, two_weeks(TrialEndAction::Convert)).await;
    assert_eq!(
        effective(reversed).await.plan_id,
        PLAN_PRO_ID,
        "the running trial keeps the plan it started with"
    );

    env.run_until(day(1, 16)).await;
    assert_eq!(effective(reversed).await.plan_id, PLAN_STARTER_ID);
    assert!(!enabled(CUST_UBER_ID).await, "off once the trial ended");
}

/// An archived offer is no plan's trial any more: new subscriptions on the plan get none and are
/// still created.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn an_archived_offer_leaves_its_plans_without_a_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let plan_trial = offer(&env, TrialEndAction::Convert, TrialEligibility::None).await;
    starter_start_offer(&env, plan_trial).await;
    let plans = env
        .services()
        .archive_offer(TENANT_ID, plan_trial)
        .await
        .expect("archived");
    assert_eq!(plans, vec![PLAN_STARTER_ID]);
    let sub = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .create(env.services())
        .await;
    env.run_until(day(1, 2)).await;
    assert!(
        documents(&env, sub)
            .await
            .iter()
            .any(|line| line.ends_with("Platform Fee 2024-01-01..2024-02-01 2900")),
        "billed from its start"
    );
}

/// The trial a plan's screens and pricing page show, as Starter's overview and card read it.
async fn shown_trial(env: &TestEnv) -> (Option<(u32, bool)>, Option<u32>) {
    use meteroid_domain::pricing_pages::PricingPageRequest;
    use meteroid_store::repositories::{PlansInterface, PricingPagesInterface};
    let overview = env
        .store()
        .get_plan_overview(PLAN_STARTER_ID, TENANT_ID)
        .await
        .expect("Starter");
    let page = env
        .store()
        .pricing_page(TENANT_ID, PRODUCT_FAMILY_ID, PricingPageRequest::default())
        .await
        .expect("a pricing page");
    let card = page
        .cards
        .iter()
        .find(|card| card.plan_name == "Starter")
        .expect("Starter's card");
    (
        overview
            .trial
            .map(|trial| (trial.offer.duration_days, trial.offer.free)),
        card.trial_days,
    )
}

/// What the plan says it gives a new subscriber is the trial it gives, and an archived offer is no
/// longer shown.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn a_plans_trial_is_the_trial_its_screens_show(#[future] test_env: TestEnv) {
    use meteroid_store::repositories::PlansInterface;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    env.store()
        .set_self_serve_ladder(
            Actor::System,
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![PLAN_STARTER_ID],
            None,
        )
        .await
        .expect("a ladder");
    assert_eq!(shown_trial(&env).await, (None, None), "no trial yet");

    let plan_trial = offer(&env, TrialEndAction::Convert, TrialEligibility::None).await;
    starter_start_offer(&env, plan_trial).await;
    assert_eq!(shown_trial(&env).await, (Some((14, true)), Some(14)));
    assert_eq!(
        env.store()
            .plan_trial(TENANT_ID, PLAN_STARTER_ID)
            .await
            .expect("its trial")
            .map(|trial| trial.offer.id),
        Some(plan_trial)
    );

    env.services()
        .archive_offer(TENANT_ID, plan_trial)
        .await
        .expect("archived");
    assert_eq!(shown_trial(&env).await, (None, None), "none again");
}

/// A free trial extended by a week bills from its new end; ended early, it bills from today; an
/// offer edited gives its new length to redemptions to come only, the trials it started keep
/// theirs. Starter is 29.00 + Seats 10.00 a month in advance.
/// Rules: R-153
#[rstest]
#[tokio::test]
async fn a_trial_is_extended_or_ended_and_an_edited_offer_holds_for_what_comes(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::trials::{SubscriptionTrial, TrialEnd, TrialMove};
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let trial = offer(&env, TrialEndAction::Convert, TrialEligibility::None).await;
    let starter = || {
        subscription()
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(day(1, 1))
            .on_start()
            .trial_offer(trial)
    };
    let extended = starter().create(env.services()).await;
    let ended = starter().create(env.services()).await;
    let kept = starter().create(env.services()).await;
    edit_trial(
        &env,
        trial,
        OfferTrial {
            days: 21,
            ..two_weeks(TrialEndAction::Convert)
        },
    )
    .await;
    let longer = starter().create(env.services()).await;

    env.set_now(at(1, 5, 12));
    let moved = env
        .services()
        .move_trial(Actor::System, TENANT_ID, extended, TrialMove::Days(7))
        .await
        .expect("a week more");
    assert_eq!(
        moved,
        SubscriptionTrial {
            from: day(1, 1),
            until: day(1, 22),
            free: true,
            trial_plan_id: None,
            offer_id: Some(trial),
            end_action: TrialEnd::Convert,
            without_card: meteroid_domain::trials::TrialWithoutCard::AwaitPayment,
            outcome: None,
            ended_at: None,
        }
    );
    env.services()
        .move_trial(Actor::System, TENANT_ID, ended, TrialMove::Now)
        .await
        .expect("billed from today");
    let shorter = env
        .services()
        .move_trial(Actor::System, TENANT_ID, kept, TrialMove::Until(day(1, 10)))
        .await;
    assert!(
        format!("{:?}", shorter.expect_err("an extension ends later")).contains("after the trial"),
    );

    env.run_until(day(1, 23)).await;
    let first = |lines: Vec<String>| {
        lines
            .into_iter()
            .find(|line| line.contains("Platform Fee") && !line.ends_with(" 0"))
    };
    for (sub, expected) in [
        (
            extended,
            "Recurring 2024-01-22: Platform Fee 2024-01-22..2024-02-22 2900",
        ),
        (
            ended,
            "Recurring 2024-01-05: Platform Fee 2024-01-05..2024-02-05 2900",
        ),
        (
            kept,
            "Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 2900",
        ),
        (
            longer,
            "Recurring 2024-01-22: Platform Fee 2024-01-22..2024-02-22 2900",
        ),
    ] {
        assert_eq!(first(documents(&env, sub).await).as_deref(), Some(expected));
    }
}

/// A trial cancelling at its end, extended, cancels on its new end (its end date, no term); ended
/// now, it ends today, nothing billed, its outcome cancelled.
/// Rules: R-153, R-167
#[rstest]
#[tokio::test]
async fn a_cancelling_trial_extended_cancels_later_and_ended_now_ends_today(
    #[future] test_env: TestEnv,
) {
    use meteroid_domain::trials::{TrialMove, TrialOutcome};
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let ends = offer(&env, TrialEndAction::Cancel, TrialEligibility::None).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(ends)
        .create(env.services())
        .await;
    env.set_now(at(1, 5, 12));
    env.services()
        .move_trial(Actor::System, TENANT_ID, sub_id, TrialMove::Days(7))
        .await
        .expect("a week more");
    assert_eq!(
        env.get_subscription(sub_id).await.end_date,
        Some(day(1, 22))
    );
    env.set_now(at(1, 8, 12));
    let ended = env
        .services()
        .move_trial(Actor::System, TENANT_ID, sub_id, TrialMove::Now)
        .await
        .expect("ended today");
    assert_eq!(
        (ended.until, ended.outcome),
        (day(1, 8), Some(TrialOutcome::Cancelled))
    );
    assert_eq!(env.get_subscription(sub_id).await.end_date, Some(day(1, 8)));
    env.run_until(day(1, 10)).await;
    assert_eq!(
        env.get_subscription(sub_id).await.status,
        diesel_models::enums::SubscriptionStatusEnum::Completed
    );
    assert!(billed(&env, sub_id).await.is_empty());
}

/// A trial falling back to the annual plan, ended now on January 5, switches today: 290.00 a
/// year from January 5, its outcome switched.
/// Rules: R-153, R-150, R-167
#[rstest]
#[tokio::test]
async fn a_falling_back_trial_ended_now_switches_today(#[future] test_env: TestEnv) {
    use meteroid_domain::trials::{TrialMove, TrialOutcome};
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let (annual, _) = seed_annual_platform(&env).await;
    let falls_back = offer(
        &env,
        TrialEndAction::Fallback {
            plan_version_id: annual,
            option: None,
        },
        TrialEligibility::None,
    )
    .await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_offer(falls_back)
        .create(env.services())
        .await;
    env.set_now(at(1, 5, 12));
    let ended = env
        .services()
        .move_trial(Actor::System, TENANT_ID, sub_id, TrialMove::Now)
        .await
        .expect("switched today");
    assert_eq!(ended.outcome, Some(TrialOutcome::Switched));
    env.run_until(day(1, 7)).await;
    assert_eq!(
        billed(&env, sub_id).await,
        vec!["Recurring 2024-01-05: Platform Fee 2024-01-05..2025-01-05 29000"]
    );
    assert_eq!(env.get_subscription(sub_id).await.plan_version_id, annual);
}

/// The lines billing something.
async fn billed(env: &TestEnv, sub_id: common_domain::ids::SubscriptionId) -> Vec<String> {
    documents(env, sub_id)
        .await
        .into_iter()
        .filter(|line| !line.ends_with(" 0"))
        .collect()
}

async fn trial_of(
    env: &TestEnv,
    sub_id: common_domain::ids::SubscriptionId,
) -> meteroid_domain::trials::SubscriptionTrial {
    env.services()
        .subscription_trial(TENANT_ID, sub_id)
        .await
        .expect("read")
        .expect("a trial")
        .0
}

/// A converting offer of two weeks taking `without_card` when no payment method resolves.
async fn without_card_offer(
    env: &TestEnv,
    end_action: TrialEndAction,
    without_card: meteroid_domain::trials::TrialWithoutCard,
) -> common_domain::ids::OfferId {
    trial_offer(
        env,
        "Two weeks, no card",
        OfferTrial {
            card_required: false,
            without_card,
            ..two_weeks(end_action)
        },
        TrialEligibility::None,
    )
    .await
}

/// Starter from January 1 on `offer`, charged automatically through the mock card provider, the
/// customer holding no payment method.
async fn without_a_card(
    env: &TestEnv,
    offer: common_domain::ids::OfferId,
) -> common_domain::ids::SubscriptionId {
    subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .auto_charge()
        .trial_offer(offer)
        .create(env.services())
        .await
}

/// Without a card at the trial's end, awaiting payment: TrialExpired on January 15 with its
/// opening invoice issued and nothing renewed; paid on January 20, Active and converted, and
/// February is billed.
/// Rules: R-179, R-167
#[rstest]
#[tokio::test]
async fn a_trial_ending_without_a_card_awaits_its_payment(#[future] test_env: TestEnv) {
    use diesel_models::enums::SubscriptionStatusEnum;
    use meteroid_domain::enums::InvoiceStatusEnum;
    use meteroid_domain::trials::{TrialOutcome, TrialWithoutCard};
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;
    env.set_now(at(1, 1, 12));
    let awaits = without_card_offer(
        &env,
        TrialEndAction::Convert,
        TrialWithoutCard::AwaitPayment,
    )
    .await;
    let sub_id = without_a_card(&env, awaits).await;
    env.run_until(day(1, 18)).await;
    assert_eq!(
        env.get_subscription(sub_id).await.status,
        SubscriptionStatusEnum::TrialExpired
    );
    assert_eq!(
        trial_of(&env, sub_id).await.outcome,
        Some(TrialOutcome::AwaitingPayment)
    );
    assert_eq!(
        billed(&env, sub_id).await,
        vec![
            "Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 2900",
            "Recurring 2024-01-15: Seats 2024-01-15..2024-02-15 1000",
        ]
    );

    env.set_now(at(1, 20, 12));
    let opening = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.status == InvoiceStatusEnum::Finalized && invoice.total > 0)
        .expect("the opening invoice issued");
    env.services()
        .mark_invoice_as_paid(
            Actor::System,
            TENANT_ID,
            opening.id,
            rust_decimal::Decimal::new(opening.total, 2),
            at(1, 20, 12).fixed_offset(),
            None,
        )
        .await
        .expect("paid");
    env.run_outbox_and_orchestration().await;
    assert_eq!(
        env.get_subscription(sub_id).await.status,
        SubscriptionStatusEnum::Active
    );
    assert_eq!(
        trial_of(&env, sub_id).await.outcome,
        Some(TrialOutcome::Converted)
    );
    env.run_until(day(2, 16)).await;
    assert!(
        billed(&env, sub_id).await.contains(
            &"Recurring 2024-02-15: Platform Fee 2024-02-15..2024-03-15 2900".to_string()
        )
    );
}

/// Without a card at the trial's end, cancel: the subscription completes on January 15, nothing
/// billed; switch: it moves to the annual plan on January 15. A customer with a card converts.
/// Rules: R-179, R-167
#[rstest]
#[tokio::test]
async fn a_trial_ending_without_a_card_cancels_or_switches(#[future] test_env: TestEnv) {
    use diesel_models::enums::SubscriptionStatusEnum;
    use meteroid_domain::trials::{TrialOutcome, TrialWithoutCard};
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;
    env.set_now(at(1, 1, 12));
    let (annual, _) = seed_annual_platform(&env).await;
    let cancels = without_card_offer(&env, TrialEndAction::Convert, TrialWithoutCard::Cancel).await;
    let switches = without_card_offer(
        &env,
        TrialEndAction::Convert,
        TrialWithoutCard::Switch {
            plan_version_id: annual,
            option: None,
        },
    )
    .await;
    let cancelled = without_a_card(&env, cancels).await;
    let switched = without_a_card(&env, switches).await;
    env.run_until(day(1, 17)).await;

    assert_eq!(
        env.get_subscription(cancelled).await.status,
        SubscriptionStatusEnum::Completed
    );
    assert!(billed(&env, cancelled).await.is_empty());
    let trial = trial_of(&env, cancelled).await;
    assert_eq!(
        (trial.outcome, trial.ended_at),
        (
            Some(TrialOutcome::Cancelled),
            Some(day(1, 15).utc_and_hms_opt(0, 0, 0).unwrap())
        )
    );

    assert_eq!(env.get_subscription(switched).await.plan_version_id, annual);
    assert_eq!(
        billed(&env, switched).await,
        vec!["Recurring 2024-01-15: Platform Fee 2024-01-15..2025-01-15 29000"]
    );
    assert_eq!(
        trial_of(&env, switched).await.outcome,
        Some(TrialOutcome::Switched)
    );
}

/// Previewed on January 5 then ended now, without a card: awaiting payment, cancelled and switched
/// as the end decides; a trial running at the upgrade (CONVERT) converts as it did, Active.
/// Rules: R-153, R-179
#[rstest]
#[tokio::test]
async fn a_trial_end_preview_says_what_the_end_does(#[future] test_env: TestEnv) {
    use diesel::sql_types::Uuid;
    use diesel_models::enums::SubscriptionStatusEnum;
    use diesel_models::run::RunQueryDsl;
    use meteroid_domain::trials::{TrialMove, TrialOutcome, TrialWithoutCard};
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;
    env.set_now(at(1, 1, 12));
    let (annual, _) = seed_annual_platform(&env).await;
    let awaits = without_card_offer(
        &env,
        TrialEndAction::Convert,
        TrialWithoutCard::AwaitPayment,
    )
    .await;
    let cancels = without_card_offer(&env, TrialEndAction::Convert, TrialWithoutCard::Cancel).await;
    let switches = without_card_offer(
        &env,
        TrialEndAction::Convert,
        TrialWithoutCard::Switch {
            plan_version_id: annual,
            option: None,
        },
    )
    .await;
    let awaiting = without_a_card(&env, awaits).await;
    let cancelled = without_a_card(&env, cancels).await;
    let switched = without_a_card(&env, switches).await;
    let legacy = without_a_card(&env, awaits).await;
    diesel::sql_query(
        "UPDATE subscription_trial SET without_card = 'CONVERT' WHERE subscription_id = $1",
    )
    .bind::<Uuid, _>(legacy)
    .execute(&mut env.conn().await)
    .await
    .expect("a trial running at the upgrade");

    env.set_now(at(1, 5, 12));
    for (sub_id, outcome, switch_to) in [
        (awaiting, TrialOutcome::AwaitingPayment, None),
        (cancelled, TrialOutcome::Cancelled, None),
        (switched, TrialOutcome::Switched, Some(annual)),
        (legacy, TrialOutcome::Converted, None),
    ] {
        let preview = env
            .services()
            .preview_trial_end(TENANT_ID, sub_id)
            .await
            .expect("a preview");
        assert_eq!(
            (preview.effective_date, preview.outcome, preview.switch_to),
            (day(1, 5), outcome, switch_to)
        );
        let ended = env
            .services()
            .move_trial(Actor::System, TENANT_ID, sub_id, TrialMove::Now)
            .await
            .expect("ended now");
        assert_eq!(ended.outcome, Some(outcome));
    }
    assert_eq!(
        env.get_subscription(legacy).await.status,
        SubscriptionStatusEnum::Active
    );
    assert_eq!(
        env.get_subscription(awaiting).await.status,
        SubscriptionStatusEnum::TrialExpired
    );
    // The switch written ahead is the controller's to apply, woken at once.
    for _ in 0..5 {
        if env.run_billing_controller().await == 0 {
            break;
        }
    }
    assert_eq!(env.get_subscription(switched).await.plan_version_id, annual);
}

/// The upgrade backfill (B1) gives CONVERT to the trials still running and only them: running on
/// January 15 without a card, the trial converts as on v2.3.3, Active, its opening invoice issued.
/// Rules: R-179
#[rstest]
#[tokio::test]
async fn a_trial_running_at_the_upgrade_converts_as_before(#[future] test_env: TestEnv) {
    use diesel_async::SimpleAsyncConnection;
    use diesel_models::enums::SubscriptionStatusEnum;
    use diesel_models::subscription_facts::SubscriptionTrialRow;
    use meteroid_domain::trials::{TrialMove, TrialOutcome, TrialWithoutCard};
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;
    env.set_now(at(1, 1, 12));
    let awaits = without_card_offer(
        &env,
        TrialEndAction::Convert,
        TrialWithoutCard::AwaitPayment,
    )
    .await;
    let running = without_a_card(&env, awaits).await;
    let ended = without_a_card(&env, awaits).await;
    env.services()
        .move_trial(Actor::System, TENANT_ID, ended, TrialMove::Now)
        .await
        .expect("ended before the upgrade");
    let up = meteroid_testkit::release::migration_part(
        include_str!("../../../migrations/diesel/2026-11-29-191852_subscription_lifecycle/up.sql"),
        "trials_v2_and_offers",
    );
    let backfill = up
        .lines()
        .find(|line| line.starts_with("UPDATE subscription_trial SET without_card"))
        .expect("the backfill of running trials");
    let mut conn = env.conn().await;
    conn.batch_execute(backfill).await.expect("backfilled");
    let without_card = |row: Option<SubscriptionTrialRow>| row.expect("a trial").without_card;
    assert_eq!(
        without_card(
            SubscriptionTrialRow::find(&mut conn, running)
                .await
                .unwrap()
        ),
        "CONVERT"
    );
    assert_eq!(
        without_card(SubscriptionTrialRow::find(&mut conn, ended).await.unwrap()),
        "AWAIT_PAYMENT"
    );
    drop(conn);

    env.run_until(day(1, 18)).await;
    assert_eq!(
        env.get_subscription(running).await.status,
        SubscriptionStatusEnum::Active
    );
    assert_eq!(
        trial_of(&env, running).await.outcome,
        Some(TrialOutcome::Converted)
    );
    assert!(
        billed(&env, running).await.contains(
            &"Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 2900".to_string()
        )
    );
}

/// A sign-up plan's trial moved to an offer at the upgrade keeps the v2.3.3 end for trials started
/// after it (R2-TRIAL): the backfill gives its offer CONVERT, so a trial started on January 1
/// without a card converts on January 15, Active, its opening invoice issued and unpaid.
/// Rules: R-179
#[rstest]
#[tokio::test]
async fn a_signup_plan_trial_started_after_the_upgrade_converts_without_a_card(
    #[future] test_env: TestEnv,
) {
    use diesel_async::SimpleAsyncConnection;
    use diesel_models::enums::SubscriptionStatusEnum;
    use meteroid_domain::enums::{InvoicePaymentStatus, InvoiceStatusEnum};
    use meteroid_domain::product_family_journeys::ProductFamilyJourney;
    use meteroid_domain::trials::{TrialOutcome, TrialWithoutCard};
    use meteroid_store::repositories::ProductFamilyJourneysInterface;
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;
    env.set_now(at(1, 1, 12));
    let plan_trial = without_card_offer(
        &env,
        TrialEndAction::Convert,
        TrialWithoutCard::AwaitPayment,
    )
    .await;
    starter_start_offer(&env, plan_trial).await;
    env.store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                product_family_id: PRODUCT_FAMILY_ID,
                signup_plan_id: Some(PLAN_STARTER_ID),
                signup_option: None,
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
        .expect("Starter, the sign-up plan");
    let up = meteroid_testkit::release::migration_part(
        include_str!("../../../migrations/diesel/2026-11-29-191852_subscription_lifecycle/up.sql"),
        "trials_v2_and_offers",
    );
    let start = up
        .find("UPDATE trial_offer o SET without_card = 'CONVERT'")
        .expect("the backfill of plan trials");
    let end = start + up[start..].find(';').expect("its end") + 1;
    let mut conn = env.conn().await;
    conn.batch_execute(&up[start..end])
        .await
        .expect("backfilled");
    drop(conn);

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .auto_charge()
        .create(env.services())
        .await;
    env.run_until(day(1, 18)).await;
    assert_eq!(
        env.get_subscription(sub_id).await.status,
        SubscriptionStatusEnum::Active
    );
    assert_eq!(
        trial_of(&env, sub_id).await.outcome,
        Some(TrialOutcome::Converted)
    );
    let opening = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.status == InvoiceStatusEnum::Finalized && invoice.total > 0)
        .expect("the opening invoice issued");
    assert_eq!(opening.payment_status, InvoicePaymentStatus::Unpaid);
    assert_eq!(
        billed(&env, sub_id).await,
        vec![
            "Recurring 2024-01-15: Platform Fee 2024-01-15..2024-02-15 2900",
            "Recurring 2024-01-15: Seats 2024-01-15..2024-02-15 1000",
        ]
    );
}

/// A manual end bills nothing from January 15 and keeps the trial: converted now on January 20 it
/// bills from then; extended by ten days it runs again to January 25; cancelled with it, it ends
/// on January 20, nothing billed.
/// Rules: R-167
#[rstest]
#[tokio::test]
async fn a_manual_trial_awaits_a_decision(#[future] test_env: TestEnv) {
    use diesel_models::enums::SubscriptionStatusEnum;
    use meteroid_domain::trials::{TrialMove, TrialOutcome};
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let manual = offer(&env, TrialEndAction::Manual, TrialEligibility::None).await;
    let starter = || {
        subscription()
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(day(1, 1))
            .on_start()
            .trial_offer(manual)
    };
    let converted = starter().create(env.services()).await;
    let extended = starter().create(env.services()).await;
    let cancelled = starter().create(env.services()).await;
    env.run_until(day(1, 19)).await;
    for sub in [converted, extended, cancelled] {
        let row = env.get_subscription(sub).await;
        assert_eq!(
            (row.status, row.current_period_end),
            (SubscriptionStatusEnum::TrialActive, None)
        );
        assert_eq!(
            trial_of(&env, sub).await.outcome,
            Some(TrialOutcome::AwaitingDecision)
        );
        assert!(billed(&env, sub).await.is_empty());
    }

    env.set_now(at(1, 20, 12));
    let now = env
        .services()
        .move_trial(Actor::System, TENANT_ID, converted, TrialMove::Now)
        .await
        .expect("converted today");
    assert_eq!(now.outcome, Some(TrialOutcome::Converted));
    let later = env
        .services()
        .move_trial(Actor::System, TENANT_ID, extended, TrialMove::Days(10))
        .await
        .expect("ten days more");
    assert_eq!((later.until, later.outcome), (day(1, 25), None));
    let ended = env
        .services()
        .move_trial(Actor::System, TENANT_ID, cancelled, TrialMove::Cancel)
        .await
        .expect("cancelled with it");
    assert_eq!(ended.outcome, Some(TrialOutcome::Cancelled));

    env.run_until(day(1, 26)).await;
    assert_eq!(
        billed(&env, converted).await,
        vec![
            "Recurring 2024-01-20: Platform Fee 2024-01-20..2024-02-20 2900",
            "Recurring 2024-01-20: Seats 2024-01-20..2024-02-20 1000",
        ]
    );
    assert_eq!(
        trial_of(&env, extended).await.outcome,
        Some(TrialOutcome::AwaitingDecision)
    );
    assert!(billed(&env, extended).await.is_empty());
    assert_eq!(
        env.get_subscription(cancelled).await.status,
        SubscriptionStatusEnum::Completed
    );
    assert!(billed(&env, cancelled).await.is_empty());
}
