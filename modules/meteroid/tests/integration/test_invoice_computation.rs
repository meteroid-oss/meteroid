use crate::data::ids::*;
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use chrono::NaiveDate;
use common_domain::country::CountryCode;
use meteroid_domain::coupons::{CouponDiscount, CouponNew};
use meteroid_domain::enums::FeeTypeEnum;
use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::subscription_components::{CreateSubscriptionComponents, ExtraComponent};
use meteroid_domain::subscription_coupons::CreateSubscriptionCoupon;
use meteroid_domain::{
    CreateSubscription, CreateSubscriptionCoupons, CustomerTaxRate, InvoicingEntityPatch,
    SubscriptionActivationCondition, SubscriptionNew,
};
use meteroid_store::Services;
use meteroid_store::clients::usage::MockUsageClient;
use meteroid_store::repositories::SubscriptionInterface;
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;
use meteroid_store::store::PgConn;
use meteroid_testkit::mailer::MockMailerService;
use rust_decimal_macros::dec;
use serde_json::json;
use std::str::FromStr;
use std::sync::Arc;

#[tokio::test]
async fn test_compute_invoice_scenarios() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;

    let mock_mailer = Arc::new(MockMailerService::new());
    let setup = meteroid_it::container::start_meteroid_with_clients(
        postgres_connection_string,
        SeedLevel::PLANS,
        Arc::new(MockUsageClient::noop()),
        mock_mailer.clone(),
    )
    .await;

    let services = setup.services.clone();
    let store = setup.store.clone();
    let mut conn = setup.store.pool.get().await.unwrap();

    test_compute_invoice_basic(&services, &store, &mut conn).await;
    test_compute_invoice_with_eu_vat(&services, &store, &mut conn).await;
    test_compute_invoice_with_reverse_charge(&services, &store, &mut conn).await;
    test_compute_invoice_with_manual_tax_and_coupon(&services, &store, &mut conn).await;
    test_compute_invoice_with_tax_category_custom_tax(&services, &store, &mut conn).await;
    test_compute_invoice_rounds_vat_once_over_the_invoice(&services, &store, &mut conn).await;
}

async fn test_compute_invoice_basic(
    services: &Services,
    store: &meteroid_store::Store,
    conn: &mut PgConn,
) {
    let subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id: CUST_UBER_ID,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: None,
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;

    let subscription_details = renewal_details(store, conn, subscription_id).await;

    let invoice_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let result = services
        .compute_period_invoice(&invoice_date, &subscription_details)
        .await
        .unwrap();

    assert_eq!(
        result.subtotal, 3500,
        "Subtotal should be the full price component price"
    );
    assert_eq!(
        result.tax_amount, 0,
        "Tax amount should be zero for no tax scenario"
    );
    assert_eq!(
        result.total, result.subtotal,
        "Total should be equal to subtotal"
    );
    assert_eq!(
        result.invoice_lines.len(),
        1,
        "Should have one invoice line"
    );
    assert_eq!(
        result.tax_breakdown.len(),
        0,
        "Should have no tax breakdown"
    );

    assert_eq!(
        result.total,
        result.subtotal + result.tax_amount - result.discount + result.applied_credits.abs(),
        "Total calculation should be consistent"
    );
}

/// The period invoice under the EU VAT tax resolver (France B2B scenario)
async fn test_compute_invoice_with_eu_vat(
    services: &Services,
    store: &meteroid_store::Store,
    conn: &mut PgConn,
) {
    store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                tax_resolver: Some(meteroid_domain::enums::TaxResolverEnum::MeteroidEuVat),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .unwrap();

    let french_customer_id = create_french_b2b_customer(services, conn).await;

    let subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id: french_customer_id,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: None,
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;

    let subscription_details = renewal_details(store, conn, subscription_id).await;

    let invoice_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let result = services
        .compute_period_invoice(&invoice_date, &subscription_details)
        .await
        .unwrap();

    // we expect a subtotal of 3500, and a 20% tax rate
    assert_eq!(
        result.subtotal, 3500,
        "Subtotal should be 3500 cents for LeetCode plan"
    );
    assert_eq!(
        result.tax_breakdown,
        vec![meteroid_domain::TaxBreakdownItem {
            name: "VAT".to_string(),
            tax_rate: dec!(0.2),
            taxable_amount: 3500,
            tax_amount: 700,
            exemption_type: None,
            exemption_reason: None,
            tax_reference: None,
            overridden: false,
            supply_basis: None,
            // The engine records what kind of tax the rate is, so the renderer can
            // word the breakdown row in the document's own language.
            tax_kind: Some(meteroid_domain::TaxKind::Vat),
            prepaid_credit: false,
        }],
        "Tax breakdown should contain VAT at 20%"
    );

    assert_eq!(
        result.tax_amount, 700,
        "Tax amount should be 700 cents (20% of 3500)"
    );
    assert_eq!(
        result.total, 4200,
        "Total should be 4200 cents (3500 + 700 tax)"
    );
}

async fn create_french_b2b_customer(
    _services: &Services,
    conn: &mut PgConn,
) -> common_domain::ids::CustomerId {
    use diesel_models::customers::CustomerRowNew;
    use meteroid_domain::Address;

    let customer_id =
        common_domain::ids::CustomerId::from_proto(uuid::Uuid::new_v4().to_string()).unwrap();

    let french_address = Address {
        line1: Some("123 Avenue des Champs-Élysées".to_string()),
        line2: None,
        city: Some("Paris".to_string()),
        country: Some(CountryCode::from_str("FR").expect("failed to parse country code")),
        state: Some("Île-de-France".to_string()),
        zip_code: Some("75008".to_string()),
    };

    let customer_row = CustomerRowNew {
        timezone: common_domain::timezone::Timezone::UTC,
        id: customer_id,
        name: "French Business Customer SAS".to_string(),
        created_at: Some(chrono::Utc::now().naive_utc()),
        tenant_id: TENANT_ID,
        alias: None,
        currency: Some("EUR".to_string()),
        invoicing_entity_id: INVOICING_ENTITY_ID,
        billing_address: Some(serde_json::to_value(&french_address).unwrap()),
        shipping_address: None,
        billing_email: None,
        current_payment_method_id: None,
        vat_number: Some("FR12345678901".to_string()),
        legal_number: None,
        buyer_reference: None,
        electronic_address_scheme: None,
        electronic_address: None,
        custom_taxes: json!([]),
        invoicing_emails: vec![],
        phone: None,
        tax_status: diesel_models::enums::CustomerTaxStatusEnum::Taxable,
        exemption_reason: None,
        vat_number_format_valid: true,
        connected_account_id: None,
        vat_number_validation_status: None,
        custom_properties: serde_json::Value::Null,
        preferred_locales: vec![],
        customer_type: diesel_models::enums::CustomerTypeEnum::Company,
        first_name: None,
        last_name: None,
    };

    customer_row.insert(conn).await.unwrap();

    customer_id
}

/// The period invoice under EU B2B cross-border VAT (FR to DE)
async fn test_compute_invoice_with_reverse_charge(
    services: &Services,
    store: &meteroid_store::Store,
    conn: &mut PgConn,
) {
    store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                tax_resolver: Some(meteroid_domain::enums::TaxResolverEnum::MeteroidEuVat),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .unwrap();

    let german_customer_id = create_german_b2b_customer(services, conn).await;

    let subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id: german_customer_id,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: None,
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;

    let subscription_details = renewal_details(store, conn, subscription_id).await;

    let invoice_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let result = services
        .compute_period_invoice(&invoice_date, &subscription_details)
        .await
        .unwrap();

    assert_eq!(
        result.subtotal, 3500,
        "Subtotal should be 3500 cents for LeetCode plan"
    );

    // Reverse charge scenario - German B2B customer is responsible for VAT
    assert_eq!(
        result.total, 3500,
        "Total should equal subtotal for reverse charge"
    );
    assert_eq!(
        result.tax_breakdown.len(),
        1,
        "Should have exactly one tax breakdown item for reverse charge"
    );

    assert_eq!(
        result.tax_breakdown[0].exemption_type,
        Some(meteroid_domain::TaxExemptionType::ReverseCharge),
        "Tax breakdown should have ReverseCharge exemption type"
    );
    assert_eq!(
        result.tax_breakdown[0].tax_amount, 0,
        "Tax amount should be 0 for reverse charge"
    );
    assert_eq!(
        result.tax_breakdown[0].taxable_amount, 3500,
        "Taxable amount should be 3500"
    );
}

async fn test_compute_invoice_with_manual_tax_and_coupon(
    services: &Services,
    store: &meteroid_store::Store,
    conn: &mut PgConn,
) {
    store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                tax_resolver: Some(meteroid_domain::enums::TaxResolverEnum::Manual),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .unwrap();

    let custom_tax_customer_id = create_customer_with_custom_tax_rate(services, conn).await;

    let coupon_id = create_test_coupon(services, store, "TEST10").await;

    let subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id: custom_tax_customer_id,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(CreateSubscriptionCoupons {
                    coupons: vec![CreateSubscriptionCoupon { coupon_id }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;

    let subscription_details = renewal_details(store, conn, subscription_id).await;

    let invoice_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let result = services
        .compute_period_invoice(&invoice_date, &subscription_details)
        .await
        .unwrap();

    assert_eq!(
        result.subtotal, 3500,
        "Subtotal should be 3500 cents before discount"
    );

    assert_eq!(
        result.discount, 350,
        "Discount should be 350 cents (10% of 3500)"
    );

    let taxable_amount = result.subtotal - result.discount;
    let expected_tax = (taxable_amount as f64 * 0.0825).round() as i64;
    assert_eq!(
        result.tax_amount, expected_tax,
        "Tax amount should be {} cents (8.25% of {} taxable amount)",
        expected_tax, taxable_amount
    );

    assert_eq!(
        result.applied_coupons[0].value, 350,
        "Applied coupon value should be 350 cents"
    );

    assert_eq!(
        result.applied_coupons[0].code, "TEST10",
        "Applied coupon code should be TEST10"
    );

    let expected_total =
        result.subtotal - result.discount + result.tax_amount + result.applied_credits;
    assert_eq!(
        result.total, expected_total,
        "Total calculation should be consistent with manual tax and coupon"
    );

    // The same subscription, sold tax-included: the customer pays the quoted 35.00 less
    // the coupon's 10% — 31.50 to the cent — and the 8.25% is carved out of that instead
    // of being added to it.
    set_leetcode_tax_inclusive(conn, true).await;
    let inclusive_coupon_id = create_test_coupon(services, store, "TEST10INC").await;
    let inclusive_subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id: custom_tax_customer_id,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: Some(CreateSubscriptionCoupons {
                    coupons: vec![CreateSubscriptionCoupon {
                        coupon_id: inclusive_coupon_id,
                    }],
                }),
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;
    set_leetcode_tax_inclusive(conn, false).await;
    let inclusive_details = renewal_details(store, conn, inclusive_subscription_id).await;
    assert!(inclusive_details.subscription.tax_inclusive);
    let inclusive = services
        .compute_period_invoice(&invoice_date, &inclusive_details)
        .await
        .unwrap();

    assert_eq!(
        inclusive.total, 3150,
        "Total is the quoted price after the coupon"
    );
    // 31.50 * 0.0825 / 1.0825 = 2.4007
    assert_eq!(
        inclusive.tax_amount, 240,
        "Tax is carved out of the quoted price"
    );
    assert_eq!(
        inclusive.subtotal - inclusive.discount + inclusive.tax_amount,
        inclusive.total,
        "The invoice still reads net: subtotal - discount + tax = total"
    );
    assert_eq!(
        inclusive.subtotal - inclusive.discount,
        2910,
        "Net of tax and discount"
    );
    assert!(
        inclusive.subtotal < result.subtotal,
        "The stored subtotal is net of the tax the quoted price contained"
    );
    assert_eq!(
        inclusive.applied_coupons[0].value, inclusive.discount,
        "The coupon row is restated net, in step with the discount"
    );
    assert_eq!(
        inclusive.applied_coupons[0].consumed_value(),
        350,
        "The coupon is drawn down by what it took off the quoted price"
    );
    for line in &inclusive.invoice_lines {
        let quote = line
            .tax_inclusive_quote
            .as_ref()
            .expect("A netted line keeps the figures it was quoted in");
        assert!(quote.amount_subtotal > line.amount_subtotal);
        assert_eq!(line.amount_total, line.taxable_amount + line.tax_amount);
    }
    assert_eq!(
        inclusive
            .invoice_lines
            .iter()
            .map(|line| line.amount_total)
            .sum::<i64>(),
        inclusive.total,
        "Lines add up to the quoted total"
    );
}

/// A rate is rounded once over the invoice's whole taxable base. Lines that would each
/// round down on their own must not shave a cent off the VAT the customer checks by
/// applying the rate to the subtotal.
async fn test_compute_invoice_rounds_vat_once_over_the_invoice(
    services: &Services,
    store: &meteroid_store::Store,
    conn: &mut PgConn,
) {
    store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                tax_resolver: Some(meteroid_domain::enums::TaxResolverEnum::MeteroidEuVat),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .unwrap();

    let customer_id = create_french_b2b_customer(services, conn).await;

    // The plan's own component is dropped so the invoice is exactly two lines whose VAT
    // at 20% ends in .4 of a cent (3.024 and 2.034): rounded per line they would bill
    // 5.05 instead of the 5.06 owed on the 25.29 base.
    let subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: Some(CreateSubscriptionComponents {
                    parameterized_components: vec![],
                    overridden_components: vec![],
                    extra_components: vec![
                        extra_eur_rate_component("VAT split A", 1512),
                        extra_eur_rate_component("VAT split B", 1017),
                    ],
                    remove_components: vec![COMP_LEETCODE_RATE_ID],
                }),
                add_ons: None,
                coupons: None,
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;

    let subscription_details = renewal_details(store, conn, subscription_id).await;

    let invoice_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let result = services
        .compute_period_invoice(&invoice_date, &subscription_details)
        .await
        .unwrap();

    assert_eq!(
        result.invoice_lines.len(),
        2,
        "only the two extra components bill"
    );
    assert_eq!(result.subtotal, 2529);
    assert_eq!(
        result.tax_amount, 506,
        "VAT is 20% of the subtotal rounded once (505.8), not the sum of per-line roundings (505)"
    );
    assert_eq!(result.total, 3035);

    assert_eq!(
        result
            .invoice_lines
            .iter()
            .map(|line| line.tax_amount)
            .sum::<i64>(),
        result.tax_amount,
        "line tax amounts must add up to the invoice VAT"
    );
    assert_eq!(
        result
            .invoice_lines
            .iter()
            .map(|line| line.amount_total)
            .sum::<i64>(),
        result.total,
        "line totals must add up to the invoice total"
    );

    assert_eq!(result.tax_breakdown.len(), 1);
    assert_eq!(result.tax_breakdown[0].taxable_amount, 2529);
    assert_eq!(
        result.tax_breakdown[0].tax_amount, 506,
        "the breakdown must match the invoice VAT"
    );
    assert_eq!(result.tax_breakdown[0].tax_rate, dec!(0.2));
}

/// The stored subscription as the renewal opening its second period leaves it, before that
/// renewal's draft is written.
async fn renewal_details(
    store: &meteroid_store::Store,
    conn: &mut PgConn,
    subscription_id: common_domain::ids::SubscriptionId,
) -> meteroid_domain::SubscriptionDetails {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query(
        "UPDATE subscription SET current_period_start = $1, current_period_end = $2 WHERE id = $3",
    )
    .bind::<diesel::sql_types::Date, _>(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap())
    .bind::<diesel::sql_types::Date, _>(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
    .bind::<diesel::sql_types::Uuid, _>(*subscription_id)
    .execute(conn)
    .await
    .unwrap();
    store
        .get_subscription_details_with_conn(conn, TENANT_ID, subscription_id)
        .await
        .unwrap()
}

/// Whether the LeetCode plan quotes its prices tax-included, for the subscriptions created next.
async fn set_leetcode_tax_inclusive(conn: &mut PgConn, tax_inclusive: bool) {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query("UPDATE plan_version SET tax_inclusive = $1 WHERE id = $2")
        .bind::<diesel::sql_types::Bool, _>(tax_inclusive)
        .bind::<diesel::sql_types::Uuid, _>(*PLAN_VERSION_1_LEETCODE_ID)
        .execute(conn)
        .await
        .unwrap();
}

/// An ad-hoc monthly EUR rate component, so a test can pick the exact line amounts.
fn extra_eur_rate_component(name: &str, rate_cents: i64) -> ExtraComponent {
    ExtraComponent {
        name: name.to_string(),
        product_ref: ProductRef::New {
            name: format!("{name} Product"),
            fee_type: FeeTypeEnum::Rate,
            fee_structure: FeeStructure::Rate {},
        },
        price_entry: PriceEntry::New(PriceInput {
            cadence: meteroid_domain::enums::BillingPeriodEnum::Monthly,
            currency: "EUR".to_string(),
            pricing: Pricing::Rate {
                rate: rust_decimal::Decimal::new(rate_cents, 2),
            },
            credit_unit: None,
        }),
        fee_structure: None,
    }
}

async fn create_german_b2b_customer(
    _services: &Services,
    conn: &mut PgConn,
) -> common_domain::ids::CustomerId {
    use diesel_models::customers::CustomerRowNew;
    use meteroid_domain::Address;

    let customer_id =
        common_domain::ids::CustomerId::from_proto(uuid::Uuid::new_v4().to_string()).unwrap();

    let german_address = Address {
        line1: Some("Unter den Linden 1".to_string()),
        line2: None,
        city: Some("Berlin".to_string()),
        country: Some(CountryCode::from_str("DE").expect("failed to parse country code")),
        state: Some("Berlin".to_string()),
        zip_code: Some("10117".to_string()),
    };

    let customer_row = CustomerRowNew {
        timezone: common_domain::timezone::Timezone::UTC,
        id: customer_id,
        name: "German Business Customer GmbH".to_string(),
        created_at: Some(chrono::Utc::now().naive_utc()),
        tenant_id: TENANT_ID,
        alias: None,
        currency: Some("EUR".to_string()),
        invoicing_entity_id: INVOICING_ENTITY_ID,
        billing_address: Some(serde_json::to_value(&german_address).unwrap()),
        shipping_address: None,
        billing_email: None,
        current_payment_method_id: None,
        vat_number: Some("DE123456789".to_string()),
        legal_number: None,
        buyer_reference: None,
        electronic_address_scheme: None,
        electronic_address: None,
        custom_taxes: json!([]),
        invoicing_emails: vec![],
        phone: None,
        tax_status: diesel_models::enums::CustomerTaxStatusEnum::Taxable,
        exemption_reason: None,
        vat_number_format_valid: true,
        connected_account_id: None,
        vat_number_validation_status: None,
        custom_properties: serde_json::Value::Null,
        preferred_locales: vec![],
        customer_type: diesel_models::enums::CustomerTypeEnum::Company,
        first_name: None,
        last_name: None,
    };

    customer_row.insert(conn).await.unwrap();

    customer_id
}

async fn create_customer_with_custom_tax_rate(
    _services: &Services,
    conn: &mut PgConn,
) -> common_domain::ids::CustomerId {
    use diesel_models::customers::CustomerRowNew;
    use meteroid_domain::Address;

    let customer_id =
        common_domain::ids::CustomerId::from_proto(uuid::Uuid::new_v4().to_string()).unwrap();

    let address = Address {
        line1: Some("123 Main Street".to_string()),
        line2: None,
        city: Some("New York".to_string()),
        country: Some(CountryCode::from_str("US").expect("failed to parse country code")),
        state: Some("NY".to_string()),
        zip_code: Some("10001".to_string()),
    };

    let customer_row = CustomerRowNew {
        timezone: common_domain::timezone::Timezone::UTC,
        id: customer_id,
        name: "US Customer with Custom Tax".to_string(),
        created_at: Some(chrono::Utc::now().naive_utc()),
        tenant_id: TENANT_ID,
        alias: None,
        // The plan's currency: a customer is sold only in its own.
        currency: Some("EUR".to_string()),
        invoicing_entity_id: INVOICING_ENTITY_ID,
        billing_address: Some(serde_json::to_value(&address).unwrap()),
        shipping_address: None,
        billing_email: None,
        current_payment_method_id: None,
        vat_number: None,
        legal_number: None,
        buyer_reference: None,
        electronic_address_scheme: None,
        electronic_address: None,
        custom_taxes: serde_json::to_value(vec![CustomerTaxRate {
            tax_code: "custom".to_string(),
            name: "Custom Tax".to_string(),
            rate: dec!(0.0825),
        }])
        .unwrap(),
        invoicing_emails: vec![],
        phone: None,
        tax_status: diesel_models::enums::CustomerTaxStatusEnum::Taxable,
        exemption_reason: None,
        vat_number_format_valid: false,
        connected_account_id: None,
        vat_number_validation_status: None,
        custom_properties: serde_json::Value::Null,
        preferred_locales: vec![],
        customer_type: diesel_models::enums::CustomerTypeEnum::Company,
        first_name: None,
        last_name: None,
    };

    customer_row.insert(conn).await.unwrap();

    customer_id
}

async fn create_test_coupon(
    _services: &Services,
    store: &meteroid_store::Store,
    code: &str,
) -> common_domain::ids::CouponId {
    let coupon_new = CouponNew {
        code: code.to_string(),
        description: "Test 10% discount".to_string(),
        tenant_id: TENANT_ID,
        terms: CouponDiscount::Percentage(dec!(10)).into(),
        expires_at: None,
        redemption_limit: None,
        recurring_value: None,
        reusable: false,
        plan_ids: vec![],
    };

    store
        .create_coupon(common_domain::actor::Actor::System, coupon_new)
        .await
        .unwrap()
        .id
}

/// A custom tax attached to a tax category applies to every line whose product
/// carries that category — no per-product wiring.
async fn test_compute_invoice_with_tax_category_custom_tax(
    services: &Services,
    store: &meteroid_store::Store,
    conn: &mut PgConn,
) {
    use meteroid_domain::PaginationRequest;
    use meteroid_domain::accounting::{TaxRateNew, TaxRateRule};
    use meteroid_store::repositories::accounting::AccountingInterface;
    use meteroid_store::repositories::products::{ProductInterface, ProductUpdate};
    use meteroid_store::repositories::tax_categories::TaxCategoryInterface;

    store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                tax_resolver: Some(meteroid_domain::enums::TaxResolverEnum::Manual),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .unwrap();

    let digital_services = store
        .list_tax_categories(TENANT_ID)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.key == "digital_services")
        .expect("built-in digital_services category should be seeded");

    let products = store
        .list_products(
            TENANT_ID,
            None,
            false,
            PaginationRequest {
                per_page: Some(100),
                page: 0,
                exact_total: false,
            },
            None,
        )
        .await
        .unwrap();

    for product in products.items {
        store
            .update_product(
                common_domain::actor::Actor::System,
                ProductUpdate {
                    id: product.id,
                    tenant_id: TENANT_ID,
                    name: None,
                    description: None,
                    tax_category_id: Some(Some(digital_services.id)),
                    icon: None,
                    color: None,
                },
            )
            .await
            .unwrap();
    }

    // 10% (rates are fractions) for the invoicing entity's country (FR),
    // targeting the Digital services category.
    store
        .insert_custom_tax(
            TENANT_ID,
            TaxRateNew {
                invoicing_entity_id: INVOICING_ENTITY_ID,
                name: "Digital services France".to_string(),
                tax_code: "DIGITAL_SERVICES_FR".to_string(),
                tax_category_id: Some(digital_services.id),
                rules: vec![TaxRateRule {
                    country: Some(CountryCode::from_str("FR").unwrap()),
                    region: None,
                    rate: dec!(0.10),
                }],
            },
        )
        .await
        .unwrap();

    let customer_id = create_french_b2b_customer(services, conn).await;

    let subscription_id = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()),
                    activation_condition: SubscriptionActivationCondition::OnStart,
                    offer: Default::default(),
                    trial: Default::default(),
                    billing_day_anchor: None,
                    payment_methods_config: None,
                    auto_advance_invoices: true,
                    charge_automatically: false,
                    purchase_order: None,
                    backdate_invoices: false,
                    skip_checkout_session: false,
                    skip_past_invoices: false,
                    resource_id: None,
                    custom_properties: serde_json::Value::Null,
                    external_id: None,
                },
                price_components: None,
                add_ons: None,
                coupons: None,
                entitlements: vec![],
                minimum_override: None,
                drop_minimum: false,
                phases: None,
                term: Default::default(),
            },
            TENANT_ID,
        )
        .await
        .unwrap()
        .id;

    let subscription_details = renewal_details(store, conn, subscription_id).await;

    let invoice_date = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();
    let result = services
        .compute_period_invoice(&invoice_date, &subscription_details)
        .await
        .unwrap();

    let expected_tax = (result.subtotal as f64 * 0.10).round() as i64;
    assert_eq!(
        result.tax_amount, expected_tax,
        "The category's custom tax (10%) should apply to every line"
    );
    assert_eq!(
        result.tax_breakdown.len(),
        1,
        "The category tax should produce a single breakdown entry"
    );
    assert_eq!(result.tax_breakdown[0].name, "Digital services France");
}
