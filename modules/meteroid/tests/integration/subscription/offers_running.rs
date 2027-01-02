//! Offers and codes given to a running subscription (R-184): from today, their discounts from the
//! next period in force, the period in course keeping its price. Starter is 29.00 + Seats 10.00 a
//! month in advance, billed on the 1st.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CouponId, OfferId, SubscriptionId};
use diesel_models::applied_coupons::{AppliedCouponDetailedRow, AppliedCouponRow};
use diesel_models::offers::{OfferApplicationItemRow, OfferApplicationRow};
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::{CouponDiscount, CouponNew, CouponTerms};
use meteroid_domain::errors::{NotApplicable, NotRedeemable, OfferRefusal, StoreError};
use meteroid_domain::offers::{
    GrantAnchor, GrantDefinition, GrantDiscount, GrantDuration, GrantWindow, Offer, OfferGrantNew,
    OfferNew, OfferSource, OfferTrial, SubscriptionGrant,
};
use meteroid_domain::trials::{TrialEligibility, TrialTerms};
use meteroid_store::repositories::coupons::CouponInterfaceAuto;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use meteroid_store::services::{CodeAsk, Redeemed};
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{SubscriptionBuilder, TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day};
use common_domain::timezone::UtcDay;

fn discount(percent: Decimal, months: u32) -> OfferGrantNew {
    OfferGrantNew {
        window: GrantWindow {
            anchor: GrantAnchor::BillingStart,
            duration: GrantDuration::Months(months),
        },
        definition: GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Percentage(percent),
            fixed_amounts: BTreeMap::new(),
            add_on_ids: vec![],
        }),
    }
}

async fn catalog_offer(
    env: &TestEnv,
    trial: Option<OfferTrial>,
    grants: Vec<OfferGrantNew>,
) -> Offer {
    env.services()
        .create_offer(
            TENANT_ID,
            OfferNew {
                name: "Loyalty".to_string(),
                description: None,
                trial,
                grants,
                eligibility: TrialEligibility::Offer,
            },
        )
        .await
        .expect("a catalog offer")
}

fn starter() -> SubscriptionBuilder {
    subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
}

async fn apply(
    env: &TestEnv,
    sub_id: SubscriptionId,
    offer: OfferId,
) -> StoreResult<Vec<SubscriptionGrant>> {
    env.services()
        .apply_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            sub_id,
            offer,
            OfferSource::Operator,
        )
        .await
}

async fn redeem(env: &TestEnv, sub_id: SubscriptionId, code: &str) -> StoreResult<Redeemed> {
    env.services()
        .redeem_now(
            Actor::User { id: USER_ID },
            TENANT_ID,
            sub_id,
            CodeAsk::Code(code),
            OfferSource::Operator,
        )
        .await
}

fn refusal<T: std::fmt::Debug>(result: StoreResult<T>) -> Option<OfferRefusal> {
    OfferRefusal::of(&result.expect_err("refused"))
}

fn is_precondition<T: std::fmt::Debug>(result: StoreResult<T>) -> bool {
    matches!(
        result.expect_err("refused").current_context(),
        StoreError::FailedPrecondition(_)
    )
}

async fn applications(env: &TestEnv, sub_id: SubscriptionId) -> Vec<OfferApplicationRow> {
    let mut conn = env.conn().await;
    OfferApplicationRow::list_by_subscriptions(&mut conn, &TENANT_ID, &[sub_id])
        .await
        .expect("the offers applied")
}

async fn only_application(env: &TestEnv, sub_id: SubscriptionId) -> OfferApplicationRow {
    let mut applied = applications(env, sub_id).await;
    assert_eq!(applied.len(), 1, "one application: {applied:?}");
    applied.remove(0)
}

async fn applied_coupons(env: &TestEnv, sub_id: SubscriptionId) -> Vec<AppliedCouponRow> {
    let mut conn = env.conn().await;
    AppliedCouponDetailedRow::list_by_subscription_id(&mut conn, &sub_id)
        .await
        .expect("applied coupons")
        .into_iter()
        .map(|row| row.applied_coupon)
        .collect()
}

/// The billing controller run on each of `days`, the clock on it.
async fn bill_on(env: &TestEnv, days: &[NaiveDate]) {
    for on in days {
        env.set_now(on.utc_and_hms_opt(6, 0, 0).expect("6:00").and_utc());
        for _ in 0..10 {
            if env.run_billing_controller().await == 0 {
                break;
            }
        }
    }
}

/// Each invoice's period start, subtotal and discount, in order.
async fn billed(env: &TestEnv, sub_id: SubscriptionId) -> Vec<(NaiveDate, i64, i64)> {
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    invoices
        .iter()
        .map(|invoice| {
            (
                invoice.billing_period_start,
                invoice.subtotal,
                invoice.discount,
            )
        })
        .collect()
}

/// Given 20% for three months on January 10, Starter keeps January's price and is discounted
/// from February to April; May is billed in full.
/// Rules: R-184
#[rstest]
#[tokio::test]
async fn an_offer_applied_to_a_running_subscription_discounts_from_the_next_period(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let sub_id = starter().create(env.services()).await;
    let offer = catalog_offer(&env, None, vec![discount(dec!(20), 3)]).await;

    env.set_now(at(1, 10, 12));
    let given = apply(&env, sub_id, offer.id).await.expect("applied");
    assert_eq!(given.len(), 1, "{given:?}");
    let application = only_application(&env, sub_id).await;
    assert_eq!(
        (
            application.start_on,
            application.billing_start_on,
            application.source.as_str(),
            application.coupon_id,
        ),
        (day(1, 10), day(2, 1), "OPERATOR", None)
    );
    let coupons = applied_coupons(&env, sub_id).await;
    assert_eq!(
        coupons
            .iter()
            .map(|c| (c.coupon_id, c.effective_from, c.discounts_from))
            .collect::<Vec<_>>(),
        vec![(
            offer.grants[0].coupon_id.expect("its coupon"),
            day(2, 1),
            Some(day(2, 1))
        )]
    );

    bill_on(&env, &[day(2, 1), day(3, 1), day(4, 1), day(5, 1)]).await;
    assert_eq!(
        billed(&env, sub_id).await,
        vec![
            (day(1, 1), 3900, 0),
            (day(2, 1), 3900, 780),
            (day(3, 1), 3900, 780),
            (day(4, 1), 3900, 780),
            (day(5, 1), 3900, 0),
        ]
    );
}

/// A code limited to one redemption, redeemed on Uber's running subscription on January 10:
/// checked, counted once, recorded as a `COUPON` application naming it whose item is its applied
/// coupon, discounting from February. Spotify's redemption of it is then refused, nothing counted.
/// Rules: R-181, R-183, R-184
#[rstest]
#[tokio::test]
async fn a_code_redeemed_on_a_running_subscription_is_checked_counted_and_recorded(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let coupon_id = env.create_limited_redemption_coupon("ONCE20", 20, 1).await;
    let uber = starter().create(env.services()).await;
    let spotify = starter()
        .customer(CUST_SPOTIFY_ID)
        .create(env.services())
        .await;

    env.set_now(at(1, 10, 12));
    let redeemed = redeem(&env, uber, "ONCE20").await.expect("redeemed");
    assert_eq!(redeemed.coupon_id, coupon_id);
    let coupons = applied_coupons(&env, uber).await;
    assert_eq!(
        coupons
            .iter()
            .map(|c| (c.id, c.coupon_id, c.effective_from, c.discounts_from))
            .collect::<Vec<_>>(),
        vec![(
            redeemed.applied_coupon_id.expect("its applied coupon"),
            coupon_id,
            day(2, 1),
            Some(day(2, 1))
        )]
    );
    let application = only_application(&env, uber).await;
    assert_eq!(application.id, redeemed.application_id);
    assert_eq!(
        (
            application.coupon_id,
            application.source.as_str(),
            application.start_on,
            application.billing_start_on,
        ),
        (Some(coupon_id), "COUPON", day(1, 10), day(2, 1))
    );
    let mut conn = env.conn().await;
    let items = OfferApplicationItemRow::list_by_applications(&mut conn, &[application.id])
        .await
        .expect("its items");
    drop(conn);
    assert_eq!(
        items
            .iter()
            .map(|i| (i.kind.as_str(), i.target_id))
            .collect::<Vec<_>>(),
        vec![("APPLIED_COUPON", coupons[0].id.as_uuid())]
    );
    let counted = env
        .store()
        .get_coupon_by_id(TENANT_ID, coupon_id)
        .await
        .expect("the coupon");
    assert_eq!(counted.redemption_count, 1);
    assert!(counted.last_redemption_at.is_some());

    assert_eq!(
        refusal(redeem(&env, spotify, "ONCE20").await),
        Some(OfferRefusal::NotRedeemable(NotRedeemable::LimitReached))
    );
    assert!(applications(&env, spotify).await.is_empty());
    assert_eq!(
        env.store()
            .get_coupon_by_id(TENANT_ID, coupon_id)
            .await
            .expect("the coupon")
            .redemption_count,
        1
    );
}

/// An offer with a trial is given at a creation only: named on a running subscription, or given
/// by a code redeemed on it, it is refused and writes nothing.
/// Rules: R-184
#[rstest]
#[tokio::test]
async fn an_offer_with_a_trial_is_refused_on_a_running_subscription(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let sub_id = starter().create(env.services()).await;
    let trial = catalog_offer(
        &env,
        Some(OfferTrial::from_terms(TrialTerms::days(14, None))),
        vec![discount(dec!(20), 3)],
    )
    .await;
    assert_eq!(
        refusal(apply(&env, sub_id, trial.id).await),
        Some(OfferRefusal::TrialNotApplicable)
    );
    env.create_coupon(CouponNew {
        code: "TRIAL14".to_string(),
        description: String::new(),
        tenant_id: TENANT_ID,
        terms: CouponTerms::Offer(trial.id),
        expires_at: None,
        redemption_limit: None,
        recurring_value: None,
        reusable: false,
        plan_ids: vec![],
    })
    .await;
    let refused = refusal(redeem(&env, sub_id, "TRIAL14").await);
    assert!(
        matches!(
            refused,
            Some(
                OfferRefusal::TrialNotApplicable
                    | OfferRefusal::NotApplicable(NotApplicable::Trial)
            )
        ),
        "{refused:?}"
    );
    assert!(applications(&env, sub_id).await.is_empty());
    assert!(applied_coupons(&env, sub_id).await.is_empty());
}

/// A subscription set to cancel, or to change plan, at its period's end is given nothing mid-life.
/// Rules: R-184
#[rstest]
#[tokio::test]
async fn an_offer_is_refused_with_a_pending_cancellation_or_plan_change(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let offer = catalog_offer(&env, None, vec![discount(dec!(20), 3)]).await;
    env.create_reusable_coupon("STAY20", 20).await;

    let cancelling = starter().create(env.services()).await;
    env.services()
        .cancel_subscription(
            Actor::System,
            cancelling,
            TENANT_ID,
            None,
            CancellationEffectiveAt::EndOfBillingPeriod,
        )
        .await
        .expect("cancelled at the period's end");
    assert!(is_precondition(apply(&env, cancelling, offer.id).await));
    assert!(is_precondition(redeem(&env, cancelling, "STAY20").await));

    let changing = starter().create(env.services()).await;
    env.services()
        .schedule_plan_change(
            Actor::System,
            changing,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("a change at the period's end");
    assert!(is_precondition(apply(&env, changing, offer.id).await));
    assert!(is_precondition(redeem(&env, changing, "STAY20").await));

    for sub_id in [cancelling, changing] {
        assert!(applications(&env, sub_id).await.is_empty());
        assert!(applied_coupons(&env, sub_id).await.is_empty());
    }
}

/// Ending on February 1, the day its discounts would start, the subscription is refused an offer
/// discounting, and a code.
/// Rules: R-184
#[rstest]
#[tokio::test]
async fn an_offer_is_refused_when_the_subscription_ends_before_its_discount_starts(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let sub_id = starter().end_date(day(2, 1)).create(env.services()).await;
    let offer = catalog_offer(&env, None, vec![discount(dec!(20), 3)]).await;
    env.create_reusable_coupon("LAST20", 20).await;

    assert_eq!(
        refusal(apply(&env, sub_id, offer.id).await),
        Some(OfferRefusal::NotApplicable(NotApplicable::EndsBefore))
    );
    assert_eq!(
        refusal(redeem(&env, sub_id, "LAST20").await),
        Some(OfferRefusal::NotApplicable(NotApplicable::EndsBefore))
    );
    assert!(applications(&env, sub_id).await.is_empty());
    assert!(applied_coupons(&env, sub_id).await.is_empty());
}

/// An offer is applied once to a subscription, a code redeemed once on it: asked again, each is
/// refused as already applied and writes nothing more, the code counted once.
/// Rules: R-173, R-183
#[rstest]
#[tokio::test]
async fn the_same_offer_applied_twice_is_refused_and_a_replay_writes_nothing(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let sub_id = starter().create(env.services()).await;
    let offer = catalog_offer(&env, None, vec![discount(dec!(20), 3)]).await;
    let coupon_id: CouponId = env.create_reusable_coupon("AGAIN10", 10).await;

    apply(&env, sub_id, offer.id).await.expect("applied");
    assert_eq!(
        refusal(apply(&env, sub_id, offer.id).await),
        Some(OfferRefusal::AlreadyApplied)
    );
    redeem(&env, sub_id, "AGAIN10").await.expect("redeemed");
    assert_eq!(
        refusal(redeem(&env, sub_id, "AGAIN10").await),
        Some(OfferRefusal::AlreadyApplied)
    );

    assert_eq!(applications(&env, sub_id).await.len(), 2);
    assert_eq!(applied_coupons(&env, sub_id).await.len(), 2);
    assert_eq!(
        env.store()
            .get_coupon_by_id(TENANT_ID, coupon_id)
            .await
            .expect("the coupon")
            .redemption_count,
        1
    );
}

/// An offer an operator applied to a running subscription counts as given: once it gives a trial
/// too, as Starter's start offer, the customer's next subscription gets no trial from it.
/// Rules: R-173, R-159
#[rstest]
#[tokio::test]
async fn an_offer_applied_by_an_operator_counts_for_its_trial(#[future] test_env: TestEnv) {
    use meteroid_domain::offers::{OfferPatch, StartOfferChange};
    use meteroid_domain::trials::{TrialEndAction, TrialWithoutCard};
    let env = test_env.await;
    env.set_now(at(1, 5, 12));
    let loyalty = catalog_offer(&env, None, vec![discount(dec!(10), 2)]).await;
    let first = starter().create(env.services()).await;
    apply(&env, first, loyalty.id)
        .await
        .expect("given by an operator");
    env.services()
        .update_offer(
            TENANT_ID,
            loyalty.id,
            OfferPatch {
                trial: Some(Some(OfferTrial {
                    days: 14,
                    free: true,
                    trial_plan_id: None,
                    card_required: false,
                    end_action: TrialEndAction::Convert,
                    without_card: TrialWithoutCard::AwaitPayment,
                })),
                ..OfferPatch::default()
            },
        )
        .await
        .expect("a trial added to the offer");
    env.services()
        .set_plan_start_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            PLAN_STARTER_ID,
            StartOfferChange::Catalog(loyalty.id),
        )
        .await
        .expect("Starter starts with it");

    let second = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 5))
        .on_start()
        .create(env.services())
        .await;
    assert!(
        env.services()
            .subscription_trial(TENANT_ID, second)
            .await
            .expect("its trial read")
            .is_none(),
        "the offer was given once already"
    );
}
