//! A subscription's grants ended early on request (R-185): each engine ends what the grant wrote
//! there, its items end and `offer.grant_ended` is sent once. Starter is 29.00 + Seats 10.00 a
//! month in advance, LeetCode 35.00.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    CouponId, CreditGrantId, EntitlementEntityId, FeatureId, OfferGrantId, PlanId, SubscriptionId,
};
use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use diesel::{ExpressionMethods, QueryDsl};
use diesel_models::applied_coupons::{AppliedCouponDetailedRow, AppliedCouponRow};
use diesel_models::customer_credit::{CustomerCreditEntryRow, CustomerCreditGrantRow};
use diesel_models::offers::{OfferApplicationItemRow, OfferApplicationRow};
use diesel_models::run::RunQueryDsl;
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::{CouponDiscount, CouponNew};
use meteroid_domain::credit::{CreditGrant, CreditGrantSource, CreditGrantState};
use meteroid_domain::entitlement_fold::GrantValue;
use meteroid_domain::entitlements::{Entitlement, FeatureKind, FeatureNew};
use meteroid_domain::enums::InvoiceStatusEnum;
use meteroid_domain::errors::{NotApplicable, OfferRefusal, StoreError};
use meteroid_domain::offers::{
    GrantAnchor, GrantCredit, GrantDefinition, GrantDiscount, GrantDuration, GrantEntitlement,
    GrantKind, GrantStatus, GrantWindow, Keep, Offer, OfferGrant, OfferGrantNew, StartOfferChange,
    SubscriptionGrant,
};
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_domain::pgmq::PgmqQueue;
use meteroid_domain::usage_alert_events::{GrantEndReason, OfferGrantEndedEvent};
use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use meteroid_store::repositories::pgmq::PgmqInterface;
use meteroid_store::services::CheckoutPaymentOutcome;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{SubscriptionBuilder, TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day};
use common_domain::timezone::UtcDay;

fn midnight(day: NaiveDate) -> DateTime<Utc> {
    day.utc_and_hms_opt(0, 0, 0).expect("midnight").and_utc()
}

/// Ended at the clock set to `at`, which kept running since.
fn ended_at_about(ends_at: Option<DateTime<Utc>>, at: DateTime<Utc>) -> bool {
    ends_at.is_some_and(|ends_at| ends_at >= at && ends_at < at + chrono::Duration::hours(1))
}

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

fn credit(amount: Decimal, days: u32) -> OfferGrantNew {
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

fn entitlement(feature_id: FeatureId, days: u32) -> OfferGrantNew {
    OfferGrantNew {
        window: GrantWindow {
            anchor: GrantAnchor::Start,
            duration: GrantDuration::Days(days),
        },
        definition: GrantDefinition::Entitlement(GrantEntitlement {
            feature_id,
            value: GrantValue::Boolean(true),
            effect: None,
        }),
    }
}

async fn feature(env: &TestEnv, code: &str) -> FeatureId {
    env.store()
        .create_feature(
            Actor::System,
            FeatureNew {
                group: None,
                tenant_id: TENANT_ID,
                product_id: None,
                name: code.into(),
                code: code.into(),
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
        .expect("a feature")
        .id
}

async fn start_offer(env: &TestEnv, plan: PlanId, grants: Vec<OfferGrantNew>) -> Offer {
    env.services()
        .set_plan_start_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            plan,
            StartOfferChange::Inline {
                trial: Keep::Set(None),
                grants: Keep::Set(grants),
                eligibility: None,
            },
        )
        .await
        .expect("the plan's start offer")
        .expect("a start offer")
        .offer
}

fn grant_of(offer: &Offer, kind: GrantKind) -> &OfferGrant {
    offer
        .grants
        .iter()
        .find(|grant| grant.kind() == kind)
        .unwrap_or_else(|| panic!("a {kind:?} grant: {:?}", offer.grants))
}

fn starter() -> SubscriptionBuilder {
    subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
}

async fn end_grant(env: &TestEnv, sub_id: SubscriptionId, grant: OfferGrantId) -> StoreResult<()> {
    env.services()
        .end_grant(Actor::User { id: USER_ID }, TENANT_ID, sub_id, grant)
        .await
}

async fn end_coupon(env: &TestEnv, sub_id: SubscriptionId, coupon: CouponId) -> StoreResult<()> {
    env.services()
        .end_coupon(Actor::User { id: USER_ID }, TENANT_ID, sub_id, coupon)
        .await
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

async fn promo_grants(env: &TestEnv) -> Vec<CreditGrant> {
    env.store()
        .customer_credit_wallets(TENANT_ID, CUST_UBER_ID)
        .await
        .expect("wallets")
        .into_iter()
        .flat_map(|wallet| wallet.grants)
        .filter(|grant| grant.source == CreditGrantSource::Coupon)
        .collect()
}

async fn grant_row(env: &TestEnv, id: CreditGrantId) -> CustomerCreditGrantRow {
    let mut conn = env.conn().await;
    CustomerCreditGrantRow::list_by_ids_scoped(&mut conn, TENANT_ID, &[id])
        .await
        .expect("the grant")
        .remove(0)
        .grant
}

async fn entitlements(env: &TestEnv, sub_id: SubscriptionId) -> Vec<Entitlement> {
    env.store()
        .list_entitlements_by_entity(EntitlementEntityId::Subscription(sub_id), TENANT_ID)
        .await
        .expect("the subscription's entitlements")
}

async fn grants(env: &TestEnv, sub_id: SubscriptionId) -> Vec<SubscriptionGrant> {
    env.services()
        .subscription_grants(TENANT_ID, sub_id)
        .await
        .expect("the subscription's grants")
}

fn status_of(grants: &[SubscriptionGrant], id: OfferGrantId) -> GrantStatus {
    grants
        .iter()
        .find(|grant| grant.grant.id == id)
        .unwrap_or_else(|| panic!("the grant {id}: {grants:?}"))
        .status
}

/// The `offer.grant_ended` events published for `grant` so far.
async fn ended_events(env: &TestEnv, grant: OfferGrantId) -> Vec<OfferGrantEndedEvent> {
    env.store()
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(1000),
            MessageReadVtSec(0),
        )
        .await
        .expect("webhook queue")
        .into_iter()
        .filter_map(|message| message.message)
        .filter_map(|message| serde_json::from_value::<OutboxEvent>(message.0).ok())
        .filter_map(|event| match event {
            OutboxEvent::OfferGrantEnded(ended) if ended.grant_id == grant => Some(*ended),
            _ => None,
        })
        .collect()
}

/// January's invoice, finalized.
async fn issued_january(env: &TestEnv, sub_id: SubscriptionId) -> meteroid_domain::Invoice {
    let january = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(1, 1))
        .expect("January's invoice");
    if january.status == InvoiceStatusEnum::Draft {
        env.manual_finalize_invoice(january.id)
            .await
            .expect("January finalized");
    }
    let january = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == january.id)
        .expect("January's invoice");
    assert_eq!(january.status, InvoiceStatusEnum::Finalized);
    january
}

/// Starter's start offer, 20% for three months: January issued at 31.20, the grant ended on
/// January 10 takes its applied coupon off February's invoice; January keeps its discount.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_a_discount_grant_takes_it_off_the_next_invoice_and_keeps_issued_ones(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![discount(dec!(20), 3)]).await;
    let grant = grant_of(&offer, GrantKind::Discount).id;
    let sub_id = starter().create(env.services()).await;
    let january = issued_january(&env, sub_id).await;
    assert_eq!((january.subtotal, january.discount), (3900, 780));

    env.set_now(at(1, 10, 12));
    end_grant(&env, sub_id, grant).await.expect("ended");
    let coupons = applied_coupons(&env, sub_id).await;
    assert_eq!(coupons.len(), 1, "{coupons:?}");
    assert!(!coupons[0].is_active);
    assert!(
        items(&env, sub_id)
            .await
            .iter()
            .all(|i| i.ended_at.is_some())
    );
    assert_eq!(
        status_of(&grants(&env, sub_id).await, grant),
        GrantStatus::Ended
    );

    env.set_now(at(2, 1, 6));
    for _ in 0..10 {
        if env.run_billing_controller().await == 0 {
            break;
        }
    }
    let invoices = env.get_invoices(sub_id).await;
    let january = invoices
        .iter()
        .find(|invoice| invoice.id == january.id)
        .expect("January's invoice");
    assert_eq!(january.discount, 780, "an issued invoice keeps it");
    let february = invoices
        .iter()
        .find(|invoice| invoice.billing_period_start == day(2, 1))
        .expect("February's invoice");
    assert_eq!((february.subtotal, february.discount), (3900, 0));
}

/// Starter's start offer gives 50.00 of credit for 90 days; January's invoice draws on it. Ended
/// on January 10, what is left lapses then, ledgered as ended early; January keeps what it drew.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_a_credit_grant_lapses_what_is_left_now(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![credit(dec!(50), 90)]).await;
    let grant = grant_of(&offer, GrantKind::Credit).id;
    let sub_id = starter().create(env.services()).await;
    let january = issued_january(&env, sub_id).await;
    let funded = promo_grants(&env).await;
    assert_eq!(funded.len(), 1, "{funded:?}");
    let (funded_id, left) = (funded[0].id, funded[0].remaining_minor);
    assert!(left > 0, "some credit is left: {funded:?}");

    env.set_now(at(1, 10, 12));
    end_grant(&env, sub_id, grant).await.expect("ended");
    let row = grant_row(&env, funded_id).await;
    assert!(ended_at_about(row.ends_at, at(1, 10, 12)), "{row:?}");
    assert_eq!(row.end_reason.as_deref(), Some("REVOKED"));
    assert_eq!(
        status_of(&grants(&env, sub_id).await, grant),
        GrantStatus::Ended
    );

    // The sweep lapses as of the clock: never a moment ahead of it.
    env.set_now(at(1, 10, 13));
    env.store()
        .expire_customer_credit_for(TENANT_ID, CUST_UBER_ID, at(1, 10, 13))
        .await
        .expect("expiry sweep");
    let lapsed = promo_grants(&env)
        .await
        .into_iter()
        .find(|grant| grant.id == funded_id)
        .expect("the funded grant");
    assert_eq!(
        (lapsed.state, lapsed.remaining_minor, lapsed.expired_minor),
        (CreditGrantState::Expired, 0, Some(left))
    );
    let mut conn = env.conn().await;
    let movements: Vec<(String, i64, Option<String>)> =
        CustomerCreditEntryRow::list_by_grant(&mut conn, TENANT_ID, funded_id)
            .await
            .expect("movements")
            .into_iter()
            .map(|entry| (entry.kind, entry.amount, entry.reason))
            .collect();
    drop(conn);
    assert_eq!(
        movements.last(),
        Some(&("EXPIRY".to_string(), -left, Some("Ended early".to_string()))),
        "{movements:?}"
    );
    let kept = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.id == january.id)
        .expect("January's invoice");
    assert_eq!(kept.promotional_credits, january.promotional_credits);
}

/// Starter's start offer gives SSO for 30 days from January 1; ended on January 10, its row ends
/// then, 00:00 UTC.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_an_entitlement_grant_ends_its_row_today(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let sso = feature(&env, "sso").await;
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![entitlement(sso, 30)]).await;
    let grant = grant_of(&offer, GrantKind::Entitlement).id;
    let sub_id = starter().create(env.services()).await;
    let rows = entitlements(&env, sub_id).await;
    assert_eq!(
        rows.iter()
            .map(|row| (row.valid_from, row.valid_until))
            .collect::<Vec<_>>(),
        vec![(Some(midnight(day(1, 1))), Some(midnight(day(1, 31))))]
    );

    env.set_now(at(1, 10, 12));
    end_grant(&env, sub_id, grant).await.expect("ended");
    let rows = entitlements(&env, sub_id).await;
    assert_eq!(
        rows.iter()
            .map(|row| (row.feature_id, row.valid_from, row.valid_until))
            .collect::<Vec<_>>(),
        vec![(sso, Some(midnight(day(1, 1))), Some(midnight(day(1, 10))))]
    );
    assert!(
        items(&env, sub_id)
            .await
            .iter()
            .all(|i| i.ended_at.is_some())
    );
    assert_eq!(
        status_of(&grants(&env, sub_id).await, grant),
        GrantStatus::Ended
    );
}

/// Ended on request, a grant sends `offer.grant_ended` once, reason `revoked`.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_a_grant_publishes_offer_grant_ended_once_with_reason_revoked(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![discount(dec!(20), 3)]).await;
    let grant = grant_of(&offer, GrantKind::Discount).id;
    let sub_id = starter().create(env.services()).await;

    env.set_now(at(1, 10, 12));
    end_grant(&env, sub_id, grant).await.expect("ended");
    end_grant(&env, sub_id, grant).await.expect("ended again");
    let events = ended_events(&env, grant).await;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        (
            events[0].reason,
            events[0].subscription_id,
            events[0].offer_id
        ),
        (GrantEndReason::Revoked, sub_id, offer.id)
    );
}

/// Starter's start offer, 20% for 3 months: an immediate change to Pro, which does not name it,
/// on January 10 ends the grant then, `offer.grant_ended` sent once, reason `plan_changed`.
/// Rules: B13
#[rstest]
#[tokio::test]
async fn a_switch_off_its_start_offer_s_plans_ends_the_grant_with_reason_plan_changed(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![discount(dec!(20), 3)]).await;
    let grant = grant_of(&offer, GrantKind::Discount).id;
    let sub_id = starter().create(env.services()).await;

    env.set_now(at(1, 10, 12));
    env.services()
        .apply_plan_change_immediate(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("Pro from January 10");
    let events = ended_events(&env, grant).await;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].reason, GrantEndReason::PlanChanged);
    assert_eq!(
        status_of(&grants(&env, sub_id).await, grant),
        GrantStatus::Ended
    );
}

/// An offer an operator gave the customer, 20% for 3 months, is the customer's whatever the plan:
/// an immediate change to Pro keeps the grant.
/// Rules: B13
#[rstest]
#[tokio::test]
async fn a_switch_keeps_an_offer_given_to_the_customer(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = env
        .services()
        .create_offer(
            TENANT_ID,
            meteroid_domain::offers::OfferNew {
                name: "Loyalty".to_string(),
                description: None,
                trial: None,
                grants: vec![discount(dec!(20), 3)],
                eligibility: meteroid_domain::trials::TrialEligibility::Offer,
            },
        )
        .await
        .expect("a catalog offer");
    let grant = grant_of(&offer, GrantKind::Discount).id;
    let sub_id = starter().create(env.services()).await;
    env.services()
        .apply_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            sub_id,
            offer.id,
            meteroid_domain::offers::OfferSource::Operator,
        )
        .await
        .expect("given by an operator");

    env.set_now(at(1, 10, 12));
    env.services()
        .apply_plan_change_immediate(
            Actor::System,
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("Pro from January 10");
    assert!(ended_events(&env, grant).await.is_empty());
    assert_ne!(
        status_of(&grants(&env, sub_id).await, grant),
        GrantStatus::Ended
    );
}

/// LeetCode's start offer gives 25.00 of credit and SSO, its subscription awaiting its checkout:
/// the credit's grant ends (its applied coupon deactivated, nothing funded once paid); SSO's,
/// which wrote nothing yet, is refused and given at the start.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_a_grant_of_a_subscription_not_started_is_refused(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.set_now(at(1, 1, 9));
    let sso = feature(&env, "sso").await;
    let offer = start_offer(
        &env,
        PLAN_LEETCODE_ID,
        vec![credit(dec!(25), 30), entitlement(sso, 30)],
    )
    .await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(day(1, 1))
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    let refused = end_grant(&env, sub_id, grant_of(&offer, GrantKind::Entitlement).id).await;
    assert_eq!(
        OfferRefusal::of(&refused.expect_err("refused")),
        Some(OfferRefusal::NotApplicable(NotApplicable::NothingWritten))
    );
    end_grant(&env, sub_id, grant_of(&offer, GrantKind::Credit).id)
        .await
        .expect("its applied coupon ended");
    assert!(
        applied_coupons(&env, sub_id)
            .await
            .iter()
            .all(|c| !c.is_active)
    );

    env.set_now(at(1, 3, 9));
    let mut conn = env.conn().await;
    let (_, outcome) = env
        .services()
        .complete_subscription_checkout_tx(
            &mut conn,
            TENANT_ID,
            sub_id,
            CUST_UBER_PAYMENT_METHOD_ID,
            3500,
            "EUR".to_string(),
            None,
        )
        .await
        .expect("the checkout");
    drop(conn);
    assert_eq!(outcome, CheckoutPaymentOutcome::Settled);
    assert!(promo_grants(&env).await.is_empty(), "nothing funded");
    assert_eq!(entitlements(&env, sub_id).await.len(), 1);
}

/// A percentage code and a credit code redeemed before codes were recorded as applications (as an
/// older release did: their applications removed here): ending them deactivates their applied
/// coupons, ends the credit funded, and sends no `offer.grant_ended`. A code not redeemed on the
/// subscription is not found.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_a_legacy_coupon_redemption_deactivates_it_without_event(
    #[future] test_env: TestEnv,
) {
    use diesel_models::schema::offer_application::dsl as a;
    use diesel_models::schema::offer_application_item::dsl as i;

    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let percentage = env.create_percentage_coupon("OLD10", 10).await;
    let credit_code = env
        .create_coupon(CouponNew {
            code: "OLD25".to_owned(),
            description: "Welcome".to_owned(),
            tenant_id: TENANT_ID,
            terms: CouponDiscount::Credit {
                currency: "EUR".to_owned(),
                amount: dec!(25),
                expires_in_days: Some(30),
                scope: Default::default(),
            }
            .into(),
            expires_at: None,
            redemption_limit: None,
            recurring_value: None,
            reusable: false,
            plan_ids: vec![],
        })
        .await;
    let sub_id = starter()
        .coupons(vec![percentage, credit_code])
        .create(env.services())
        .await;
    let ids: Vec<_> = applications(&env, sub_id)
        .await
        .iter()
        .map(|a| a.id)
        .collect();
    let mut conn = env.conn().await;
    diesel::delete(i::offer_application_item.filter(i::application_id.eq_any(ids.clone())))
        .execute(&mut conn)
        .await
        .expect("items removed");
    diesel::delete(a::offer_application.filter(a::id.eq_any(ids.clone())))
        .execute(&mut conn)
        .await
        .expect("applications removed");
    drop(conn);
    let funded = promo_grants(&env).await;
    assert_eq!(funded.len(), 1, "{funded:?}");

    env.set_now(at(1, 10, 12));
    end_coupon(&env, sub_id, percentage).await.expect("ended");
    end_coupon(&env, sub_id, credit_code).await.expect("ended");
    let coupons = applied_coupons(&env, sub_id).await;
    assert_eq!(coupons.len(), 2, "{coupons:?}");
    assert!(coupons.iter().all(|c| !c.is_active), "{coupons:?}");
    let row = grant_row(&env, funded[0].id).await;
    assert!(ended_at_about(row.ends_at, at(1, 10, 12)), "{row:?}");
    assert_eq!(row.end_reason.as_deref(), Some("REVOKED"));
    let published = env
        .store()
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(1000),
            MessageReadVtSec(0),
        )
        .await
        .expect("webhook queue")
        .into_iter()
        .filter_map(|message| message.message)
        .filter_map(|message| serde_json::from_value::<OutboxEvent>(message.0).ok())
        .filter(|event| matches!(event, OutboxEvent::OfferGrantEnded(_)))
        .count();
    assert_eq!(published, 0);

    let other = env.create_percentage_coupon("NEVER", 10).await;
    let missing = end_coupon(&env, sub_id, other)
        .await
        .expect_err("not redeemed");
    assert!(
        matches!(missing.current_context(), StoreError::ValueNotFound(_)),
        "{missing:?}"
    );
}

/// A grant ended twice: the second end changes nothing, its items keep their end.
/// Rules: R-185
#[rstest]
#[tokio::test]
async fn ending_an_ended_grant_changes_nothing(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![credit(dec!(50), 90)]).await;
    let grant = grant_of(&offer, GrantKind::Credit).id;
    let sub_id = starter().create(env.services()).await;
    let funded = promo_grants(&env).await;
    assert_eq!(funded.len(), 1, "{funded:?}");

    env.set_now(at(1, 10, 12));
    end_grant(&env, sub_id, grant).await.expect("ended");
    let credit_end = grant_row(&env, funded[0].id).await.ends_at;
    assert!(ended_at_about(credit_end, at(1, 10, 12)), "{credit_end:?}");
    let ended: Vec<_> = items(&env, sub_id)
        .await
        .into_iter()
        .map(|i| (i.kind, i.target_id, i.ended_at))
        .collect();
    assert!(ended.iter().all(|(_, _, at)| at.is_some()), "{ended:?}");

    env.set_now(at(1, 12, 12));
    end_grant(&env, sub_id, grant).await.expect("ended again");
    assert_eq!(
        items(&env, sub_id)
            .await
            .into_iter()
            .map(|i| (i.kind, i.target_id, i.ended_at))
            .collect::<Vec<_>>(),
        ended
    );
    assert_eq!(grant_row(&env, funded[0].id).await.ends_at, credit_end);
    assert_eq!(ended_events(&env, grant).await.len(), 1);
}

/// The row an entitlement grant writes is the grant's: edited or removed alone it is refused,
/// ended with the grant it is.
/// Rules: R-208, R-185
#[rstest]
#[tokio::test]
async fn an_entitlement_a_grant_writes_changes_only_with_the_grant(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let sso = feature(&env, "sso").await;
    let offer = start_offer(&env, PLAN_STARTER_ID, vec![entitlement(sso, 30)]).await;
    let grant = grant_of(&offer, GrantKind::Entitlement).id;
    let sub_id = starter().create(env.services()).await;
    let row = entitlements(&env, sub_id).await.remove(0);
    let actor = Actor::User { id: USER_ID };

    let removed = env
        .store()
        .delete_entitlement(&actor, row.id, TENANT_ID)
        .await
        .expect_err("removed alone");
    assert!(
        matches!(removed.current_context(), StoreError::FailedPrecondition(_)),
        "{removed:?}"
    );
    let edited = env
        .store()
        .update_entitlement(
            &actor,
            row.id,
            TENANT_ID,
            meteroid_domain::entitlements::EntitlementUpdate {
                reason: Some(Some("by hand".to_string())),
                ..Default::default()
            },
        )
        .await
        .expect_err("edited alone");
    assert!(
        matches!(edited.current_context(), StoreError::FailedPrecondition(_)),
        "{edited:?}"
    );

    env.set_now(at(1, 10, 12));
    end_grant(&env, sub_id, grant).await.expect("ended");
    assert_eq!(
        entitlements(&env, sub_id)
            .await
            .iter()
            .map(|row| row.valid_until)
            .collect::<Vec<_>>(),
        vec![Some(midnight(day(1, 10)))]
    );
}
