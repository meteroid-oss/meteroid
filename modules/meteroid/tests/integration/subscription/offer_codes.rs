//! One check of a code on every path, and its redemption recorded as an application of the offer
//! it gives (R-181, R-182, R-183). Starter is 29.00 + Seats 10.00 a month in EUR, LeetCode 35.00;
//! neither has a trial of its own.

use std::collections::BTreeMap;

use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, CheckoutSessionId, CouponId, CustomerId, OfferId, SubscriptionId,
};
use diesel_models::applied_coupons::{AppliedCouponDetailedRow, AppliedCouponRow};
use diesel_models::offers::{OfferApplicationItemRow, OfferApplicationRow};
use meteroid_domain::StoreResult;
use meteroid_domain::checkout_sessions::{
    CheckoutCompletionResult, CheckoutType, CreateCheckoutSession,
};
use meteroid_domain::connectors::MockChargeBehavior;
use meteroid_domain::coupons::{CouponDiscount, CouponNew, CouponOptions, CouponTerms};
use meteroid_domain::credit::CreditGrantSource;
use meteroid_domain::eligibility::CustomerFacts;
use meteroid_domain::errors::{NotRedeemable, OfferRefusal, StoreError};
use meteroid_domain::offers::{
    GrantAnchor, GrantCredit, GrantDefinition, GrantDiscount, GrantDuration, GrantWindow, Offer,
    OfferGrantNew, OfferNew, OfferTrial, StartOfferChange,
};
use meteroid_domain::trials::{TrialEligibility, TrialEndAction, TrialWithoutCard};
use meteroid_domain::{CreatedSubscription, PaymentStatusEnum};
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;
use meteroid_store::repositories::coupons::{CouponInterface, CouponInterfaceAuto};
use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
use meteroid_store::repositories::purchase_links::PurchaseLinksInterface;
use meteroid_store::services::{CheckedCode, CodeAsk, CodeContext, CodeRefusal, CodeUse};
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{
    InvoicesAssertExt, SubscriptionAssertExt, SubscriptionBuilder, TestEnv, subscription, test_env,
};
use crate::helpers::phases::{at, day};

const NOT_REDEEMABLE: &str = "This code can't be redeemed on your account.";

fn percent_off(percent: Decimal, months: u32) -> OfferGrantNew {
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

fn credit_of(amount: Decimal, days: u32) -> OfferGrantNew {
    OfferGrantNew {
        window: GrantWindow {
            anchor: GrantAnchor::Start,
            duration: GrantDuration::Days(days),
        },
        definition: GrantDefinition::Credit(GrantCredit {
            currency: "EUR".to_string(),
            amount,
            scope: Default::default(),
            amounts: Default::default(),
        }),
    }
}

fn trial_of(days: u32) -> OfferTrial {
    OfferTrial {
        days,
        free: true,
        trial_plan_id: None,
        card_required: false,
        end_action: TrialEndAction::Convert,
        without_card: TrialWithoutCard::AwaitPayment,
    }
}

async fn catalog_offer(
    env: &TestEnv,
    name: &str,
    trial: Option<OfferTrial>,
    grants: Vec<OfferGrantNew>,
) -> Offer {
    env.services()
        .create_offer(
            TENANT_ID,
            OfferNew {
                name: name.to_string(),
                description: None,
                trial,
                grants,
                eligibility: TrialEligibility::None,
            },
        )
        .await
        .expect("a catalog offer")
}

fn offer_code(code: &str, offer_id: OfferId, limit: Option<i32>, reusable: bool) -> CouponNew {
    CouponNew {
        code: code.to_owned(),
        description: String::new(),
        tenant_id: TENANT_ID,
        terms: CouponTerms::Offer(offer_id),
        expires_at: None,
        redemption_limit: limit,
        recurring_value: None,
        reusable,
        plan_ids: vec![],
    }
}

async fn create_code(env: &TestEnv, coupon: CouponNew) -> CouponId {
    env.store()
        .create_coupon_with_terms(Actor::System, coupon, CouponOptions::default())
        .await
        .expect("a coupon")
        .id
}

fn percent_code(code: &str, percent: i64, limit: Option<i32>) -> CouponNew {
    CouponNew {
        code: code.to_owned(),
        description: String::new(),
        tenant_id: TENANT_ID,
        terms: CouponDiscount::Percentage(Decimal::from(percent)).into(),
        expires_at: None,
        redemption_limit: limit,
        recurring_value: None,
        reusable: true,
        plan_ids: vec![],
    }
}

fn credit_code(code: &str, limit: Option<i32>) -> CouponNew {
    CouponNew {
        code: code.to_owned(),
        description: "Welcome credit".to_owned(),
        tenant_id: TENANT_ID,
        terms: CouponDiscount::Credit {
            currency: "EUR".to_owned(),
            amount: dec!(25),
            expires_in_days: Some(30),
            scope: Default::default(),
        }
        .into(),
        expires_at: None,
        redemption_limit: limit,
        recurring_value: None,
        reusable: false,
        plan_ids: vec![],
    }
}

fn starter(customer: CustomerId) -> SubscriptionBuilder {
    subscription()
        .customer(customer)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
}

async fn create(env: &TestEnv, builder: SubscriptionBuilder) -> StoreResult<CreatedSubscription> {
    env.services()
        .insert_subscription(Actor::User { id: USER_ID }, builder.request(), TENANT_ID)
        .await
}

fn refusal<T: std::fmt::Debug>(result: StoreResult<T>) -> Option<OfferRefusal> {
    OfferRefusal::of(&result.expect_err("refused"))
}

fn message<T: std::fmt::Debug>(result: StoreResult<T>) -> String {
    match result.expect_err("refused").current_context() {
        StoreError::InvalidArgument(message) => message.clone(),
        other => panic!("unexpected refusal {other:?}"),
    }
}

async fn applications(env: &TestEnv, sub_id: SubscriptionId) -> Vec<OfferApplicationRow> {
    let mut conn = env.conn().await;
    OfferApplicationRow::list_by_subscriptions(&mut conn, &TENANT_ID, &[sub_id])
        .await
        .expect("the offers applied")
}

async fn items(env: &TestEnv, sub_id: SubscriptionId) -> Vec<OfferApplicationItemRow> {
    let ids: Vec<_> = applications(env, sub_id)
        .await
        .iter()
        .map(|a| a.id)
        .collect();
    let mut conn = env.conn().await;
    OfferApplicationItemRow::list_by_applications(&mut conn, &ids)
        .await
        .expect("the rows offers wrote")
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

async fn redemption_count(env: &TestEnv, coupon_id: CouponId) -> i32 {
    env.store()
        .get_coupon_by_id(TENANT_ID, coupon_id)
        .await
        .expect("the coupon")
        .redemption_count
}

async fn promo_grant_count(env: &TestEnv, customer_id: CustomerId) -> usize {
    env.store()
        .customer_credit_wallets(TENANT_ID, customer_id)
        .await
        .expect("wallets")
        .into_iter()
        .flat_map(|wallet| wallet.grants)
        .filter(|grant| grant.source == CreditGrantSource::Coupon)
        .count()
}

fn preview(customer: CustomerId) -> CodeContext<'static> {
    CodeContext {
        tenant_id: TENANT_ID,
        customer: Some(customer),
        plan: Some((PLAN_STARTER_ID, PLAN_VERSION_STARTER_ID)),
        add_on_ids: &[],
        currency: Some("EUR"),
        at: common_clock::now(),
        use_: CodeUse::Preview,
    }
}

async fn check(env: &TestEnv, code: &str) -> Result<CheckedCode, CodeRefusal> {
    env.services()
        .check_coupon_code(TENANT_ID, CodeAsk::Code(code), preview(CUST_UBER_ID))
        .await
        .expect("checked")
}

async fn trial_days(env: &TestEnv, sub_id: SubscriptionId) -> Option<i64> {
    let mut conn = env.conn().await;
    diesel_models::subscription_facts::SubscriptionTrialRow::find(&mut conn, sub_id)
        .await
        .expect("its trial")
        .map(|trial| (trial.until_date - trial.from_date).num_days())
}

async fn preview_refusal(env: &TestEnv, code: &str, customer: CustomerId) -> Option<OfferRefusal> {
    env.services()
        .check_coupon_code(TENANT_ID, CodeAsk::Code(code), preview(customer))
        .await
        .expect("checked")
        .err()
        .map(|refused| refused.refusal)
}

async fn link_refusal(env: &TestEnv, code: &str) -> Option<String> {
    env.store()
        .check_coupon_code(
            TENANT_ID,
            code,
            PLAN_STARTER_ID,
            "EUR",
            &CustomerFacts::default(),
        )
        .await
        .expect("checked")
        .err()
        .map(|refused| refused.message)
}

fn session(customer: CustomerId) -> CreateCheckoutSession {
    CreateCheckoutSession {
        tenant_id: TENANT_ID,
        customer_id: customer,
        plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
        option: None,
        billing_start_date: Some(day(1, 1)),
        billing_day_anchor: Some(1),
        net_terms: None,
        offer: Default::default(),
        trial: meteroid_domain::trials::TrialRequest::None,
        end_date: None,
        auto_advance_invoices: true,
        charge_automatically: true,
        invoice_memo: None,
        purchase_order: None,
        payment_methods_config: None,
        components: None,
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

/// A checkout of `customer` whose payment of `coupon` still settles: it holds the redemption.
async fn held_by_a_checkout(
    env: &TestEnv,
    customer: CustomerId,
    coupon: CouponId,
) -> CheckoutSessionId {
    use diesel_models::run::RunQueryDsl;

    let id = env
        .store()
        .create_checkout_session(session(customer))
        .await
        .expect("a checkout session")
        .id;
    diesel::sql_query(
        "UPDATE checkout_session SET status = 'AWAITING_PAYMENT', coupon_ids = ARRAY[$1]::uuid[] \
         WHERE id = $2",
    )
    .bind::<diesel::sql_types::Uuid, _>(coupon)
    .bind::<diesel::sql_types::Uuid, _>(id)
    .execute(&mut env.conn().await)
    .await
    .expect("awaiting its payment");
    id
}

/// "Winter 2026" gives 20 % for 3 months and 25.00 credit: redeemed at a creation, its code is
/// one application of the offer naming it, whose two grants write their own rows; the code has
/// no applied coupon of its own and counts one redemption.
/// Rules: R-182, I39
#[rstest]
#[tokio::test]
async fn an_offer_coupon_redeemed_at_creation_applies_its_offers_grants_not_itself(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(
        &env,
        "Winter 2026",
        None,
        vec![percent_off(dec!(20), 3), credit_of(dec!(25), 30)],
    )
    .await;
    let code = create_code(&env, offer_code("WINTER", offer.id, None, false)).await;

    let sub_id = starter(CUST_UBER_ID)
        .no_trial()
        .coupon(code)
        .create(env.services())
        .await;

    let coupons = applied_coupons(&env, sub_id).await;
    assert!(
        coupons.iter().all(|c| c.coupon_id != code),
        "the code is never applied itself: {coupons:?}"
    );
    let grant_coupons: Vec<CouponId> = offer.grants.iter().filter_map(|g| g.coupon_id).collect();
    let mut applied: Vec<CouponId> = coupons.iter().map(|c| c.coupon_id).collect();
    applied.sort_by_key(|id| id.as_uuid());
    let mut expected = grant_coupons.clone();
    expected.sort_by_key(|id| id.as_uuid());
    assert_eq!(applied, expected);

    let applied = applications(&env, sub_id).await;
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert_eq!(
        (
            applied[0].offer_id,
            applied[0].coupon_id,
            applied[0].source.as_str()
        ),
        (offer.id, Some(code), "COUPON")
    );
    assert_eq!(
        applied[0]
            .grant_ids
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>(),
        offer.grants.iter().map(|g| g.id).collect::<Vec<_>>()
    );
    assert!(applied[0].started_at.is_some());
    assert_eq!(redemption_count(&env, code).await, 1);
    assert!(
        env.store()
            .get_coupon_by_id(TENANT_ID, code)
            .await
            .expect("the code")
            .last_redemption_at
            .is_some()
    );
    assert_eq!(promo_grant_count(&env, CUST_UBER_ID).await, 1);
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_subtotal(3900)
        .has_discount(780);
}

/// A code giving an offer limited to two redemptions: two customers redeem it, a third is
/// refused, the count stays at two.
/// Rules: R-181
#[rstest]
#[tokio::test]
async fn an_offer_coupon_counts_each_redemption_and_refuses_past_its_limit(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, "Launch", None, vec![percent_off(dec!(10), 1)]).await;
    let code = create_code(&env, offer_code("LAUNCH", offer.id, Some(2), true)).await;

    for customer in [CUST_UBER_ID, CUST_SPOTIFY_ID] {
        starter(customer)
            .no_trial()
            .coupon(code)
            .create(env.services())
            .await;
    }
    assert_eq!(redemption_count(&env, code).await, 2);
    let third = create(&env, starter(CUST_COMODO_ID).no_trial().coupon(code)).await;
    assert_eq!(
        refusal(third),
        Some(OfferRefusal::NotRedeemable(NotRedeemable::LimitReached))
    );
    assert_eq!(redemption_count(&env, code).await, 2);
}

/// A code giving an offer, not reusable, has no applied coupon of its own: the customer's second
/// subscription is refused through the application naming it.
/// Rules: R-181
#[rstest]
#[tokio::test]
async fn an_offer_coupon_not_reusable_is_refused_to_the_same_customer_through_its_application(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, "Once", None, vec![percent_off(dec!(10), 1)]).await;
    let code = create_code(&env, offer_code("ONCE", offer.id, None, false)).await;
    let first = starter(CUST_UBER_ID)
        .no_trial()
        .coupon(code)
        .create(env.services())
        .await;
    assert!(
        applied_coupons(&env, first)
            .await
            .iter()
            .all(|c| c.coupon_id != code)
    );

    let again = create(&env, starter(CUST_UBER_ID).no_trial().coupon(code)).await;
    assert_eq!(refusal(again), Some(OfferRefusal::CodeAlreadyRedeemed));
    starter(CUST_SPOTIFY_ID)
        .no_trial()
        .coupon(code)
        .create(env.services())
        .await;
    assert_eq!(redemption_count(&env, code).await, 2);
}

/// An offer giving credit makes its code once per customer, so the code cannot be reusable; its
/// redemption funds the credit by the offer's window, linked to its grant (finding 4).
/// Rules: R-182
#[rstest]
#[tokio::test]
async fn an_offer_coupon_whose_offer_gives_credit_is_once_per_customer_and_funds_its_credit(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, "Credit", None, vec![credit_of(dec!(25), 30)]).await;
    let reusable = env
        .store()
        .create_coupon_with_terms(
            Actor::System,
            offer_code("CREDIT25", offer.id, None, true),
            CouponOptions::default(),
        )
        .await
        .expect_err("a reusable code giving credit");
    assert!(matches!(
        reusable.current_context(),
        StoreError::InvalidArgument(_)
    ));
    let code = create_code(&env, offer_code("CREDIT25", offer.id, None, false)).await;

    let sub_id = starter(CUST_UBER_ID)
        .no_trial()
        .coupon(code)
        .create(env.services())
        .await;
    assert_eq!(promo_grant_count(&env, CUST_UBER_ID).await, 1);
    let kinds: Vec<String> = items(&env, sub_id)
        .await
        .into_iter()
        .map(|i| i.kind)
        .collect();
    assert!(
        kinds.iter().any(|kind| kind == "CREDIT_GRANT"),
        "its credit funded and linked: {kinds:?}"
    );

    let again = create(&env, starter(CUST_UBER_ID).no_trial().coupon(code)).await;
    assert_eq!(refusal(again), Some(OfferRefusal::CodeAlreadyRedeemed));
    assert_eq!(promo_grant_count(&env, CUST_UBER_ID).await, 1);
}

/// A code limited to one redemption, held by a checkout awaiting its payment: refused at a
/// creation, a preview, a purchase link, and in the portal; the checkout holding it is not.
/// Rules: R-181
#[rstest]
#[tokio::test]
async fn a_code_held_by_a_checkout_awaiting_payment_is_counted_at_every_path(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let held = create_code(&env, percent_code("HELD1", 10, Some(1))).await;
    let holder = held_by_a_checkout(&env, CUST_SPOTIFY_ID, held).await;

    let created = create(&env, starter(CUST_UBER_ID).no_trial().coupon(held)).await;
    assert_eq!(
        refusal(created),
        Some(OfferRefusal::NotRedeemable(NotRedeemable::LimitReached))
    );
    assert_eq!(
        preview_refusal(&env, "HELD1", CUST_UBER_ID).await,
        Some(OfferRefusal::NotRedeemable(NotRedeemable::LimitReached))
    );
    let link = link_refusal(&env, "held1").await.expect("refused");
    assert!(link.contains("has reached its redemption limit"), "{link}");

    let own = CodeContext {
        use_: CodeUse::Checkout {
            session: Some(holder),
            subscription: None,
        },
        ..preview(CUST_SPOTIFY_ID)
    };
    assert!(
        env.services()
            .check_coupon_code(TENANT_ID, CodeAsk::Code("HELD1"), own)
            .await
            .expect("checked")
            .is_ok(),
        "the checkout holding it is not refused by itself"
    );

    let credit = create_code(&env, credit_code("HELDCREDIT", Some(1))).await;
    held_by_a_checkout(&env, CUST_SPOTIFY_ID, credit).await;
    starter(CUST_UBER_ID)
        .no_trial()
        .create(env.services())
        .await;
    let portal = env
        .services()
        .redeem_coupon_credit_code(TENANT_ID, CUST_UBER_ID, "heldcredit", None)
        .await;
    assert_eq!(message(portal), NOT_REDEEMABLE);
}

/// Every redemption path of this crate records an application naming the code: a creation, an
/// activation checkout, a paid checkout's settlement, the portal and a sandbox replay. The API
/// paths (v1 and v2 creation, a v2 code on a running subscription), retention and quote paths are
/// covered where their transports are tested (`test_rest_v2_offers`).
/// Rules: R-183
#[rstest]
#[tokio::test]
async fn every_redemption_path_writes_an_application_naming_the_code(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.set_now(at(1, 1, 12));
    let named = |applications: &[OfferApplicationRow], code: CouponId| {
        applications
            .iter()
            .any(|a| a.coupon_id == Some(code) && a.source == "COUPON")
    };

    let at_creation = create_code(&env, percent_code("CREATED10", 10, None)).await;
    let created = starter(CUST_UBER_ID)
        .no_trial()
        .coupon(at_creation)
        .create(env.services())
        .await;
    assert!(
        named(&applications(&env, created).await, at_creation),
        "creation"
    );

    let at_checkout = create_code(&env, percent_code("CHECKOUT10", 10, None)).await;
    let pending = subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(day(1, 1))
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    {
        let mut conn = env.conn().await;
        env.services()
            .complete_subscription_checkout_tx(
                &mut conn,
                TENANT_ID,
                pending,
                CUST_SPOTIFY_PAYMENT_METHOD_ID,
                3150,
                "EUR".to_string(),
                Some("checkout10".to_string()),
            )
            .await
            .expect("the checkout");
    }
    env.get_subscription(pending).await.assert().is_active();
    assert!(
        named(&applications(&env, pending).await, at_checkout),
        "activation checkout"
    );

    // A self-serve checkout paid by a debit: its subscription, and the code, when it settles.
    let at_settlement = create_code(&env, percent_code("SETTLED10", 10, None)).await;
    let paid = env
        .store()
        .create_checkout_session(session(CUST_SPOTIFY_ID))
        .await
        .expect("a checkout session")
        .id;
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    let CheckoutCompletionResult::AwaitingPayment {
        mut transaction, ..
    } = env
        .services()
        .complete_checkout(
            TENANT_ID,
            paid,
            CUST_SPOTIFY_PAYMENT_METHOD_ID,
            3150,
            "EUR".to_string(),
            Some("settled10".to_string()),
        )
        .await
        .expect("the debit")
    else {
        panic!("a debit settling later");
    };
    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query(
            "UPDATE payment_transaction SET status = 'SETTLED', processed_at = $2, \
             created_at = $3 WHERE id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(transaction.id.as_uuid())
        .bind::<diesel::sql_types::Timestamp, _>(at(1, 1, 12).naive_utc())
        .bind::<diesel::sql_types::Timestamptz, _>(at(1, 1, 12))
        .execute(&mut env.conn().await)
        .await
        .expect("the debit settled");
    }
    transaction.status = PaymentStatusEnum::Settled;
    transaction.processed_at = Some(at(1, 1, 12).naive_utc());
    env.services()
        .on_payment_transaction_settled(transaction.into())
        .await
        .expect("the settlement");
    let settled = env
        .store()
        .get_checkout_session(TENANT_ID, paid)
        .await
        .expect("the checkout")
        .subscription_id
        .expect("its subscription");
    assert!(
        named(&applications(&env, settled).await, at_settlement),
        "paid checkout settlement"
    );

    let portal = create_code(&env, credit_code("PORTAL25", None)).await;
    let running = starter(CUST_COMODO_ID)
        .no_trial()
        .create(env.services())
        .await;
    env.services()
        .redeem_coupon_credit_code(TENANT_ID, CUST_COMODO_ID, "portal25", None)
        .await
        .expect("redeemed in the portal");
    assert!(named(&applications(&env, running).await, portal), "portal");
    assert_eq!(redemption_count(&env, portal).await, 1);

    // A sandbox replays its past billing only: the tenant made one, the code put in its catalog
    // at noon by the replay (a code is redeemed at a moment it existed), redeemed at 13:00.
    env.set_now(at(1, 1, 14));
    let replayed = {
        use diesel_models::run::RunQueryDsl;
        use meteroid_store::services::sandbox_replay::SandboxReplayInterface;
        let mut conn = env.conn().await;
        diesel::sql_query(format!(
            "UPDATE tenant SET environment = 'SANDBOX' WHERE id = '{}'",
            TENANT_ID.as_uuid()
        ))
        .execute(&mut conn)
        .await
        .expect("the tenant is a sandbox");
        let replayed = env
            .services()
            .create_coupon_at(Actor::System, credit_code("REPLAY25", None), at(1, 1, 12))
            .await
            .expect("a code in the sandbox's catalog since noon")
            .id;
        env.services()
            .redeem_coupon_credit_code_at(TENANT_ID, CUST_UBER_ID, "replay25", at(1, 1, 13))
            .await
            .expect("redeemed by a sandbox replay");
        replayed
    };
    assert!(
        named(&applications(&env, created).await, replayed),
        "sandbox replay"
    );
    assert_eq!(redemption_count(&env, replayed).await, 1);
}

/// A code names the live coupon it equals exactly, else trimmed, else the only one equal
/// ignoring ASCII case; two differing only in case are ambiguous for anything but the exact code.
/// Rules: R-181
#[rstest]
#[tokio::test]
async fn a_code_matches_padded_and_ascii_case_once_and_refuses_two(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    create_code(&env, percent_code("Summer10", 10, None)).await;
    create_code(&env, percent_code("SUMMER10", 20, None)).await;
    let spring = create_code(&env, percent_code("Spring5", 5, None)).await;
    assert_eq!(
        check(&env, " spring5 ").await.expect("matched").coupon.id,
        spring
    );
    assert_eq!(
        check(&env, "SUMMER10").await.expect("exact").coupon.code,
        "SUMMER10"
    );
    assert_eq!(
        check(&env, "summer10")
            .await
            .expect_err("ambiguous")
            .refusal,
        OfferRefusal::CodeAmbiguous
    );
    assert_eq!(
        check(&env, "WINTER").await.expect_err("unknown").refusal,
        OfferRefusal::CodeUnknown
    );
}

/// An expired code is `not_redeemable`/`expired` wherever it is asked: a creation, a preview, a
/// purchase link, the portal (its one answer).
/// Rules: R-181
#[rstest]
#[tokio::test]
async fn an_expired_code_reads_the_same_refusal_on_every_path(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let mut expired = percent_code("OLD10", 10, None);
    expired.expires_at = Some(at(1, 5, 0).naive_utc());
    let coupon = create_code(&env, expired).await;
    let mut expired_credit = credit_code("OLDCREDIT", None);
    expired_credit.expires_at = Some(at(1, 5, 0).naive_utc());
    create_code(&env, expired_credit).await;
    let expired_refusal = Some(OfferRefusal::NotRedeemable(NotRedeemable::Expired));

    let created = create(&env, starter(CUST_UBER_ID).no_trial().coupon(coupon)).await;
    assert_eq!(refusal(created), expired_refusal);
    assert_eq!(
        preview_refusal(&env, "old10", CUST_UBER_ID).await,
        expired_refusal
    );
    let link = link_refusal(&env, "OLD10").await.expect("refused");
    assert!(link.contains("has expired"), "{link}");

    starter(CUST_UBER_ID)
        .no_trial()
        .create(env.services())
        .await;
    let portal = env
        .services()
        .redeem_coupon_credit_code(TENANT_ID, CUST_UBER_ID, "OLDCREDIT", None)
        .await;
    assert_eq!(message(portal), NOT_REDEEMABLE);
}

/// A code giving the offer the subscription is created with, or two codes giving one offer, is
/// `already_applied`: an offer is applied once per subscription.
/// Rules: R-183, R-173
#[rstest]
#[tokio::test]
async fn a_code_giving_the_offer_the_subscription_has_is_already_applied(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, "Start", None, vec![percent_off(dec!(10), 2)]).await;
    env.services()
        .set_plan_start_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            PLAN_STARTER_ID,
            StartOfferChange::Catalog(offer.id),
        )
        .await
        .expect("the plan's start offer");
    let first = create_code(&env, offer_code("START1", offer.id, None, true)).await;
    let second = create_code(&env, offer_code("START2", offer.id, None, true)).await;

    let with_plan_offer = create(&env, starter(CUST_UBER_ID).no_trial().coupon(first)).await;
    assert_eq!(refusal(with_plan_offer), Some(OfferRefusal::AlreadyApplied));

    let two = create(
        &env,
        starter(CUST_SPOTIFY_ID)
            .no_trial()
            .offer(meteroid_domain::offers::OfferRequest::None)
            .coupons(vec![first, second]),
    )
    .await;
    assert_eq!(refusal(two), Some(OfferRefusal::AlreadyApplied));
    assert_eq!(redemption_count(&env, first).await, 0);
}

/// A code giving an offer with a 14-day trial gives it when the chosen offer has none; the
/// plan's 7-day trial wins when it has one.
/// Rules: R-172
#[rstest]
#[tokio::test]
async fn a_code_with_a_trial_offer_gives_its_trial_only_when_the_chosen_offer_has_none(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(
        &env,
        "Try it",
        Some(trial_of(14)),
        vec![percent_off(dec!(10), 1)],
    )
    .await;
    let code = create_code(&env, offer_code("TRY14", offer.id, None, true)).await;

    let coded = starter(CUST_UBER_ID)
        .coupon(code)
        .create(env.services())
        .await;
    env.get_subscription(coded).await.assert().is_trial_active();
    assert_eq!(trial_days(&env, coded).await, Some(14));

    let plan_offer = catalog_offer(&env, "Week", Some(trial_of(7)), vec![]).await;
    env.services()
        .set_plan_start_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            PLAN_STARTER_ID,
            StartOfferChange::Catalog(plan_offer.id),
        )
        .await
        .expect("the plan's start offer");
    let planned = starter(CUST_SPOTIFY_ID)
        .coupon(code)
        .create(env.services())
        .await;
    assert_eq!(trial_days(&env, planned).await, Some(7));
}

/// Its offer archived, a code is refused (`not_redeemable`/`archived`); unarchived, it is given
/// again. Archiving the offer leaves the code live.
/// Rules: R-182
#[rstest]
#[tokio::test]
async fn an_archived_offer_refuses_its_codes_and_unarchived_gives_them_again(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, "Seasonal", None, vec![percent_off(dec!(15), 1)]).await;
    let code = create_code(&env, offer_code("SEASON", offer.id, None, true)).await;

    env.services()
        .archive_offer(TENANT_ID, offer.id)
        .await
        .expect("archived");
    assert!(
        env.store()
            .get_coupon_by_id(TENANT_ID, code)
            .await
            .expect("the code")
            .archived_at
            .is_none()
    );
    let refused = create(&env, starter(CUST_UBER_ID).no_trial().coupon(code)).await;
    assert_eq!(
        refusal(refused),
        Some(OfferRefusal::NotRedeemable(NotRedeemable::Archived))
    );

    env.services()
        .unarchive_offer(TENANT_ID, offer.id)
        .await
        .expect("unarchived");
    let sub_id = starter(CUST_UBER_ID)
        .no_trial()
        .coupon(code)
        .create(env.services())
        .await;
    assert_eq!(
        applications(&env, sub_id)
            .await
            .iter()
            .map(|a| (a.offer_id, a.coupon_id))
            .collect::<Vec<_>>(),
        vec![(offer.id, Some(code))]
    );
}
