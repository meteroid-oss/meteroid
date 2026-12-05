//! A plan that bills nothing has no currency (ADR-0028): sign-up, the plan list, the portal and
//! quotes offer it in every currency, and it fixes no customer's.
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerId, PlanId, PlanVersionId, PriceComponentId, PriceId};
use common_domain::ids::{QuoteId, SubscriptionId};
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper};
use diesel_models::customers::CustomerRow;
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use diesel_models::run::RunQueryDsl;
use diesel_models::subscriptions::SubscriptionRow;
use meteroid_domain::enums::{CustomerType, QuoteStatusEnum};
use meteroid_domain::product_family_journeys::ProductFamilyJourney;
use meteroid_domain::quotes::{QuoteNew, RecipientDetails};
use meteroid_domain::subscription_components::CreateSubscriptionComponents;
use meteroid_domain::{
    CustomerNew, CustomerTaxStatus, PaginationRequest, PlanFilters, SubscriptionActivationCondition,
};
use meteroid_store::repositories::quotes::QuotesInterface;
use meteroid_store::repositories::{
    CustomersInterface, PlansInterface, ProductFamilyJourneysInterface,
};
use meteroid_store::services::quote_lines::QuoteLinesAsked;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use super::currency_portal::{list, monthly_subscription, portal_choices, rate};
use super::portal_plan_change::rank;
use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{TestEnv, test_env};

/// A typed Free plan of an included product whose column says USD.
async fn typed_free(env: &TestEnv, name: &'static str) -> (PlanId, PlanVersionId) {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    PlanSeed::new(plan, name, version)
        .free()
        .currency("USD")
        .components(vec![SeedComp::included(
            PriceComponentId::new(),
            "Seats",
            PRODUCT_SEATS_ID,
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a typed Free plan");
    (plan, version)
}

/// A Standard plan whose platform fee is priced at zero, in USD only.
async fn zero_in_usd(env: &TestEnv, name: &'static str) -> (PlanId, PlanVersionId) {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    PlanSeed::new(plan, name, version)
        .currency("USD")
        .components(vec![
            SeedComp::rate(
                PriceComponentId::new(),
                "Platform",
                PRODUCT_PLATFORM_FEE_ID,
                PriceId::new(),
                DieselBillingPeriodEnum::Monthly,
                Decimal::ZERO,
            ),
            SeedComp::included(PriceComponentId::new(), "Seats", PRODUCT_SEATS_ID),
        ])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan priced at zero in USD");
    (plan, version)
}

async fn signup_plan(env: &TestEnv, plan: PlanId) {
    env.store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                product_family_id: PRODUCT_FAMILY_ID,
                signup_plan_id: Some(plan),
                signup_option: None,
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
        .expect("the sign-up plan");
}

fn customer_new(alias: &str, currency: Option<&str>) -> CustomerNew {
    CustomerNew {
        name: alias.to_string(),
        alias: Some(alias.to_string()),
        billing_email: Some(format!("{alias}@example.com")),
        invoicing_emails: vec![],
        phone: None,
        currency: currency.map(str::to_owned),
        billing_address: None,
        shipping_address: None,
        invoicing_entity_id: None,
        force_created_date: None,
        vat_number: None,
        legal_number: None,
        buyer_reference: None,
        electronic_address: None,
        custom_taxes: vec![],
        tax_status: CustomerTaxStatus::Taxable,
        exemption_reason: None,
        connected_account_id: None,
        custom_properties: serde_json::json!({}),
        preferred_locales: vec![],
        customer_type: CustomerType::Company,
        first_name: None,
        last_name: None,
    }
}

async fn customer(env: &TestEnv, alias: &str, currency: Option<&str>) -> CustomerId {
    env.store()
        .insert_customer(Actor::System, customer_new(alias, currency), TENANT_ID)
        .await
        .expect("a customer")
        .id
}

/// Created through sign-up, as the dashboard and API v1 create a customer asking for it.
async fn signed_up(env: &TestEnv, alias: &str, currency: Option<&str>) -> CustomerId {
    let offer = env
        .services()
        .signup_offer_for(TENANT_ID, Some(PRODUCT_FAMILY_ID), currency, &[])
        .await
        .expect("the sign-up offer");
    env.services()
        .create_customer_on_signup(
            Actor::System,
            TENANT_ID,
            customer_new(alias, currency),
            offer,
            None,
        )
        .await
        .expect("the customer, subscribed")
        .id
}

async fn currency_of(env: &TestEnv, customer_id: CustomerId) -> Option<String> {
    CustomerRow::find_by_id(&mut env.conn().await, &customer_id, &TENANT_ID)
        .await
        .expect("the customer")
        .currency
}

async fn subscriptions_of(env: &TestEnv, customer_id: CustomerId) -> Vec<SubscriptionRow> {
    use diesel_models::schema::subscription::dsl as s;
    s::subscription
        .filter(s::tenant_id.eq(TENANT_ID))
        .filter(s::customer_id.eq(customer_id))
        .select(SubscriptionRow::as_select())
        .load(&mut env.conn().await)
        .await
        .expect("the customer's subscriptions")
}

/// The founder's journey: a customer billed in EUR signs up to a free plan whose column says USD,
/// typed Free or priced at zero in USD only. Created and subscribed in EUR, provisional: billing
/// nothing, the subscription fixes no currency.
#[rstest]
#[case::typed_free(true)]
#[case::priced_at_zero_in_usd(false)]
#[tokio::test]
async fn a_customer_in_eur_signs_up_to_a_free_plan_whose_column_says_usd(#[case] typed: bool) {
    let env = test_env().await;
    let (plan, version) = if typed {
        typed_free(&env, "Free").await
    } else {
        zero_in_usd(&env, "Hobby").await
    };
    signup_plan(&env, plan).await;

    let customer_id = signed_up(&env, "signup-eur", Some("EUR")).await;

    let subscriptions = subscriptions_of(&env, customer_id).await;
    assert_eq!(subscriptions.len(), 1, "subscribed with the customer");
    assert_eq!(subscriptions[0].plan_version_id, version);
    assert_eq!(subscriptions[0].currency, "EUR", "the customer's currency");
    assert!(subscriptions[0].currency_provisional);
    assert_eq!(currency_of(&env, customer_id).await.as_deref(), Some("EUR"));
    assert!(
        env.get_invoices(subscriptions[0].id).await.is_empty(),
        "a free plan opens no invoice"
    );
}

/// A customer without a currency signs up to a free plan: subscribed provisionally in the
/// tenant's currency, its own still unset.
#[tokio::test]
async fn a_customer_without_a_currency_signs_up_provisionally() {
    let env = test_env().await;
    let (plan, _) = typed_free(&env, "Free").await;
    signup_plan(&env, plan).await;

    let customer_id = signed_up(&env, "signup-none", None).await;

    let subscriptions = subscriptions_of(&env, customer_id).await;
    assert_eq!(subscriptions.len(), 1);
    assert_eq!(
        subscriptions[0].currency, "EUR",
        "the tenant's, not the plan's USD"
    );
    assert!(subscriptions[0].currency_provisional);
    assert_eq!(currency_of(&env, customer_id).await, None, "still unset");
}

/// The plan list filtered by EUR keeps a free plan whose column says USD, typed Free or priced at
/// zero in USD only; a plan priced in USD alone is left out.
#[tokio::test]
async fn the_plan_list_in_eur_keeps_free_plans_of_any_currency() {
    let env = test_env().await;
    let (free, _) = typed_free(&env, "Free").await;
    let (hobby, _) = zero_in_usd(&env, "Hobby").await;
    let dollars = PlanId::new();
    PlanSeed::new(dollars, "Dollars", PlanVersionId::new())
        .currency("USD")
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(10),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan priced in USD");

    // By id: the seeded catalog has a Free plan of its own, in EUR.
    let listed: Vec<PlanId> = env
        .store()
        .list_plans(
            TENANT_ID,
            None,
            PlanFilters {
                search: None,
                filter_status: vec![],
                filter_type: vec![],
                filter_currency: Some("EUR".to_string()),
            },
            PaginationRequest {
                per_page: Some(100),
                page: 0,
            },
            None,
        )
        .await
        .expect("the plans")
        .items
        .into_iter()
        .map(|plan| plan.id)
        .filter(|id| [free, hobby, dollars].contains(id))
        .collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(
        listed.contains(&free),
        "the typed Free plan, its column USD"
    );
    assert!(
        listed.contains(&hobby),
        "the plan priced at zero in USD only"
    );
}

/// A customer on a EUR plan is offered a ranked plan priced at zero in USD only: it bills
/// nothing, so it is sold in EUR too. A paid plan priced in USD is not.
#[tokio::test]
async fn the_portal_offers_a_free_plan_to_a_subscription_in_another_currency() {
    let env = test_env().await;
    let pro = super::currency_portal::plan(
        &env,
        "Pro",
        1,
        "EUR",
        vec![rate(
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(20),
        )],
    )
    .await;
    let (free, _) = zero_in_usd(&env, "Hobby").await;
    rank(&env, free, Some(2)).await;
    super::currency_portal::plan(
        &env,
        "Team",
        3,
        "USD",
        vec![rate(
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(50),
        )],
    )
    .await;
    let sub: SubscriptionId = monthly_subscription(&env, pro).await;
    portal_choices(&env, sub, true).await;

    let response = list(&env, sub).await.expect("the plans");
    let names: Vec<&str> = response
        .plans
        .iter()
        .map(|plan| plan.plan_name.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["Pro", "Hobby"],
        "never Team, priced in USD only"
    );
    let hobby = &response.plans[1];
    assert!(!hobby.options.is_empty(), "its option is offered");
    assert!(
        hobby.options.iter().all(|option| option.currency == "EUR"),
        "priced in the subscription's currency"
    );
}

fn quote_new(quote_id: QuoteId, customer_id: CustomerId, version: PlanVersionId) -> QuoteNew {
    QuoteNew {
        id: quote_id,
        status: QuoteStatusEnum::Draft,
        tenant_id: TENANT_ID,
        customer_id,
        plan_version_id: version,
        currency: "EUR".to_string(),
        quote_number: String::new(),
        trial_duration_days: None,
        trial_free: None,
        trial_plan_id: None,
        trial_end_action: Default::default(),
        resource_id: None,
        billing_start_date: Some(chrono::Utc::now().date_naive()),
        billing_end_date: None,
        billing_day_anchor: None,
        activation_condition: SubscriptionActivationCondition::OnStart,
        valid_until: None,
        expires_at: None,
        internal_notes: None,
        cover_image: None,
        overview: None,
        terms_and_services: None,
        net_terms: 0,
        attachments: vec![],
        pdf_document_id: None,
        sharing_key: None,
        recipients: vec![RecipientDetails {
            name: "Buyer".to_string(),
            email: "buyer@example.com".to_string(),
        }],
        auto_advance_invoices: true,
        charge_automatically: false,
        invoice_memo: None,
        create_subscription_on_acceptance: false,
        payment_methods_config: None,
        custom_properties: serde_json::Value::Null,
        entitlements: vec![],
        owner_id: None,
        template_id: None,
        display_options: Default::default(),
        sections: vec![],
        signature_level: Default::default(),
        consent_text: None,
        countersigners: vec![],
        hubspot_deal_id: None,
        max_discount_percent: None,
        allow_questions: true,
        allow_change_requests: true,
        allow_decline: true,
        plan_option: None,
        offer: None,
    }
}

fn no_components() -> CreateSubscriptionComponents {
    CreateSubscriptionComponents {
        parameterized_components: vec![],
        overridden_components: vec![],
        extra_components: vec![],
        remove_components: vec![],
    }
}

/// A quote of a free plan whose column says USD is in its customer's currency, EUR: refused in
/// USD. For a customer without one it is in the tenant's, and converts to a provisional
/// subscription that leaves the customer's currency unset.
#[tokio::test]
async fn a_quote_of_a_free_plan_takes_the_customers_currency() {
    let env = test_env().await;
    let (_, version) = zero_in_usd(&env, "Hobby").await;
    let asked = |customer_id: CustomerId, currency: &str| QuoteLinesAsked {
        plan_version_id: version,
        customer_id,
        currency: currency.to_string(),
        option: None,
        components: Some(no_components()),
        add_ons: None,
        net_terms: None,
    };

    assert_eq!(
        env.services()
            .free_quote_currency(TENANT_ID, CUST_UBER_ID)
            .await
            .expect("the currency"),
        "EUR"
    );
    env.services()
        .resolve_quote_lines(TENANT_ID, QuoteId::new(), asked(CUST_UBER_ID, "EUR"))
        .await
        .expect("quoted in the customer's EUR");
    assert!(
        env.services()
            .resolve_quote_lines(TENANT_ID, QuoteId::new(), asked(CUST_UBER_ID, "USD"))
            .await
            .is_err(),
        "never in the plan's column currency"
    );

    let none = customer(&env, "quote-none", None).await;
    assert_eq!(
        env.services()
            .free_quote_currency(TENANT_ID, none)
            .await
            .expect("the currency"),
        "EUR",
        "the tenant's"
    );
    let quote_id = QuoteId::new();
    env.store()
        .insert_quote_with_details(
            quote_new(quote_id, none, version),
            vec![],
            vec![],
            vec![],
            vec![],
            None,
            None,
            Actor::System,
        )
        .await
        .expect("a draft quote of the free plan");
    env.store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("published");
    env.store()
        .accept_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("accepted");
    env.services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
        .expect("converted");

    let subscriptions = subscriptions_of(&env, none).await;
    assert_eq!(subscriptions.len(), 1);
    assert!(subscriptions[0].currency_provisional, "it bills nothing");
    assert_eq!(subscriptions[0].currency, "EUR");
    assert_eq!(currency_of(&env, none).await, None, "still unset");
}

/// A quote of a free plan written in the tenant's EUR, the customer adopting USD before it is
/// accepted: it converts in USD, the customer's currency as it then stands, provisional.
/// Rules: R-212
#[tokio::test]
async fn a_quote_of_a_free_plan_converts_in_the_currency_adopted_since() {
    use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;

    let env = test_env().await;
    let (_, version) = typed_free(&env, "Free").await;
    let buyer = customer(&env, "quote-adopts", None).await;
    let quote_id = QuoteId::new();
    env.store()
        .insert_quote_with_details(
            quote_new(quote_id, buyer, version),
            vec![],
            vec![],
            vec![],
            vec![],
            None,
            None,
            Actor::System,
        )
        .await
        .expect("a draft quote in EUR");
    env.store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("published");

    env.store()
        .create_customer_credit_wallet(TENANT_ID, buyer, "USD")
        .await
        .expect("the customer adopts USD");
    env.store()
        .accept_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("accepted");
    env.services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
        .expect("converted in the customer's currency");

    let subscriptions = subscriptions_of(&env, buyer).await;
    assert_eq!(subscriptions.len(), 1);
    assert_eq!(subscriptions[0].currency, "USD");
    assert!(subscriptions[0].currency_provisional);
    assert_eq!(currency_of(&env, buyer).await.as_deref(), Some("USD"));
}
