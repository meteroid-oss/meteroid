//! The level a usage-levels charge starts on (R-135): the one picked, of its cell only, else the
//! lowest. Volume: €199 for €50K managed revenue, €479 for €125K, €899 for €250K.
use rstest::rstest;
use rust_decimal::Decimal;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp, SeedPrice};
use crate::harness::{TestEnv, test_env};
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::checkout_sessions::CheckoutType;
use meteroid_domain::prices::Pricing;
use meteroid_domain::product_family_journeys::ProductFamilyJourney;
use meteroid_domain::usage_levels::ChosenLevel;
use meteroid_domain::{
    ComponentParameterization, ComponentParameters, CreateCheckoutSession,
    CreateSubscriptionComponents, SubscriptionFee,
};
use meteroid_store::repositories::ProductFamilyJourneysInterface;
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

/// A plan of `name` selling the managed-revenue charge at `levels` (units, monthly rate).
struct LevelsPlan {
    plan: PlanId,
    version: PlanVersionId,
    component: PriceComponentId,
}

async fn levels_plan(
    env: &TestEnv,
    name: &'static str,
    levels: &[(u64, i64)],
    trial_days: Option<i32>,
) -> LevelsPlan {
    let seeded = LevelsPlan {
        plan: PlanId::new(),
        version: PlanVersionId::new(),
        component: PriceComponentId::new(),
    };
    let (first_units, first_rate) = levels[0];
    let mut charge = SeedComp::capacity(
        seeded.component,
        "Managed revenue",
        PRODUCT_CAPACITY_ID,
        METRIC_BANDWIDTH,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        Decimal::from(first_rate),
        first_units,
        Decimal::new(5, 3),
    );
    for (included, rate) in &levels[1..] {
        charge.prices.push(SeedPrice {
            id: PriceId::new(),
            cadence: DieselBillingPeriodEnum::Monthly,
            pricing: Pricing::Capacity {
                rate: Decimal::from(*rate),
                included: *included,
                overage_rate: Decimal::new(5, 3),
            },
        });
    }
    let mut plan = PlanSeed::new(seeded.plan, name, seeded.version).components(vec![charge]);
    if let Some(days) = trial_days {
        plan = plan.trial(days, seeded.plan, true);
    }
    plan.seed(&mut env.conn().await)
        .await
        .expect("a plan with usage levels");
    seeded
}

const VOLUME: &[(u64, i64)] = &[(50_000, 199), (125_000, 479), (250_000, 899)];

/// The units each usage-levels charge of the subscription includes now.
async fn included(env: &TestEnv, sub_id: SubscriptionId) -> Vec<u64> {
    env.store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("details")
        .price_components
        .iter()
        .filter_map(|c| match c.fee {
            SubscriptionFee::Capacity { included, .. } => Some(included),
            _ => None,
        })
        .collect()
}

fn committed(params: &[ComponentParameterization]) -> Vec<Option<u64>> {
    params
        .iter()
        .map(|p| p.parameters.committed_capacity)
        .collect()
}

async fn signup_plan(env: &TestEnv, plan: PlanId) {
    env.store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                signup_plan_id: Some(plan),
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
        .expect("the sign-up plan");
}

/// A sign-up starts on the level picked, else the lowest, the one a pricing page reads the plan's
/// price from; a level the plan does not sell is refused before anything is created.
/// Rules: R-135
#[rstest]
#[tokio::test]
async fn a_signup_starts_on_the_level_picked_else_the_lowest(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let volume = levels_plan(&env, "Volume", VOLUME, Some(14)).await;
    signup_plan(&env, volume.plan).await;

    let refused = env
        .services()
        .signup_offer_at_levels(
            TENANT_ID,
            None,
            "EUR",
            &[ChosenLevel {
                product_id: None,
                included: 1_000_000,
            }],
        )
        .await
        .expect_err("not a level of the plan");
    let refused = format!("{refused:?}");
    assert!(
        refused.contains("1000000 is not a level of Managed revenue"),
        "{refused}"
    );
    let refused = env
        .services()
        .signup_offer_at_levels(
            TENANT_ID,
            None,
            "EUR",
            &[ChosenLevel {
                product_id: Some(PRODUCT_PLATFORM_FEE_ID),
                included: 125_000,
            }],
        )
        .await
        .expect_err("no usage levels for that product");
    assert!(format!("{refused:?}").contains("no usage levels"));

    let picked = env
        .services()
        .signup_offer_at_levels(
            TENANT_ID,
            None,
            "EUR",
            &[ChosenLevel {
                product_id: Some(PRODUCT_CAPACITY_ID),
                included: 125_000,
            }],
        )
        .await
        .expect("a level of the plan");
    let created = env
        .services()
        .subscribe_to_signup_plan(Actor::System, TENANT_ID, CUST_UBER_ID, picked)
        .await
        .expect("subscribed on the level picked");
    assert_eq!(included(&env, created.id).await, vec![125_000]);

    // None picked: the lowest, where it used to be refused as ambiguous.
    let offer = env
        .services()
        .signup_offer(TENANT_ID, None, "EUR")
        .await
        .expect("the sign-up offer");
    assert_eq!(committed(&offer.levels), vec![Some(50_000)]);
    let created = env
        .services()
        .subscribe_to_signup_plan(Actor::System, TENANT_ID, CUST_SPOTIFY_ID, offer)
        .await
        .expect("subscribed on the lowest level");
    assert_eq!(included(&env, created.id).await, vec![50_000]);
}

fn self_serve_checkout(
    version: PlanVersionId,
    components: Option<CreateSubscriptionComponents>,
) -> CreateCheckoutSession {
    CreateCheckoutSession {
        tenant_id: TENANT_ID,
        customer_id: CUST_UBER_ID,
        plan_version_id: version,
        option: None,
        billing_start_date: None,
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
        components,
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
    }
}

fn at_level(component: PriceComponentId, included: u64) -> CreateSubscriptionComponents {
    CreateSubscriptionComponents {
        parameterized_components: vec![ComponentParameterization {
            component_id: component,
            parameters: ComponentParameters {
                initial_slot_count: None,
                billing_period: None,
                committed_capacity: Some(included),
            },
        }],
        overridden_components: vec![],
        extra_components: vec![],
        remove_components: vec![],
    }
}

/// A checkout keeps the level it asks, else the lowest, and its page previews that level; one the
/// plan does not sell is refused when the checkout is created.
/// Rules: R-135
#[rstest]
#[tokio::test]
async fn a_checkout_bills_the_level_asked_else_the_lowest(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let volume = levels_plan(&env, "Volume", VOLUME, None).await;

    let unasked = env
        .store()
        .create_checkout_session(self_serve_checkout(volume.version, None))
        .await
        .expect("a checkout without a level");
    assert_eq!(committed(&unasked.component_params()), vec![Some(50_000)]);
    let previewed = env
        .services()
        .build_preview_subscription_details(&unasked, TENANT_ID, None)
        .await
        .expect("its page previews it");
    assert!(previewed.price_components.iter().any(|c| matches!(
        c.fee,
        SubscriptionFee::Capacity {
            included: 50_000,
            ..
        }
    )));

    let asked = env
        .store()
        .create_checkout_session(self_serve_checkout(
            volume.version,
            Some(at_level(volume.component, 250_000)),
        ))
        .await
        .expect("a checkout at a level of the plan");
    assert_eq!(committed(&asked.component_params()), vec![Some(250_000)]);

    let refused = env
        .store()
        .create_checkout_session(self_serve_checkout(
            volume.version,
            Some(at_level(volume.component, 60_000)),
        ))
        .await
        .expect_err("not a level of the plan");
    assert!(
        format!("{refused:?}").contains("60000 is not a level of Managed revenue"),
        "{refused:?}"
    );
}
