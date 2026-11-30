//! The portal's "Redeem a code" with a code giving a discount (R-181, R-184): applied to the
//! customer's running subscription from its next period, as an application naming the code.
//! Starter is billed on the 1st.
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use common_domain::ids::{CouponId, SubscriptionId};
use diesel_models::applied_coupons::AppliedCouponRow;
use diesel_models::offers::OfferApplicationRow;
use meteroid_domain::jwt_claims::{PortalScope, ResourceAccess, generate_portal_token};
use meteroid_grpc::meteroid::portal::wallets::v1 as portal;
use meteroid_grpc::meteroid::portal::wallets::v1::portal_wallets_service_client::PortalWalletsServiceClient;
use meteroid_grpc::meteroid::portal::wallets::v1::redeem_code_response::Outcome;
use meteroid_store::repositories::coupons::CouponInterfaceAuto;
use meteroid_store::services::CODE_ALREADY_REDEEMED;
use rstest::rstest;
use tonic::Code;

use crate::data::ids::{CUST_UBER_ID, PLAN_VERSION_STARTER_ID, TENANT_ID};
use crate::harness::{SubscriptionBuilder, TestEnv, subscription, test_env};

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, m, d).unwrap()
}

fn at(m: u32, d: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, m, d, h, 0, 0).unwrap()
}

fn starter() -> SubscriptionBuilder {
    subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
}

fn portal_request<T>(token: &str, message: T) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert("x-portal-token", token.parse().unwrap());
    request
}

async fn redeem(
    env: &TestEnv,
    code: &str,
    subscription_id: Option<SubscriptionId>,
) -> Result<Outcome, tonic::Status> {
    let token = generate_portal_token(
        &env.setup.config.jwt_secret,
        TENANT_ID,
        ResourceAccess::Customer(CUST_UBER_ID),
        Some(PortalScope::ALL.to_vec()),
        None,
        false,
    )
    .unwrap();
    PortalWalletsServiceClient::new(env.setup.channel.clone())
        .redeem_code(portal_request(
            &token,
            portal::RedeemCodeRequest {
                code: code.to_owned(),
                subscription_id: subscription_id.map(|id| id.as_proto()),
            },
        ))
        .await
        .map(|response| response.into_inner().outcome.expect("an outcome"))
}

async fn applications(env: &TestEnv, sub_id: SubscriptionId) -> Vec<OfferApplicationRow> {
    let mut conn = env.conn().await;
    OfferApplicationRow::list_by_subscriptions(&mut conn, &TENANT_ID, &[sub_id])
        .await
        .expect("the applications")
}

async fn applied_coupons(env: &TestEnv, sub_id: SubscriptionId) -> Vec<AppliedCouponRow> {
    let mut conn = env.conn().await;
    diesel_models::applied_coupons::AppliedCouponDetailedRow::list_by_subscription_id(
        &mut conn, &sub_id,
    )
    .await
    .expect("the applied coupons")
    .into_iter()
    .map(|row| row.applied_coupon)
    .collect()
}

async fn redemption_count(env: &TestEnv, coupon_id: CouponId) -> i32 {
    env.store()
        .get_coupon_by_id(TENANT_ID, coupon_id)
        .await
        .expect("the coupon")
        .redemption_count
}

/// Uber, with one running Starter subscription, redeems `portal20` (the code `PORTAL20`, matched
/// ignoring case) in the portal on January 10: applied to that subscription from February 1 as a
/// `COUPON` application naming it, counted once. Redeemed again, it is already redeemed.
/// Rules: R-181, R-183, R-184
#[rstest]
#[tokio::test]
async fn the_portal_redeems_a_discount_code_on_the_only_running_subscription(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let coupon_id = env.create_reusable_coupon("PORTAL20", 20).await;
    let sub_id = starter().create(env.services()).await;

    env.set_now(at(1, 10, 12));
    let outcome = redeem(&env, "portal20", None).await.expect("redeemed");
    assert_eq!(
        outcome,
        Outcome::RedeemedOffer(portal::RedeemedOffer {
            offer_name: "PORTAL20".to_owned(),
            subscription_id: sub_id.as_proto(),
        })
    );
    let applied = applications(&env, sub_id).await;
    assert_eq!(
        applied
            .iter()
            .map(|a| (
                a.coupon_id,
                a.source.as_str(),
                a.start_on,
                a.billing_start_on
            ))
            .collect::<Vec<_>>(),
        vec![(Some(coupon_id), "COUPON", day(1, 10), day(2, 1))]
    );
    assert_eq!(
        applied_coupons(&env, sub_id)
            .await
            .iter()
            .map(|c| (c.coupon_id, c.effective_from, c.discounts_from))
            .collect::<Vec<_>>(),
        vec![(coupon_id, day(2, 1), Some(day(2, 1)))]
    );
    assert_eq!(redemption_count(&env, coupon_id).await, 1);

    let again = redeem(&env, "PORTAL20", None)
        .await
        .expect_err("already redeemed");
    assert_eq!(again.code(), Code::InvalidArgument, "{again:?}");
    assert_eq!(again.message(), CODE_ALREADY_REDEEMED);
    assert_eq!(applications(&env, sub_id).await.len(), 1);
    assert_eq!(redemption_count(&env, coupon_id).await, 1);
}

/// With two running subscriptions the code fits, nothing is redeemed until the customer names
/// one of the choices, then it is applied to the one named only.
/// Rules: R-181, R-184
#[rstest]
#[tokio::test]
async fn the_portal_asks_which_subscription_a_discount_code_fitting_several_applies_to(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let coupon_id = env.create_reusable_coupon("TWICE20", 20).await;
    let older = starter().create(env.services()).await;
    let newer = starter().create(env.services()).await;

    env.set_now(at(1, 10, 12));
    let Outcome::SubscriptionRequired(required) =
        redeem(&env, "TWICE20", None).await.expect("a choice")
    else {
        panic!("the customer chooses the subscription");
    };
    let mut choices: Vec<String> = required
        .subscriptions
        .iter()
        .map(|s| s.id.clone())
        .collect();
    choices.sort();
    let mut expected = vec![older.as_proto(), newer.as_proto()];
    expected.sort();
    assert_eq!(choices, expected);
    assert!(applications(&env, older).await.is_empty());
    assert!(applications(&env, newer).await.is_empty());
    assert_eq!(redemption_count(&env, coupon_id).await, 0);

    let outcome = redeem(&env, "TWICE20", Some(newer))
        .await
        .expect("redeemed");
    assert!(
        matches!(
            &outcome,
            Outcome::RedeemedOffer(offer) if offer.subscription_id == newer.as_proto()
        ),
        "{outcome:?}"
    );
    assert!(applications(&env, older).await.is_empty());
    assert_eq!(applications(&env, newer).await.len(), 1);
    assert_eq!(redemption_count(&env, coupon_id).await, 1);
}
