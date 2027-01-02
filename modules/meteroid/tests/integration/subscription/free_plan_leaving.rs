//! A provisional subscription leaving a plan that bills nothing (ADR-0028, rule 7): a plan that
//! bills prices it in its customer's currency, else as a new subscription to it would be sold,
//! the customer adopts it and it is fixed; another plan billing nothing keeps it provisional.
//! The tenant's currency is EUR, so a free subscription of a customer without one is in EUR.
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerId, PlanId, PlanVersionId, PriceComponentId};
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::price_components::{PriceComponentNew, PriceInput};
use meteroid_domain::prices::Pricing;
use meteroid_domain::subscription_changes::PlanTarget;
use meteroid_store::repositories::price_components::PriceComponentInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use meteroid_testkit::schedules::ScheduleFixtures;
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

fn refused(err: &error_stack::Report<StoreError>, says: &str) -> bool {
    err.current_context().to_string().contains(says) || format!("{err:?}").contains(says)
}

async fn set_draft(env: &TestEnv, version: PlanVersionId, draft: bool) {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query("UPDATE plan_version SET is_draft_version = $2 WHERE id = $1")
        .bind::<diesel::sql_types::Uuid, _>(version.as_uuid())
        .bind::<diesel::sql_types::Bool, _>(draft)
        .execute(&mut env.conn().await)
        .await
        .expect("the version's state");
}

/// A typed Free plan of an included product, its column in USD.
pub(super) async fn free_plan(env: &TestEnv, name: &'static str) -> PlanVersionId {
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), name, version)
        .currency("USD")
        .free()
        .components(vec![SeedComp::included(
            PriceComponentId::new(),
            "Seats",
            PRODUCT_SEATS_ID,
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a free plan");
    version
}

/// A published plan, its column in USD, its platform fee priced monthly at `prices`.
pub(super) async fn paid_plan(env: &TestEnv, prices: &[(&str, Decimal)]) -> PlanVersionId {
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Pro", version)
        .currency("USD")
        .seed(&mut env.conn().await)
        .await
        .expect("a plan");
    set_draft(env, version, true).await;
    env.store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: "Platform".to_string(),
                product_id: Some(PRODUCT_PLATFORM_FEE_ID),
                plan_version_id: version,
                fee_structure: crate::data::plans::catalog_structure(PRODUCT_PLATFORM_FEE_ID),
            },
            prices
                .iter()
                .map(|(currency, rate)| PriceInput {
                    cadence: BillingPeriodEnum::Monthly,
                    currency: currency.to_string(),
                    pricing: Pricing::Rate { rate: *rate },
                    credit_unit: None,
                })
                .collect(),
            TENANT_ID,
        )
        .await
        .expect("a priced charge");
    set_draft(env, version, false).await;
    version
}

/// A new customer without a currency.
pub(super) async fn customer_without_currency(env: &TestEnv, name: &str) -> CustomerId {
    use meteroid_store::repositories::customers::CustomersInterface;
    env.store()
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
                currency: None,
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
        .expect("a customer without a currency")
        .id
}

/// Sets `customer`'s currency as a merchant does while it is still changeable.
pub(super) async fn set_currency(env: &TestEnv, customer: CustomerId, currency: &str) {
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
        .expect("the currency set while changeable");
}

async fn customer_currency(env: &TestEnv, customer: CustomerId) -> Option<String> {
    use meteroid_store::repositories::customers::CustomersInterfaceAuto;
    env.store()
        .find_customer_by_id(customer, TENANT_ID)
        .await
        .expect("the customer")
        .currency
}

pub(super) async fn subscribe(
    env: &TestEnv,
    customer: CustomerId,
    version: PlanVersionId,
) -> common_domain::ids::SubscriptionId {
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
        .expect("subscribed")
        .id
}

/// Its currency, whether provisional, and its platform fee's rate when it has one.
async fn sold(
    env: &TestEnv,
    sub: common_domain::ids::SubscriptionId,
) -> (String, bool, Option<Decimal>) {
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details");
    let rate = details
        .price_components
        .iter()
        .find(|c| c.name == "Platform")
        .and_then(|c| match &c.fee {
            meteroid_domain::SubscriptionFee::Rate { rate } => Some(*rate),
            _ => None,
        });
    (
        details.subscription.currency,
        details.subscription.currency_provisional,
        rate,
    )
}

async fn change(
    env: &TestEnv,
    sub: common_domain::ids::SubscriptionId,
    target: impl Into<PlanTarget>,
) -> meteroid_domain::StoreResult<()> {
    env.services()
        .apply_plan_change_immediate_at(Actor::System, sub, TENANT_ID, target, vec![], day(15))
        .await
        .map(|_| ())
}

/// A customer without a currency leaves a free plan for one sold in EUR and USD, its column in
/// USD: the change picks USD as a new subscription would, the customer adopts it.
#[tokio::test]
async fn leaving_a_free_plan_picks_as_a_new_subscription_would_and_fixes_the_currency() {
    let env = test_env().await;
    let free = free_plan(&env, "Free").await;
    let pro = paid_plan(&env, &[("EUR", dec!(18)), ("USD", dec!(20))]).await;
    let customer = customer_without_currency(&env, "Leaver").await;

    let sub = subscribe(&env, customer, free).await;
    assert_eq!(sold(&env, sub).await, ("EUR".to_owned(), true, None));
    assert_eq!(customer_currency(&env, customer).await, None);

    change(&env, sub, pro).await.expect("to the paid plan");
    assert_eq!(
        sold(&env, sub).await,
        ("USD".to_owned(), false, Some(dec!(20))),
        "priced in the plan's currency, as a new subscription would be, and fixed"
    );
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
}

/// The customer's currency, set while still changeable, decides: the change bills in EUR.
#[tokio::test]
async fn leaving_a_free_plan_bills_in_the_customers_currency() {
    let env = test_env().await;
    let free = free_plan(&env, "Free").await;
    let pro = paid_plan(&env, &[("EUR", dec!(18)), ("USD", dec!(20))]).await;
    let customer = customer_without_currency(&env, "Euro").await;

    let sub = subscribe(&env, customer, free).await;
    set_currency(&env, customer, "EUR").await;
    assert_eq!(
        sold(&env, sub).await,
        ("EUR".to_owned(), true, None),
        "it follows the customer's currency, still provisional"
    );

    change(&env, sub, pro).await.expect("to the paid plan");
    assert_eq!(
        sold(&env, sub).await,
        ("EUR".to_owned(), false, Some(dec!(18)))
    );
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("EUR")
    );
}

/// A plan not sold in the customer's currency is refused as any change to it is, the
/// subscription left provisional and the customer's currency as it was.
#[tokio::test]
async fn leaving_a_free_plan_for_one_not_sold_in_the_customers_currency_is_refused() {
    let env = test_env().await;
    let free = free_plan(&env, "Free").await;
    let usd_only = paid_plan(&env, &[("USD", dec!(20))]).await;
    let customer = customer_without_currency(&env, "Euro only").await;

    let sub = subscribe(&env, customer, free).await;
    set_currency(&env, customer, "EUR").await;

    let err = change(&env, sub, usd_only)
        .await
        .expect_err("not sold in EUR");
    assert!(
        refused(
            &err,
            "The new plan version is not sold in EUR, and a subscription never changes currency"
        ),
        "{err:?}"
    );
    assert_eq!(sold(&env, sub).await, ("EUR".to_owned(), true, None));
}

/// Another plan billing nothing keeps it provisional: no currency fixed for the customer.
#[tokio::test]
async fn moving_between_free_plans_keeps_it_provisional() {
    let env = test_env().await;
    let free = free_plan(&env, "Free").await;
    let hobby = free_plan(&env, "Hobby").await;
    let customer = customer_without_currency(&env, "Hobbyist").await;

    let sub = subscribe(&env, customer, free).await;
    change(&env, sub, hobby)
        .await
        .expect("to the other free plan");
    assert_eq!(sold(&env, sub).await, ("EUR".to_owned(), true, None));
    assert_eq!(customer_currency(&env, customer).await, None);
}

/// A change scheduled for the period's end fixes the currency as it is recorded, so the switch
/// later bills in it.
#[tokio::test]
async fn a_scheduled_change_to_a_paid_plan_fixes_the_currency_when_recorded() {
    let env = test_env().await;
    let free = free_plan(&env, "Free").await;
    let pro = paid_plan(&env, &[("EUR", dec!(18)), ("USD", dec!(20))]).await;
    let customer = customer_without_currency(&env, "Planner").await;

    let sub = subscribe(&env, customer, free).await;
    env.services()
        .schedule_plan_change(Actor::System, sub, TENANT_ID, pro, vec![])
        .await
        .expect("scheduled at the period's end");
    let (currency, provisional, _) = sold(&env, sub).await;
    assert_eq!((currency.as_str(), provisional), ("USD", false));
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
}

/// A Standard plan of an included product, nothing priced: it bills nothing.
async fn unpriced_plan(env: &TestEnv, name: &'static str) -> PlanVersionId {
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), name, version)
        .currency("USD")
        .components(vec![SeedComp::included(
            PriceComponentId::new(),
            "Seats",
            PRODUCT_SEATS_ID,
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("an unpriced plan");
    version
}

/// A plan's template switching, a month in, to a plan priced in USD only: the subscription stays
/// provisional, priced in USD as a new subscription to that plan would be; reaching the switch
/// fixes USD, never the tenant's EUR, and the customer adopts it.
/// Rules: R-212
#[tokio::test]
async fn a_plan_phase_to_a_paid_plan_fixes_the_currency_when_it_applies() {
    use meteroid_domain::subscription_phases::{PhasePlan, PhaseTerms};
    use meteroid_domain::trial_offers::PlanPhaseTemplate;

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let free = unpriced_plan(&env, "Starter free").await;
    let usd_only = paid_plan(&env, &[("USD", dec!(20))]).await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            free,
            vec![PlanPhaseTemplate {
                offset_months: 1,
                label: Some("Paid".into()),
                terms: PhaseTerms {
                    plan: Some(PhasePlan {
                        plan_version_id: usd_only,
                        option: None,
                        component_params: vec![],
                        name: None,
                    }),
                    ..PhaseTerms::default()
                },
            }],
        )
        .await
        .expect("the plan's template");
    let customer = customer_without_currency(&env, "Phased").await;

    let sub = subscribe(&env, customer, free).await;
    assert_eq!(
        sold(&env, sub).await,
        ("USD".to_owned(), true, None),
        "priced ahead in USD, still provisional"
    );
    assert_eq!(customer_currency(&env, customer).await, None);

    env.run_until(date(2, 2)).await;
    assert_eq!(env.get_subscription(sub).await.plan_version_id, usd_only);
    assert_eq!(
        sold(&env, sub).await,
        ("USD".to_owned(), false, Some(dec!(20)))
    );
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
    let invoices = env.get_invoices(sub).await;
    assert!(!invoices.is_empty(), "the paid plan bills");
    assert!(invoices.iter().all(|invoice| invoice.currency == "USD"));
}

fn extra(
    name: &str,
    currency: &str,
    rate: Decimal,
) -> meteroid_domain::subscription_amendment::AddExtraComponent {
    use meteroid_domain::enums::FeeTypeEnum;
    use meteroid_domain::price_components::{PriceEntry, ProductRef};
    use meteroid_domain::prices::FeeStructure;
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

fn amendment(
    mode: meteroid_domain::subscription_changes::PlanChangeMode,
    components: meteroid_domain::subscription_amendment::ComponentChanges,
    add_ons: meteroid_domain::subscription_amendment::AddOnChanges,
) -> meteroid_domain::subscription_amendment::SubscriptionAmendment {
    meteroid_domain::subscription_amendment::SubscriptionAmendment {
        apply_mode: mode,
        component_changes: components,
        add_on_changes: add_ons,
    }
}

async fn provisional(env: &TestEnv, sub: common_domain::ids::SubscriptionId) -> (String, bool) {
    let row = env.get_subscription(sub).await;
    (row.currency, row.currency_provisional)
}

/// A product at a zero price, a zero-priced add-on and its quantity bill nothing: the
/// subscription stays provisional and writes nothing.
/// Rules: R-212
#[tokio::test]
async fn an_amendment_billing_nothing_keeps_it_provisional() {
    use meteroid_domain::subscription_add_ons::{
        CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
    };
    use meteroid_domain::subscription_amendment::{
        AddOnChanges, ComponentChanges, EditSubscriptionAddOn,
    };
    use meteroid_domain::subscription_changes::PlanChangeMode;

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let customer = customer_without_currency(&env, "Amended").await;
    let sub = subscribe(&env, customer, free_plan(&env, "Free").await).await;
    env.set_now(noon(1, 10));
    let amend = |amendment| {
        env.services().apply_amendment_immediate_at(
            Actor::System,
            sub,
            TENANT_ID,
            amendment,
            day(10),
        )
    };

    amend(amendment(
        PlanChangeMode::Immediate,
        ComponentChanges {
            edited: vec![],
            added: vec![extra("Sandbox", "EUR", Decimal::ZERO)],
            removed: vec![],
        },
        AddOnChanges::default(),
    ))
    .await
    .expect("a product at a zero price");
    assert_eq!(provisional(&env, sub).await, ("EUR".to_owned(), true));

    let add_on = super::amendment::create_rate_addon(&env, "Community support", 0).await;
    amend(amendment(
        PlanChangeMode::Immediate,
        ComponentChanges::default(),
        AddOnChanges {
            added: vec![CreateSubscriptionAddOn {
                add_on_id: add_on,
                customization: SubscriptionAddOnCustomization::None,
                quantity: 1,
            }],
            edited: vec![],
            removed: vec![],
        },
    ))
    .await
    .expect("a zero-priced add-on");
    assert_eq!(provisional(&env, sub).await, ("EUR".to_owned(), true));

    let held = diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_by_subscription_id(
        &mut env.conn().await,
        &TENANT_ID,
        &sub,
    )
    .await
    .expect("its add-ons")
    .into_iter()
    .find(|row| row.add_on_id == add_on)
    .expect("the add-on held")
    .id;
    amend(amendment(
        PlanChangeMode::Immediate,
        ComponentChanges::default(),
        AddOnChanges {
            added: vec![],
            edited: vec![EditSubscriptionAddOn {
                subscription_add_on_id: held,
                quantity: Some(2),
                customization: None,
            }],
            removed: vec![],
        },
    ))
    .await
    .expect("a quantity of what bills nothing");
    assert_eq!(provisional(&env, sub).await, ("EUR".to_owned(), true));
    assert_eq!(customer_currency(&env, customer).await, None);
    assert!(env.get_invoices(sub).await.is_empty());
}

/// A positive price fixes the currency as the amendment is recorded: the customer's when it holds
/// one, else the price's.
/// Rules: R-212
#[rstest::rstest]
#[case::the_prices_currency(None, "USD")]
#[case::the_customers_currency(Some("EUR"), "EUR")]
#[tokio::test]
async fn an_amendment_adding_a_positive_price_fixes_the_currency(
    #[case] held: Option<&str>,
    #[case] priced_in: &str,
) {
    use meteroid_domain::subscription_amendment::{AddOnChanges, ComponentChanges};
    use meteroid_domain::subscription_changes::PlanChangeMode;

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let customer = customer_without_currency(&env, "Upsold").await;
    let sub = subscribe(&env, customer, free_plan(&env, "Free").await).await;
    if let Some(held) = held {
        set_currency(&env, customer, held).await;
    }
    env.set_now(noon(1, 10));

    env.services()
        .schedule_amendment(
            Actor::System,
            sub,
            TENANT_ID,
            amendment(
                PlanChangeMode::EndOfPeriod,
                ComponentChanges {
                    edited: vec![],
                    added: vec![extra("Support", priced_in, dec!(30))],
                    removed: vec![],
                },
                AddOnChanges::default(),
            ),
        )
        .await
        .expect("a priced charge from the period's end");
    assert_eq!(provisional(&env, sub).await, (priced_in.to_owned(), false));
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some(priced_in)
    );
}

/// An add-on bought at checkout on a provisional EUR subscription, priced in USD only: refused
/// as its price is resolved in the subscription's currency, before anything is fixed.
/// Rules: R-212
#[tokio::test]
async fn a_checkout_add_on_not_priced_in_the_provisional_currency_is_refused() {
    use meteroid_domain::enums::FeeTypeEnum;
    use meteroid_domain::price_components::{PriceEntry, ProductRef};
    use meteroid_domain::prices::FeeStructure;
    use meteroid_domain::subscription_add_ons::{
        CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
    };
    use meteroid_store::repositories::add_ons::AddOnInterface;

    let env = test_env().await;
    env.set_now(noon(1, 1));
    let customer = customer_without_currency(&env, "Shopper").await;
    let sub = subscribe(&env, customer, free_plan(&env, "Free").await).await;
    let add_on = env
        .store()
        .create_add_on_from_ref(
            "Priority".to_string(),
            ProductRef::New {
                name: "Priority Product".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "USD".to_string(),
                pricing: Pricing::Rate { rate: dec!(9.99) },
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
        .expect("an add-on priced in USD only")
        .id;
    env.set_now(noon(1, 10));

    let err = env
        .services()
        .compute_addon_purchase_checkout_invoice(
            TENANT_ID,
            sub,
            &[CreateSubscriptionAddOn {
                add_on_id: add_on,
                customization: SubscriptionAddOnCustomization::None,
                quantity: 1,
            }],
            day(10),
        )
        .await
        .expect_err("no price in EUR");
    assert!(refused(&err, "has no price in EUR"), "{err:?}");
    assert_eq!(provisional(&env, sub).await, ("EUR".to_owned(), true));
    assert_eq!(customer_currency(&env, customer).await, None);
}

/// The portal's target currency is the store's leaving choice: Monthly sold in EUR and USD,
/// Annual in USD only, the column EUR. Without an option asked EUR, Annual asked USD, and a
/// customer's own currency whatever; the change then bills in it.
/// Rules: R-212
#[tokio::test]
async fn the_portal_target_currency_is_the_stores_choice() {
    use crate::data::plans::option_id;
    use crate::helpers::ladder::{plan, rate};
    use diesel_models::plan_component_prices::PlanComponentPriceRowNew;
    use diesel_models::prices::PriceRowNew;
    use meteroid_domain::plan_options::PlanOptionRef;

    let env = test_env().await;
    let target = plan(
        &env,
        "Team",
        1,
        "USD",
        vec![
            rate(
                common_domain::ids::PriceId::new(),
                diesel_models::enums::BillingPeriodEnum::Monthly,
                dec!(20),
            ),
            rate(
                common_domain::ids::PriceId::new(),
                diesel_models::enums::BillingPeriodEnum::Annual,
                dec!(200),
            ),
        ],
    )
    .await;
    {
        use diesel_models::run::RunQueryDsl;
        let mut conn = env.conn().await;
        let eur = PriceRowNew {
            id: common_domain::ids::PriceId::new(),
            product_id: PRODUCT_PLATFORM_FEE_ID,
            cadence: diesel_models::enums::BillingPeriodEnum::Monthly,
            currency: "EUR".to_string(),
            pricing: serde_json::to_value(Pricing::Rate { rate: dec!(18) }).unwrap(),
            tenant_id: TENANT_ID,
            catalog: true,
            credit_unit_id: None,
            credit_unit_rate: None,
        }
        .insert(&mut conn)
        .await
        .expect("its EUR price");
        let component =
            diesel_models::price_components::PriceComponentRow::list_by_plan_version_id(
                &mut conn, TENANT_ID, target,
            )
            .await
            .expect("its components")
            .remove(0)
            .id;
        PlanComponentPriceRowNew::insert_batch(
            &mut conn,
            &[PlanComponentPriceRowNew {
                plan_component_id: component,
                price_id: eur.id,
                option_id: option_id(target, "monthly"),
            }],
        )
        .await
        .expect("Monthly sold in EUR");
        diesel::sql_query("UPDATE plan_version SET currency = 'EUR' WHERE id = $1")
            .bind::<diesel::sql_types::Uuid, _>(target.as_uuid())
            .execute(&mut conn)
            .await
            .expect("its column in EUR");
    }
    let annual = PlanOptionRef::Alias("annual".to_owned());
    let portal_currency = |sub, asked: Option<PlanOptionRef>| {
        let env = &env;
        async move {
            let details = env
                .store()
                .get_subscription_details(TENANT_ID, sub)
                .await
                .expect("details");
            env.services()
                .plan_change_currency(&details.subscription, target, asked.as_ref())
                .await
                .expect("the target currency")
        }
    };

    let unnamed = subscribe(
        &env,
        customer_without_currency(&env, "Unnamed").await,
        free_plan(&env, "Free").await,
    )
    .await;
    let shown = portal_currency(unnamed, None).await;
    assert_eq!(shown, "EUR", "the column's currency, sold by Monthly");
    change(&env, unnamed, target)
        .await
        .expect("no option named");
    assert_eq!(provisional(&env, unnamed).await, (shown, false));

    let named = subscribe(
        &env,
        customer_without_currency(&env, "Named").await,
        free_plan(&env, "Free 2").await,
    )
    .await;
    let shown = portal_currency(named, Some(annual.clone())).await;
    assert_eq!(shown, "USD", "Annual is sold in USD only");
    change(
        &env,
        named,
        PlanTarget {
            version: target,
            option: Some(annual.clone()),
            prices: vec![],
            billing_cycle: None,
        },
    )
    .await
    .expect("Annual named");
    assert_eq!(provisional(&env, named).await, (shown, false));

    let holder = customer_without_currency(&env, "Holder").await;
    let held = subscribe(&env, holder, free_plan(&env, "Free 3").await).await;
    set_currency(&env, holder, "USD").await;
    assert_eq!(portal_currency(held, None).await, "USD", "the customer's");
}

/// The merchant's plan-change option and preview report the currency the change is priced in,
/// and the plans offered follow it: a customer without one, the tenant in EUR, leaves for a plan
/// sold in USD only (USD, any plan offered), then, fixed, reports its own; a customer in GBP
/// leaves for one sold in USD and GBP (GBP).
/// Rules: R-212
#[tokio::test]
async fn the_merchant_preview_reports_the_change_currency() {
    let env = test_env().await;
    let usd_only = paid_plan(&env, &[("USD", dec!(20))]).await;
    let usd_gbp = paid_plan(&env, &[("USD", dec!(20)), ("GBP", dec!(16))]).await;
    let reported = |sub, target| {
        let env = &env;
        async move {
            let details = env
                .store()
                .get_subscription_details(TENANT_ID, sub)
                .await
                .expect("details");
            let offered = env
                .services()
                .plan_change_offer_currency(&details.subscription)
                .await
                .expect("the currency offered");
            let (option, _) = env
                .services()
                .plan_change_option_choice(TENANT_ID, sub, target, None)
                .await
                .expect("the option chosen");
            let preview = env
                .services()
                .preview_plan_change(sub, TENANT_ID, target, vec![], None)
                .await
                .expect("the preview");
            (offered, option, preview.currency)
        }
    };

    let unset = customer_without_currency(&env, "Unset").await;
    let sub = subscribe(&env, unset, free_plan(&env, "Free").await).await;
    assert_eq!(sold(&env, sub).await, ("EUR".to_owned(), true, None));
    assert_eq!(
        reported(sub, usd_only).await,
        (None, "USD".to_owned(), "USD".to_owned()),
        "any plan offered, the change priced as a new subscription to it"
    );
    change(&env, sub, usd_only).await.expect("to the USD plan");
    assert_eq!(
        sold(&env, sub).await,
        ("USD".to_owned(), false, Some(dec!(20))),
        "billed as reported"
    );
    assert_eq!(
        reported(sub, usd_gbp).await,
        (Some("USD".to_owned()), "USD".to_owned(), "USD".to_owned()),
        "fixed, its own"
    );

    use meteroid_store::repositories::TenantInterface;
    let mut currencies = env
        .store()
        .list_tenant_currencies(TENANT_ID)
        .await
        .expect("the tenant's currencies");
    currencies.push("GBP".to_owned());
    env.store()
        .update_tenant_available_currencies(TENANT_ID, currencies)
        .await
        .expect("GBP offered by the tenant");
    let pounds = customer_without_currency(&env, "Pounds").await;
    let sub = subscribe(&env, pounds, free_plan(&env, "Free 2").await).await;
    set_currency(&env, pounds, "GBP").await;
    assert_eq!(sold(&env, sub).await, ("GBP".to_owned(), true, None));
    assert_eq!(
        reported(sub, usd_gbp).await,
        (Some("GBP".to_owned()), "GBP".to_owned(), "GBP".to_owned()),
        "the customer's currency"
    );
}
