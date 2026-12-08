//! A customer changes plan in the portal only to a plan the portal offers: the active version of a
//! ranked plan of the same family and currency, from a self-servable subscription.
use rstest::rstest;
use tonic::Code;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, InvoiceId, PlanId, PlanVersionId, SubscriptionId};
use meteroid_domain::PlanPatch;
use meteroid_grpc::meteroid::portal::subscription::v1 as portal;
use meteroid_store::repositories::{PlansInterface, PricingPagesInterface};

pub(crate) async fn rank(env: &TestEnv, plan_id: PlanId, rank: Option<i32>) {
    env.store()
        .patch_published_plan(
            Actor::User { id: USER_ID },
            PlanPatch {
                id: plan_id,
                tenant_id: TENANT_ID,
                name: None,
                description: None,
                active_version_id: None,
                self_service_rank: Some(rank),
                issues_license: None,
            },
        )
        .await
        .expect("rank plan");
}

pub(crate) fn request<T>(env: &TestEnv, message: T) -> tonic::Request<T> {
    let token = meteroid_domain::jwt_claims::generate_portal_token(
        &env.setup.config.jwt_secret,
        TENANT_ID,
        meteroid_domain::jwt_claims::ResourceAccess::Customer(CUST_UBER_ID),
        None,
        None,
        false,
    )
    .expect("portal token");
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert("x-portal-token", token.parse().expect("token header"));
    request
}

pub(crate) fn client(
    env: &TestEnv,
) -> portal::portal_subscription_service_client::PortalSubscriptionServiceClient<
    tonic::transport::Channel,
> {
    portal::portal_subscription_service_client::PortalSubscriptionServiceClient::new(
        env.setup.channel.clone(),
    )
}

async fn preview(
    env: &TestEnv,
    sub_id: SubscriptionId,
    target: PlanVersionId,
) -> Result<portal::PreviewPlanChangeResponse, tonic::Status> {
    client(env)
        .preview_plan_change(request(
            env,
            portal::PreviewPlanChangeRequest {
                option: None,
                subscription_id: sub_id.to_string(),
                new_plan_version_id: target.to_string(),
                levels: vec![],
            },
        ))
        .await
        .map(tonic::Response::into_inner)
}

async fn confirm(
    env: &TestEnv,
    sub_id: SubscriptionId,
    target: PlanVersionId,
) -> Result<portal::ConfirmPlanChangeResponse, tonic::Status> {
    client(env)
        .confirm_plan_change(request(
            env,
            portal::ConfirmPlanChangeRequest {
                option: None,
                subscription_id: sub_id.to_string(),
                new_plan_version_id: target.to_string(),
                levels: vec![],
            },
        ))
        .await
        .map(tonic::Response::into_inner)
}

pub(crate) async fn available(env: &TestEnv, sub_id: SubscriptionId) -> Vec<portal::AvailablePlan> {
    client(env)
        .list_available_plans(request(
            env,
            portal::ListAvailablePlansRequest {
                subscription_id: sub_id.to_string(),
            },
        ))
        .await
        .expect("available plans")
        .into_inner()
        .plans
}

async fn can_change_plan(env: &TestEnv, sub_id: SubscriptionId) -> bool {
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
        .expect("subscription")
        .can_change_plan
}

#[rstest]
#[tokio::test]
async fn portal_plan_change_is_limited_to_the_offered_plans(#[future] test_env: TestEnv) {
    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, Some(1)).await;
    rank(&env, PLAN_PRO_ID, Some(2)).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(chrono::Utc::now().date_naive())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    assert!(can_change_plan(&env, sub_id).await);

    preview(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect("a ranked plan of the family is offered");

    // Same family and currency, but unranked (hidden from the portal), or not the active version.
    for target in [PLAN_VERSION_NOTION_ID, PLAN_VERSION_PRO_DRAFT_ID] {
        let refused = preview(&env, sub_id, target)
            .await
            .expect_err("an unoffered plan cannot be previewed");
        assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
        let refused = confirm(&env, sub_id, target)
            .await
            .expect_err("an unoffered plan cannot be confirmed");
        assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    }
    assert!(
        env.get_subscription(sub_id).await.plan_version_id == PLAN_VERSION_STARTER_ID,
        "a refused change leaves the subscription on its plan"
    );
    assert!(
        available(&env, sub_id).await.iter().any(|p| !p.is_current),
        "a self-servable subscription is offered the ranked plans"
    );

    // A scheduled plan change is cancelled before another is chosen: nothing else is offered.
    let pending = env
        .services()
        .schedule_plan_change(
            Actor::User { id: USER_ID },
            sub_id,
            TENANT_ID,
            PLAN_VERSION_PRO_ID,
            vec![],
        )
        .await
        .expect("scheduled change");
    assert!(!can_change_plan(&env, sub_id).await);
    assert!(available(&env, sub_id).await.iter().all(|p| p.is_current));
    let refused = preview(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect_err("a pending change blocks another");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(
        refused.message().contains("already scheduled"),
        "{refused:?}"
    );
    env.services()
        .cancel_scheduled_event(Actor::User { id: USER_ID }, pending.id, sub_id, TENANT_ID)
        .await
        .expect("cancel the scheduled change");

    // A plan not on offer (no rank) is managed by the account team, even towards a ranked plan.
    rank(&env, PLAN_STARTER_ID, None).await;
    assert!(!can_change_plan(&env, sub_id).await);
    let refused = preview(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect_err("a sales-led subscription cannot self-serve a plan change");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    let refused = confirm(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect_err("a sales-led subscription cannot self-serve a plan change");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
}

async fn sell_by_sales(env: &TestEnv, plan_id: PlanId, sales_led: bool) {
    use meteroid_domain::pricing_pages::PlanPricingPage;
    env.store()
        .update_plan_pricing_page(
            TENANT_ID,
            PlanPricingPage {
                plan_id,
                tagline: None,
                popular: false,
                cta_label: None,
                highlights: vec![],
                sales_led,
                hide_price: false,
                unlisted: false,
                contact_url: Some("https://acme.test/contact".to_string()),
                product_order: vec![],
                hidden_product_ids: vec![],
                custom_prices: vec![],
            },
        )
        .await
        .expect("how the plan is sold");
}

/// A sales-led plan stays on the pricing page but is never offered in the portal as an upgrade,
/// and a subscription to one follows the Sales-led policy.
#[rstest]
#[tokio::test]
async fn portal_never_offers_a_sales_led_plan(#[future] test_env: TestEnv) {
    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, Some(1)).await;
    rank(&env, PLAN_PRO_ID, Some(2)).await;
    sell_by_sales(&env, PLAN_PRO_ID, true).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(chrono::Utc::now().date_naive())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let offered = available(&env, sub_id).await;
    assert!(
        offered.iter().all(|p| p.plan_id != PLAN_PRO_ID.as_proto()),
        "a sales-led plan is not an upgrade: {offered:?}"
    );
    let refused = preview(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect_err("a sales-led plan cannot be previewed");
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    let refused = confirm(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect_err("a sales-led plan cannot be confirmed");
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");

    let ladder = env
        .store()
        .pricing_page(
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            meteroid_domain::pricing_pages::PricingPageRequest::default(),
        )
        .await
        .expect("the pricing page");
    assert!(
        ladder
            .cards
            .iter()
            .any(|card| card.plan_id == PLAN_PRO_ID && card.sales_led),
        "the pricing page keeps it"
    );

    // Sold self-serve again, it is offered.
    sell_by_sales(&env, PLAN_PRO_ID, false).await;
    preview(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect("a self-serve plan is offered");

    // A subscription to a sales-led plan follows the Sales-led policy: a change is shown and
    // sends the customer to the team.
    sell_by_sales(&env, PLAN_STARTER_ID, true).await;
    assert!(can_change_plan(&env, sub_id).await);
    let refused = confirm(&env, sub_id, PLAN_VERSION_PRO_ID)
        .await
        .expect_err("a sales-led subscription asks the team");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!(refused.message(), "Please contact us to upgrade your plan.");
    assert_eq!(
        env.get_subscription(sub_id).await.plan_version_id,
        PLAN_VERSION_STARTER_ID
    );
}

async fn unlist(env: &TestEnv, plan_id: PlanId, unlisted: bool) {
    use meteroid_domain::pricing_pages::PlanPricingPage;
    let page = env
        .store()
        .get_plan_pricing_page(TENANT_ID, plan_id)
        .await
        .expect("the plan's copy");
    env.store()
        .update_plan_pricing_page(TENANT_ID, PlanPricingPage { unlisted, ..page })
        .await
        .expect("listed or not");
}

/// An unlisted plan is off the pricing page but keeps its rung: its subscribers change plans in
/// the portal as before, and a plan change into one works too.
#[rstest]
#[tokio::test]
async fn portal_plan_change_ignores_whether_a_plan_is_listed(#[future] test_env: TestEnv) {
    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, Some(1)).await;
    rank(&env, PLAN_PRO_ID, Some(2)).await;
    unlist(&env, PLAN_STARTER_ID, true).await;

    let page = env
        .store()
        .pricing_page(
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            meteroid_domain::pricing_pages::PricingPageRequest::default(),
        )
        .await
        .expect("the pricing page");
    assert!(
        page.cards
            .iter()
            .all(|card| card.plan_id != PLAN_STARTER_ID),
        "an unlisted plan has no card"
    );
    assert!(page.cards.iter().any(|card| card.plan_id == PLAN_PRO_ID));

    let starter = || {
        subscription()
            .customer(CUST_UBER_ID)
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(chrono::Utc::now().date_naive() - chrono::Duration::days(10))
            .on_start()
            .no_trial()
    };
    let from_unlisted = starter().create(env.services()).await;
    assert!(can_change_plan(&env, from_unlisted).await);
    let offered = available(&env, from_unlisted).await;
    assert!(
        offered
            .iter()
            .any(|p| p.plan_id == PLAN_PRO_ID.as_proto() && !p.is_current),
        "{offered:?}"
    );
    preview(&env, from_unlisted, PLAN_VERSION_PRO_ID)
        .await
        .expect("an upgrade from an unlisted plan");
    let confirmed = confirm(&env, from_unlisted, PLAN_VERSION_PRO_ID)
        .await
        .expect("the upgrade applies");
    assert_eq!(
        confirmed.status,
        portal::PlanChangeStatus::PlanChangeCompleted as i32,
        "{confirmed:?}"
    );
    assert_eq!(
        env.get_subscription(from_unlisted).await.plan_version_id,
        PLAN_VERSION_PRO_ID
    );

    unlist(&env, PLAN_STARTER_ID, false).await;
    unlist(&env, PLAN_PRO_ID, true).await;
    let to_unlisted = starter().create(env.services()).await;
    assert!(
        available(&env, to_unlisted)
            .await
            .iter()
            .any(|p| p.plan_id == PLAN_PRO_ID.as_proto()),
        "an unlisted plan is still offered in the portal"
    );
    preview(&env, to_unlisted, PLAN_VERSION_PRO_ID)
        .await
        .expect("a change into an unlisted plan");
}

/// RF-37: two subscriptions to one plan are told apart in the portal by their resources.
#[rstest]
#[tokio::test]
async fn portal_lists_each_subscriptions_resource(#[future] test_env: TestEnv) {
    use meteroid_grpc::meteroid::portal::customer::v1 as customer;

    let env = test_env.await;
    let mut create = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(chrono::Utc::now().date_naive())
        .on_start()
        .no_trial()
        .request();
    let team =
        crate::helpers::resources::keyed_type(env.store(), TENANT_ID, "team", &["team"]).await;
    let mobile =
        crate::helpers::resources::resource(env.store(), &team, CUST_UBER_ID, "mobile").await;
    create.subscription.resource_id = Some(mobile);
    let filtered = env
        .services()
        .insert_subscription(Actor::User { id: USER_ID }, create, TENANT_ID)
        .await
        .expect("filtered subscription")
        .id;

    let overview = customer::portal_customer_service_client::PortalCustomerServiceClient::new(
        env.setup.channel.clone(),
    )
    .get_customer_portal_overview(request(&env, customer::GetCustomerPortalOverviewRequest {}))
    .await
    .expect("portal overview")
    .into_inner()
    .overview
    .expect("overview");
    let summary = overview
        .active_subscriptions
        .iter()
        .find(|s| s.id == filtered.to_string())
        .expect("the filtered subscription is listed");
    assert_eq!(summary.resource_id, Some(mobile.as_proto()));
}

/// A hidden option is never offered in the portal: not among its plan's options, nor as a switch,
/// though the customer may switch option.
#[tokio::test]
async fn portal_never_offers_a_hidden_option() {
    use super::currency_portal::{list, monthly_subscription, offered, plan, rate};
    use common_domain::ids::{BaseId, PriceId};
    use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
    use rust_decimal_macros::dec;

    let env = test_env().await;
    let pro = plan(
        &env,
        "Pro",
        1,
        "EUR",
        vec![
            rate(PriceId::new(), DieselBillingPeriodEnum::Monthly, dec!(20)),
            rate(PriceId::new(), DieselBillingPeriodEnum::Annual, dec!(200)),
        ],
    )
    .await;
    diesel_models::plan_version_options::PlanVersionOptionRow::set_hidden(
        &mut env.conn().await,
        TENANT_ID,
        crate::data::plans::option_id(pro, "annual"),
        true,
    )
    .await
    .expect("a hidden option");
    let sub = monthly_subscription(&env, pro).await;

    let response = list(&env, sub).await.expect("the plans");
    assert_eq!(
        offered(&response),
        vec![("Pro".to_string(), vec![("Monthly".to_string(), true)])],
        "Annual is hidden"
    );
    let refused = client(&env)
        .preview_plan_change(request(
            &env,
            portal::PreviewPlanChangeRequest {
                subscription_id: sub.to_string(),
                new_plan_version_id: pro.to_string(),
                option: Some("annual".to_string()),
                levels: vec![],
            },
        ))
        .await
        .expect_err("a hidden option is no switch");
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
}

/// Pro at 99.00 a month to Starter at 100.00 a year: cheaper per month, a downgrade whatever
/// the longer period, so self-serve refuses it while downgrades are arranged by the team.
#[tokio::test]
async fn a_cheaper_plan_on_a_longer_period_is_a_downgrade_the_portal_refuses() {
    use super::currency_portal::{monthly_subscription, plan, portal_choices, rate};
    use common_domain::ids::PriceId;
    use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
    use rust_decimal_macros::dec;

    let env = test_env().await;
    let pro = plan(
        &env,
        "Pro",
        2,
        "EUR",
        vec![rate(
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(99),
        )],
    )
    .await;
    let starter = plan(
        &env,
        "Starter",
        1,
        "EUR",
        vec![rate(
            PriceId::new(),
            DieselBillingPeriodEnum::Annual,
            dec!(100),
        )],
    )
    .await;
    let sub = monthly_subscription(&env, pro).await;
    portal_choices(&env, sub, true).await;

    let previewed = preview(&env, sub, starter)
        .await
        .expect("previewed")
        .preview
        .expect("a preview");
    assert_eq!(
        previewed.change_direction,
        portal::ChangeDirection::Downgrade as i32
    );
    let refused = confirm(&env, sub, starter)
        .await
        .expect_err("a downgrade is arranged with the team");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!(
        refused.message(),
        "Please contact us to downgrade your plan."
    );
    assert_eq!(env.get_subscription(sub).await.plan_version_id, pro);
}

async fn credit_notes_of(env: &TestEnv, sub: SubscriptionId) -> i64 {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query("SELECT count(*) AS n FROM credit_note WHERE subscription_id = $1")
        .bind::<diesel::sql_types::Uuid, _>(sub.as_uuid())
        .get_result::<Count>(&mut env.conn().await)
        .await
        .expect("count credit notes")
        .n
}

/// Pro sold at 99.00 a month or 950.00 a year. From monthly, the annual option is an upgrade on
/// its plan, a commitment; from annual, the monthly option is a downgrade, scheduled at the
/// period's end with no note giving back the year.
#[tokio::test]
async fn an_option_switch_is_an_upgrade_to_the_longer_period_and_waits_to_the_shorter() {
    use super::currency_portal::{plan, rate};
    use common_domain::ids::PriceId;
    use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
    use rust_decimal_macros::dec;

    let env = test_env().await;
    let pro = plan(
        &env,
        "Pro",
        1,
        "EUR",
        vec![
            rate(PriceId::new(), DieselBillingPeriodEnum::Monthly, dec!(99)),
            rate(PriceId::new(), DieselBillingPeriodEnum::Annual, dec!(950)),
        ],
    )
    .await;
    let switch_to = |sub: SubscriptionId, option: &str| portal::PreviewPlanChangeRequest {
        subscription_id: sub.to_string(),
        new_plan_version_id: pro.to_string(),
        option: Some(option.to_string()),
        levels: vec![],
    };
    let subscribed = |option: &'static str| {
        subscription()
            .customer(CUST_UBER_ID)
            .plan_version(pro)
            .option(option)
            .start_date(chrono::Utc::now().date_naive())
            .on_start()
            .no_trial()
            .create(env.services())
    };

    let monthly = subscribed("monthly").await;
    let to_annual = client(&env)
        .preview_plan_change(request(&env, switch_to(monthly, "annual")))
        .await
        .expect("the annual option previewed")
        .into_inner()
        .preview
        .expect("a preview");
    assert_eq!(
        to_annual.change_direction,
        portal::ChangeDirection::Upgrade as i32
    );

    let annual = subscribed("annual").await;
    let to_monthly = client(&env)
        .preview_plan_change(request(&env, switch_to(annual, "monthly")))
        .await
        .expect("the monthly option previewed")
        .into_inner()
        .preview
        .expect("a preview");
    assert_eq!(
        to_monthly.change_direction,
        portal::ChangeDirection::Downgrade as i32
    );
    let confirmed = client(&env)
        .confirm_plan_change(request(
            &env,
            portal::ConfirmPlanChangeRequest {
                subscription_id: annual.to_string(),
                new_plan_version_id: pro.to_string(),
                option: Some("monthly".to_string()),
                levels: vec![],
            },
        ))
        .await
        .expect("the monthly option confirmed")
        .into_inner();
    assert_eq!(
        confirmed.status,
        portal::PlanChangeStatus::PlanChangeScheduled as i32,
        "{confirmed:?}"
    );
    assert!(confirmed.adjustment_invoice_id.is_none(), "{confirmed:?}");
    assert_eq!(credit_notes_of(&env, annual).await, 0, "the year is kept");
}

#[derive(diesel::QueryableByName)]
struct Count {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

async fn awaiting_review(env: &TestEnv, invoice_id: InvoiceId) -> i64 {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query(
        "SELECT count(*) AS n FROM entity_activity WHERE activity_type = 'invoice.awaiting_review' \
         AND entity_id = $1 AND actor_type = 'CUSTOMER'",
    )
    .bind::<diesel::sql_types::Uuid, _>(invoice_id.as_uuid())
    .get_result::<Count>(&mut env.conn().await)
    .await
    .expect("count activities")
    .n
}

/// A customer's upgrade on a subscription whose invoices the team finalizes applies at once, its
/// invoice a draft the team is told to review (R-166); the portal hears its invoice will follow.
#[rstest]
#[tokio::test]
async fn a_customer_upgrade_without_auto_advance_awaits_review(#[future] test_env: TestEnv) {
    use meteroid_domain::enums::InvoiceStatusEnum;
    use meteroid_store::repositories::InvoiceInterface;

    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, Some(1)).await;
    rank(&env, PLAN_PRO_ID, Some(2)).await;

    for auto_advance in [false, true] {
        let builder = subscription()
            .customer(CUST_UBER_ID)
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(chrono::Utc::now().date_naive() - chrono::Duration::days(10))
            .on_start()
            .no_trial()
            .external_payment();
        let builder = if auto_advance {
            builder
        } else {
            builder.no_auto_advance()
        };
        let sub_id = builder.create(env.services()).await;

        let confirmed = confirm(&env, sub_id, PLAN_VERSION_PRO_ID)
            .await
            .expect("the upgrade applies");
        assert_eq!(
            confirmed.status,
            portal::PlanChangeStatus::PlanChangeCompleted as i32,
            "{confirmed:?}"
        );
        let invoice_id = InvoiceId::from_proto(
            confirmed
                .adjustment_invoice_id
                .as_deref()
                .expect("the upgrade bills the new plan"),
        )
        .expect("invoice id");
        let status = env
            .store()
            .get_detailed_invoice_by_id(TENANT_ID, invoice_id)
            .await
            .expect("adjustment invoice")
            .invoice
            .status;

        assert_eq!(confirmed.invoice_pending, !auto_advance, "{confirmed:?}");
        let expected = if auto_advance {
            InvoiceStatusEnum::Finalized
        } else {
            InvoiceStatusEnum::Draft
        };
        assert_eq!(status, expected);
        assert_eq!(
            awaiting_review(&env, invoice_id).await,
            i64::from(!auto_advance),
            "only a draft the customer's change left is flagged for review"
        );
    }
}

/// A customer's upgrade goes through checkout only when the subscription's payment can be taken
/// online: an online subscription whose invoicing entity routes no provider is upgraded at once
/// and invoiced, never sent to a checkout that offers nothing to pay with.
#[rstest]
#[tokio::test]
async fn an_upgrade_goes_to_checkout_only_when_a_payment_can_be_taken_online(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, Some(1)).await;
    rank(&env, PLAN_PRO_ID, Some(2)).await;

    let starter = || {
        subscription()
            .customer(CUST_UBER_ID)
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(chrono::Utc::now().date_naive() - chrono::Duration::days(10))
            .on_start()
            .no_trial()
    };

    let without_provider = starter().create(env.services()).await;
    let confirmed = confirm(&env, without_provider, PLAN_VERSION_PRO_ID)
        .await
        .expect("the upgrade applies");
    assert_eq!(
        confirmed.status,
        portal::PlanChangeStatus::PlanChangeCompleted as i32,
        "{confirmed:?}"
    );
    assert!(confirmed.checkout_token.is_none(), "{confirmed:?}");
    assert!(confirmed.adjustment_invoice_id.is_some(), "{confirmed:?}");
    assert_eq!(
        env.get_subscription(without_provider).await.plan_version_id,
        PLAN_VERSION_PRO_ID
    );

    env.seed_mock_payment_provider(false).await;

    let online = starter().create(env.services()).await;
    let confirmed = confirm(&env, online, PLAN_VERSION_PRO_ID)
        .await
        .expect("the upgrade is offered at checkout");
    assert_eq!(
        confirmed.status,
        portal::PlanChangeStatus::PlanChangeCheckoutRequired as i32,
        "{confirmed:?}"
    );
    assert!(confirmed.checkout_token.is_some(), "{confirmed:?}");
    assert_eq!(
        env.get_subscription(online).await.plan_version_id,
        PLAN_VERSION_STARTER_ID,
        "the change waits for the payment"
    );

    let external = starter().external_payment().create(env.services()).await;
    let confirmed = confirm(&env, external, PLAN_VERSION_PRO_ID)
        .await
        .expect("the upgrade applies");
    assert_eq!(
        confirmed.status,
        portal::PlanChangeStatus::PlanChangeCompleted as i32,
        "{confirmed:?}"
    );
}

/// Starter's seat charge as the portal lists it, and whether its quantities may change.
async fn seats(env: &TestEnv, sub_id: SubscriptionId) -> (portal::AdjustableComponent, bool) {
    let listed = client(env)
        .list_adjustable_components(request(
            env,
            portal::ListAdjustableComponentsRequest {
                subscription_id: sub_id.to_string(),
            },
        ))
        .await
        .expect("adjustable components")
        .into_inner();
    let seats = listed
        .components
        .into_iter()
        .find(|c| c.kind == "seats" && c.add_on_id.is_none())
        .expect("Starter sells seats");
    (seats, listed.can_self_serve)
}

async fn add_a_seat(
    env: &TestEnv,
    sub_id: SubscriptionId,
    seats: &portal::AdjustableComponent,
) -> Result<portal::UpdateSeatsResponse, tonic::Status> {
    client(env)
        .update_seats(request(
            env,
            portal::UpdateSeatsRequest {
                subscription_id: sub_id.to_string(),
                component_id: seats.component_id.clone(),
                quantity: u32::try_from(seats.current + 1).expect("a seat count"),
                add_on_id: None,
            },
        ))
        .await
        .map(tonic::Response::into_inner)
}

/// Seats are the customer's to change on a plan not on offer, as its portal policy allows: the
/// Self-serve policy lets them add one, the Sales-led policy sends them to the team.
#[rstest]
#[tokio::test]
async fn seats_change_on_a_plan_not_on_offer_as_its_policy_allows(#[future] test_env: TestEnv) {
    let env = test_env.await;
    rank(&env, PLAN_STARTER_ID, None).await;

    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(chrono::Utc::now().date_naive())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    assert!(!can_change_plan(&env, sub_id).await);

    let (charge, can_self_serve) = seats(&env, sub_id).await;
    assert!(can_self_serve);
    let added = add_a_seat(&env, sub_id, &charge)
        .await
        .expect("a Self-serve subscription adds a seat");
    assert_eq!(
        added.status,
        portal::AdjustmentStatus::AdjustmentCompleted as i32,
        "{added:?}"
    );

    sell_by_sales(&env, PLAN_STARTER_ID, true).await;
    let (charge, _) = seats(&env, sub_id).await;
    let refused = add_a_seat(&env, sub_id, &charge)
        .await
        .expect_err("a Sales-led subscription asks the team");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("contact us"), "{refused:?}");

    // A custom plan's quantities stay the account team's, whatever its policy.
    sell_by_sales(&env, PLAN_STARTER_ID, false).await;
    {
        use diesel::{ExpressionMethods, QueryDsl};
        use diesel_models::run::RunQueryDsl;
        use diesel_models::schema::plan::dsl as p;
        diesel::update(p::plan.filter(p::id.eq(PLAN_STARTER_ID)))
            .set(p::plan_type.eq(diesel_models::enums::PlanTypeEnum::Custom))
            .execute(&mut env.conn().await)
            .await
            .unwrap();
    }
    let (charge, can_self_serve) = seats(&env, sub_id).await;
    assert!(!can_self_serve);
    let refused = add_a_seat(&env, sub_id, &charge)
        .await
        .expect_err("a custom plan asks the team");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("account team"), "{refused:?}");
}

async fn set_seats(
    env: &TestEnv,
    sub_id: SubscriptionId,
    seats: &portal::AdjustableComponent,
    count: i64,
) -> Result<portal::UpdateSeatsResponse, tonic::Status> {
    client(env)
        .update_seats(request(
            env,
            portal::UpdateSeatsRequest {
                subscription_id: sub_id.to_string(),
                component_id: seats.component_id.clone(),
                quantity: u32::try_from(count).expect("a seat count"),
                add_on_id: None,
            },
        ))
        .await
        .map(tonic::Response::into_inner)
}

/// The count a customer picks is the count they end with: it replaces the decrease waiting for
/// the period's end, and picking the seats held withdraws it.
#[rstest]
#[tokio::test]
async fn a_seat_count_replaces_the_change_waiting(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(chrono::Utc::now().date_naive())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let (charge, _) = seats(&env, sub_id).await;
    let held = charge.current + 2;
    let added = set_seats(&env, sub_id, &charge, held)
        .await
        .expect("add two");
    assert_eq!(
        added.status,
        portal::AdjustmentStatus::AdjustmentCompleted as i32
    );

    for count in [held - 1, held - 2] {
        let reduced = set_seats(&env, sub_id, &charge, count)
            .await
            .expect("reduce");
        assert_eq!(
            reduced.status,
            portal::AdjustmentStatus::AdjustmentScheduled as i32
        );
        let (listed, _) = seats(&env, sub_id).await;
        assert_eq!(listed.current, held);
        assert_eq!(listed.scheduled.map(|s| s.count), Some(count));
    }

    let preview = client(&env)
        .preview_seats(request(
            &env,
            portal::PreviewSeatsRequest {
                subscription_id: sub_id.to_string(),
                component_id: charge.component_id.clone(),
                quantity: u32::try_from(held).unwrap(),
                add_on_id: None,
            },
        ))
        .await
        .expect("preview withdrawing")
        .into_inner()
        .preview
        .expect("a preview");
    assert_eq!(preview.immediate_total_cents, 0);

    let kept = set_seats(&env, sub_id, &charge, held)
        .await
        .expect("withdraw");
    assert_eq!(
        kept.status,
        portal::AdjustmentStatus::AdjustmentCompleted as i32
    );
    let (listed, _) = seats(&env, sub_id).await;
    assert_eq!((listed.current, listed.scheduled), (held, None));

    let unchanged = set_seats(&env, sub_id, &charge, held)
        .await
        .expect_err("nothing to change");
    assert_eq!(unchanged.code(), Code::InvalidArgument, "{unchanged:?}");
}

async fn preview_seats(
    env: &TestEnv,
    sub_id: SubscriptionId,
    seats: &portal::AdjustableComponent,
    count: i64,
) -> portal::QuantityChangePreview {
    client(env)
        .preview_seats(request(
            env,
            portal::PreviewSeatsRequest {
                subscription_id: sub_id.to_string(),
                component_id: seats.component_id.clone(),
                quantity: u32::try_from(count).expect("a seat count"),
                add_on_id: None,
            },
        ))
        .await
        .expect("seat preview")
        .into_inner()
        .preview
        .expect("a preview")
}

/// A seat change answers when its quantity's policies place it, whichever its direction: an
/// increase for the next period is scheduled for the period's end, a decrease at once applies
/// today.
#[rstest]
#[tokio::test]
async fn a_seat_change_answers_when_its_policies_place_it(#[future] test_env: TestEnv) {
    use meteroid_domain::managed_quantities::{
        ManagedQuantityPatch, QuantityDecrease, QuantityIncrease,
    };
    use meteroid_store::repositories::ManagedQuantitiesInterface;

    let env = test_env.await;
    let today = chrono::Utc::now().date_naive();
    let sub_id = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(today)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let period_end = env
        .get_subscription(sub_id)
        .await
        .current_period_end
        .expect("a billed period");
    let (charge, _) = seats(&env, sub_id).await;
    // Above the charge's minimum, so one can be removed.
    let held = charge.current + 2;
    let added = set_seats(&env, sub_id, &charge, held)
        .await
        .expect("an increase at once");
    assert_eq!(
        (added.status, added.effective_date.clone()),
        (
            portal::AdjustmentStatus::AdjustmentCompleted as i32,
            Some(today.to_string())
        ),
        "{added:?}"
    );

    env.store()
        .update_managed_quantity(ManagedQuantityPatch {
            tenant_id: TENANT_ID,
            id: QUANTITY_SEATS_ID,
            name: None,
            on_increase: Some(QuantityIncrease::NextPeriod),
            on_decrease: Some(QuantityDecrease::Immediately),
        })
        .await
        .expect("policies");
    let (charge, _) = seats(&env, sub_id).await;
    assert_eq!(charge.current, held);

    let previewed = preview_seats(&env, sub_id, &charge, held + 2).await;
    assert!(!previewed.immediate, "{previewed:?}");
    assert_eq!(previewed.effective_date, period_end.to_string());
    assert_eq!(previewed.immediate_total_cents, 0, "{previewed:?}");

    let added = set_seats(&env, sub_id, &charge, held + 2)
        .await
        .expect("an increase for the next period");
    assert_eq!(
        added.status,
        portal::AdjustmentStatus::AdjustmentScheduled as i32,
        "{added:?}"
    );
    assert_eq!(added.effective_date, Some(period_end.to_string()));
    assert!(!added.invoice_pending, "{added:?}");
    let (listed, _) = seats(&env, sub_id).await;
    assert_eq!(listed.current, held, "nothing in force before the renewal");

    let previewed = preview_seats(&env, sub_id, &charge, held - 1).await;
    assert!(previewed.immediate, "{previewed:?}");
    assert_eq!(previewed.effective_date, today.to_string());

    let removed = set_seats(&env, sub_id, &charge, held - 1)
        .await
        .expect("a decrease at once");
    assert_eq!(
        removed.status,
        portal::AdjustmentStatus::AdjustmentCompleted as i32,
        "{removed:?}"
    );
    assert_eq!(removed.effective_date, Some(today.to_string()));
    let (listed, _) = seats(&env, sub_id).await;
    assert_eq!(
        (listed.current, listed.scheduled),
        (held - 1, None),
        "out of force today, the increase waiting replaced"
    );
}
