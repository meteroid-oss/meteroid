//! Prices by currency and plan option: a subscription bills the option it buys in its customer's
//! currency, each charge its cell there, whatever cadence each cell bills on; a plan change keeps
//! the currency and the option's alias unless an option is asked; a draft's cells are set and
//! cleared by option and currency.
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, CustomerId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::enums::{BillingPeriodEnum, FeeTypeEnum, SubscriptionFeeBillingPeriod};
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::price_cells::{priced_options, sold_options};
use meteroid_domain::price_components::{PriceComponentNew, PriceEntry, PriceInput, ProductRef};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::subscription_add_ons::{
    CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
};
use meteroid_domain::subscription_changes::PlanTarget;
use meteroid_domain::{
    ComponentParameterization, ComponentParameters, CreateSubscriptionAddOns,
    CreateSubscriptionComponents, SubscriptionFee, UsagePricingModel,
};
use meteroid_store::repositories::PlanOptionInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::price_components::{
    PriceComponentInterface, PriceComponentInterfaceAuto,
};
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use meteroid_testkit::schedules::ScheduleFixtures;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp, SeedPrice};
use crate::harness::{TestEnv, subscription, test_env};

use BillingPeriodEnum::{Annual, Monthly, Quarterly};

fn day(d: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2025, 1, d).unwrap()
}

fn rate(currency: &str, cadence: BillingPeriodEnum, rate: Decimal) -> PriceInput {
    PriceInput {
        cadence,
        currency: currency.to_string(),
        pricing: Pricing::Rate { rate },
        credit_unit: None,
    }
}

fn context(err: &error_stack::Report<StoreError>) -> &StoreError {
    err.current_context()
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

/// A plan whose only version is a draft, without components, sold in its one default option.
async fn draft_version(env: &TestEnv) -> PlanVersionId {
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Pro", version)
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    set_draft(env, version, true).await;
    version
}

/// The options of the draft `version` named `names`: its default renamed after the first, a copy
/// of it for each other; aliases are the names in lowercase.
async fn options(env: &TestEnv, version: PlanVersionId, names: &[&str]) -> Vec<PlanOption> {
    let store = env.store();
    let alias = |name: &str| name.to_ascii_lowercase();
    let default = store
        .list_plan_options(TENANT_ID, version)
        .await
        .expect("the options")
        .remove(0);
    let mut options = vec![
        store
            .update_plan_option(
                TENANT_ID,
                default.id,
                Some(names[0].to_string()),
                Some(alias(names[0])),
                None,
            )
            .await
            .expect("the default renamed"),
    ];
    for name in &names[1..] {
        options.push(
            store
                .create_plan_option(
                    TENANT_ID,
                    version,
                    name.to_string(),
                    Some(alias(name)),
                    None,
                )
                .await
                .expect("an option"),
        );
    }
    options
}

/// A charge `name` on `version`, its `prices` in every option.
async fn charge(
    env: &TestEnv,
    version: PlanVersionId,
    name: &str,
    prices: Vec<PriceInput>,
) -> PriceComponentId {
    env.store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: name.to_string(),
                product_id: Some(PRODUCT_PLATFORM_FEE_ID),
                plan_version_id: version,
                fee_structure: crate::data::plans::catalog_structure(PRODUCT_PLATFORM_FEE_ID),
            },
            prices,
            TENANT_ID,
        )
        .await
        .expect("a charge")
        .id
}

/// `component`'s cell of `option` in the price's currency: `price` alone.
async fn cell(env: &TestEnv, component: PriceComponentId, option: &PlanOption, price: PriceInput) {
    env.store()
        .set_component_price(TENANT_ID, component, vec![option.id], price)
        .await
        .expect("the cell");
}

/// A published plan of one option whose platform fee is priced by `prices`, in as many
/// currencies as given.
async fn plan(env: &TestEnv, prices: Vec<PriceInput>) -> (PlanVersionId, PriceComponentId) {
    let version = draft_version(env).await;
    let component = charge(env, version, "Platform", prices).await;
    set_draft(env, version, false).await;
    (version, component)
}

/// A published plan sold `names[0]` (its platform fee monthly) or `names[1]` (on `second`), at
/// `(currency, monthly, second)` in each currency.
async fn two_options(
    env: &TestEnv,
    names: [&str; 2],
    second: BillingPeriodEnum,
    prices: &[(&str, Decimal, Decimal)],
) -> (PlanVersionId, PriceComponentId, Vec<PlanOption>) {
    let version = draft_version(env).await;
    let options = options(env, version, &names).await;
    let component = charge(
        env,
        version,
        "Platform",
        prices
            .iter()
            .map(|(currency, monthly, _)| rate(currency, Monthly, *monthly))
            .collect(),
    )
    .await;
    for (currency, _, amount) in prices {
        cell(env, component, &options[1], rate(currency, second, *amount)).await;
    }
    set_draft(env, version, false).await;
    (version, component, options)
}

/// A published plan sold Monthly or Annual.
async fn monthly_or_annual(
    env: &TestEnv,
    prices: &[(&str, Decimal, Decimal)],
) -> (PlanVersionId, PriceComponentId, Vec<PlanOption>) {
    two_options(env, ["Monthly", "Annual"], Annual, prices).await
}

/// `customer`, an EUR one in the fixtures, pays in `currency` from now on.
async fn customer_in(env: &TestEnv, customer: CustomerId, currency: &str) {
    env.set_customer_currency(customer, currency).await;
}

/// A new customer without a currency, as created before its first subscription.
async fn customer_without_currency(env: &TestEnv, name: &str) -> CustomerId {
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

/// A full update of `customer` as it is, its currency removed.
async fn clear_currency(env: &TestEnv, customer: CustomerId) -> meteroid_domain::StoreResult<()> {
    use meteroid_store::repositories::customers::CustomersInterface;
    use meteroid_store::repositories::customers::CustomersInterfaceAuto;
    let held = env
        .store()
        .find_customer_by_id(customer, TENANT_ID)
        .await
        .expect("the customer");
    env.store()
        .update_customer(
            Actor::System,
            TENANT_ID,
            meteroid_domain::CustomerUpdate {
                scheduled_timezone_change: None,
                id_or_alias: common_domain::ids::AliasOr::Id(customer),
                name: held.name,
                alias: held.alias,
                billing_email: held.billing_email,
                invoicing_emails: held.invoicing_emails,
                phone: held.phone,
                currency: None,
                billing_address: held.billing_address,
                shipping_address: held.shipping_address,
                invoicing_entity_id: held.invoicing_entity_id,
                vat_number: held.vat_number,
                legal_number: held.legal_number,
                buyer_reference: held.buyer_reference,
                electronic_address: held.electronic_address,
                custom_taxes: held.custom_taxes,
                tax_status: held.tax_status,
                exemption_reason: held.exemption_reason,
                custom_properties: held.custom_properties,
                preferred_locales: held.preferred_locales,
                customer_type: held.customer_type,
                first_name: held.first_name,
                last_name: held.last_name,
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

/// Asks `component` on `cadence`, as integrators chose a term before options.
fn on(component: PriceComponentId, cadence: BillingPeriodEnum) -> CreateSubscriptionComponents {
    CreateSubscriptionComponents {
        parameterized_components: vec![ComponentParameterization {
            component_id: component,
            parameters: ComponentParameters {
                initial_slot_count: None,
                billing_period: Some(cadence),
                committed_capacity: None,
            },
        }],
        overridden_components: vec![],
        extra_components: vec![],
        remove_components: vec![],
    }
}

fn alias(alias: &str) -> Option<PlanOptionRef> {
    Some(PlanOptionRef::Alias(alias.to_string()))
}

async fn subscribe(
    env: &TestEnv,
    customer: CustomerId,
    version: PlanVersionId,
    option: Option<PlanOptionRef>,
    components: Option<CreateSubscriptionComponents>,
    add_ons: Option<CreateSubscriptionAddOns>,
) -> meteroid_domain::StoreResult<SubscriptionId> {
    let mut request = subscription()
        .customer(customer)
        .plan_version(version)
        .start_date(day(1))
        .on_start()
        .no_trial()
        .request();
    request.option = option;
    request.price_components = components;
    request.add_ons = add_ons;
    env.services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .map(|created| created.id)
}

/// The charge `name` of `sub`: its rate and period.
async fn fee_of(
    env: &TestEnv,
    sub: SubscriptionId,
    name: &str,
) -> (Decimal, SubscriptionFeeBillingPeriod) {
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details");
    let component = details
        .price_components
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("the charge {name}"));
    match &component.fee {
        SubscriptionFee::Rate { rate } => (*rate, component.period),
        fee => panic!("a rate, got {fee:?}"),
    }
}

async fn currency_of(env: &TestEnv, sub: SubscriptionId) -> String {
    env.store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details")
        .subscription
        .currency
}

/// The alias of the option `sub` bills.
async fn option_of(env: &TestEnv, sub: SubscriptionId) -> Option<String> {
    env.store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details")
        .plan_option
        .map(|option| option.alias)
}

async fn change(
    env: &TestEnv,
    sub: SubscriptionId,
    target: impl Into<PlanTarget>,
) -> meteroid_domain::StoreResult<()> {
    env.services()
        .apply_plan_change_immediate_at(Actor::System, sub, TENANT_ID, target, vec![], day(15))
        .await
        .map(|_| ())
}

/// One plan version sells in EUR and USD: each customer is billed in their own currency, in the
/// option asked by alias, else the default.
#[tokio::test]
async fn a_subscription_bills_its_option_in_its_customers_currency() {
    let env = test_env().await;
    let (version, _, _) = monthly_or_annual(
        &env,
        &[("EUR", dec!(20), dec!(200)), ("USD", dec!(22), dec!(220))],
    )
    .await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;

    let eur = subscribe(&env, CUST_UBER_ID, version, alias("annual"), None, None)
        .await
        .expect("in EUR");
    assert_eq!(currency_of(&env, eur).await, "EUR");
    assert_eq!(
        fee_of(&env, eur, "Platform").await,
        (dec!(200), SubscriptionFeeBillingPeriod::Annual)
    );
    assert_eq!(option_of(&env, eur).await.as_deref(), Some("annual"));

    let usd = subscribe(&env, CUST_SPOTIFY_ID, version, None, None, None)
        .await
        .expect("in USD");
    assert_eq!(currency_of(&env, usd).await, "USD");
    assert_eq!(
        fee_of(&env, usd, "Platform").await,
        (dec!(22), SubscriptionFeeBillingPeriod::Monthly),
        "the default option"
    );
    assert_eq!(option_of(&env, usd).await.as_deref(), Some("monthly"));
}

/// An alias the plan does not have is refused, never read as the default.
#[tokio::test]
async fn an_unknown_option_is_refused() {
    let env = test_env().await;
    let (version, _, _) = monthly_or_annual(&env, &[("EUR", dec!(20), dec!(200))]).await;
    let err = subscribe(&env, CUST_UBER_ID, version, alias("weekly"), None, None)
        .await
        .expect_err("no such option");
    assert!(
        matches!(context(&err), StoreError::InvalidArgument(_)) && refused(&err, "weekly"),
        "{err:?}"
    );
}

/// A request naming no option but the cadence of a charge, as before options, buys the option
/// whose cell bills on it; a cadence no option bills on is refused, naming the charge.
#[tokio::test]
async fn a_cadence_asked_buys_the_option_billing_on_it() {
    let env = test_env().await;
    let (version, component, _) = monthly_or_annual(&env, &[("EUR", dec!(20), dec!(200))]).await;

    let sub = subscribe(
        &env,
        CUST_UBER_ID,
        version,
        None,
        Some(on(component, Annual)),
        None,
    )
    .await
    .expect("annual");
    assert_eq!(option_of(&env, sub).await.as_deref(), Some("annual"));
    assert_eq!(
        fee_of(&env, sub, "Platform").await,
        (dec!(200), SubscriptionFeeBillingPeriod::Annual)
    );

    let err = subscribe(
        &env,
        CUST_SPOTIFY_ID,
        version,
        None,
        Some(on(component, Quarterly)),
        None,
    )
    .await
    .expect_err("no option bills quarterly");
    assert!(
        matches!(context(&err), StoreError::InvalidArgument(_)) && refused(&err, "Platform"),
        "{err:?}"
    );
}

/// A customer is sold only in its currency: a plan not sold there is refused. One without a
/// currency buys in the plan's (EUR here), else the first the plan is sold in, and takes it on.
#[tokio::test]
async fn a_customer_is_sold_only_in_its_currency_else_takes_on_the_first() {
    let env = test_env().await;
    customer_in(&env, CUST_SPOTIFY_ID, "GBP").await;
    let (both, _) = plan(
        &env,
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;
    let err = subscribe(&env, CUST_SPOTIFY_ID, both, None, None, None)
        .await
        .expect_err("not sold in GBP");
    assert!(refused(&err, "billed in GBP"), "{err:?}");

    let (usd_only, _) = plan(&env, vec![rate("USD", Monthly, dec!(30))]).await;
    let err = subscribe(&env, CUST_UBER_ID, usd_only, None, None, None)
        .await
        .expect_err("an EUR customer is not sold in USD");
    assert!(refused(&err, "billed in EUR"), "{err:?}");

    let first = customer_without_currency(&env, "first").await;
    let sub = subscribe(&env, first, both, None, None, None)
        .await
        .expect("in the plan's currency");
    assert_eq!(currency_of(&env, sub).await, "EUR");
    assert_eq!(fee_of(&env, sub, "Platform").await.0, dec!(20));
    assert_eq!(customer_currency(&env, first).await.as_deref(), Some("EUR"));
    let err = subscribe(&env, first, usd_only, None, None, None)
        .await
        .expect_err("billed in EUR since");
    assert!(refused(&err, "billed in EUR"), "{err:?}");

    let second = customer_without_currency(&env, "second").await;
    let sub = subscribe(&env, second, usd_only, None, None, None)
        .await
        .expect("in the one currency it is sold in");
    assert_eq!(currency_of(&env, sub).await, "USD");
    assert_eq!(
        customer_currency(&env, second).await.as_deref(),
        Some("USD")
    );
}

/// A customer's currency changes freely until it bills in it: a subscription fixes it, while a
/// draft invoice only sets a missing one.
#[tokio::test]
async fn a_customers_currency_is_fixed_once_it_bills_in_it() {
    let env = test_env().await;
    let customer = customer_without_currency(&env, "fixed").await;
    let invoice = env
        .services()
        .create_manual_invoice(TENANT_ID, manual_invoice(customer, "USD"))
        .await
        .expect("a draft one-off invoice");
    assert_eq!(invoice.currency, "USD");
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("USD")
    );
    patch_currency(&env, customer, "EUR")
        .await
        .expect("a draft does not fix it");
    env.services()
        .create_manual_invoice(TENANT_ID, manual_invoice(customer, "USD"))
        .await
        .expect("a one-off invoice in another currency than the customer's");
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("EUR")
    );

    let err = clear_currency(&env, customer)
        .await
        .expect_err("a currency is never removed");
    assert!(refused(&err, "never removed"), "{err:?}");

    let (eur, _) = plan(&env, vec![rate("EUR", Monthly, dec!(20))]).await;
    subscribe(&env, customer, eur, None, None, None)
        .await
        .expect("in its currency");
    patch_currency(&env, customer, "EUR")
        .await
        .expect("the same currency is no change");
    let err = patch_currency(&env, customer, "USD")
        .await
        .expect_err("fixed by its subscription");
    assert!(refused(&err, "can't change"), "{err:?}");
    assert_eq!(
        customer_currency(&env, customer).await.as_deref(),
        Some("EUR")
    );
}

/// An option bills each charge on its own cell's cadence: Annual bills the platform fee yearly
/// and support quarterly; Monthly bills both monthly.
#[tokio::test]
async fn an_option_mixes_cadences() {
    let env = test_env().await;
    let version = draft_version(&env).await;
    let options = options(&env, version, &["Monthly", "Annual"]).await;
    let platform = charge(
        &env,
        version,
        "Platform",
        vec![rate("EUR", Monthly, dec!(20))],
    )
    .await;
    cell(&env, platform, &options[1], rate("EUR", Annual, dec!(200))).await;
    let support = charge(
        &env,
        version,
        "Support",
        vec![rate("EUR", Monthly, dec!(5))],
    )
    .await;
    cell(&env, support, &options[1], rate("EUR", Quarterly, dec!(14))).await;
    set_draft(&env, version, false).await;

    let components = env
        .store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("components");
    assert_eq!(sold_options(&options, &components, "EUR").len(), 2);
    assert_eq!(
        priced_options(&options, &components),
        vec![
            ("EUR".to_string(), options[0].id),
            ("EUR".to_string(), options[1].id)
        ]
    );

    let annual = subscribe(&env, CUST_UBER_ID, version, alias("annual"), None, None)
        .await
        .expect("annual");
    assert_eq!(
        fee_of(&env, annual, "Platform").await,
        (dec!(200), SubscriptionFeeBillingPeriod::Annual)
    );
    assert_eq!(
        fee_of(&env, annual, "Support").await,
        (dec!(14), SubscriptionFeeBillingPeriod::Quarterly)
    );
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, annual)
        .await
        .expect("details");
    assert_eq!(
        details.subscription.period, Quarterly,
        "it renews on its shortest fee's period"
    );

    let monthly = subscribe(&env, CUST_SPOTIFY_ID, version, None, None, None)
        .await
        .expect("monthly");
    assert_eq!(
        fee_of(&env, monthly, "Platform").await,
        (dec!(20), SubscriptionFeeBillingPeriod::Monthly)
    );
    assert_eq!(
        fee_of(&env, monthly, "Support").await,
        (dec!(5), SubscriptionFeeBillingPeriod::Monthly)
    );
}

/// A plan change never changes the currency, and keeps the option's alias when the target sells
/// it in the subscription's currency: Annual moves to the target's Annual in USD. Else it moves to
/// the option billing on the same period, else to the first sold; a target not sold in the
/// currency is refused.
#[tokio::test]
async fn a_plan_change_keeps_the_currency_and_the_option() {
    let env = test_env().await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;
    let (from, _, _) = monthly_or_annual(&env, &[("USD", dec!(20), dec!(200))]).await;
    let (to, _, _) = monthly_or_annual(
        &env,
        &[("EUR", dec!(38), dec!(380)), ("USD", dec!(40), dec!(400))],
    )
    .await;
    let (no_annual, _, _) = two_options(
        &env,
        ["Monthly", "Quarterly"],
        Quarterly,
        &[("USD", dec!(50), dec!(140))],
    )
    .await;
    let (eur_only, _) = plan(&env, vec![rate("EUR", Annual, dec!(500))]).await;
    let (yearly_named, _, _) = two_options(
        &env,
        ["Monthly", "Yearly"],
        Annual,
        &[("USD", dec!(45), dec!(450))],
    )
    .await;
    // Annual is sold in EUR only; Monthly in USD too.
    let (annual_in_eur, annual_in_eur_platform, annual_in_eur_options) =
        monthly_or_annual(&env, &[("EUR", dec!(38), dec!(380))]).await;
    set_draft(&env, annual_in_eur, true).await;
    cell(
        &env,
        annual_in_eur_platform,
        &annual_in_eur_options[0],
        rate("USD", Monthly, dec!(40)),
    )
    .await;
    set_draft(&env, annual_in_eur, false).await;

    let yearly = subscribe(&env, CUST_SPOTIFY_ID, from, alias("annual"), None, None)
        .await
        .expect("yearly in USD");
    let err = change(&env, yearly, eur_only)
        .await
        .expect_err("not priced in USD");
    assert!(
        refused(
            &err,
            "The new plan version is not sold in USD, and a subscription never changes currency"
        ),
        "{err:?}"
    );

    change(&env, yearly, to)
        .await
        .expect("annual to the target's annual");
    assert_eq!(currency_of(&env, yearly).await, "USD");
    assert_eq!(
        fee_of(&env, yearly, "Platform").await,
        (dec!(400), SubscriptionFeeBillingPeriod::Annual),
        "the target's USD annual price, never its EUR one"
    );
    assert_eq!(option_of(&env, yearly).await.as_deref(), Some("annual"));

    let other = subscribe(&env, CUST_SPOTIFY_ID, from, alias("annual"), None, None)
        .await
        .expect("yearly in USD");
    change(&env, other, no_annual)
        .await
        .expect("to the target's default");
    assert_eq!(
        fee_of(&env, other, "Platform").await,
        (dec!(50), SubscriptionFeeBillingPeriod::Monthly)
    );
    assert_eq!(option_of(&env, other).await.as_deref(), Some("monthly"));

    let renamed = subscribe(&env, CUST_SPOTIFY_ID, from, alias("annual"), None, None)
        .await
        .expect("yearly in USD");
    change(&env, renamed, yearly_named)
        .await
        .expect("to the option billing yearly");
    assert_eq!(
        fee_of(&env, renamed, "Platform").await,
        (dec!(450), SubscriptionFeeBillingPeriod::Annual)
    );
    assert_eq!(option_of(&env, renamed).await.as_deref(), Some("yearly"));

    let unsold_alias = subscribe(&env, CUST_SPOTIFY_ID, from, alias("annual"), None, None)
        .await
        .expect("yearly in USD");
    change(&env, unsold_alias, annual_in_eur)
        .await
        .expect("its Annual is not sold in USD: the first sold there");
    assert_eq!(currency_of(&env, unsold_alias).await, "USD");
    assert_eq!(
        fee_of(&env, unsold_alias, "Platform").await,
        (dec!(40), SubscriptionFeeBillingPeriod::Monthly)
    );
    assert_eq!(
        option_of(&env, unsold_alias).await.as_deref(),
        Some("monthly")
    );
}

/// `component` made a pre-currency charge: one monthly `rate` in its version's currency.
async fn to_legacy(env: &TestEnv, component: PriceComponentId, rate: Decimal) {
    use diesel_models::run::RunQueryDsl;
    use meteroid_domain::{FeeType, TermRate};
    let fee = serde_json::to_string(&FeeType::Rate {
        rates: vec![TermRate {
            term: Monthly,
            price: rate,
        }],
    })
    .expect("a legacy fee");
    let mut conn = env.conn().await;
    diesel::sql_query("DELETE FROM plan_component_price WHERE plan_component_id = $1")
        .bind::<diesel::sql_types::Uuid, _>(component.as_uuid())
        .execute(&mut conn)
        .await
        .expect("its prices dropped");
    diesel::sql_query("UPDATE price_component SET legacy_fee = $2::jsonb WHERE id = $1")
        .bind::<diesel::sql_types::Uuid, _>(component.as_uuid())
        .bind::<diesel::sql_types::Text, _>(fee)
        .execute(&mut conn)
        .await
        .expect("its legacy fee");
}

/// A pre-currency charge has one amount, in its version's currency (EUR): a USD subscription is
/// refused the move, never billed €49 as $49; an EUR one moves.
#[tokio::test]
async fn a_plan_change_to_a_legacy_plan_in_another_currency_is_refused() {
    let env = test_env().await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;
    let (from, _) = plan(
        &env,
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;
    let (legacy, legacy_component) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_legacy(&env, legacy_component, dec!(49)).await;

    let usd = subscribe(&env, CUST_SPOTIFY_ID, from, None, None, None)
        .await
        .expect("in USD");
    assert_eq!(currency_of(&env, usd).await, "USD");
    let err = change(&env, usd, legacy)
        .await
        .expect_err("a EUR legacy price on a USD subscription");
    assert!(
        matches!(context(&err), StoreError::InvalidArgument(_))
            && refused(&err, "Platform is priced in EUR only"),
        "{err:?}"
    );
    assert_eq!(fee_of(&env, usd, "Platform").await.0, dec!(22), "unchanged");

    let eur = subscribe(&env, CUST_UBER_ID, from, None, None, None)
        .await
        .expect("in EUR");
    change(&env, eur, legacy).await.expect("EUR to EUR");
    assert_eq!(fee_of(&env, eur, "Platform").await.0, dec!(49));
}

/// A move to another option of the plan it is on: the same version, the option asked; the same
/// option is no change.
#[tokio::test]
async fn an_option_asked_moves_the_subscription_to_it() {
    let env = test_env().await;
    let (version, _, options) = monthly_or_annual(&env, &[("EUR", dec!(20), dec!(200))]).await;
    let sub = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("monthly");

    assert!(
        change(&env, sub, version).await.is_err(),
        "the plan and option it is on"
    );
    change(
        &env,
        sub,
        PlanTarget {
            version,
            option: Some(PlanOptionRef::Id(options[1].id)),
            prices: Vec::new(),
            billing_cycle: None,
        },
    )
    .await
    .expect("a switch to annual");
    assert_eq!(
        fee_of(&env, sub, "Platform").await,
        (dec!(200), SubscriptionFeeBillingPeriod::Annual)
    );
    assert_eq!(option_of(&env, sub).await.as_deref(), Some("annual"));
}

/// A platform fee on each of `prices`, beside monthly bandwidth usage, in EUR, in one option.
async fn fee_with_usage(
    env: &TestEnv,
    prices: Vec<SeedPrice>,
) -> (PlanVersionId, PriceComponentId) {
    let version = PlanVersionId::new();
    let platform_id = PriceComponentId::new();
    let mut platform = SeedComp::rate(
        platform_id,
        "Platform",
        PRODUCT_PLATFORM_FEE_ID,
        prices[0].id,
        prices[0].cadence.clone(),
        dec!(1),
    );
    platform.prices = prices;
    let usage = SeedComp::usage(
        PriceComponentId::new(),
        "Bandwidth",
        PRODUCT_BANDWIDTH_ID,
        METRIC_BANDWIDTH,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        UsagePricingModel::PerUnit { rate: dec!(0.10) },
    );
    PlanSeed::new(PlanId::new(), "Usage", version)
        .components(vec![platform, usage])
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    (version, platform_id)
}

fn seed_price(cadence: DieselBillingPeriodEnum, rate: Decimal) -> SeedPrice {
    SeedPrice {
        id: PriceId::new(),
        cadence,
        pricing: Pricing::Rate { rate },
    }
}

/// A change naming no option keeps its alias over the target's default: an annual fee beside
/// monthly usage moves to the target's option of the same alias, never its first one.
#[tokio::test]
async fn a_plan_change_keeps_the_alias_over_the_default() {
    let env = test_env().await;
    let (from, _) = fee_with_usage(
        &env,
        vec![seed_price(DieselBillingPeriodEnum::Annual, dec!(1200))],
    )
    .await;
    let (to, platform) = fee_with_usage(
        &env,
        vec![seed_price(DieselBillingPeriodEnum::Annual, dec!(1500))],
    )
    .await;
    // The target ranks a Monthly option before the one named like the subscription's.
    set_draft(&env, to, true).await;
    let standard = env
        .store()
        .list_plan_options(TENANT_ID, to)
        .await
        .expect("options")
        .remove(0);
    let monthly = env
        .store()
        .create_plan_option(
            TENANT_ID,
            to,
            "Monthly".to_string(),
            Some("monthly".to_string()),
            None,
        )
        .await
        .expect("an option");
    cell(&env, platform, &monthly, rate("EUR", Monthly, dec!(150))).await;
    env.store()
        .reorder_plan_options(TENANT_ID, to, vec![monthly.id, standard.id])
        .await
        .expect("monthly first");
    set_draft(&env, to, false).await;

    let sub = subscribe(&env, CUST_UBER_ID, from, None, None, None)
        .await
        .expect("an annual fee with monthly usage");
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details");
    assert_eq!(details.subscription.period, Monthly);
    assert_eq!(
        fee_of(&env, sub, "Platform").await,
        (dec!(1200), SubscriptionFeeBillingPeriod::Annual)
    );

    change(&env, sub, to).await.expect("the upgrade");
    assert_eq!(
        fee_of(&env, sub, "Platform").await,
        (dec!(1500), SubscriptionFeeBillingPeriod::Annual),
        "the target's standard option, not 150.00 a month"
    );
    assert_eq!(option_of(&env, sub).await.as_deref(), Some("standard"));
}

/// A 100.00 monthly add-on, priced in `currency`.
async fn add_on_in(env: &TestEnv, currency: &str) -> AddOnId {
    env.store()
        .create_add_on_from_ref(
            "Priority support".to_string(),
            ProductRef::New {
                name: "Priority support".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            PriceEntry::New(rate(currency, Monthly, dec!(100))),
            None,
            true,
            Some(10),
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("add-on")
        .id
}

/// An add-on priced in another currency than the customer's is refused.
#[tokio::test]
async fn an_add_on_in_another_currency_is_refused() {
    let env = test_env().await;
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(20))]).await;
    let with = |add_on| {
        Some(CreateSubscriptionAddOns {
            add_ons: vec![CreateSubscriptionAddOn {
                add_on_id: add_on,
                customization: SubscriptionAddOnCustomization::None,
                quantity: 1,
            }],
        })
    };
    // A cadence asked of a plan of one option buys it, as before options.
    let monthly = || Some(on(component, Monthly));

    let in_usd = add_on_in(&env, "USD").await;
    let err = subscribe(&env, CUST_UBER_ID, version, None, monthly(), with(in_usd))
        .await
        .expect_err("not priced in EUR");
    assert!(
        refused(&err, "Priority support has no price in EUR")
            || refused(&err, "Priority support is priced in USD"),
        "{err:?}"
    );

    let in_eur = add_on_in(&env, "EUR").await;
    let sub = subscribe(
        &env,
        CUST_SPOTIFY_ID,
        version,
        None,
        monthly(),
        with(in_eur),
    )
    .await
    .expect("priced in EUR");
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details");
    assert_eq!(details.add_ons.len(), 1);
}

async fn prices_of(
    env: &TestEnv,
    version: PlanVersionId,
    component: PriceComponentId,
) -> Vec<meteroid_domain::Price> {
    env.store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("the components")
        .into_iter()
        .find(|c| c.id == component)
        .expect("the component")
        .prices
}

fn rate_of(price: &meteroid_domain::Price) -> Option<Decimal> {
    match price.pricing {
        Pricing::Rate { rate } => Some(rate),
        _ => None,
    }
}

/// A cell is one option in one currency: setting it again replaces its price, the other
/// option's and currency's cells stay; a price set in every option is one price; a price of an
/// unknown currency is refused.
#[tokio::test]
async fn a_cell_is_set_by_option_and_currency() {
    let env = test_env().await;
    let version = draft_version(&env).await;
    let options = options(&env, version, &["Monthly", "Annual"]).await;
    let fee = charge(
        &env,
        version,
        "Platform",
        vec![rate("USD", Monthly, dec!(30))],
    )
    .await;
    cell(&env, fee, &options[1], rate("USD", Annual, dec!(300))).await;

    for amount in [dec!(35), dec!(40)] {
        cell(&env, fee, &options[0], rate("USD", Monthly, amount)).await;
    }
    let euros = env
        .store()
        .set_component_price(TENANT_ID, fee, vec![], rate("EUR", Monthly, dec!(28)))
        .await
        .expect("the EUR cells set");
    assert_eq!(
        euros.prices.len(),
        3,
        "40 and 300 in USD, 28 in EUR in both options"
    );

    let component = env
        .store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("the components")
        .into_iter()
        .find(|c| c.id == fee)
        .expect("the component");
    let in_cell = |option: &PlanOption, currency: &str| {
        meteroid_domain::price_cells::option_cell(&component, option.id, currency)
            .into_iter()
            .filter_map(rate_of)
            .collect::<Vec<_>>()
    };
    assert_eq!(in_cell(&options[0], "USD"), vec![dec!(40)]);
    assert_eq!(in_cell(&options[1], "USD"), vec![dec!(300)]);
    assert_eq!(in_cell(&options[0], "EUR"), vec![dec!(28)]);
    assert_eq!(in_cell(&options[1], "EUR"), vec![dec!(28)]);

    let err = env
        .store()
        .set_component_price(TENANT_ID, fee, vec![], rate("XYZ", Monthly, dec!(1)))
        .await
        .expect_err("an unknown currency");
    assert!(matches!(context(&err), StoreError::InvalidArgument(_)));
}

/// Clearing a currency's cells leaves the others; the charge's last price is refused.
#[tokio::test]
async fn a_cell_is_cleared_by_currency() {
    let env = test_env().await;
    let version = draft_version(&env).await;
    let fee = charge(
        &env,
        version,
        "Platform",
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;

    let cleared = env
        .store()
        .clear_component_price(TENANT_ID, fee, vec![], "USD".to_string())
        .await
        .expect("the USD cell cleared");
    assert_eq!(cleared.prices.len(), 1);
    assert_eq!(cleared.prices[0].currency, "EUR");

    let last = env
        .store()
        .clear_component_price(TENANT_ID, fee, vec![], "EUR".to_string())
        .await
        .expect_err("the charge's last price cleared");
    assert!(matches!(context(&last), StoreError::FailedPrecondition(_)));
}

/// A published version's cells never change.
#[tokio::test]
async fn a_published_version_cell_is_refused() {
    let env = test_env().await;
    let (version, fee) = plan(
        &env,
        vec![
            rate("USD", Monthly, dec!(30)),
            rate("USD", Annual, dec!(300)),
        ],
    )
    .await;
    let set = env
        .store()
        .set_component_price(TENANT_ID, fee, vec![], rate("USD", Monthly, dec!(35)))
        .await
        .expect_err("a published cell set");
    assert!(matches!(context(&set), StoreError::FailedPrecondition(_)));
    let clear = env
        .store()
        .clear_component_price(TENANT_ID, fee, vec![], "USD".to_string())
        .await
        .expect_err("a published cell cleared");
    assert!(matches!(context(&clear), StoreError::FailedPrecondition(_)));
    assert_eq!(prices_of(&env, version, fee).await.len(), 2);
}

/// Editing a draft's prices in one currency keeps those of another it names to keep.
#[tokio::test]
async fn editing_one_currency_keeps_the_others() {
    let env = test_env().await;
    let version = draft_version(&env).await;
    let component = charge(
        &env,
        version,
        "Platform",
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;
    let usd = prices_of(&env, version, component)
        .await
        .into_iter()
        .find(|p| p.currency == "USD")
        .expect("the USD price")
        .id;
    let current = env
        .store()
        .get_price_component_by_id(TENANT_ID, component)
        .await
        .expect("the component");
    let edited = env
        .store()
        .update_price_component_with_prices(
            current,
            vec![rate("EUR", Monthly, dec!(21))],
            vec![usd],
            TENANT_ID,
            version,
        )
        .await
        .expect("the EUR price edited");
    assert_eq!(edited.prices.len(), 2);
    assert!(edited.prices.iter().any(|price| price.id == usd));
    assert!(
        edited
            .prices
            .iter()
            .any(|p| p.currency == "EUR" && rate_of(p) == Some(dec!(21)))
    );
}

/// A capacity cell holds a level per commitment: setting one replaces that level only, a new
/// commitment adds one.
#[tokio::test]
async fn editing_one_capacity_level_keeps_the_others() {
    let env = test_env().await;
    let version = draft_version(&env).await;
    let capacity = |rate: Decimal, included: u64| PriceInput {
        cadence: Monthly,
        currency: "USD".to_string(),
        pricing: Pricing::Capacity {
            rate,
            included,
            overage_rate: dec!(0.10),
        },
        credit_unit: None,
    };
    let fee = env
        .store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: "Bandwidth".to_string(),
                product_id: Some(PRODUCT_CAPACITY_ID),
                plan_version_id: version,
                fee_structure: crate::data::plans::catalog_structure(PRODUCT_CAPACITY_ID),
            },
            vec![capacity(dec!(99), 10_000), capacity(dec!(499), 100_000)],
            TENANT_ID,
        )
        .await
        .expect("a capacity charge")
        .id;
    let levels = |prices: Vec<meteroid_domain::Price>| {
        let mut levels: Vec<(u64, Decimal)> = prices
            .iter()
            .filter_map(|p| match p.pricing {
                Pricing::Capacity { included, rate, .. } => Some((included, rate)),
                _ => None,
            })
            .collect();
        levels.sort();
        levels
    };

    env.store()
        .set_component_price(TENANT_ID, fee, vec![], capacity(dec!(89), 10_000))
        .await
        .expect("a level set");
    assert_eq!(
        levels(prices_of(&env, version, fee).await),
        vec![(10_000, dec!(89)), (100_000, dec!(499))]
    );

    env.store()
        .set_component_price(TENANT_ID, fee, vec![], capacity(dec!(1999), 1_000_000))
        .await
        .expect("a level added");
    assert_eq!(
        levels(prices_of(&env, version, fee).await),
        vec![
            (10_000, dec!(89)),
            (100_000, dec!(499)),
            (1_000_000, dec!(1999))
        ]
    );
}

/// The plan editor writes a capacity cell whole: the levels sent are the cell, those left out
/// leave it, a level whose commitment changed replaces the old one instead of adding to it.
#[tokio::test]
async fn setting_a_capacity_cell_writes_every_level() {
    let env = test_env().await;
    let version = draft_version(&env).await;
    let capacity = |rate: Decimal, included: u64, overage_rate: Decimal| PriceInput {
        cadence: Monthly,
        currency: "EUR".to_string(),
        pricing: Pricing::Capacity {
            rate,
            included,
            overage_rate,
        },
        credit_unit: None,
    };
    let fee = env
        .store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: "Volume".to_string(),
                product_id: Some(PRODUCT_CAPACITY_ID),
                plan_version_id: version,
                fee_structure: crate::data::plans::catalog_structure(PRODUCT_CAPACITY_ID),
            },
            vec![
                capacity(dec!(479), 50_000, dec!(0.005)),
                capacity(dec!(899), 125_000, dec!(0.005)),
                capacity(dec!(1499), 250_000, dec!(0.005)),
            ],
            TENANT_ID,
        )
        .await
        .expect("a capacity charge")
        .id;
    let levels = |prices: Vec<meteroid_domain::Price>| {
        let mut levels: Vec<(u64, Decimal, Decimal)> = prices
            .iter()
            .filter_map(|p| match p.pricing {
                Pricing::Capacity {
                    included,
                    rate,
                    overage_rate,
                } => Some((included, rate, overage_rate)),
                _ => None,
            })
            .collect();
        levels.sort();
        levels
    };

    // One level removed, one moved to another commitment, one overage of its own.
    env.store()
        .set_component_prices(
            TENANT_ID,
            fee,
            vec![],
            vec![
                capacity(dec!(479), 50_000, dec!(0.005)),
                capacity(dec!(999), 150_000, dec!(0.004)),
            ],
        )
        .await
        .expect("the cell set");
    assert_eq!(
        levels(prices_of(&env, version, fee).await),
        vec![
            (50_000, dec!(479), dec!(0.005)),
            (150_000, dec!(999), dec!(0.004))
        ]
    );

    let refused_with = |says: &'static str| {
        move |err: error_stack::Report<StoreError>| assert!(refused(&err, says), "{err:?}")
    };
    env.store()
        .set_component_prices(
            TENANT_ID,
            fee,
            vec![],
            vec![
                capacity(dec!(479), 50_000, dec!(0.005)),
                capacity(dec!(499), 50_000, dec!(0.005)),
            ],
        )
        .await
        .map(|_| panic!("two levels of one commitment"))
        .unwrap_or_else(refused_with("same amount"));
    let mut in_usd = capacity(dec!(999), 150_000, dec!(0.004));
    in_usd.currency = "USD".to_string();
    env.store()
        .set_component_prices(
            TENANT_ID,
            fee,
            vec![],
            vec![capacity(dec!(479), 50_000, dec!(0.005)), in_usd],
        )
        .await
        .map(|_| panic!("levels in two currencies"))
        .unwrap_or_else(refused_with("one currency"));
    env.store()
        .set_component_prices(
            TENANT_ID,
            fee,
            vec![],
            vec![
                capacity(dec!(479), 50_000, dec!(0.005)),
                rate("EUR", Monthly, dec!(10)),
            ],
        )
        .await
        .map(|_| panic!("a rate among levels"))
        .unwrap_or_else(refused_with("levels share a cell"));
    // Refused writes leave the cell as it was.
    assert_eq!(levels(prices_of(&env, version, fee).await).len(), 2);
}

/// Another option on the cadence it is on, at once: its price and its alias.
#[tokio::test]
async fn an_option_on_the_same_cadence_applies_at_once() {
    let env = test_env().await;
    let (version, _, options) = two_options(
        &env,
        ["Standard", "Startup"],
        Monthly,
        &[("EUR", dec!(20), dec!(15))],
    )
    .await;
    let sub = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("standard");
    change(
        &env,
        sub,
        PlanTarget {
            version,
            option: Some(PlanOptionRef::Id(options[1].id)),
            prices: Vec::new(),
            billing_cycle: None,
        },
    )
    .await
    .expect("a switch to startup");
    assert_eq!(
        fee_of(&env, sub, "Platform").await,
        (dec!(15), SubscriptionFeeBillingPeriod::Monthly)
    );
    assert_eq!(option_of(&env, sub).await.as_deref(), Some("startup"));
}

/// Another option on the cadence it is on, at the period end: the old price until then, the
/// new one and its alias after.
#[tokio::test]
async fn an_option_on_the_same_cadence_applies_at_the_period_end() {
    let env = test_env().await;
    let (version, _, options) = two_options(
        &env,
        ["Standard", "Startup"],
        Monthly,
        &[("EUR", dec!(20), dec!(15))],
    )
    .await;
    let sub = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("standard");
    env.services()
        .schedule_plan_change(
            Actor::System,
            sub,
            TENANT_ID,
            PlanTarget {
                version,
                option: Some(PlanOptionRef::Id(options[1].id)),
                prices: Vec::new(),
                billing_cycle: None,
            },
            vec![],
        )
        .await
        .expect("a switch to startup at the period end");
    assert_eq!(fee_of(&env, sub, "Platform").await.0, dec!(20));
    assert_eq!(option_of(&env, sub).await.as_deref(), Some("standard"));

    env.process_cycles().await;
    assert_eq!(fee_of(&env, sub, "Platform").await.0, dec!(15));
    assert_eq!(option_of(&env, sub).await.as_deref(), Some("startup"));
}

fn template_phase(
    offset_months: u32,
    component: PriceComponentId,
    price: Decimal,
    list_rate: Option<Decimal>,
) -> meteroid_domain::trial_offers::PlanPhaseTemplate {
    use meteroid_domain::subscription_phases::{PhaseComponent, PhaseTerms};
    meteroid_domain::trial_offers::PlanPhaseTemplate {
        offset_months,
        label: None,
        terms: PhaseTerms {
            components: vec![PhaseComponent {
                lineage: None,
                plan_component: Some(component),
                // A charge is priced one way: by its share when it has one.
                price: list_rate.is_none().then_some(price),
                list_rate,
                name: None,
                ..Default::default()
            }],
            ..PhaseTerms::default()
        },
    }
}

/// A template on a plan sold in EUR and USD names no currency: an amount would bill 10 EUR and
/// 10 USD alike, so it is refused; a share of the list price bills each currency's own.
/// Rules: R-154
#[tokio::test]
async fn a_template_prices_each_currency_by_its_list_price() {
    let env = test_env().await;
    let (version, platform) = plan(
        &env,
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;

    let amounts = env
        .services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, dec!(10), None),
                template_phase(3, platform, dec!(20), None),
            ],
        )
        .await;
    assert!(
        refused(&amounts.expect_err("amounts in two currencies"), "share of"),
        "an amount names no currency"
    );

    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, Decimal::ZERO, Some(dec!(0.5))),
                template_phase(3, platform, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("half the list price for three months");

    let eur = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("in EUR");
    let usd = subscribe(&env, CUST_SPOTIFY_ID, version, None, None, None)
        .await
        .expect("in USD");
    assert_eq!(fee_of(&env, eur, "Platform").await.0, dec!(10));
    assert_eq!(fee_of(&env, usd, "Platform").await.0, dec!(11));
    // Each phase in the subscription's own currency, the first listed from its start (R-193).
    assert_eq!(
        phase_prices(&env, eur).await,
        vec![(dec!(10), None), (dec!(20), None)]
    );
    assert_eq!(
        phase_prices(&env, usd).await,
        vec![(dec!(11), None), (dec!(22), None)]
    );
}

/// A promotion is given in every currency the plan sells: credit or a fixed discount with no amount
/// in USD would refuse a USD subscription on the template, so the template is refused.
/// Rules: R-189
#[tokio::test]
async fn a_template_promotes_in_every_currency_the_plan_sells() {
    use meteroid_domain::coupons::CouponDiscount;
    use meteroid_domain::offers::{GrantCredit, GrantDefinition, GrantDiscount};
    use meteroid_domain::subscription_phases::{PhasePromotion, PhaseTerms};
    use meteroid_domain::trial_offers::PlanPhaseTemplate;

    let env = test_env().await;
    let (version, _) = plan(
        &env,
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;
    let promoting = |definition| {
        vec![PlanPhaseTemplate {
            offset_months: 3,
            label: Some("Launch".to_string()),
            terms: PhaseTerms {
                promotions: vec![PhasePromotion {
                    definition,
                    months: Some(1),
                }],
                ..PhaseTerms::default()
            },
        }]
    };
    let fixed = |fixed_amounts: &[(&str, Decimal)]| {
        GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Fixed {
                currency: "EUR".to_string(),
                amount: dec!(5),
            },
            fixed_amounts: fixed_amounts
                .iter()
                .map(|(currency, amount)| (currency.to_string(), *amount))
                .collect(),
            add_on_ids: vec![],
        })
    };

    let credit = |amounts: &[(&str, Decimal)]| {
        GrantDefinition::Credit(GrantCredit {
            currency: "EUR".to_string(),
            amount: dec!(25),
            scope: Default::default(),
            amounts: amounts
                .iter()
                .map(|(currency, amount)| (currency.to_string(), *amount))
                .collect(),
        })
    };
    let euros_only = env
        .services()
        .set_plan_version_phases(TENANT_ID, version, promoting(credit(&[])))
        .await;
    assert!(
        refused(
            &euros_only.expect_err("credit in EUR only on a plan sold in USD too"),
            "Launch: a promotion gives credit with no amount in USD"
        ),
        "credit needs an amount in each currency"
    );
    env.services()
        .set_plan_version_phases(TENANT_ID, version, promoting(credit(&[("USD", dec!(27))])))
        .await
        .expect("credit with an amount in each currency");

    let no_dollars = env
        .services()
        .set_plan_version_phases(TENANT_ID, version, promoting(fixed(&[])))
        .await;
    assert!(
        refused(
            &no_dollars.expect_err("no amount in USD"),
            "no amount in USD"
        ),
        "a fixed discount needs an amount in each currency"
    );

    env.services()
        .set_plan_version_phases(TENANT_ID, version, promoting(fixed(&[("USD", dec!(6))])))
        .await
        .expect("an amount in each currency");
}

/// A minimum names one currency: on a plan sold in EUR and USD, a template's minimum of 100.00
/// would bill 100 EUR and 100 USD alike, so it is refused; shares of the list price still save.
/// Rules: R-154
#[tokio::test]
async fn a_template_on_several_currencies_sets_no_minimum_amount() {
    let env = test_env().await;
    let (version, platform) = plan(
        &env,
        vec![
            rate("EUR", Monthly, dec!(20)),
            rate("USD", Monthly, dec!(22)),
        ],
    )
    .await;
    let mut later = template_phase(3, platform, Decimal::ZERO, Some(Decimal::ONE));
    later.terms.minimum = meteroid_domain::subscription_phases::PhaseMinimum::Amount {
        amount_subunit: 10000,
        products: vec![],
    };
    let refused_minimum = env
        .services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, Decimal::ZERO, Some(dec!(0.5))),
                later,
            ],
        )
        .await;
    assert!(
        refused(
            &refused_minimum.expect_err("a minimum in two currencies"),
            "minimum"
        ),
        "an amount names no currency"
    );
}

async fn phase_prices(env: &TestEnv, sub: SubscriptionId) -> Vec<(Decimal, Option<Decimal>)> {
    env.services()
        .list_subscription_phases(TENANT_ID, sub)
        .await
        .expect("phases")
        .into_iter()
        .flat_map(|phase| phase.terms.components)
        .map(|component| {
            // A price by option and currency reads as the price of its own it resolved to.
            let own = match &component.price_entry {
                Some(PriceEntry::New(input)) => match &input.pricing {
                    Pricing::Rate { rate } => Some(*rate),
                    _ => None,
                },
                _ => None,
            };
            (
                component.price.or(own).unwrap_or_default(),
                component.list_rate,
            )
        })
        .collect()
}

/// The plans list prices a v1 charge from its legacy fee: €49 a month, not free.
#[tokio::test]
async fn the_plans_list_reads_a_legacy_charge() {
    use meteroid_store::repositories::PlansInterface;
    let env = test_env().await;
    let plan_id = PlanId::new();
    let version = PlanVersionId::new();
    PlanSeed::new(plan_id, "Legacy", version)
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    set_draft(&env, version, true).await;
    let component = charge(
        &env,
        version,
        "Platform",
        vec![rate("EUR", Monthly, dec!(49))],
    )
    .await;
    set_draft(&env, version, false).await;
    to_legacy(&env, component, dec!(49)).await;

    let overview = env
        .store()
        .get_plan_overview(plan_id, TENANT_ID)
        .await
        .expect("the overview");
    assert!(!overview.free, "a €49 charge is not free");
    let [priced] = overview.priced_options.as_slice() else {
        panic!("one priced option, got {:?}", overview.priced_options);
    };
    assert_eq!(priced.currency, "EUR");
    assert_eq!(priced.amount, Some(dec!(49)));
    assert_eq!(priced.period, Some(Monthly));
}

/// `version` made a v1 one, `component` priced by `fee` alone: no linked price, product nor
/// structure.
async fn to_v1(
    env: &TestEnv,
    version: PlanVersionId,
    component: PriceComponentId,
    fee: meteroid_domain::FeeType,
) {
    use diesel_models::run::RunQueryDsl;
    let fee = serde_json::to_string(&fee).expect("a legacy fee");
    let mut conn = env.conn().await;
    diesel::sql_query("DELETE FROM plan_component_price WHERE plan_component_id = $1")
        .bind::<diesel::sql_types::Uuid, _>(component.as_uuid())
        .execute(&mut conn)
        .await
        .expect("its prices dropped");
    diesel::sql_query(
        "UPDATE price_component SET legacy_fee = $2::jsonb, product_id = NULL, fee_structure = NULL WHERE id = $1",
    )
    .bind::<diesel::sql_types::Uuid, _>(component.as_uuid())
    .bind::<diesel::sql_types::Text, _>(fee)
    .execute(&mut conn)
    .await
    .expect("its legacy fee");
    diesel::sql_query("UPDATE plan_version SET uses_product_pricing = false WHERE id = $1")
        .bind::<diesel::sql_types::Uuid, _>(version.as_uuid())
        .execute(&mut conn)
        .await
        .expect("a v1 version");
}

async fn uses_product_pricing(env: &TestEnv, version: PlanVersionId) -> bool {
    use diesel_models::run::RunQueryDsl;
    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = diesel::sql_types::Bool)]
        uses_product_pricing: bool,
    }
    diesel::sql_query("SELECT uses_product_pricing FROM plan_version WHERE id = $1")
        .bind::<diesel::sql_types::Uuid, _>(version.as_uuid())
        .get_result::<Row>(&mut env.conn().await)
        .await
        .expect("the version")
        .uses_product_pricing
}

async fn price_id_of(env: &TestEnv, sub: SubscriptionId) -> Option<PriceId> {
    env.store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details")
        .price_components
        .remove(0)
        .price_id
}

fn v1_rate(rates: &[(BillingPeriodEnum, Decimal)]) -> meteroid_domain::FeeType {
    meteroid_domain::FeeType::Rate {
        rates: rates
            .iter()
            .map(|(term, price)| meteroid_domain::TermRate {
                term: *term,
                price: *price,
            })
            .collect(),
    }
}

/// The start-up upgrade prices a v1 version as its draft would be, once: a subscription made
/// before keeps billing its stored fee, one made after bills the price.
#[tokio::test]
async fn a_v1_version_is_upgraded_and_its_subscriptions_keep_their_fee() {
    let env = test_env().await;
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_v1(&env, version, component, v1_rate(&[(Monthly, dec!(49))])).await;
    let before = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("on v1");
    assert_eq!(price_id_of(&env, before).await, None);

    let report = env
        .store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade");
    assert!(report.upgraded >= 1 && report.failed == 0, "{report:?}");
    assert!(uses_product_pricing(&env, version).await);

    let options = env
        .store()
        .list_plan_options(TENANT_ID, version)
        .await
        .expect("the options");
    let charge = env
        .store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("the charges")
        .remove(0);
    assert!(charge.legacy_pricing.is_none() && charge.product_id.is_some());
    assert_eq!(charge.prices.len(), 1);
    assert_eq!(charge.prices[0].currency, "EUR");
    assert!(matches!(charge.prices[0].pricing, Pricing::Rate { rate } if rate == dec!(49)));
    assert_eq!(charge.option_prices.len(), options.len());

    env.store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("a second run");
    let again = env
        .store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("the charges")
        .remove(0);
    assert_eq!(again.prices.len(), 1, "no second price");

    assert_eq!(price_id_of(&env, before).await, None, "left as it was");
    assert_eq!(
        fee_of(&env, before, "Platform").await,
        (dec!(49), SubscriptionFeeBillingPeriod::Monthly)
    );
    let after = subscribe(&env, CUST_SPOTIFY_ID, version, None, None, None)
        .await
        .expect("on the upgraded version");
    assert_eq!(price_id_of(&env, after).await, Some(charge.prices[0].id));
    assert_eq!(
        fee_of(&env, after, "Platform").await,
        (dec!(49), SubscriptionFeeBillingPeriod::Monthly)
    );
}

/// A v1 rate on several terms would need an option per term: its version stays v1, untouched.
#[tokio::test]
async fn a_v1_rate_on_several_terms_stays_v1() {
    let env = test_env().await;
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_v1(
        &env,
        version,
        component,
        v1_rate(&[(Monthly, dec!(49)), (Annual, dec!(490))]),
    )
    .await;

    let report = env
        .store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade");
    assert!(report.several_cadences >= 1, "{report:?}");
    assert!(!uses_product_pricing(&env, version).await);
    let charge = env
        .store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("the charges")
        .remove(0);
    assert!(charge.prices.is_empty() && charge.legacy_pricing.is_some());
}

/// A v1 rate on two terms copied to a draft: an option per term, as the options migration builds
/// them, each holding its term's price alone (B1).
#[tokio::test]
async fn a_v1_rate_on_several_terms_copied_to_a_draft_gets_an_option_per_term() {
    use meteroid_store::repositories::PlansInterface;
    let env = test_env().await;
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_v1(
        &env,
        version,
        component,
        v1_rate(&[(Monthly, dec!(49)), (Annual, dec!(490))]),
    )
    .await;

    let draft = env
        .store()
        .copy_plan_version_to_draft(version, TENANT_ID)
        .await
        .expect("a draft")
        .id;
    let options = env
        .store()
        .list_plan_options(TENANT_ID, draft)
        .await
        .expect("the options");
    assert_eq!(
        options.iter().map(|o| o.alias.as_str()).collect::<Vec<_>>(),
        vec!["monthly", "annual"]
    );
    let charge = env
        .store()
        .list_price_components(draft, TENANT_ID)
        .await
        .expect("the charges")
        .remove(0);
    assert_eq!(charge.prices.len(), 2);
    for option in &options {
        let linked: Vec<PriceId> = charge
            .option_prices
            .iter()
            .filter(|link| link.option_id == option.id)
            .map(|link| link.price_id)
            .collect();
        let [price_id] = linked.as_slice() else {
            panic!("one price in {}, got {linked:?}", option.alias);
        };
        let price = charge
            .prices
            .iter()
            .find(|price| price.id == *price_id)
            .expect("its price");
        let term = if option.alias == "monthly" {
            Monthly
        } else {
            Annual
        };
        assert_eq!(price.cadence, term, "the {} option", option.alias);
    }
}

/// Two plans' v1 "Platform" rates upgraded at start-up: the second is sold as the catalog product
/// the first was given, not as a new one (B14).
#[tokio::test]
async fn a_v1_charge_is_sold_as_the_family_s_product_of_the_same_charge() {
    let env = test_env().await;
    let (first, a) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_v1(&env, first, a, v1_rate(&[(Monthly, dec!(49))])).await;
    let (second, b) = plan(&env, vec![rate("EUR", Monthly, dec!(59))]).await;
    to_v1(&env, second, b, v1_rate(&[(Monthly, dec!(59))])).await;

    let report = env
        .store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade");
    assert_eq!(report.failed, 0, "{report:?}");
    let mut products = Vec::new();
    for version in [first, second] {
        products.push(
            env.store()
                .list_price_components(version, TENANT_ID)
                .await
                .expect("the charges")
                .remove(0)
                .product_id,
        );
    }
    assert!(products[0].is_some());
    assert_eq!(products[0], products[1], "one product for the same charge");
}

fn parameterized(
    component: PriceComponentId,
    parameters: Option<ComponentParameters>,
) -> Option<CreateSubscriptionComponents> {
    parameters.map(|parameters| CreateSubscriptionComponents {
        parameterized_components: vec![ComponentParameterization {
            component_id: component,
            parameters,
        }],
        overridden_components: vec![],
        extra_components: vec![],
        remove_components: vec![],
    })
}

/// The only charge of `sub` as billed: its period and fee, the seat count and its quantity left
/// out (seats are counted by their ledger).
async fn billed(
    env: &TestEnv,
    sub: SubscriptionId,
) -> (SubscriptionFeeBillingPeriod, serde_json::Value) {
    let component = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details")
        .price_components
        .remove(0);
    let mut fee = serde_json::to_value(&component.fee).expect("a fee");
    if let Some(fields) = fee
        .as_object_mut()
        .and_then(|f| f.values_mut().next())
        .and_then(|fields| fields.as_object_mut())
    {
        fields.remove("quantity_id");
        fields.remove("initial_slots");
    }
    (component.period, fee)
}

/// What a subscription on a v1 charge billed, a subscription on its upgraded version bills.
async fn bills_the_same_once_upgraded(
    env: &TestEnv,
    fee: meteroid_domain::FeeType,
    parameters: Option<ComponentParameters>,
) {
    let (version, component) = plan(env, vec![rate("EUR", Monthly, dec!(1))]).await;
    to_v1(env, version, component, fee.clone()).await;
    let before = subscribe(
        env,
        CUST_UBER_ID,
        version,
        None,
        parameterized(component, parameters.clone()),
        None,
    )
    .await
    .unwrap_or_else(|e| panic!("on v1 {fee:?}: {e:?}"));
    let report = env
        .store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade");
    assert_eq!(report.failed, 0, "{fee:?}");
    assert!(uses_product_pricing(env, version).await, "{fee:?}");
    let after = subscribe(
        env,
        CUST_SPOTIFY_ID,
        version,
        None,
        parameterized(component, parameters),
        None,
    )
    .await
    .unwrap_or_else(|e| panic!("upgraded {fee:?}: {e:?}"));
    assert!(price_id_of(env, after).await.is_some(), "{fee:?}");
    assert_eq!(
        billed(env, before).await,
        billed(env, after).await,
        "{fee:?}"
    );
}

#[tokio::test]
async fn every_v1_fee_bills_the_same_once_upgraded() {
    use meteroid_domain::enums::BillingType;
    use meteroid_domain::price_components::{
        CreditExpiry, DowngradePolicy, TierRow, UpgradePolicy,
    };
    use meteroid_domain::{FeeType, TermRate};
    let env = test_env().await;
    let tier = |first_unit, rate| TierRow {
        first_unit,
        rate,
        flat_fee: None,
        flat_cap: None,
    };
    let seats = |count| ComponentParameters {
        initial_slot_count: Some(count),
        billing_period: None,
        committed_capacity: None,
    };
    let cases = vec![
        (
            FeeType::Slot {
                rates: vec![TermRate {
                    term: Quarterly,
                    price: dec!(12.5),
                }],
                slot_unit_name: "seat".to_string(),
                upgrade_policy: UpgradePolicy::Prorated,
                downgrade_policy: DowngradePolicy::RemoveAtEndOfPeriod,
                minimum_count: Some(3),
                quota: Some(40),
            },
            Some(seats(7)),
        ),
        (
            FeeType::Usage {
                metric_id: METRIC_BANDWIDTH,
                pricing: UsagePricingModel::Tiered {
                    tiers: vec![tier(0, dec!(0)), tier(1000, dec!(0.02))],
                    block_size: None,
                },
                cadence: Annual,
            },
            None,
        ),
        (
            FeeType::Usage {
                metric_id: METRIC_BANDWIDTH,
                pricing: UsagePricingModel::Package {
                    block_size: 100,
                    rate: dec!(3),
                },
                cadence: Monthly,
            },
            None,
        ),
        (
            FeeType::ExtraRecurring {
                unit_price: dec!(15),
                quantity: 2,
                billing_type: BillingType::Arrears,
                cadence: Quarterly,
            },
            None,
        ),
        (
            FeeType::OneTime {
                unit_price: dec!(500),
                quantity: 1,
            },
            None,
        ),
        (
            FeeType::Credit {
                unit_price: dec!(90),
                quantity: 1,
                credit_amount: dec!(100),
                expiry: Some(CreditExpiry::Month(12)),
                once: false,
            },
            None,
        ),
    ];
    for (fee, parameters) in cases {
        bills_the_same_once_upgraded(&env, fee, parameters).await;
    }
}

/// A v1 capacity row bills its stored level and offers no level to move to; on the upgraded
/// version a subscription buys the level it asks.
#[tokio::test]
async fn a_v1_capacity_row_offers_no_level_and_the_upgraded_version_sells_each() {
    use meteroid_domain::FeeType;
    use meteroid_domain::price_components::CapacityThreshold;
    let env = test_env().await;
    let level = |included_amount, price| CapacityThreshold {
        included_amount,
        price,
        per_unit_overage: dec!(0.01),
    };
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(1))]).await;
    to_v1(
        &env,
        version,
        component,
        FeeType::Capacity {
            metric_id: METRIC_BANDWIDTH,
            thresholds: vec![
                level(50_000, dec!(199)),
                level(125_000, dec!(479)),
                level(250_000, dec!(899)),
            ],
            cadence: Monthly,
        },
    )
    .await;
    let asked = |committed| ComponentParameters {
        initial_slot_count: None,
        billing_period: None,
        committed_capacity: Some(committed),
    };
    let v1 = subscribe(
        &env,
        CUST_UBER_ID,
        version,
        None,
        parameterized(
            component,
            Some(ComponentParameters {
                billing_period: Some(Monthly),
                ..asked(50_000)
            }),
        ),
        None,
    )
    .await
    .expect("on v1");

    env.store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade");

    let levels = env
        .services()
        .list_capacity_levels(TENANT_ID, v1)
        .await
        .expect("the levels");
    assert!(
        levels.is_empty(),
        "a stored fee has no level to leave: {levels:?}"
    );
    let after = subscribe(
        &env,
        CUST_SPOTIFY_ID,
        version,
        None,
        parameterized(component, Some(asked(125_000))),
        None,
    )
    .await
    .expect("the 125k level");
    let (_, fee) = billed(&env, after).await;
    assert_eq!(fee["Capacity"]["included"], 125_000, "{fee}");
}

/// A v1 charge is sold as the product its draft made for it; a charge billing something else
/// under the same name gets its own.
#[tokio::test]
async fn a_v1_charge_reuses_the_product_of_the_same_charge() {
    use meteroid_store::repositories::PlansInterface;
    let env = test_env().await;
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_v1(&env, version, component, v1_rate(&[(Monthly, dec!(49))])).await;
    let draft = env
        .store()
        .copy_plan_version_to_draft(version, TENANT_ID)
        .await
        .expect("a draft");
    let drafted = env
        .store()
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("the draft's charges")
        .remove(0)
        .product_id
        .expect("a product");

    env.store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade");
    let upgraded = env
        .store()
        .list_price_components(version, TENANT_ID)
        .await
        .expect("the charges")
        .remove(0);
    assert_eq!(upgraded.product_id, Some(drafted));
}

/// A legacy fee that doesn't read leaves its version v1, nothing written.
#[tokio::test]
async fn an_unreadable_v1_fee_leaves_its_version_untouched() {
    use diesel_models::run::RunQueryDsl;
    let env = test_env().await;
    let (version, component) = plan(&env, vec![rate("EUR", Monthly, dec!(49))]).await;
    to_v1(&env, version, component, v1_rate(&[(Monthly, dec!(49))])).await;
    diesel::sql_query(
        "UPDATE price_component SET legacy_fee = '{\"Rate\": {\"oops\": 1}}' WHERE id = $1",
    )
    .bind::<diesel::sql_types::Uuid, _>(component.as_uuid())
    .execute(&mut env.conn().await)
    .await
    .expect("an unreadable fee");

    let report = env
        .store()
        .upgrade_legacy_plan_versions()
        .await
        .expect("the upgrade runs");
    assert!(report.failed >= 1, "{report:?}");
    assert!(!uses_product_pricing(&env, version).await);
    let charge = env
        .store()
        .list_price_components_with_conn(&mut env.conn().await, version, TENANT_ID)
        .await;
    assert!(charge.is_err(), "still unreadable, never half converted");
}

/// A template's shares price each option and currency by its own list price: half the Monthly
/// fee of 20 EUR or 22 USD for a year, half the Annual fee of 200 EUR or 220 USD for its first
/// year, then each list price.
/// Rules: R-154
#[tokio::test]
async fn a_template_prices_each_option_and_currency_by_its_own_list_price() {
    let env = test_env().await;
    let (version, platform, _) = monthly_or_annual(
        &env,
        &[("EUR", dec!(20), dec!(200)), ("USD", dec!(22), dec!(220))],
    )
    .await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, Decimal::ZERO, Some(dec!(0.5))),
                template_phase(12, platform, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("half the list price for a year");

    for (customer, option, launch, list) in [
        (CUST_UBER_ID, "monthly", dec!(10), dec!(20)),
        (CUST_UBER_ID, "annual", dec!(100), dec!(200)),
        (CUST_SPOTIFY_ID, "monthly", dec!(11), dec!(22)),
        (CUST_SPOTIFY_ID, "annual", dec!(110), dec!(220)),
    ] {
        let sub = subscribe(&env, customer, version, alias(option), None, None)
            .await
            .unwrap_or_else(|e| panic!("{option}: {e:?}"));
        assert_eq!(fee_of(&env, sub, "Platform").await.0, launch, "{option}");
        assert_eq!(
            phase_prices(&env, sub).await,
            vec![(launch, None), (list, None)],
            "{option}"
        );
    }
}

/// The platform fee bills yearly in one option and monthly in the other: a template phase from
/// month 3 would change the yearly fee inside its period, so it is refused, whatever the options
/// are named.
/// Rules: R-154
#[tokio::test]
async fn a_template_phase_inside_a_fee_s_period_is_refused() {
    let env = test_env().await;
    let (version, platform, _) = monthly_or_annual(&env, &[("EUR", dec!(20), dec!(200))]).await;
    let inside = env
        .services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, Decimal::ZERO, Some(dec!(0.5))),
                template_phase(3, platform, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await;
    assert!(inside.is_err(), "month 3 is inside the yearly fee's period");
}

/// A share resolves in the currency's minor units: 49.748744 % of 199.00 USD bills 99.00 USD,
/// and half of 20.01 EUR rounds once, half up, to 10.01 EUR.
/// Rules: R-154
#[tokio::test]
async fn a_template_share_rounds_to_the_currency_s_minor_unit() {
    let env = test_env().await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;
    for (customer, price, share, launch) in [
        (
            CUST_SPOTIFY_ID,
            rate("USD", Monthly, dec!(199)),
            dec!(0.49748744),
            dec!(99.00),
        ),
        (
            CUST_UBER_ID,
            rate("EUR", Monthly, dec!(20.01)),
            dec!(0.5),
            dec!(10.01),
        ),
    ] {
        let (version, platform) = plan(&env, vec![price]).await;
        env.services()
            .set_plan_version_phases(
                TENANT_ID,
                version,
                vec![
                    template_phase(0, platform, Decimal::ZERO, Some(share)),
                    template_phase(3, platform, Decimal::ZERO, Some(Decimal::ONE)),
                ],
            )
            .await
            .expect("a share of the list price");
        let sub = subscribe(&env, customer, version, None, None, None)
            .await
            .expect("subscribed");
        assert_eq!(fee_of(&env, sub, "Platform").await.0, launch, "{share}");
        assert_eq!(phase_prices(&env, sub).await[0].0, launch, "{share}");
    }
}

/// A share scales every amount of a price of another model: half a tiered usage price bills each
/// tier at half its rate, then the list's tiers again.
/// Rules: R-154, R-191
#[tokio::test]
async fn a_template_share_scales_each_tier_of_a_usage_price() {
    use meteroid_domain::price_components::TierRow;
    use meteroid_domain::prices::UsageModel;
    let env = test_env().await;
    let tier = |first_unit, rate| TierRow {
        first_unit,
        rate,
        flat_fee: None,
        flat_cap: None,
    };
    let tiers = |first: Decimal, then: Decimal| UsagePricingModel::Tiered {
        tiers: vec![tier(0, first), tier(1000, then)],
        block_size: None,
    };
    let version = draft_version(&env).await;
    let bandwidth = env
        .store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: "Bandwidth".to_string(),
                product_id: Some(PRODUCT_BANDWIDTH_ID),
                plan_version_id: version,
                fee_structure: Some(FeeStructure::Usage {
                    metric_id: METRIC_BANDWIDTH,
                    model: UsageModel::Tiered,
                }),
            },
            vec![PriceInput {
                cadence: Monthly,
                currency: "EUR".to_string(),
                pricing: Pricing::Usage(tiers(dec!(0.02), dec!(0.01))),
                credit_unit: None,
            }],
            TENANT_ID,
        )
        .await
        .expect("a tiered usage charge")
        .id;
    set_draft(&env, version, false).await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, bandwidth, Decimal::ZERO, Some(dec!(0.5))),
                template_phase(3, bandwidth, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("half the tiered price");
    let sub = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("subscribed");

    let models: Vec<_> = env
        .services()
        .list_subscription_phases(TENANT_ID, sub)
        .await
        .expect("phases")
        .into_iter()
        .flat_map(|phase| phase.terms.components)
        .map(|component| match component.fee {
            Some(SubscriptionFee::Usage {
                model: UsagePricingModel::Tiered { tiers, .. },
                ..
            }) => tiers.iter().map(|tier| tier.rate).collect::<Vec<_>>(),
            other => panic!(
                "a tiered usage fee, got {other:?} priced {:?}",
                component.price
            ),
        })
        .collect();
    assert_eq!(
        models,
        vec![vec![dec!(0.01), dec!(0.005)], vec![dec!(0.02), dec!(0.01)]]
    );
}

/// A template's amounts name the plan's one currency. A new version sold in EUR as well keeps
/// them; publishing it must not leave EUR subscriptions billed the USD figure as euros: refused
/// until each phase prices EUR.
/// Rules: R-154
#[tokio::test]
async fn a_version_adding_a_currency_does_not_bill_a_template_amount_in_it() {
    use meteroid_store::repositories::PlansInterface;
    let env = test_env().await;
    let (version, platform) = plan(&env, vec![rate("USD", Monthly, dec!(199))]).await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, dec!(0), None),
                template_phase(3, platform, dec!(99), None),
            ],
        )
        .await
        .expect("amounts on a plan sold in USD only");

    let draft = env
        .store()
        .copy_plan_version_to_draft(version, TENANT_ID)
        .await
        .expect("a draft");
    let draft_platform = env
        .store()
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("the draft's components")
        .into_iter()
        .find(|component| component.name == "Platform")
        .expect("the draft's platform fee")
        .id;
    let draft_options: Vec<_> = env
        .store()
        .list_plan_options(TENANT_ID, draft.id)
        .await
        .expect("the draft's options")
        .into_iter()
        .map(|option| option.id)
        .collect();
    env.store()
        .set_component_price(
            TENANT_ID,
            draft_platform,
            draft_options,
            rate("EUR", Monthly, dec!(180)),
        )
        .await
        .expect("an EUR price");

    let published = env
        .store()
        .publish_plan_version(Actor::System, draft.id, TENANT_ID)
        .await;
    if published.is_ok() {
        let sub = subscribe(&env, CUST_UBER_ID, draft.id, None, None, None)
            .await
            .expect("subscribed in EUR");
        panic!(
            "published with the USD amounts: an EUR subscription's phases bill {:?}",
            phase_prices(&env, sub).await
        );
    }
    assert!(
        refused(&published.expect_err("refused"), "share of"),
        "the template must price EUR before the version sells it"
    );
}

/// A template is one for every option, and an amount names one figure: on a plan whose platform
/// fee is 20 EUR a month in one option and 200 EUR a year in the other, an amount of 10 would bill
/// 10 a month in one and 10 a year in the other, so it is refused; a share bills each its own.
/// Rules: R-154
#[tokio::test]
async fn a_template_amount_on_a_fee_sold_at_several_prices_is_refused() {
    let env = test_env().await;
    let (version, platform, _) = monthly_or_annual(&env, &[("EUR", dec!(20), dec!(200))]).await;
    let amounts = env
        .services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                template_phase(0, platform, dec!(10), None),
                template_phase(12, platform, dec!(20), None),
            ],
        )
        .await;
    assert!(
        refused(
            &amounts.expect_err("one figure for two prices"),
            "several prices"
        ),
        "an amount names one price"
    );
}

/// A template phase pricing `component` by option and currency, each cell its own price.
fn priced_phase(
    offset_months: u32,
    component: PriceComponentId,
    cells: Vec<(&PlanOption, PriceInput)>,
) -> meteroid_domain::trial_offers::PlanPhaseTemplate {
    use meteroid_domain::subscription_phases::{PhaseCell, PhaseComponent, PhaseTerms};
    meteroid_domain::trial_offers::PlanPhaseTemplate {
        offset_months,
        label: None,
        terms: PhaseTerms {
            components: vec![PhaseComponent {
                plan_component: Some(component),
                cells: cells
                    .into_iter()
                    .map(|(option, price)| PhaseCell {
                        option: option.id,
                        currency: price.currency.clone(),
                        price: PriceEntry::New(price),
                    })
                    .collect(),
                ..Default::default()
            }],
            ..PhaseTerms::default()
        },
    }
}

/// A template phase pricing the platform fee by option and currency at a rate each, on the
/// cadence each option bills it (the first option monthly, the second annually).
fn cells_phase(
    offset_months: u32,
    component: PriceComponentId,
    cells: &[(&PlanOption, &str, Decimal)],
) -> meteroid_domain::trial_offers::PlanPhaseTemplate {
    priced_phase(
        offset_months,
        component,
        cells
            .iter()
            .map(|(option, currency, price)| {
                let cadence = if option.position == 0 {
                    Monthly
                } else {
                    Annual
                };
                (*option, rate(currency, cadence, *price))
            })
            .collect(),
    )
}

/// A template prices a fee in each option and currency by an amount of its own, as the list
/// does: a launch at 9 EUR or 10 USD a month, 99 EUR or 110 USD a year, then each list price; a
/// subscription takes its own option's and currency's.
/// Rules: R-154
#[tokio::test]
async fn a_template_prices_each_option_and_currency_by_its_own_amount() {
    let env = test_env().await;
    let (version, platform, options) = monthly_or_annual(
        &env,
        &[("EUR", dec!(20), dec!(200)), ("USD", dec!(22), dec!(220))],
    )
    .await;
    let (monthly, annual) = (&options[0], &options[1]);
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                cells_phase(
                    0,
                    platform,
                    &[
                        (monthly, "EUR", dec!(9)),
                        (annual, "EUR", dec!(99)),
                        (monthly, "USD", dec!(10)),
                        (annual, "usd", dec!(110)),
                    ],
                ),
                template_phase(12, platform, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("an amount in each option and currency");

    for (customer, option, launch, list) in [
        (CUST_UBER_ID, "monthly", dec!(9), dec!(20)),
        (CUST_UBER_ID, "annual", dec!(99), dec!(200)),
        (CUST_SPOTIFY_ID, "monthly", dec!(10), dec!(22)),
        (CUST_SPOTIFY_ID, "annual", dec!(110), dec!(220)),
    ] {
        let sub = subscribe(&env, customer, version, alias(option), None, None)
            .await
            .unwrap_or_else(|e| panic!("{option}: {e:?}"));
        assert_eq!(fee_of(&env, sub, "Platform").await.0, launch, "{option}");
        assert_eq!(
            phase_prices(&env, sub).await,
            vec![(launch, None), (list, None)],
            "{option}"
        );
    }
}

/// Prices by option and currency cover each the plan sells the fee in, and none it does not:
/// one missing (USD for Annual) or one more (CHF) is refused, as is a fee priced two ways.
/// Rules: R-154
#[tokio::test]
async fn a_template_prices_every_option_and_currency_once() {
    let env = test_env().await;
    let (version, platform, options) = monthly_or_annual(
        &env,
        &[("EUR", dec!(20), dec!(200)), ("USD", dec!(22), dec!(220))],
    )
    .await;
    let (monthly, annual) = (&options[0], &options[1]);
    let save = |first| {
        let env = &env;
        async move {
            env.services()
                .set_plan_version_phases(
                    TENANT_ID,
                    version,
                    vec![
                        first,
                        template_phase(12, platform, Decimal::ZERO, Some(Decimal::ONE)),
                    ],
                )
                .await
        }
    };
    let missing = save(cells_phase(
        0,
        platform,
        &[
            (monthly, "EUR", dec!(9)),
            (annual, "EUR", dec!(99)),
            (monthly, "USD", dec!(10)),
        ],
    ))
    .await;
    assert!(
        refused(&missing.expect_err("USD for Annual"), "no price in USD"),
        "every cell sold"
    );
    let extra = save(cells_phase(
        0,
        platform,
        &[
            (monthly, "EUR", dec!(9)),
            (annual, "EUR", dec!(99)),
            (monthly, "USD", dec!(10)),
            (annual, "USD", dec!(110)),
            (monthly, "CHF", dec!(9)),
        ],
    ))
    .await;
    assert!(
        refused(&extra.expect_err("CHF"), "does not sell it in"),
        "no cell unsold"
    );
    let mut two_ways = cells_phase(
        0,
        platform,
        &[
            (monthly, "EUR", dec!(9)),
            (annual, "EUR", dec!(99)),
            (monthly, "USD", dec!(10)),
            (annual, "USD", dec!(110)),
        ],
    );
    two_ways.terms.components[0].list_rate = Some(dec!(0.5));
    let both = save(two_ways).await;
    assert!(
        refused(&both.expect_err("two ways"), "one way"),
        "a fee priced one way"
    );
}

/// A new version selling the fee in USD as well keeps the template's EUR amounts: publishing it
/// is refused until the template prices USD.
/// Rules: R-154
#[tokio::test]
async fn a_version_adding_a_currency_prices_it_in_its_template_first() {
    use meteroid_store::repositories::PlansInterface;
    let env = test_env().await;
    let (version, platform, options) =
        monthly_or_annual(&env, &[("EUR", dec!(20), dec!(200))]).await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                cells_phase(
                    0,
                    platform,
                    &[
                        (&options[0], "EUR", dec!(9)),
                        (&options[1], "EUR", dec!(99)),
                    ],
                ),
                template_phase(12, platform, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("EUR amounts");
    let draft = env
        .store()
        .copy_plan_version_to_draft(version, TENANT_ID)
        .await
        .expect("a draft");
    let draft_platform = env
        .store()
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("the draft's components")
        .into_iter()
        .find(|component| component.name == "Platform")
        .expect("the draft's platform fee")
        .id;
    let draft_options = env
        .store()
        .list_plan_options(TENANT_ID, draft.id)
        .await
        .expect("the draft's options");
    for (option, cadence, amount) in [(0, Monthly, dec!(22)), (1, Annual, dec!(220))] {
        cell(
            &env,
            draft_platform,
            &draft_options[option],
            rate("USD", cadence, amount),
        )
        .await;
    }
    let published = env
        .store()
        .publish_plan_version(Actor::System, draft.id, TENANT_ID)
        .await;
    assert!(
        refused(&published.expect_err("USD unpriced"), "no price in USD"),
        "the template prices USD before the version sells it"
    );
}

/// A template prices a tiered usage fee in each currency by tiers of its own, as the plan lists
/// one: half the list's rates in EUR, other rates in USD, then the list; a subscription bills its
/// own currency's tiers from its start.
/// Rules: R-154, R-191
#[tokio::test]
async fn a_template_prices_a_usage_fee_by_tiers_in_each_currency() {
    use meteroid_domain::price_components::TierRow;
    use meteroid_domain::prices::UsageModel;
    let env = test_env().await;
    customer_in(&env, CUST_SPOTIFY_ID, "USD").await;
    let tier = |first_unit, rate| TierRow {
        first_unit,
        rate,
        flat_fee: None,
        flat_cap: None,
    };
    let tiered = |currency: &str, first: Decimal, then: Decimal| PriceInput {
        cadence: Monthly,
        currency: currency.to_string(),
        pricing: Pricing::Usage(UsagePricingModel::Tiered {
            tiers: vec![tier(0, first), tier(1000, then)],
            block_size: None,
        }),
        credit_unit: None,
    };
    let version = draft_version(&env).await;
    let bandwidth = env
        .store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: "Bandwidth".to_string(),
                product_id: Some(PRODUCT_BANDWIDTH_ID),
                plan_version_id: version,
                fee_structure: Some(FeeStructure::Usage {
                    metric_id: METRIC_BANDWIDTH,
                    model: UsageModel::Tiered,
                }),
            },
            vec![
                tiered("EUR", dec!(0.02), dec!(0.01)),
                tiered("USD", dec!(0.022), dec!(0.011)),
            ],
            TENANT_ID,
        )
        .await
        .expect("a tiered usage charge in EUR and USD")
        .id;
    let option = env
        .store()
        .list_plan_options(TENANT_ID, version)
        .await
        .expect("the options")
        .remove(0);
    set_draft(&env, version, false).await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                priced_phase(
                    0,
                    bandwidth,
                    vec![
                        (&option, tiered("EUR", dec!(0.01), dec!(0.005))),
                        (&option, tiered("USD", dec!(0.015), dec!(0.0075))),
                    ],
                ),
                template_phase(3, bandwidth, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("tiers of its own in each currency");

    for (customer, rates) in [
        (CUST_UBER_ID, vec![dec!(0.01), dec!(0.005)]),
        (CUST_SPOTIFY_ID, vec![dec!(0.015), dec!(0.0075)]),
    ] {
        let sub = subscribe(&env, customer, version, None, None, None)
            .await
            .expect("subscribed");
        let details = env
            .store()
            .get_subscription_details(TENANT_ID, sub)
            .await
            .expect("details");
        let fee = &details
            .price_components
            .iter()
            .find(|c| c.name == "Bandwidth")
            .expect("the usage fee")
            .fee;
        match fee {
            SubscriptionFee::Usage {
                model: UsagePricingModel::Tiered { tiers, .. },
                ..
            } => assert_eq!(
                tiers.iter().map(|t| t.rate).collect::<Vec<_>>(),
                rates,
                "its own currency's tiers from its start"
            ),
            other => panic!("a tiered usage fee, got {other:?}"),
        }
    }
}

/// A single-currency template's first phase priced by tiers of its own (not one amount) bills
/// them from the subscription's start, as one amount or a share does.
/// Rules: R-154, R-191
#[tokio::test]
async fn a_template_first_phase_priced_by_tiers_bills_them_from_the_start() {
    use meteroid_domain::price_components::TierRow;
    use meteroid_domain::prices::UsageModel;
    use meteroid_domain::subscription_phases::{PhaseComponent, PhaseTerms};
    let env = test_env().await;
    let tier = |first_unit, rate| TierRow {
        first_unit,
        rate,
        flat_fee: None,
        flat_cap: None,
    };
    let tiered = |first: Decimal, then: Decimal| PriceInput {
        cadence: Monthly,
        currency: "EUR".to_string(),
        pricing: Pricing::Usage(UsagePricingModel::Tiered {
            tiers: vec![tier(0, first), tier(1000, then)],
            block_size: None,
        }),
        credit_unit: None,
    };
    let version = draft_version(&env).await;
    let bandwidth = env
        .store()
        .create_price_component_with_prices(
            PriceComponentNew {
                name: "Bandwidth".to_string(),
                product_id: Some(PRODUCT_BANDWIDTH_ID),
                plan_version_id: version,
                fee_structure: Some(FeeStructure::Usage {
                    metric_id: METRIC_BANDWIDTH,
                    model: UsageModel::Tiered,
                }),
            },
            vec![tiered(dec!(0.02), dec!(0.01))],
            TENANT_ID,
        )
        .await
        .expect("a tiered usage charge")
        .id;
    set_draft(&env, version, false).await;
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            version,
            vec![
                meteroid_domain::trial_offers::PlanPhaseTemplate {
                    offset_months: 0,
                    label: None,
                    terms: PhaseTerms {
                        components: vec![PhaseComponent {
                            plan_component: Some(bandwidth),
                            price_entry: Some(PriceEntry::New(tiered(dec!(0.01), dec!(0.005)))),
                            ..Default::default()
                        }],
                        ..PhaseTerms::default()
                    },
                },
                template_phase(3, bandwidth, Decimal::ZERO, Some(Decimal::ONE)),
            ],
        )
        .await
        .expect("tiers of its own");
    let sub = subscribe(&env, CUST_UBER_ID, version, None, None, None)
        .await
        .expect("subscribed");
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub)
        .await
        .expect("details");
    match &details
        .price_components
        .iter()
        .find(|c| c.name == "Bandwidth")
        .expect("the usage fee")
        .fee
    {
        SubscriptionFee::Usage {
            model: UsagePricingModel::Tiered { tiers, .. },
            ..
        } => assert_eq!(
            tiers.iter().map(|t| t.rate).collect::<Vec<_>>(),
            vec![dec!(0.01), dec!(0.005)],
            "the first phase's tiers from the start"
        ),
        other => panic!("a tiered usage fee, got {other:?}"),
    }
}
