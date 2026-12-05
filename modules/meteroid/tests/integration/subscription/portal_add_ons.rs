//! A customer sees and reduces in the portal an add-on bought up to its maximum, the add-on's own
//! when its plan version sets none.
use chrono::Utc;
use rust_decimal::Decimal;
use tonic::Code;

use super::portal_plan_change::{client, rank, request};
use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use common_domain::actor::Actor;
use common_domain::ids::{AddOnId, SubscriptionId};
use meteroid_domain::BillingPeriodEnum;
use meteroid_domain::enums::FeeTypeEnum;
use meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew;
use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::subscription_add_ons::{
    CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
};
use meteroid_domain::subscription_amendment::{
    AddOnChanges, ComponentChanges, SubscriptionAmendment,
};
use meteroid_domain::subscription_changes::PlanChangeMode;
use meteroid_grpc::meteroid::portal::subscription::v1 as portal;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;
use rstest::rstest;

async fn single_add_on(env: &TestEnv) -> AddOnId {
    let add_on = env
        .store()
        .create_add_on_from_ref(
            "Priority support".to_string(),
            ProductRef::New {
                name: "Priority support Product".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_string(),
                pricing: Pricing::Rate {
                    rate: Decimal::new(300, 2),
                },
                credit_unit: None,
            }),
            None,
            true,
            Some(1),
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("create the add-on")
        .id;
    env.store()
        .attach_add_on_to_plan_version(PlanVersionAddOnNew {
            plan_version_id: PLAN_VERSION_STARTER_ID,
            add_on_id: add_on,
            price_id: None,
            self_serviceable: None,
            max_instances_per_subscription: None,
            tenant_id: TENANT_ID,
        })
        .await
        .expect("offer the add-on on Starter");
    add_on
}

async fn subscribe_with(env: &TestEnv, add_on: AddOnId) -> SubscriptionId {
    let today = Utc::now().date_naive();
    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(today)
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
            today,
        )
        .await
        .expect("add the add-on");
    sub_id
}

async fn set_quantity(
    env: &TestEnv,
    sub_id: SubscriptionId,
    add_on: AddOnId,
    quantity: u32,
) -> Result<portal::UpdateAddOnQuantityResponse, tonic::Status> {
    client(env)
        .update_add_on_quantity(request(
            env,
            portal::UpdateAddOnQuantityRequest {
                subscription_id: sub_id.to_string(),
                add_on_id: add_on.to_string(),
                quantity,
            },
        ))
        .await
        .map(tonic::Response::into_inner)
}

#[rstest]
#[tokio::test]
async fn an_add_on_at_its_maximum_stays_listed_and_can_be_reduced(#[future] test_env: TestEnv) {
    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, Some(1)).await;
    let add_on = single_add_on(&env).await;
    let sub_id = subscribe_with(&env, add_on).await;

    let listed = client(&env)
        .list_available_add_ons(request(
            &env,
            portal::ListAvailableAddOnsRequest {
                subscription_id: sub_id.to_string(),
            },
        ))
        .await
        .expect("available add-ons")
        .into_inner()
        .add_ons;
    let bought = listed
        .iter()
        .find(|a| a.add_on_id == add_on.to_string())
        .expect("the bought add-on is still listed at its maximum");
    assert_eq!(bought.current_quantity, 1);
    assert_eq!(bought.max_instances, Some(1));

    let refused = set_quantity(&env, sub_id, add_on, 2)
        .await
        .expect_err("the add-on's own maximum holds when its plan version sets none");
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");

    let removal = set_quantity(&env, sub_id, add_on, 0)
        .await
        .expect("the customer removes it");
    assert_eq!(
        removal.status,
        portal::AdjustmentStatus::AdjustmentScheduled as i32,
        "a removal applies at the period end"
    );
}

async fn plan_price(env: &TestEnv, sub_id: SubscriptionId) -> i64 {
    client(env)
        .get_subscription_details(request(
            env,
            portal::GetSubscriptionDetailsRequest {
                subscription_id: sub_id.to_string(),
            },
        ))
        .await
        .expect("subscription details")
        .into_inner()
        .subscription
        .and_then(|sub| sub.plan_price)
        .expect("a plan price")
        .amount
}

/// The price the portal headlines counts the seats held and the add-ons bought, not only the
/// plan's rate.
#[rstest]
#[tokio::test]
async fn the_plan_price_counts_seats_and_add_ons(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let add_on = single_add_on(&env).await;
    let without = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(Utc::now().date_naive())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let with = subscribe_with(&env, add_on).await;

    assert_eq!(plan_price(&env, without).await, 3900, "fee and seats");
    assert_eq!(plan_price(&env, with).await, 3900 + 300, "and the add-on");
}
