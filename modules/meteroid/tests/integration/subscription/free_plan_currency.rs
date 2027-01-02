//! A subscription to a plan that bills nothing does not fix its customer's currency (ADR-0028):
//! it takes the customer's, else the tenant's provisionally, and money fixes the currency.
//! The tenant's currency is EUR: money in USD shows the free subscription following it.
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, CustomerId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::outbox_event::{OutboxEvent, SubscriptionUpdateType};
use meteroid_domain::pgmq::PgmqQueue;
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
use meteroid_store::repositories::pgmq::PgmqInterface;
use meteroid_testkit::schedules::ScheduleFixtures;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{TestEnv, subscription, test_env};
use common_domain::timezone::UtcDay;

fn day(d: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2025, 1, d).unwrap()
}

fn date(m: u32, d: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2025, m, d).unwrap()
}

fn noon(m: u32, d: u32) -> chrono::DateTime<chrono::Utc> {
    date(m, d).utc_and_hms_opt(12, 0, 0).unwrap().and_utc()
}

/// A plan of an included product whose column says USD: typed Free, or Standard with no price.
async fn free_plan(env: &TestEnv, typed_free: bool) -> PlanVersionId {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    let seed = PlanSeed::new(plan, "Free", version)
        .currency("USD")
        .components(vec![SeedComp::included(
            PriceComponentId::new(),
            "Seats",
            PRODUCT_SEATS_ID,
        )]);
    let seed = if typed_free { seed.free() } else { seed };
    seed.seed(&mut env.conn().await)
        .await
        .expect("a plan that bills nothing");
    version
}

/// A plan of a platform fee at 20 a month, priced in USD only.
async fn usd_plan(env: &TestEnv) -> PlanVersionId {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    PlanSeed::new(plan, "Pro", version)
        .currency("USD")
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(20),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a paid plan in USD");
    version
}

async fn subscribe(
    env: &TestEnv,
    customer: CustomerId,
    version: PlanVersionId,
) -> meteroid_domain::StoreResult<common_domain::ids::SubscriptionId> {
    let request = subscription()
        .customer(customer)
        .plan_version(version)
        .start_date(day(1))
        .on_start()
        .no_trial()
        .request();
    env.services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .map(|created| created.id)
}

async fn customer_without_currency(env: &TestEnv, name: &str) -> CustomerId {
    customer_in(env.store(), name, None).await
}

async fn customer_in(
    store: &meteroid_store::Store,
    name: &str,
    currency: Option<&str>,
) -> CustomerId {
    use meteroid_store::repositories::customers::CustomersInterface;
    store
        .insert_customer(
            Actor::System,
            meteroid_domain::CustomerNew {
                timezone: None,
                name: name.to_string(),
                customer_type: meteroid_domain::enums::CustomerType::Company,
                first_name: None,
                last_name: None,
                alias: None,
                billing_email: None,
                invoicing_emails: vec![],
                phone: None,
                currency: currency.map(str::to_owned),
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                force_created_date: None,
                tax_status: meteroid_domain::CustomerTaxStatus::Taxable,
                exemption_reason: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: vec![],
                connected_account_id: None,
                custom_properties: serde_json::Value::Null,
                preferred_locales: vec![],
            },
            TENANT_ID,
        )
        .await
        .expect("a customer")
        .id
}

async fn customer_currency(env: &TestEnv, customer: CustomerId) -> Option<String> {
    use meteroid_store::repositories::customers::CustomersInterfaceAuto;
    env.store()
        .find_customer_by_id(customer, TENANT_ID)
        .await
        .expect("the customer")
        .currency
}

async fn patch_currency(
    env: &TestEnv,
    customer: CustomerId,
    currency: &str,
) -> meteroid_domain::StoreResult<()> {
    use meteroid_store::repositories::customers::CustomersInterface;
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            meteroid_domain::CustomerPatch {
                scheduled_timezone_change: None,
                id: customer,
                name: None,
                alias: None,
                billing_email: None,
                invoicing_emails: None,
                phone: None,
                currency: Some(currency.to_string()),
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: None,
                current_payment_method_id: None,
                tax_status: None,
                exemption_reason: None,
                connected_account_id: None,
                custom_properties: None,
                preferred_locales: None,
                customer_type: None,
                first_name: None,
                last_name: None,
            },
        )
        .await
        .map(|_| ())
}

fn manual_invoice(customer: CustomerId, currency: &str) -> meteroid_store::services::ManualInvoice {
    meteroid_store::services::ManualInvoice {
        customer_id: customer,
        currency: currency.to_string(),
        invoice_date: day(1),
        due_date: None,
        lines: vec![meteroid_store::services::ManualInvoiceLine {
            name: "Setup".to_string(),
            description: None,
            quantity: Some(dec!(1)),
            unit_price: Some(dec!(100)),
            tax_rate: dec!(0),
            start_date: day(1),
            end_date: day(1),
            sub_lines: vec![],
        }],
        discount: None,
        tax_inclusive: false,
        reference: None,
        purchase_order: None,
        memo: None,
        customer_details: None,
        annexes: vec![],
        custom_properties: serde_json::Value::Null,
    }
}

/// A customer billed in EUR subscribes to a plan billing nothing whose column says USD: in EUR,
/// provisional, as every sale billing nothing is.
/// Rules: R-212
#[rstest]
#[case::typed_free(true)]
#[case::unpriced_standard(false)]
#[tokio::test]
async fn a_customer_billed_in_eur_takes_a_free_plan_in_eur(#[case] typed_free: bool) {
    let env = test_env().await;
    let free = free_plan(&env, typed_free).await;
    let sub = subscribe(&env, CUST_UBER_ID, free)
        .await
        .expect("a plan billing nothing is sold in every currency");
    let row = env.get_subscription(sub).await;
    assert_eq!(row.currency, "EUR");
    assert!(
        row.currency_provisional,
        "billing nothing, it fixes nothing"
    );
    assert_eq!(
        customer_currency(&env, CUST_UBER_ID).await.as_deref(),
        Some("EUR")
    );
}

/// Without a currency, a customer subscribing to a plan billing nothing keeps none: the
/// subscription is in the tenant's, provisionally, and follows each currency set while the
/// customer's is still changeable.
/// Rules: R-212
#[tokio::test]
async fn a_free_subscription_leaves_the_customer_currency_unset() {
    let env = test_env().await;
    let free = free_plan(&env, true).await;
    let customer = customer_without_currency(&env, "free").await;
    let sub = subscribe(&env, customer, free)
        .await
        .expect("subscribed without a currency");
    let row = env.get_subscription(sub).await;
    assert_eq!(row.currency, "EUR", "the tenant's");
    assert!(row.currency_provisional);
    assert_eq!(customer_currency(&env, customer).await, None);

    patch_currency(&env, customer, "USD")
        .await
        .expect("set: a free subscription does not fix it");
    let row = env.get_subscription(sub).await;
    assert_eq!(row.currency, "USD", "the free subscription takes it");
    assert!(row.currency_provisional, "still following its customer's");

    patch_currency(&env, customer, "EUR")
        .await
        .expect("changed: a free subscription is no billing history");
    assert_eq!(env.get_subscription(sub).await.currency, "EUR");
}

#[derive(Debug, Clone, Copy)]
enum Money {
    PaidSubscription,
    ManualInvoice,
    Wallet,
}

/// The first money in USD fixes the customer's currency, and its free subscription takes it in
/// the same transaction.
/// Rules: R-212
#[rstest]
#[case::paid_subscription(Money::PaidSubscription)]
#[case::manual_invoice(Money::ManualInvoice)]
#[case::wallet(Money::Wallet)]
#[tokio::test]
async fn money_fixes_the_currency_and_aligns_the_free_subscription(#[case] money: Money) {
    let env = test_env().await;
    let free = free_plan(&env, false).await;
    let customer = customer_without_currency(&env, "aligned").await;
    let free_sub = subscribe(&env, customer, free)
        .await
        .expect("subscribed without a currency");
    assert!(env.get_subscription(free_sub).await.currency_provisional);

    match money {
        Money::PaidSubscription => {
            let paid = subscribe(&env, customer, usd_plan(&env).await)
                .await
                .expect("a paid subscription in USD, the plan's only currency");
            let row = env.get_subscription(paid).await;
            assert_eq!(row.currency, "USD");
            assert!(!row.currency_provisional, "it bills");
        }
        Money::ManualInvoice => {
            env.services()
                .create_manual_invoice(TENANT_ID, manual_invoice(customer, "USD"))
                .await
                .expect("a one-off invoice in USD");
        }
        Money::Wallet => {
            env.store()
                .create_customer_credit_wallet(TENANT_ID, customer, "USD")
                .await
                .expect("a money wallet in USD");
        }
    }

    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
    let row = env.get_subscription(free_sub).await;
    assert_eq!(row.currency, "USD", "aligned with the money's currency");
    assert!(row.currency_provisional);

    if matches!(money, Money::PaidSubscription) {
        let err = patch_currency(&env, customer, "EUR")
            .await
            .expect_err("fixed by its paid subscription");
        assert!(format!("{err:?}").contains("can't change"), "{err:?}");
    }
}

/// A subscription to a plan billing nothing for a customer billed in USD since is in USD, still
/// provisional: it bills nothing.
/// Rules: R-212
#[tokio::test]
async fn a_free_subscription_after_money_takes_the_customer_currency() {
    let env = test_env().await;
    let customer = customer_without_currency(&env, "later").await;
    subscribe(&env, customer, usd_plan(&env).await)
        .await
        .expect("a paid subscription in USD");
    let sub = subscribe(&env, customer, free_plan(&env, true).await)
        .await
        .expect("a free plan in the customer's currency");
    let row = env.get_subscription(sub).await;
    assert_eq!(row.currency, "USD");
    assert!(row.currency_provisional);
}

#[derive(Debug, Clone, Copy)]
enum LegacyMoney {
    UsagePrice,
    Minimum,
    IncludedCredit,
}

/// A typed Free version holding money, as REST v1 wrote it before the refusal: seeded directly.
async fn legacy_free_plan(env: &TestEnv, money: LegacyMoney) -> PlanVersionId {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    let component = match money {
        LegacyMoney::UsagePrice => SeedComp::usage(
            PriceComponentId::new(),
            "Bandwidth",
            PRODUCT_BANDWIDTH_ID,
            METRIC_BANDWIDTH,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            meteroid_domain::UsagePricingModel::PerUnit { rate: dec!(0.10) },
        ),
        LegacyMoney::Minimum => {
            SeedComp::included(PriceComponentId::new(), "Seats", PRODUCT_SEATS_ID)
        }
        LegacyMoney::IncludedCredit => {
            let mut credits = SeedComp::rate(
                PriceComponentId::new(),
                "Included credits",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::ZERO,
            )
            .with_structure(FeeStructure::Credit {});
            credits.prices[0].pricing = Pricing::Credit {
                unit_price: Decimal::ZERO,
                quantity: 1,
                credit_amount: dec!(100),
                expiry: None,
                credit_unit_id: None,
                rollover: None,
                once: false,
                pays_for: Vec::new(),
            };
            credits
        }
    };
    PlanSeed::new(plan, "Legacy free", version)
        .free()
        .currency("USD")
        .components(vec![component])
        .seed(&mut env.conn().await)
        .await
        .expect("a legacy typed Free version");
    if matches!(money, LegacyMoney::Minimum) {
        meteroid_domain::plan_minimums::PlanMinimumNew {
            plan_version_id: version,
            amount_subunit: 1_000,
            scope: meteroid_domain::plan_minimums::MinimumScope::AllComponents,
        }
        .to_row()
        .upsert(&mut env.conn().await)
        .await
        .expect("its minimum");
    }
    version
}

/// A legacy typed Free version holding money bills: sold as a paid plan, in its currency, fixed,
/// and a later currency never rewrites it.
/// Rules: R-211, R-212
#[rstest]
#[case::usage_price(LegacyMoney::UsagePrice)]
#[case::minimum(LegacyMoney::Minimum)]
#[case::included_credit(LegacyMoney::IncludedCredit)]
#[tokio::test]
async fn a_legacy_free_plan_holding_money_fixes_the_currency(#[case] money: LegacyMoney) {
    let env = test_env().await;
    let version = legacy_free_plan(&env, money).await;
    assert!(
        !env.store()
            .plan_version_bills_nothing(version, TENANT_ID)
            .await
            .expect("read"),
        "its type alone never makes it bill nothing"
    );
    let customer = customer_without_currency(&env, "legacy").await;
    let sub = subscribe(&env, customer, version)
        .await
        .expect("sold as a plan that bills");
    let row = env.get_subscription(sub).await;
    assert_eq!(row.currency, "USD", "the plan's currency");
    assert!(!row.currency_provisional);
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );

    let err = patch_currency(&env, customer, "EUR")
        .await
        .expect_err("fixed by a subscription that bills");
    assert!(format!("{err:?}").contains("can't change"), "{err:?}");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", false)
    );
}

/// A currency set on the customer (the form's default) and never billed stays changeable on a free
/// plan: the free subscription follows it.
/// Rules: R-212
#[tokio::test]
async fn a_currency_set_and_never_billed_stays_changeable_on_a_free_plan() {
    let env = test_env().await;
    let customer = customer_in(env.store(), "defaulted", Some("EUR")).await;
    let sub = subscribe(&env, customer, free_plan(&env, true).await)
        .await
        .expect("a free plan in the customer's EUR");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );

    patch_currency(&env, customer, "USD")
        .await
        .expect("never billed: still changeable");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
}

/// A plan of zero-rated usage, its prices in EUR: a provisional subscription writes no document,
/// before and after it follows a USD currency fixed by a paid subscription.
/// Rules: R-104, R-212
#[tokio::test]
async fn a_provisional_subscription_with_zero_rated_usage_writes_no_document() {
    let env = test_env().await;
    env.set_now(noon(1, 1));
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Metered free", version)
        .components(vec![SeedComp::usage(
            PriceComponentId::new(),
            "Bandwidth",
            PRODUCT_BANDWIDTH_ID,
            METRIC_BANDWIDTH,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            meteroid_domain::UsagePricingModel::PerUnit {
                rate: Decimal::ZERO,
            },
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan of zero-rated usage");
    let customer = customer_without_currency(&env, "metered").await;
    let sub = subscribe_on(&env, customer, version, date(1, 1))
        .await
        .expect("subscribed");
    assert!(env.get_subscription(sub).await.currency_provisional);

    env.run_until(date(3, 2)).await;
    assert!(
        env.get_invoices(sub).await.is_empty(),
        "two periods, no document"
    );

    subscribe_on(&env, customer, usd_plan(&env).await, date(3, 2))
        .await
        .expect("a paid subscription in USD");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );

    env.run_until(date(5, 2)).await;
    assert!(
        env.get_invoices(sub).await.is_empty(),
        "still billing nothing, still no document"
    );
}

async fn subscribe_on(
    env: &TestEnv,
    customer: CustomerId,
    version: PlanVersionId,
    start: chrono::NaiveDate,
) -> meteroid_domain::StoreResult<SubscriptionId> {
    let request = subscription()
        .customer(customer)
        .plan_version(version)
        .start_date(start)
        .on_start()
        .no_trial()
        .request();
    env.services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .map(|created| created.id)
}

#[derive(Debug, Clone, Copy)]
enum NewVersionPath {
    ManualInvoice,
    SamePatch,
    Lifecycle,
}

/// An older version set the customer's currency without aligning its provisional subscription:
/// the next money path of this version, or the lifecycle, catches it up.
/// Rules: R-212
#[rstest]
#[case::manual_invoice(NewVersionPath::ManualInvoice)]
#[case::same_patch(NewVersionPath::SamePatch)]
#[case::lifecycle(NewVersionPath::Lifecycle)]
#[tokio::test]
async fn a_currency_an_older_version_set_is_caught_up(#[case] path: NewVersionPath) {
    let env = test_env().await;
    env.set_now(noon(1, 1));
    let customer = customer_without_currency(&env, "old pod").await;
    let sub = subscribe_on(&env, customer, free_plan(&env, false).await, date(1, 1))
        .await
        .expect("subscribed");
    env.set_customer_currency(customer, "USD").await;
    assert_eq!(
        env.get_subscription(sub).await.currency,
        "EUR",
        "left behind"
    );

    match path {
        NewVersionPath::ManualInvoice => {
            env.services()
                .create_manual_invoice(TENANT_ID, manual_invoice(customer, "USD"))
                .await
                .expect("a one-off invoice in the customer's USD");
        }
        NewVersionPath::SamePatch => patch_currency(&env, customer, "USD")
            .await
            .expect("the same currency"),
        NewVersionPath::Lifecycle => env.run_until(date(2, 2)).await,
    }
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
}

/// An older version moved a provisional subscription onto a paid plan, still provisional: another
/// currency on its customer is refused, naming what holds it.
/// Rules: R-212
#[tokio::test]
async fn a_provisional_subscription_an_older_version_made_bill_refuses_another_currency() {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::subscription::dsl as s;
    use diesel_models::schema::subscription_plan_window::dsl as w;

    let env = test_env().await;
    let customer = customer_without_currency(&env, "moved").await;
    let sub = subscribe(&env, customer, free_plan(&env, true).await)
        .await
        .expect("subscribed");
    let paid = usd_plan(&env).await;
    // Its plan and its plan window, as an older version's plan change writes both.
    diesel::update(s::subscription.filter(s::id.eq(sub)))
        .set(s::plan_version_id.eq(paid))
        .execute(&mut env.conn().await)
        .await
        .expect("moved as an older version would");
    diesel::update(w::subscription_plan_window.filter(w::subscription_id.eq(sub)))
        .set(w::plan_version_id.eq(paid))
        .execute(&mut env.conn().await)
        .await
        .expect("its plan window moved with it");

    let err = patch_currency(&env, customer, "USD")
        .await
        .expect_err("it bills in EUR");
    let said = format!("{err:?}");
    assert!(said.contains("can't become USD"), "{said}");
    assert!(said.contains("already bills in EUR"), "{said}");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );
    assert_eq!(customer_currency(&env, customer).await, None);
}

/// Made paid, a Free plan's published version stays unpriced: its subscribers stay provisional
/// and write nothing.
/// Rules: R-211, R-212
#[tokio::test]
async fn a_free_plan_made_paid_leaves_its_subscribers_provisional() {
    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    PlanSeed::new(plan, "Community", version)
        .free()
        .components(vec![SeedComp::included(
            PriceComponentId::new(),
            "Seats",
            PRODUCT_SEATS_ID,
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a free plan");
    let customer = customer_without_currency(&env, "community").await;
    let sub = subscribe_on(&env, customer, version, date(1, 1))
        .await
        .expect("subscribed");

    env.store()
        .make_plan_paid(Actor::System, plan, TENANT_ID, "USD".to_owned())
        .await
        .expect("made paid");
    env.run_until(date(3, 2)).await;

    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );
    assert!(env.get_invoices(sub).await.is_empty());
    assert_eq!(customer_currency(&env, customer).await, None);
}

/// In one batch, a paid subscription fixes the customer's USD: the free one takes it and stays
/// provisional.
/// Rules: R-212
#[tokio::test]
async fn a_free_subscription_of_a_batch_takes_the_currency_the_batch_fixes() {
    let env = test_env().await;
    let customer = customer_without_currency(&env, "batch").await;
    let request = |version| {
        subscription()
            .customer(customer)
            .plan_version(version)
            .start_date(day(1))
            .on_start()
            .no_trial()
            .request()
    };
    let created = env
        .services()
        .insert_subscription_batch(
            Actor::System,
            vec![
                request(usd_plan(&env).await),
                request(free_plan(&env, true).await),
            ],
            TENANT_ID,
        )
        .await
        .expect("the batch");
    let free = env.get_subscription(created[1].id).await;
    assert_eq!(
        (free.currency.as_str(), free.currency_provisional),
        ("USD", true)
    );
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
}

/// REST v2 shows `currency_provisional` and the currency the alignment wrote, and the alignment
/// emits a `subscription.updated`.
/// Rules: R-212
#[tokio::test]
async fn the_alignment_shows_in_rest_and_emits_subscription_updated() {
    let f = crate::helpers::rest_v2::fixture().await;
    let store = &f.setup.store;
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Free", version)
        .free()
        .components(vec![SeedComp::included(
            PriceComponentId::new(),
            "Seats",
            PRODUCT_SEATS_ID,
        )])
        .seed(&mut store.get_conn().await.expect("a connection"))
        .await
        .expect("a free plan");
    let customer = customer_in(store, "rest", None).await;
    let sub = f
        .setup
        .services
        .insert_subscription(
            Actor::System,
            subscription()
                .customer(customer)
                .plan_version(version)
                .start_date(day(1))
                .on_start()
                .no_trial()
                .request(),
            TENANT_ID,
        )
        .await
        .expect("subscribed")
        .id;

    let read = f.get(&format!("/api/v2/subscriptions/{sub}")).await;
    assert_eq!(read.status, reqwest::StatusCode::OK, "{:#}", read.body);
    assert_eq!(read.body["currency"], "EUR");
    assert_eq!(read.body["currency_provisional"], true);

    store
        .create_customer_credit_wallet(TENANT_ID, customer, "USD")
        .await
        .expect("a money wallet in USD");
    let read = f.get(&format!("/api/v2/subscriptions/{sub}")).await;
    assert_eq!(read.body["currency"], "USD", "{:#}", read.body);
    assert_eq!(read.body["currency_provisional"], true);

    let updated: Vec<_> = store
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(200),
            MessageReadVtSec(0),
        )
        .await
        .expect("the webhook_out queue")
        .into_iter()
        .filter_map(|m| m.message)
        .filter_map(|m| serde_json::from_value::<OutboxEvent>(m.0).ok())
        .filter_map(|event| match event {
            OutboxEvent::SubscriptionUpdated(s)
                if s.subscription_id == sub
                    && s.change_type
                        == Some(SubscriptionUpdateType::BillingConfigurationUpdated) =>
            {
                Some(s.currency)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        updated,
        vec!["USD".to_owned()],
        "one event, its new currency"
    );
}

/// A plan billing nothing of a platform fee priced at zero in EUR (its column) and USD.
async fn zero_priced_plan(env: &TestEnv) -> (PlanVersionId, PriceId, PriceId) {
    let (version, eur, usd) = zero_plan(env, "Zero", true).await;
    (version, eur, usd.expect("its USD price"))
}

/// A plan billing nothing of a platform fee priced at zero in EUR (its column), and in USD when
/// `in_usd`: its version and its prices.
async fn zero_plan(
    env: &TestEnv,
    name: &'static str,
    in_usd: bool,
) -> (PlanVersionId, PriceId, Option<PriceId>) {
    use diesel_models::plan_component_prices::PlanComponentPriceRowNew;
    use diesel_models::prices::PriceRowNew;

    let (version, eur) = (PlanVersionId::new(), PriceId::new());
    PlanSeed::new(PlanId::new(), name, version)
        .currency("EUR")
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform",
            PRODUCT_PLATFORM_FEE_ID,
            eur,
            DieselBillingPeriodEnum::Monthly,
            Decimal::ZERO,
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan of a zero price");
    if !in_usd {
        return (version, eur, None);
    }
    let usd = PriceId::new();
    let mut conn = env.conn().await;
    PriceRowNew {
        id: usd,
        product_id: PRODUCT_PLATFORM_FEE_ID,
        cadence: DieselBillingPeriodEnum::Monthly,
        currency: "USD".to_string(),
        pricing: serde_json::to_value(Pricing::Rate {
            rate: Decimal::ZERO,
        })
        .unwrap(),
        tenant_id: TENANT_ID,
        catalog: true,
        credit_unit_id: None,
        credit_unit_rate: None,
    }
    .insert(&mut conn)
    .await
    .expect("its USD price");
    let component = diesel_models::price_components::PriceComponentRow::list_by_plan_version_id(
        &mut conn, TENANT_ID, version,
    )
    .await
    .expect("its components")
    .remove(0)
    .id;
    PlanComponentPriceRowNew::insert_batch(
        &mut conn,
        &[PlanComponentPriceRowNew {
            plan_component_id: component,
            price_id: usd,
            option_id: crate::data::plans::default_option_id(version),
        }],
    )
    .await
    .expect("its USD cell");
    (version, eur, Some(usd))
}

async fn row_prices(env: &TestEnv, sub: SubscriptionId) -> Vec<Option<PriceId>> {
    diesel_models::subscription_components::SubscriptionComponentRow::list_fact_rows(
        &mut env.conn().await,
        sub,
    )
    .await
    .expect("its rows")
    .into_iter()
    .map(|row| row.price_id)
    .collect()
}

/// A provisional subscription's rows follow its currency: priced at the plan's EUR zero, they
/// point at its USD zero once a paid subscription aligns it to USD. Two periods write nothing,
/// then a change to a plan sold in USD bills in USD.
/// Rules: R-104, R-212
#[tokio::test]
async fn an_aligned_provisional_subscription_is_priced_in_its_new_currency() {
    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (zero, eur, usd) = zero_priced_plan(&env).await;
    let customer = customer_without_currency(&env, "Aligned").await;
    let sub = subscribe_on(&env, customer, zero, date(1, 1))
        .await
        .expect("subscribed");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );
    assert_eq!(row_prices(&env, sub).await, vec![Some(eur)]);

    let pro = usd_plan(&env).await;
    subscribe_on(&env, customer, pro, date(1, 1))
        .await
        .expect("a paid subscription in USD");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
    assert_eq!(
        row_prices(&env, sub).await,
        vec![Some(usd)],
        "re-pointed at the plan's USD cell"
    );

    env.run_until(date(3, 2)).await;
    assert!(
        env.get_invoices(sub).await.is_empty(),
        "two periods, no document"
    );

    env.services()
        .schedule_plan_change(Actor::System, sub, TENANT_ID, pro, vec![])
        .await
        .expect("a change to the paid plan");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", false),
        "fixed as the change is recorded"
    );

    env.run_until(date(4, 2)).await;
    let invoices = env.get_invoices(sub).await;
    assert!(
        invoices.iter().all(|invoice| invoice.currency == "USD"),
        "{invoices:?}"
    );
    let april = invoices
        .iter()
        // By its period: issued after its grace, it is dated the day it was issued.
        .find(|invoice| invoice.billing_period_start == date(4, 1))
        .unwrap_or_else(|| panic!("April billed on the new plan: {invoices:?}"));
    assert_eq!(april.subtotal, 2000, "20 USD a month");
    assert_eq!(invoices.len(), 1, "the free months written as nothing");
}

/// An add-on of its own product priced at zero in EUR (its own price) and USD: its id, and its
/// prices.
async fn zero_add_on(env: &TestEnv) -> (common_domain::ids::AddOnId, PriceId, PriceId) {
    use meteroid_domain::enums::{BillingPeriodEnum, FeeTypeEnum};
    use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
    use meteroid_store::repositories::add_ons::AddOnInterface;

    let zero = |currency: &str| {
        PriceEntry::New(PriceInput {
            cadence: BillingPeriodEnum::Monthly,
            currency: currency.to_string(),
            pricing: Pricing::Rate {
                rate: Decimal::ZERO,
            },
            credit_unit: None,
        })
    };
    let add_on = env
        .store()
        .create_add_on_with_prices(
            "Community support".to_string(),
            ProductRef::New {
                name: "Community support".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            None,
            vec![zero("EUR"), zero("USD")],
            None,
            true,
            None,
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("a zero-priced add-on");
    let mut conn = env.conn().await;
    let prices = diesel_models::add_ons::AddOnPriceRow::list_by_add_on_ids(&mut conn, &[add_on.id])
        .await
        .expect("its prices")
        .remove(&add_on.id)
        .unwrap_or_default();
    let usd = diesel_models::prices::PriceRow::list_by_ids(&mut conn, &prices, TENANT_ID)
        .await
        .expect("its prices")
        .into_iter()
        .find(|price| price.currency == "USD")
        .expect("its USD price")
        .id;
    (add_on.id, add_on.price_id, usd)
}

/// Sells `add_on` with `version`.
async fn offer_add_on(env: &TestEnv, version: PlanVersionId, add_on: common_domain::ids::AddOnId) {
    use meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew;
    use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;

    env.store()
        .attach_add_on_to_plan_version(PlanVersionAddOnNew {
            plan_version_id: version,
            add_on_id: add_on,
            price_id: None,
            self_serviceable: None,
            max_instances_per_subscription: None,
            tenant_id: TENANT_ID,
        })
        .await
        .expect("the add-on sold with the plan");
}

/// What a scheduled change records.
async fn recorded(
    env: &TestEnv,
    change: common_domain::ids::ScheduledEventId,
) -> diesel_models::subscription_changes::SubscriptionChangeRow {
    diesel_models::subscription_changes::SubscriptionChangeRow::get_by_id(
        &mut env.conn().await,
        change,
        &TENANT_ID,
    )
    .await
    .expect("the change")
}

async fn add_on_row_prices(env: &TestEnv, sub: SubscriptionId) -> Vec<Option<PriceId>> {
    diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_fact_rows(
        &mut env.conn().await,
        sub,
    )
    .await
    .expect("its add-on rows")
    .into_iter()
    .map(|row| row.price_id)
    .collect()
}

/// A provisional EUR subscription schedules, for its period's end, an amendment adding an add-on
/// priced at zero and a change to another plan priced at zero, both in EUR. A paid subscription
/// fixes USD: the changes are re-pointed with the rows, at the USD zero prices, resolve again as
/// recorded, and apply on their day; nothing is written.
/// Rules: R-212
#[tokio::test]
async fn pending_changes_of_a_provisional_subscription_follow_its_currency() {
    use meteroid_domain::scheduled_events::{ComponentMapping, ScheduledEventData};
    use meteroid_domain::subscription_add_ons::{
        CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
    };
    use meteroid_domain::subscription_amendment::{
        AddOnChanges, ComponentChanges, SubscriptionAmendment,
    };
    use meteroid_domain::subscription_changes::PlanChangeMode;

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, _, starter_usd) = zero_priced_plan(&env).await;
    let (hobby, _, hobby_usd) = zero_plan(&env, "Hobby", true).await;
    let hobby_usd = hobby_usd.expect("Hobby's USD price");
    let (add_on, add_on_eur, add_on_usd) = zero_add_on(&env).await;
    offer_add_on(&env, starter, add_on).await;
    offer_add_on(&env, hobby, add_on).await;
    let customer = customer_without_currency(&env, "Pending").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");

    let amendment = env
        .services()
        .schedule_amendment(
            Actor::System,
            sub,
            TENANT_ID,
            SubscriptionAmendment {
                apply_mode: PlanChangeMode::EndOfPeriod,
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
        )
        .await
        .expect("an add-on at zero at the period's end");
    let plan_change = env
        .services()
        .schedule_plan_change(Actor::System, sub, TENANT_ID, hobby, vec![])
        .await
        .expect("a change to another plan billing nothing");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );
    assert_eq!(add_on_row_prices(&env, sub).await, vec![Some(add_on_eur)]);

    subscribe_on(&env, customer, usd_plan(&env).await, date(1, 1))
        .await
        .expect("a paid subscription in USD");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );

    let data = ScheduledEventData::try_from(recorded(&env, plan_change.id).await.change)
        .expect("the plan change");
    let ScheduledEventData::ApplyPlanChange {
        component_mappings, ..
    } = &data
    else {
        panic!("a plan change: {data:?}");
    };
    let named: Vec<PriceId> = component_mappings
        .iter()
        .filter_map(|mapping| match mapping {
            ComponentMapping::Matched { price_id, .. } => Some(*price_id),
            ComponentMapping::Added { price_id, .. } => *price_id,
            ComponentMapping::Removed { .. } => None,
        })
        .collect();
    assert_eq!(named, vec![hobby_usd], "re-pointed at Hobby's USD cell");
    let data = ScheduledEventData::try_from(recorded(&env, amendment.id).await.change)
        .expect("the amendment");
    let ScheduledEventData::ApplyAmendment { addon_insert, .. } = &data else {
        panic!("an amendment: {data:?}");
    };
    assert_eq!(
        addon_insert
            .iter()
            .map(|insert| insert.price_id)
            .collect::<Vec<_>>(),
        vec![Some(add_on_usd)],
        "re-pointed at the add-on's USD price"
    );
    for change in [plan_change.id, amendment.id] {
        let resolution = env
            .services()
            .resolve_scheduled_change(TENANT_ID, change)
            .await
            .expect("resolved again");
        assert!(resolution.is_ok(), "{resolution:?}");
    }
    assert_eq!(
        row_prices(&env, sub).await,
        vec![Some(starter_usd), Some(hobby_usd)],
        "the rows, those written ahead included, at the same prices"
    );
    assert_eq!(add_on_row_prices(&env, sub).await, vec![Some(add_on_usd)]);

    env.run_until(date(2, 2)).await;
    let row = env.get_subscription(sub).await;
    assert_eq!(row.plan_version_id, hobby, "the plan change applied");
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
    for change in [plan_change.id, amendment.id] {
        assert!(recorded(&env, change).await.withdrawn_at.is_none());
    }
    assert!(
        diesel_models::subscription_changes::SubscriptionChangeRow::list_pending(
            &mut env.conn().await,
            &TENANT_ID,
            sub,
            &[
                diesel_models::enums::SubscriptionChangeKindEnum::PlanChange,
                diesel_models::enums::SubscriptionChangeKindEnum::Amendment,
            ],
        )
        .await
        .expect("its pending changes")
        .is_empty(),
        "both applied"
    );
    assert_eq!(add_on_row_prices(&env, sub).await, vec![Some(add_on_usd)]);
    assert!(env.get_invoices(sub).await.is_empty(), "no document");
}

/// The plan a pending change moves a provisional EUR subscription to has no USD price for its
/// charge: no catalog price there to re-point the change at (a price made for the subscription is
/// sold by no plan), so a currency of USD is refused, naming the change, and nothing moves.
/// Rules: R-212
#[tokio::test]
async fn a_pending_change_to_a_plan_without_a_price_in_the_new_currency_refuses_it() {
    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, starter_eur, _) = zero_priced_plan(&env).await;
    let (euro_only, euro_only_eur, _) = zero_plan(&env, "Euro only", false).await;
    let customer = customer_without_currency(&env, "No USD").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");
    let plan_change = env
        .services()
        .schedule_plan_change(Actor::System, sub, TENANT_ID, euro_only, vec![])
        .await
        .expect("a change to a plan billing nothing in EUR");

    let err = subscribe_on(&env, customer, usd_plan(&env).await, date(1, 1))
        .await
        .expect_err("the pending change can't follow to USD");
    let said = format!("{err:?}");
    assert!(said.contains("can't become USD"), "{said}");
    assert!(
        said.contains(&format!(
            "has a plan change on 2025-02-01 ({})",
            plan_change.id.as_base62()
        )),
        "{said}"
    );
    assert!(said.contains("no price in USD for Platform"), "{said}");

    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );
    assert_eq!(customer_currency(&env, customer).await, None);
    assert_eq!(
        row_prices(&env, sub).await,
        vec![Some(starter_eur), Some(euro_only_eur)]
    );
    assert!(recorded(&env, plan_change.id).await.withdrawn_at.is_none());
}

/// A plan billing nothing fits every currency: a provisional EUR subscription schedules a change
/// to a Free plan whose column says USD, then follows USD, and the change resolves and applies.
/// Rules: R-212
#[tokio::test]
async fn a_scheduled_change_to_a_plan_billing_nothing_fits_every_currency() {
    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, _, _) = zero_priced_plan(&env).await;
    let free = free_plan(&env, true).await;
    let customer = customer_without_currency(&env, "Any currency").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");
    let plan_change = env
        .services()
        .schedule_plan_change(Actor::System, sub, TENANT_ID, free, vec![])
        .await
        .expect("billing nothing, the Free plan's column says nothing of the currency");

    subscribe_on(&env, customer, usd_plan(&env).await, date(1, 1))
        .await
        .expect("a paid subscription in USD");
    let resolution = env
        .services()
        .resolve_scheduled_change(TENANT_ID, plan_change.id)
        .await
        .expect("resolved again");
    assert!(resolution.is_ok(), "{resolution:?}");

    env.run_until(date(2, 2)).await;
    let row = env.get_subscription(sub).await;
    assert_eq!(row.plan_version_id, free);
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
    assert!(env.get_invoices(sub).await.is_empty());
}

/// A charge at zero in USD, its product made with it.
fn sandbox_at_zero_in_usd() -> meteroid_domain::subscription_amendment::AddExtraComponent {
    extra_in("Sandbox", "USD", Decimal::ZERO)
}

fn extra_in(
    name: &str,
    currency: &str,
    rate: Decimal,
) -> meteroid_domain::subscription_amendment::AddExtraComponent {
    use meteroid_domain::enums::{BillingPeriodEnum, FeeTypeEnum};
    use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};

    meteroid_domain::subscription_amendment::AddExtraComponent {
        name: name.to_string(),
        product: ProductRef::New {
            name: format!("{name} Product"),
            fee_type: FeeTypeEnum::Rate,
            fee_structure: FeeStructure::Rate {},
        },
        price_entry: PriceEntry::New(PriceInput {
            cadence: BillingPeriodEnum::Monthly,
            currency: currency.to_string(),
            pricing: Pricing::Rate { rate },
            credit_unit: None,
        }),
        fee_structure: None,
    }
}

/// An amendment from the period's end adding `added`.
fn amendment_adding(
    added: meteroid_domain::subscription_amendment::AddExtraComponent,
) -> meteroid_domain::subscription_amendment::SubscriptionAmendment {
    use meteroid_domain::subscription_amendment::{AddOnChanges, ComponentChanges};

    meteroid_domain::subscription_amendment::SubscriptionAmendment {
        apply_mode: meteroid_domain::subscription_changes::PlanChangeMode::EndOfPeriod,
        component_changes: ComponentChanges {
            edited: vec![],
            added: vec![added],
            removed: vec![],
        },
        add_on_changes: AddOnChanges::default(),
    }
}

/// A phase written ahead from Mar 1 adds an add-on at its EUR zero price on a provisional EUR
/// subscription. A paid subscription fixes USD: the phase's terms name the add-on's USD zero
/// price, so an amendment from Feb 1, which writes the timeline again over it, writes the phase in
/// USD; it applies on its day and nothing is written.
/// Rules: R-212, R-162
#[tokio::test]
async fn a_phase_written_ahead_follows_the_currency_and_is_written_again_in_it() {
    use meteroid_domain::price_components::PriceEntry;
    use meteroid_domain::subscription_phases::{PhaseAddOn, PhaseTerms, SubscriptionPhaseInput};

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, _, _) = zero_priced_plan(&env).await;
    let (add_on, add_on_eur, add_on_usd) = zero_add_on(&env).await;
    offer_add_on(&env, starter, add_on).await;
    let customer = customer_without_currency(&env, "Phased").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");
    env.services()
        .set_subscription_phases(
            Actor::System,
            TENANT_ID,
            sub,
            vec![SubscriptionPhaseInput {
                start_date: date(3, 1),
                label: Some("Support".to_string()),
                terms: PhaseTerms {
                    add_ons: vec![PhaseAddOn {
                        add_on_id: add_on,
                        quantity: 1,
                        price: None,
                        price_entry: Some(PriceEntry::Existing(add_on_eur)),
                        fee: None,
                        list_rate: None,
                        free: false,
                        removed: false,
                        name: None,
                    }],
                    ..PhaseTerms::default()
                },
            }],
        )
        .await
        .expect("a phase adding the add-on at its EUR zero price");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );

    subscribe_on(&env, customer, usd_plan(&env).await, date(1, 1))
        .await
        .expect("a paid subscription in USD");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
    let phases = env
        .services()
        .list_subscription_phases(TENANT_ID, sub)
        .await
        .expect("its phases");
    assert_eq!(phases.len(), 1);
    assert!(
        matches!(
            phases[0].terms.add_ons[0].price_entry,
            Some(PriceEntry::Existing(price)) if price == add_on_usd
        ),
        "{:?}",
        phases[0].terms
    );
    assert!(
        !add_on_row_prices(&env, sub)
            .await
            .contains(&Some(add_on_eur)),
        "the row it wrote ahead follows"
    );

    env.services()
        .schedule_amendment(
            Actor::System,
            sub,
            TENANT_ID,
            amendment_adding(sandbox_at_zero_in_usd()),
        )
        .await
        .expect("an amendment from Feb 1, the phase written again over it");
    let phases = env
        .services()
        .list_subscription_phases(TENANT_ID, sub)
        .await
        .expect("its phases");
    assert_eq!(phases.len(), 1, "the phase kept");
    assert!(
        matches!(
            phases[0].terms.add_ons[0].price_entry,
            Some(PriceEntry::Existing(price)) if price == add_on_usd
        ),
        "{:?}",
        phases[0].terms
    );

    env.run_until(date(3, 2)).await;
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true)
    );
    let add_ons = diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_fact_rows(
        &mut env.conn().await,
        sub,
    )
    .await
    .expect("its add-on rows");
    assert!(
        add_ons
            .iter()
            .any(|row| row.add_on_id == add_on && row.effective_from == date(3, 1)),
        "the phase's add-on from Mar 1: {add_ons:?}"
    );
    assert!(
        add_ons.iter().all(|row| row.price_id != Some(add_on_eur)),
        "{add_ons:?}"
    );
    assert!(env.get_invoices(sub).await.is_empty(), "no document");
}

/// A phase from Mar 1 switches a provisional EUR subscription to a plan priced at zero in EUR
/// only. An amendment adding a charge priced in USD would fix USD, which the switch can't follow:
/// refused, naming the switch, and nothing changes.
/// Rules: R-212
#[tokio::test]
async fn money_of_its_own_is_refused_when_a_switch_ahead_cannot_follow() {
    use meteroid_domain::subscription_phases::{PhasePlan, PhaseTerms, SubscriptionPhaseInput};

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, starter_eur, _) = zero_priced_plan(&env).await;
    let (euro_only, euro_only_eur, _) = zero_plan(&env, "Euro only", false).await;
    let customer = customer_without_currency(&env, "Switching").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");
    let phases = env
        .services()
        .set_subscription_phases(
            Actor::System,
            TENANT_ID,
            sub,
            vec![SubscriptionPhaseInput {
                start_date: date(3, 1),
                label: Some("Euro".to_string()),
                terms: PhaseTerms {
                    plan: Some(PhasePlan {
                        plan_version_id: euro_only,
                        option: None,
                        component_params: vec![],
                        name: None,
                    }),
                    ..PhaseTerms::default()
                },
            }],
        )
        .await
        .expect("a switch to a plan billing nothing");
    let switch = phases[0].change_id;

    let err = env
        .services()
        .schedule_amendment(
            Actor::System,
            sub,
            TENANT_ID,
            amendment_adding(extra_in("Support", "USD", dec!(30))),
        )
        .await
        .expect_err("USD money the switch ahead can't follow");
    let said = format!("{err:?}");
    assert!(said.contains("can't start billing in USD"), "{said}");
    assert!(
        said.contains(&format!(
            "has a plan change on 2025-03-01 ({})",
            switch.as_base62()
        )),
        "{said}"
    );
    assert!(said.contains("no price in USD for Platform"), "{said}");

    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", true)
    );
    assert_eq!(customer_currency(&env, customer).await, None);
    assert_eq!(
        row_prices(&env, sub).await,
        vec![Some(starter_eur), Some(euro_only_eur)]
    );
    assert!(recorded(&env, switch).await.withdrawn_at.is_none());
    assert!(
        diesel_models::subscription_changes::SubscriptionChangeRow::list_pending(
            &mut env.conn().await,
            &TENANT_ID,
            sub,
            &[diesel_models::enums::SubscriptionChangeKindEnum::Amendment],
        )
        .await
        .expect("its pending amendments")
        .is_empty()
    );
}

/// A dated add-on free over February converting to 15.00 a month from Mar 1, on a provisional
/// subscription whose customer has no currency: money of its own, it fixes the subscription's
/// own EUR as it is written, the customer adopts it, and March bills the add-on in EUR.
/// Rules: R-212, R-147
#[tokio::test]
async fn a_dated_add_on_converting_to_paid_fixes_the_currency_when_written() {
    use meteroid_domain::subscription_phases::{ItemEnd, TimelineItemInput, TimelineItemTerms};

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, _, _) = zero_priced_plan(&env).await;
    let (add_on, _, _) = zero_add_on(&env).await;
    offer_add_on(&env, starter, add_on).await;
    let customer = customer_without_currency(&env, "Converting").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");
    assert!(env.get_subscription(sub).await.currency_provisional);

    env.services()
        .add_timeline_item(
            Actor::System,
            TENANT_ID,
            sub,
            TimelineItemInput {
                add_on_id: add_on,
                existing: None,
                quantity: 1,
                start_date: date(2, 1),
                until: date(3, 1),
                terms: TimelineItemTerms {
                    free: true,
                    end: ItemEnd::Convert {
                        price: Some(dec!(15)),
                    },
                    prorated: false,
                },
                label: Some("Support trial".into()),
                reason: None,
            },
        )
        .await
        .expect("a free month converting to paid");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("EUR", false),
        "fixed as the conversion is written"
    );
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("EUR")
    );

    env.run_until(date(3, 2)).await;
    let invoices = env.get_invoices(sub).await;
    assert!(
        invoices.iter().all(|invoice| invoice.currency == "EUR"),
        "{invoices:?}"
    );
    let march = invoices
        .iter()
        // By its period: issued after its grace, it is dated the day it was issued.
        .find(|invoice| invoice.billing_period_start == date(3, 1))
        .unwrap_or_else(|| panic!("March bills the converted add-on: {invoices:?}"));
    assert_eq!(march.subtotal, 1500, "15.00 EUR a month");
}

/// A dated add-on from Apr 1 at its EUR zero price is on a provisional EUR subscription whose
/// customer has no currency. Phases set from Mar 1 switch it to a plan sold in USD only: the
/// switch, written again over the timeline it lifts, moves the subscription to USD, and the dated
/// add-on it writes again after it follows, kept at its USD zero price rather than dropped.
/// Rules: R-212, R-162
#[tokio::test]
async fn a_currency_moved_inside_a_replay_moves_what_the_replay_writes_after() {
    use meteroid_domain::scheduled_events::ScheduledEventData;
    use meteroid_domain::subscription_phases::{
        ItemEnd, PhasePlan, PhaseTerms, SubscriptionPhaseInput, TimelineItemInput,
        TimelineItemTerms,
    };

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let (starter, _, _) = zero_priced_plan(&env).await;
    let pro = usd_plan(&env).await;
    let (add_on, add_on_eur, add_on_usd) = zero_add_on(&env).await;
    offer_add_on(&env, starter, add_on).await;
    offer_add_on(&env, pro, add_on).await;
    let customer = customer_without_currency(&env, "Replayed").await;
    let sub = subscribe_on(&env, customer, starter, date(1, 1))
        .await
        .expect("subscribed");
    let item = env
        .services()
        .add_timeline_item(
            Actor::System,
            TENANT_ID,
            sub,
            TimelineItemInput {
                add_on_id: add_on,
                existing: None,
                quantity: 1,
                start_date: date(4, 1),
                until: date(6, 1),
                terms: TimelineItemTerms {
                    free: false,
                    end: ItemEnd::Revert,
                    prorated: false,
                },
                label: Some("Support".into()),
                reason: None,
            },
        )
        .await
        .expect("a dated add-on at its EUR zero price");
    let start = item.start_change_id.expect("its start");
    let priced = |data: ScheduledEventData| match data {
        ScheduledEventData::ApplyPhase { addon_insert, .. } => addon_insert
            .iter()
            .map(|insert| insert.price_id)
            .collect::<Vec<_>>(),
        other => panic!("an item's boundary: {other:?}"),
    };
    assert_eq!(
        priced(
            ScheduledEventData::try_from(recorded(&env, start).await.change).expect("its start")
        ),
        vec![Some(add_on_eur)]
    );

    env.services()
        .set_subscription_phases(
            Actor::System,
            TENANT_ID,
            sub,
            vec![SubscriptionPhaseInput {
                start_date: date(3, 1),
                label: Some("Pro".to_string()),
                terms: PhaseTerms {
                    plan: Some(PhasePlan {
                        plan_version_id: pro,
                        option: None,
                        component_params: vec![],
                        name: None,
                    }),
                    ..PhaseTerms::default()
                },
            }],
        )
        .await
        .expect("a switch to Pro, the dated add-on written again after it");
    let row = env.get_subscription(sub).await;
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", true),
        "priced ahead in USD, fixed when the switch applies"
    );
    let items = env
        .services()
        .list_timeline_items(TENANT_ID, sub)
        .await
        .expect("its items");
    assert_eq!(items.len(), 1, "the dated add-on kept: {items:?}");
    let start = items[0].start_change_id.expect("its start, written again");
    assert_eq!(
        priced(
            ScheduledEventData::try_from(recorded(&env, start).await.change).expect("its start")
        ),
        vec![Some(add_on_usd)]
    );

    env.run_until(date(4, 2)).await;
    let row = env.get_subscription(sub).await;
    assert_eq!(row.plan_version_id, pro);
    assert_eq!(
        (row.currency.as_str(), row.currency_provisional),
        ("USD", false)
    );
    let add_ons = diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_fact_rows(
        &mut env.conn().await,
        sub,
    )
    .await
    .expect("its add-on rows");
    assert!(
        add_ons.iter().any(|row| row.add_on_id == add_on
            && row.effective_from == date(4, 1)
            && row.price_id == Some(add_on_usd)),
        "{add_ons:?}"
    );
    let invoices = env.get_invoices(sub).await;
    assert!(
        invoices.iter().all(|invoice| invoice.currency == "USD"),
        "{invoices:?}"
    );
}
