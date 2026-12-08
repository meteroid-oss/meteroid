//! Coupon terms: a coupon's validity start, its fixed amounts per currency and who may redeem
//! it; a plan's eligibility, set live.
use std::collections::BTreeMap;

use rstest::rstest;
use rust_decimal::Decimal;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, TestEnv, subscription, test_env};
use common_domain::actor::Actor;
use common_domain::ids::CouponId;
use meteroid_domain::PlanVersionFilter;
use meteroid_domain::coupons::{CouponDiscount, CouponNew, CouponOptions};
use meteroid_domain::eligibility::{Eligibility, PropertyMatch};
use meteroid_store::repositories::coupons::{CouponInterface, CouponInterfaceAuto};
use meteroid_store::repositories::{EligibilityInterface, PlansInterface};

fn fixed(code: &str, amount: i64, currency: &str) -> CouponNew {
    CouponNew {
        code: code.to_string(),
        description: format!("{amount} {currency} off"),
        tenant_id: TENANT_ID,
        terms: CouponDiscount::Fixed {
            amount: Decimal::from(amount),
            currency: currency.to_string(),
        }
        .into(),
        expires_at: None,
        redemption_limit: None,
        recurring_value: None,
        reusable: true,
        plan_ids: vec![],
    }
}

async fn create(env: &TestEnv, coupon: CouponNew, terms: CouponOptions) -> CouponId {
    env.store()
        .create_coupon_with_terms(Actor::System, coupon, terms)
        .await
        .expect("coupon created")
        .id
}

/// The refusal of a subscription to the EUR plan with `coupon_id`, `None` when it was created.
async fn refusal(env: &TestEnv, coupon_id: CouponId) -> Option<String> {
    let request = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .request();
    env.services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .err()
        .map(|e| format!("{e:?}"))
}

#[rstest]
#[tokio::test]
async fn a_coupon_is_refused_before_it_is_valid(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let later = common_clock::now().naive_utc() + chrono::Duration::days(30);
    let coupon_id = create(
        &env,
        fixed("SOON10", 10, "EUR"),
        CouponOptions {
            valid_from: Some(later),
            ..Default::default()
        },
    )
    .await;

    let refused = refusal(&env, coupon_id).await.expect("refused");
    assert!(refused.contains("not valid yet"), "{refused}");
}

#[rstest]
#[tokio::test]
async fn a_fixed_coupon_with_no_amount_in_the_currency_is_refused(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon_id = create(
        &env,
        fixed("USDONLY", 10, "USD"),
        CouponOptions {
            fixed_amounts: BTreeMap::from([("GBP".to_owned(), Decimal::from(8))]),
            ..Default::default()
        },
    )
    .await;

    let refused = refusal(&env, coupon_id).await.expect("refused");
    assert!(refused.contains("has no amount in EUR"), "{refused}");
}

/// A USD coupon priced 10 EUR too takes 10 EUR off an EUR subscription.
#[rstest]
#[tokio::test]
async fn a_fixed_coupon_takes_its_amount_in_the_subscription_currency(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon_id = create(
        &env,
        fixed("WORLD5", 5, "USD"),
        CouponOptions {
            fixed_amounts: BTreeMap::from([("EUR".to_owned(), Decimal::from(10))]),
            ..Default::default()
        },
    )
    .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(4900)
        .has_discount(1000)
        .has_total(3900)
        .has_coupons_count(1);
}

/// A redeemed coupon keeps its discount: an amount cannot be changed or removed, a currency
/// can be added.
#[rstest]
#[tokio::test]
async fn a_redeemed_coupon_keeps_its_discount(#[future] test_env: TestEnv) {
    use meteroid_domain::coupons::CouponPatch;
    use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

    let env = test_env.await;
    let coupon_id = create(
        &env,
        fixed("WORLD5", 5, "USD"),
        CouponOptions {
            fixed_amounts: BTreeMap::from([("EUR".to_owned(), Decimal::from(10))]),
            ..Default::default()
        },
    )
    .await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;
    let patch = |fixed_amounts: BTreeMap<String, Decimal>| CouponPatch {
        id: coupon_id,
        tenant_id: TENANT_ID,
        description: None,
        discount: None,
        plan_ids: None,
        add_on_ids: None,
        eligibility: None,
        valid_from: None,
        expires_at: None,
        fixed_amounts: Some(fixed_amounts),
        duration_months: None,
        offer_id: None,
        charges: None,
    };

    let refusal = |fixed_amounts| {
        let store = env.store();
        async move {
            let refused = store
                .update_coupon(Actor::System, patch(fixed_amounts))
                .await
                .expect_err("refused");
            format!("{refused:?}")
        }
    };
    for fixed_amounts in [
        BTreeMap::new(),
        BTreeMap::from([("EUR".to_owned(), Decimal::from(20))]),
    ] {
        let refused = refusal(fixed_amounts).await;
        assert!(
            refused.contains("its discount can no longer change"),
            "{refused}"
        );
    }
    let percentage = env
        .store()
        .update_coupon(
            Actor::System,
            CouponPatch {
                discount: Some(CouponDiscount::Percentage(Decimal::from(5))),
                fixed_amounts: Some(BTreeMap::new()),
                ..patch(BTreeMap::new())
            },
        )
        .await
        .expect_err("refused");
    assert!(
        format!("{percentage:?}").contains("its discount can no longer change"),
        "{percentage:?}"
    );

    env.store()
        .update_coupon(
            Actor::System,
            patch(BTreeMap::from([
                ("EUR".to_owned(), Decimal::from(10)),
                ("GBP".to_owned(), Decimal::from(8)),
            ])),
        )
        .await
        .expect("currency added");
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("subscription details");
    assert_eq!(
        details.applied_coupons[0].coupon.discount_in("EUR"),
        Some(CouponDiscount::Fixed {
            currency: "EUR".to_owned(),
            amount: Decimal::from(10),
        })
    );
}

/// An operator applying a coupon still respects who the customer is: a custom property rule
/// refuses a customer without the property, and lets one holding it in.
#[rstest]
#[tokio::test]
async fn a_coupon_is_refused_to_a_customer_its_rule_leaves_out(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let coupon_id = create(
        &env,
        fixed("STUDENT10", 10, "EUR"),
        CouponOptions {
            eligibility: Some(Eligibility {
                properties: vec![PropertyMatch {
                    key: " student ".to_owned(),
                    values: vec!["verified".to_owned(), "verified".to_owned()],
                }],
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;
    let stored = env
        .store()
        .get_coupon_by_id(TENANT_ID, coupon_id)
        .await
        .expect("coupon");
    assert_eq!(
        stored.eligibility.map(|rule| rule.properties),
        Some(vec![PropertyMatch {
            key: "student".to_owned(),
            values: vec!["verified".to_owned()],
        }])
    );

    let refused = refusal(&env, coupon_id).await.expect("refused");
    assert!(
        refused.contains("Your account does not qualify for this offer"),
        "{refused}"
    );

    {
        use diesel::{ExpressionMethods, QueryDsl};
        use diesel_models::run::RunQueryDsl;
        use diesel_models::schema::customer::dsl as c;
        let mut conn = env.conn().await;
        diesel::update(c::customer.filter(c::id.eq(CUST_UBER_ID)))
            .set(c::custom_properties.eq(serde_json::json!({ "student": "verified" })))
            .execute(&mut conn)
            .await
            .expect("property set");
    }
    assert_eq!(refusal(&env, coupon_id).await, None);
}

/// A plan's eligibility is set and cleared live: its versions stay as they are.
#[rstest]
#[tokio::test]
async fn a_plans_eligibility_is_set_and_cleared_live(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let before = env
        .store()
        .get_plan(
            PLAN_PAID_FREE_TRIAL_ID,
            TENANT_ID,
            PlanVersionFilter::Active,
        )
        .await
        .expect("plan");

    let rule = Eligibility {
        countries: vec!["br".to_owned()],
        ..Default::default()
    };
    let stored = env
        .store()
        .set_plan_eligibility(Actor::System, TENANT_ID, PLAN_PAID_FREE_TRIAL_ID, rule)
        .await
        .expect("set")
        .expect("a rule");
    assert_eq!(stored.countries, vec!["BR".to_owned()]);

    let after = env
        .store()
        .get_plan(
            PLAN_PAID_FREE_TRIAL_ID,
            TENANT_ID,
            PlanVersionFilter::Active,
        )
        .await
        .expect("plan");
    assert_eq!(after.plan.eligibility, Some(stored));
    assert_eq!(after.plan.active_version_id, before.plan.active_version_id);
    assert_eq!(after.plan.draft_version_id, before.plan.draft_version_id);
    let overview = env
        .store()
        .get_plan_overview(PLAN_PAID_FREE_TRIAL_ID, TENANT_ID)
        .await
        .expect("overview");
    assert!(
        overview
            .eligibility
            .is_some_and(|rule| rule.countries == ["BR"])
    );

    let cleared = env
        .store()
        .set_plan_eligibility(
            Actor::System,
            TENANT_ID,
            PLAN_PAID_FREE_TRIAL_ID,
            Eligibility::default(),
        )
        .await
        .expect("cleared");
    assert_eq!(cleared, None);
    let after = env
        .store()
        .get_plan(
            PLAN_PAID_FREE_TRIAL_ID,
            TENANT_ID,
            PlanVersionFilter::Active,
        )
        .await
        .expect("plan");
    assert_eq!(after.plan.eligibility, None);

    let refused = env
        .store()
        .set_plan_eligibility(
            Actor::System,
            TENANT_ID,
            PLAN_PAID_FREE_TRIAL_ID,
            Eligibility {
                countries: vec!["Narnia".to_owned()],
                ..Default::default()
            },
        )
        .await;
    assert!(refused.is_err());
}

fn percent(code: &str, percentage: i64) -> CouponNew {
    CouponNew {
        terms: CouponDiscount::Percentage(Decimal::from(percentage)).into(),
        ..fixed(code, 0, "EUR")
    }
}

/// A 20% coupon on fixed fees only takes 20% of Starter's 29.00 platform fee, nothing off its
/// seats (R-214).
#[rstest]
#[tokio::test]
async fn a_coupon_on_fixed_fees_leaves_the_seats_whole(#[future] test_env: TestEnv) {
    use meteroid_domain::ChargeKind;
    use meteroid_domain::coupons::CouponCharges;

    let env = test_env.await;
    let coupon_id = create(
        &env,
        percent("FEES20", 20),
        CouponOptions {
            charges: CouponCharges::Kinds(vec![ChargeKind::Fixed]),
            ..Default::default()
        },
    )
    .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices.assert().invoice_at(0).has_discount(580);
    for line in &invoices[0].line_items {
        if line.product_id == Some(PRODUCT_PLATFORM_FEE_ID) {
            assert_eq!(line.charge_kind, Some(ChargeKind::Fixed));
            assert_eq!(line.taxable_amount, 2320, "{line:?}");
        } else {
            assert_eq!(line.charge_kind, Some(ChargeKind::Seats));
            assert_eq!(line.taxable_amount, line.amount_subtotal, "{line:?}");
        }
    }
}

/// A fixed coupon on a product the plan does not bill takes nothing off its invoice.
#[rstest]
#[tokio::test]
async fn a_coupon_on_a_product_not_billed_takes_nothing(#[future] test_env: TestEnv) {
    use meteroid_domain::coupons::CouponCharges;

    let env = test_env.await;
    let coupon_id = create(
        &env,
        fixed("SEATS10", 10, "EUR"),
        CouponOptions {
            charges: CouponCharges::Products(vec![PRODUCT_SEATS_ID]),
            ..Default::default()
        },
    )
    .await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .on_start()
        .no_trial()
        .coupon(coupon_id)
        .create(env.services())
        .await;

    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .invoice_at(0)
        .has_subtotal(4900)
        .has_discount(0)
        .has_total(4900);
}

#[rstest]
#[tokio::test]
async fn a_credit_coupon_or_a_foreign_product_cannot_scope_charges(#[future] test_env: TestEnv) {
    use meteroid_domain::ChargeKind;
    use meteroid_domain::coupons::{CouponCharges, CouponCreditScope};

    let env = test_env.await;
    let credit = CouponNew {
        terms: CouponDiscount::Credit {
            currency: "EUR".to_owned(),
            amount: Decimal::from(10),
            expires_in_days: None,
            scope: CouponCreditScope::default(),
        }
        .into(),
        reusable: false,
        ..fixed("CREDIT10", 0, "EUR")
    };
    let options = |charges| CouponOptions {
        charges,
        ..Default::default()
    };

    let refused = env
        .store()
        .create_coupon_with_terms(
            Actor::System,
            credit,
            options(CouponCharges::Kinds(vec![ChargeKind::Usage])),
        )
        .await
        .expect_err("credit coupon refused");
    assert!(
        format!("{refused:?}").contains("only an invoice discount"),
        "{refused:?}"
    );

    let foreign = common_domain::ids::ProductId::from_const(uuid::Uuid::new_v4());
    let refused = env
        .store()
        .create_coupon_with_terms(
            Actor::System,
            percent("ELSEWHERE", 10),
            options(CouponCharges::Products(vec![foreign])),
        )
        .await
        .expect_err("foreign product refused");
    assert!(
        format!("{refused:?}").contains("is not one of this tenant's products"),
        "{refused:?}"
    );
}
