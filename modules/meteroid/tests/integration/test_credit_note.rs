use crate::data::ids::*;
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use chrono::NaiveDate;
use common_domain::country::CountryCode;
use common_domain::ids::{BaseId, CustomerId, PlanVersionId, PriceComponentId};
use common_domain::timezone::UtcDay;
use diesel_models::enums::{PlanStatusEnum, PlanTypeEnum};
use diesel_models::plan_versions::PlanVersionRowNew;
use diesel_models::plans::{PlanRowNew, PlanRowPatch};
use diesel_models::price_components::PriceComponentRowNew;
use diesel_models::products::ProductRowNew;
use meteroid::workers::pgmq::processors::run_once_invoice_orchestration;
use meteroid_domain::coupons::{CouponDiscount, CouponNew};
use meteroid_domain::enums::InvoiceStatusEnum;
use meteroid_domain::payment_terms::PaymentTerms;
use meteroid_domain::subscription_coupons::CreateSubscriptionCoupon;
use meteroid_domain::{
    Address, BillingPeriodEnum, CreateSubscription, CreateSubscriptionCoupons, CustomerTaxRate,
    FeeType, InvoicingEntityPatch, PaginationRequest, SubscriptionActivationCondition,
    SubscriptionNew, TermRate,
};
use meteroid_store::clients::usage::MockUsageClient;
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::credit_notes::{
    CreateCreditNoteParams, CreditLineItem, CreditType,
};
use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;
use meteroid_store::repositories::{CreditNoteInterface, InvoiceInterface};
use meteroid_store::store::PgConn;
use meteroid_testkit::mailer::MockMailerService;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::str::FromStr;
use std::sync::Arc;
use uuid::Uuid;

/// Test credit notes with partial credits, discounts, taxes, and multiple line items
#[tokio::test]
async fn test_credit_note_partial_credits() {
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

    log::info!(">>> Testing partial credit notes with taxes and coupons");

    // 1. Set up manual tax resolver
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

    // 2. Create a plan with 4 price components
    let (plan_version_id, _component_ids) = create_plan_with_4_components(&mut conn).await;

    // 3. Create customer with custom tax rate (10%)
    let customer_id = create_customer_with_tax(&mut conn).await;

    // 4. Create a 10% coupon
    let coupon_id = store
        .create_coupon(
            common_domain::actor::Actor::System,
            CouponNew {
                code: "CREDIT10".to_string(),
                description: "10% discount for credit note test".to_string(),
                tenant_id: TENANT_ID,
                terms: CouponDiscount::Percentage(dec!(10)).into(),
                expires_at: None,
                redemption_limit: None,
                recurring_value: None,
                reusable: false,
                plan_ids: vec![],
            },
        )
        .await
        .unwrap()
        .id;

    // 5. Create subscription with the plan and coupon
    let subscription = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id,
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
        .unwrap();

    // 6. Process billing events to finalize invoice
    services.run_invoice_deadlines().await.unwrap();

    // 7. Get the invoice
    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    assert_eq!(invoices.len(), 1, "Should have one invoice");
    let invoice = &invoices[0].invoice;
    assert_eq!(
        invoice.status,
        InvoiceStatusEnum::Finalized,
        "Invoice should be finalized"
    );

    // Verify invoice has 4 line items
    assert_eq!(
        invoice.line_items.len(),
        4,
        "Invoice should have 4 line items"
    );

    log::info!(
        "Invoice: subtotal={}, discount={}, tax={}, total={}",
        invoice.subtotal,
        invoice.discount,
        invoice.tax_amount,
        invoice.total
    );

    // Calculate expected values:
    // Subtotal: 1000 + 2000 + 3000 + 4000 = 10000 cents
    // Discount: 10% = 1000 cents
    // Taxable: 9000 cents
    // Tax: 10% of 9000 = 900 cents
    // Total: 9000 + 900 = 9900 cents
    assert_eq!(invoice.subtotal, 10000, "Subtotal should be 10000 cents");
    assert_eq!(
        invoice.discount, 1000,
        "Discount should be 1000 cents (10%)"
    );
    assert_eq!(
        invoice.tax_amount, 900,
        "Tax should be 900 cents (10% of 9000)"
    );
    assert_eq!(invoice.total, 9900, "Total should be 9900 cents");

    // Get line item local_ids for credit notes
    let line_ids: Vec<String> = invoice
        .line_items
        .iter()
        .map(|l| l.local_id.clone())
        .collect();

    log::info!("Line items:");
    for line in &invoice.line_items {
        log::info!(
            "  {}: subtotal={}, taxable={}, tax={}, total={}",
            line.local_id,
            line.amount_subtotal,
            line.taxable_amount,
            line.tax_amount,
            line.amount_total
        );
    }

    // CreditToBalance credit notes requires a paid invoice.
    mark_invoice_paid_and_settle(&services, &store, invoice).await;

    // 8. Create first partial credit note for lines 0 and 1
    let credit_note_1 = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![
                    CreditLineItem::Line {
                        local_id: line_ids[0].clone(),
                        quantity: dec!(1),
                    },
                    CreditLineItem::Line {
                        local_id: line_ids[1].clone(),
                        quantity: dec!(1),
                    },
                ],
                reason: Some("Partial refund - first batch".to_string()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    log::info!(
        "Credit Note 1: subtotal={}, tax={}, total={}, credited={}",
        credit_note_1.subtotal,
        credit_note_1.tax_amount,
        credit_note_1.total,
        credit_note_1.credited_amount_cents
    );

    // Verify credit note 1 totals
    // Lines 0 and 1: subtotal = 1000 + 2000 = 3000
    // Their share of discount: 10% of 3000 = 300
    // Taxable: 2700
    // Tax: 10% of 2700 = 270
    // Total: 2700 + 270 = 2970
    assert_eq!(
        credit_note_1.subtotal, -3000,
        "Credit note 1 subtotal should be -3000"
    );
    assert_eq!(
        credit_note_1.tax_amount, -270,
        "Credit note 1 tax should be -270 (10% of 2700 taxable)"
    );
    assert_eq!(
        credit_note_1.total, -2970,
        "Credit note 1 total should be -2970"
    );
    assert_eq!(
        credit_note_1.credited_amount_cents, 2970,
        "Credit note 1 credited amount should be 2970"
    );
    assert_eq!(
        credit_note_1.refunded_amount_cents, 0,
        "Credit note 1 should not have refunded amount (CreditToBalance)"
    );

    // 9. Create second partial credit note for lines 2 and 3
    let credit_note_2 = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![
                    CreditLineItem::Line {
                        local_id: line_ids[2].clone(),
                        quantity: dec!(1),
                    },
                    CreditLineItem::Line {
                        local_id: line_ids[3].clone(),
                        quantity: dec!(1),
                    },
                ],
                reason: Some("Partial refund - second batch".to_string()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    log::info!(
        "Credit Note 2: subtotal={}, tax={}, total={}, credited={}",
        credit_note_2.subtotal,
        credit_note_2.tax_amount,
        credit_note_2.total,
        credit_note_2.credited_amount_cents
    );

    // Verify credit note 2 totals
    // Lines 2 and 3: subtotal = 3000 + 4000 = 7000
    // Their share of discount: 10% of 7000 = 700
    // Taxable: 6300
    // Tax: 10% of 6300 = 630
    // Total: 6300 + 630 = 6930
    assert_eq!(
        credit_note_2.subtotal, -7000,
        "Credit note 2 subtotal should be -7000"
    );
    assert_eq!(
        credit_note_2.tax_amount, -630,
        "Credit note 2 tax should be -630 (10% of 6300 taxable)"
    );
    assert_eq!(
        credit_note_2.total, -6930,
        "Credit note 2 total should be -6930"
    );
    assert_eq!(
        credit_note_2.credited_amount_cents, 6930,
        "Credit note 2 credited amount should be 6930"
    );
    assert_eq!(
        credit_note_2.refunded_amount_cents, 0,
        "Credit note 2 should not have refunded amount (CreditToBalance)"
    );

    // 10. Verify sums match invoice (NO LOST CENTS)
    // Sum of subtotals
    let total_subtotal = (credit_note_1.subtotal + credit_note_2.subtotal).abs();
    assert_eq!(
        total_subtotal, invoice.subtotal,
        "Sum of credit note subtotals ({}) should equal invoice subtotal ({})",
        total_subtotal, invoice.subtotal
    );

    // Sum of tax amounts
    let total_tax = (credit_note_1.tax_amount + credit_note_2.tax_amount).abs();
    assert_eq!(
        total_tax, invoice.tax_amount,
        "Sum of credit note tax amounts ({}) should equal invoice tax ({})",
        total_tax, invoice.tax_amount
    );

    // Sum of totals (credit note totals are negative)
    let total_total = (credit_note_1.total + credit_note_2.total).abs();
    assert_eq!(
        total_total, invoice.total,
        "Sum of credit note totals ({}) should equal invoice total ({})",
        total_total, invoice.total
    );

    // Sum of credited amounts
    let total_credits = credit_note_1.credited_amount_cents + credit_note_2.credited_amount_cents;
    assert_eq!(
        total_credits, invoice.total,
        "Total credits ({}) should equal invoice total ({})",
        total_credits, invoice.total
    );

    // 11. Verify credit note line items have correct values
    // Credit note 1 should have 2 line items (negated versions of invoice lines 0 and 1)
    assert_eq!(
        credit_note_1.line_items.len(),
        2,
        "Credit note 1 should have 2 line items"
    );

    // Line 0: original subtotal=1000, discount=100, taxable=900, tax=90, total=990
    let cn1_line0 = &credit_note_1.line_items[0];
    assert_eq!(
        cn1_line0.amount_subtotal, -1000,
        "CN1 line 0 subtotal should be -1000"
    );
    assert_eq!(
        cn1_line0.taxable_amount, -900,
        "CN1 line 0 taxable should be -900"
    );
    assert_eq!(cn1_line0.tax_amount, -90, "CN1 line 0 tax should be -90");
    assert_eq!(
        cn1_line0.amount_total, -990,
        "CN1 line 0 total should be -990"
    );

    // Line 1: original subtotal=2000, discount=200, taxable=1800, tax=180, total=1980
    let cn1_line1 = &credit_note_1.line_items[1];
    assert_eq!(
        cn1_line1.amount_subtotal, -2000,
        "CN1 line 1 subtotal should be -2000"
    );
    assert_eq!(
        cn1_line1.taxable_amount, -1800,
        "CN1 line 1 taxable should be -1800"
    );
    assert_eq!(cn1_line1.tax_amount, -180, "CN1 line 1 tax should be -180");
    assert_eq!(
        cn1_line1.amount_total, -1980,
        "CN1 line 1 total should be -1980"
    );

    // Credit note 2 should have 2 line items
    assert_eq!(
        credit_note_2.line_items.len(),
        2,
        "Credit note 2 should have 2 line items"
    );

    // Line 2: original subtotal=3000, discount=300, taxable=2700, tax=270, total=2970
    let cn2_line0 = &credit_note_2.line_items[0];
    assert_eq!(
        cn2_line0.amount_subtotal, -3000,
        "CN2 line 0 subtotal should be -3000"
    );
    assert_eq!(
        cn2_line0.taxable_amount, -2700,
        "CN2 line 0 taxable should be -2700"
    );
    assert_eq!(cn2_line0.tax_amount, -270, "CN2 line 0 tax should be -270");
    assert_eq!(
        cn2_line0.amount_total, -2970,
        "CN2 line 0 total should be -2970"
    );

    // Line 3: original subtotal=4000, discount=400, taxable=3600, tax=360, total=3960
    let cn2_line1 = &credit_note_2.line_items[1];
    assert_eq!(
        cn2_line1.amount_subtotal, -4000,
        "CN2 line 1 subtotal should be -4000"
    );
    assert_eq!(
        cn2_line1.taxable_amount, -3600,
        "CN2 line 1 taxable should be -3600"
    );
    assert_eq!(cn2_line1.tax_amount, -360, "CN2 line 1 tax should be -360");
    assert_eq!(
        cn2_line1.amount_total, -3960,
        "CN2 line 1 total should be -3960"
    );

    // 12. Test that we can't credit the same line twice
    let duplicate_result = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![
                    CreditLineItem::Line {
                        local_id: line_ids[0].clone(),
                        quantity: dec!(1),
                    }, // Already credited
                ],
                reason: Some("Should fail - duplicate".to_string()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await;

    assert!(
        duplicate_result.is_err(),
        "Should not be able to credit the same line twice"
    );

    // 12. List credit notes for the invoice
    let credit_notes = store
        .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
        .await
        .unwrap();

    assert_eq!(credit_notes.len(), 2, "Should have 2 credit notes");
}

/// Test race condition: concurrent credit note creation should not cause issues
#[tokio::test]
async fn test_credit_note_race_condition() {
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

    let store = setup.store.clone();
    let services = setup.services.clone();
    let mut conn = setup.store.pool.get().await.unwrap();

    // Create plan with 4 components
    let (plan_version_id, _) = create_plan_with_4_components(&mut conn).await;

    // Create customer
    let customer_id = create_customer_with_tax(&mut conn).await;

    // Create subscription
    let subscription = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 2, 1).unwrap()),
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
        .unwrap();

    // Process billing to finalize invoice
    services.run_invoice_deadlines().await.unwrap();

    // Get invoice
    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    let invoice = &invoices[0].invoice;
    let line_ids: Vec<String> = invoice
        .line_items
        .iter()
        .map(|l| l.local_id.clone())
        .collect();

    // CreditToBalance requires a paid invoice
    mark_invoice_paid_and_settle(&services, &store, invoice).await;

    // Try to create two credit notes for the same line concurrently
    let store1 = store.clone();
    let store2 = store.clone();
    let invoice_id = invoice.id;
    let line_id = line_ids[0].clone();
    let line_id_clone = line_id.clone();

    let (result1, result2) = tokio::join!(
        async move {
            store1
                .create_credit_note(
                    common_domain::actor::Actor::System,
                    TENANT_ID,
                    CreateCreditNoteParams {
                        invoice_id,
                        line_items: vec![CreditLineItem::Line {
                            local_id: line_id,
                            quantity: dec!(1),
                        }],
                        reason: Some("Concurrent 1".to_string()),
                        memo: None,
                        credit_type: CreditType::CreditToBalance,
                        custom_properties: None,
                    },
                )
                .await
        },
        async move {
            store2
                .create_credit_note(
                    common_domain::actor::Actor::System,
                    TENANT_ID,
                    CreateCreditNoteParams {
                        invoice_id,
                        line_items: vec![CreditLineItem::Line {
                            local_id: line_id_clone,
                            quantity: dec!(1),
                        }],
                        reason: Some("Concurrent 2".to_string()),
                        memo: None,
                        credit_type: CreditType::CreditToBalance,
                        custom_properties: None,
                    },
                )
                .await
        }
    );

    // Only one should succeed
    let successes = [result1.is_ok(), result2.is_ok()]
        .iter()
        .filter(|&&x| x)
        .count();

    assert_eq!(
        successes, 1,
        "Exactly one concurrent credit note should succeed, got {} successes",
        successes
    );

    let error_message = if let Err(err) = if result1.is_err() { &result1 } else { &result2 } {
        format!("{:?}", err)
    } else {
        "No error".to_string()
    };

    assert!(
        error_message.contains("already been fully credited"),
        "The failed credit note should indicate the line was already credited, got error: {}",
        error_message
    );
}

/// A full Refund note on an invoice paid 20.00 by credit and 80.00 in cash gives the credit back
/// first, then the cash: 2000 returned to the balance, 8000 refunded, nothing left due.
/// Rules: R-126
#[tokio::test]
async fn test_credit_note_refund_with_applied_credits() {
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

    let store = setup.store.clone();
    let services = setup.services.clone();
    let mut conn = setup.store.pool.get().await.unwrap();

    // Create plan with 4 components
    let (plan_version_id, _) = create_plan_with_4_components(&mut conn).await;

    // Create customer with 2000 cents of invoice credit
    let customer_id = create_customer_with_tax(&mut conn).await;
    crate::helpers::credit::fund(&store, TENANT_ID, customer_id, None, 2000).await;

    // Create subscription
    let subscription = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap()),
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
        .unwrap();

    // Get invoice
    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    assert_eq!(invoices.len(), 1, "Should have a single invoice");

    // Process billing
    // services.run_subscription_steps().await.unwrap(); // no need to create the next invoice
    services.run_invoice_deadlines().await.unwrap();

    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    assert_eq!(invoices.len(), 1, "Should have a single invoice");

    let customer_balance =
        crate::helpers::credit::available(&store, TENANT_ID, customer_id, None).await;

    assert_eq!(
        customer_balance, 0,
        "Customer should have updated balance of zero"
    );

    // Get invoice
    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    let invoice = &invoices[0].invoice;

    let _res = services
        .mark_invoice_as_paid(
            common_domain::actor::Actor::System,
            TENANT_ID,
            invoice.id,
            dec!(80.00), // amount due after applying 20€ credits from 100€ plan
            invoice.created_at.and_utc().fixed_offset(),
            None,
        )
        .await
        .unwrap();

    run_once_invoice_orchestration(Arc::new(store.clone()), Arc::new(services.clone())).await;

    // Invoice should have used applied_credits
    log::info!(
        "Invoice: total={}, applied_credits={}, amount_due={}",
        invoice.total,
        invoice.applied_credits,
        invoice.amount_due
    );

    // Total should be 10000 (no discount or tax in this test since no coupon and no tax resolver)
    // applied_credits should be 2000 (customer balance)
    // amount_due should be 8000
    assert_eq!(invoice.total, 10000, "Invoice total should be 10000");
    assert_eq!(
        invoice.applied_credits, 2000,
        "Applied credits should be 2000"
    );
    assert_eq!(invoice.amount_due, 8000, "Amount due should be 8000");

    // Create credit note with CreditType::Refund
    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![], // All lines with full amounts
                reason: Some("Full refund with applied credits".to_string()),
                memo: None,
                credit_type: CreditType::Refund,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    log::info!(
        "Credit note: credited={}, refunded={}, status={:?}",
        credit_note.credited_amount_cents,
        credit_note.refunded_amount_cents,
        credit_note.status
    );

    // Credits first: the 2000 the invoice drew go back to the balance, the remaining 8000 is the
    // cash it collected, refunded.
    assert_eq!(
        credit_note.credited_amount_cents, 2000,
        "Credited amount should restore the applied credits (2000)"
    );
    assert_eq!(
        credit_note.refunded_amount_cents, 8000,
        "Refunded amount should be the amount actually paid (8000)"
    );

    assert_eq!(
        credit_note.status,
        meteroid_domain::enums::CreditNoteStatus::Draft,
        "Credit note should be draft until processed"
    );

    let customer_balance =
        crate::helpers::credit::available(&store, TENANT_ID, customer_id, None).await;

    assert_eq!(
        customer_balance, 0,
        "Customer should have balance of 0 cents before finalize"
    );

    let finalized = store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .unwrap();

    assert_eq!(
        finalized.credited_amount_cents, 2000,
        "Credited amount should restore the applied credits (2000)"
    );
    assert_eq!(
        finalized.refunded_amount_cents, 8000,
        "Refunded amount should be the amount actually paid (8000)"
    );

    assert_eq!(
        finalized.status,
        meteroid_domain::enums::CreditNoteStatus::Finalized,
        "Credit note should be finalized"
    );

    assert_eq!(finalized.debt_cancelled_amount_cents, 0);

    let customer_balance =
        crate::helpers::credit::available(&store, TENANT_ID, customer_id, None).await;

    assert_eq!(
        customer_balance, 2000,
        "Customer should have final balance of 2000 cents"
    );

    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(after.amount_due, 0, "nothing is billed any more");
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Paid
    );
}

/// Test credit notes with partial amounts (crediting less than full line item amount)
#[tokio::test]
async fn test_credit_note_partial_amounts() {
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

    log::info!(">>> Testing credit notes with partial amounts");

    // 1. Set up manual tax resolver with 10% tax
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

    // 2. Create a plan with 4 price components
    let (plan_version_id, _) = create_plan_with_4_components(&mut conn).await;

    // 3. Create customer with custom tax rate (10%)
    let customer_id = create_customer_with_tax(&mut conn).await;

    // 4. Create subscription
    let subscription = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 4, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 4, 1).unwrap()),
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
        .unwrap();

    // 5. Process billing events to finalize invoice
    services.run_invoice_deadlines().await.unwrap();

    // 6. Get the invoice
    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    assert_eq!(invoices.len(), 1, "Should have one invoice");
    let invoice = &invoices[0].invoice;
    assert_eq!(
        invoice.status,
        InvoiceStatusEnum::Finalized,
        "Invoice should be finalized"
    );

    // Invoice has 4 line items:
    // Line 0: subtotal=1000, tax=100, total=1100
    // Line 1: subtotal=2000, tax=200, total=2200
    // Line 2: subtotal=3000, tax=300, total=3300
    // Line 3: subtotal=4000, tax=400, total=4400
    // Total: 10000 + 1000 tax = 11000 (no discount in this test)
    let line_ids: Vec<String> = invoice
        .line_items
        .iter()
        .map(|l| l.local_id.clone())
        .collect();

    log::info!("Line items:");
    for line in &invoice.line_items {
        log::info!(
            "  {}: subtotal={}, tax={}, total={}",
            line.local_id,
            line.amount_subtotal,
            line.tax_amount,
            line.amount_total
        );
    }

    // CreditToBalance requires a paid invoice
    mark_invoice_paid_and_settle(&services, &store, invoice).await;

    // 7. Create a credit note with partial amounts (EXCLUDING TAX):
    // - Line 0: credit only 500 (half of subtotal 1000)
    // - Line 1: credit full amount
    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![
                    CreditLineItem::Line {
                        local_id: line_ids[0].clone(),
                        quantity: dec!(0.5),
                    }, // Half of subtotal (qty 0.5 × unit 10.00 = 500 cents)
                    CreditLineItem::Line {
                        local_id: line_ids[1].clone(),
                        quantity: dec!(1),
                    }, // Full
                ],
                reason: Some("Partial amount credit test".to_string()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    log::info!(
        "Credit Note: subtotal={}, tax={}, total={}, credited={}",
        credit_note.subtotal,
        credit_note.tax_amount,
        credit_note.total,
        credit_note.credited_amount_cents
    );

    // Verify credit note totals
    // Line 0 partial (500 = 50% of subtotal 1000):
    //   - subtotal: 500 -> -500
    //   - tax: 100 * 0.5 = 50 -> -50
    //   - total: 500 + 50 = 550 -> -550
    // Line 1 full:
    //   - subtotal: -2000
    //   - tax: -200
    //   - total: -2200
    // Combined:
    //   - subtotal: -500 + -2000 = -2500
    //   - tax: -50 + -200 = -250
    //   - total: -550 + -2200 = -2750

    assert_eq!(
        credit_note.total, -2750,
        "Credit note total should be -2750"
    );
    assert_eq!(
        credit_note.credited_amount_cents, 2750,
        "Credit note credited amount should be 2750"
    );

    // Verify line items
    assert_eq!(credit_note.line_items.len(), 2, "Should have 2 line items");

    // Line 0: partial credit (500 subtotal excl. tax)
    let cn_line0 = &credit_note.line_items[0];
    assert_eq!(
        cn_line0.amount_subtotal, -500,
        "CN line 0 subtotal should be -500"
    );
    // Tax is prorated: 100 * (500/1000) = 50
    assert_eq!(cn_line0.tax_amount, -50, "CN line 0 tax should be -50");
    // Total = subtotal + tax
    assert_eq!(
        cn_line0.amount_total, -550,
        "CN line 0 total should be -550 (partial)"
    );
    // Effective-rate display: qty × unit_price reconciles to the credited amount, with no
    // synthesized fractional quantity (and so no repeating decimal).
    let orig_line0 = &invoice.line_items[0];
    let q = cn_line0.quantity.expect("CN line 0 should have a quantity");
    let p = cn_line0
        .unit_price
        .expect("CN line 0 should have a unit price");
    assert_eq!(
        (q * p).round_dp(2),
        dec!(5.00),
        "CN line 0 qty × unit_price should reconcile to the €5.00 credited"
    );
    // Manual credit inherits the line's prorated flag (not forced true).
    assert_eq!(
        cn_line0.is_prorated, orig_line0.is_prorated,
        "manual credit should inherit the original line's prorated flag"
    );

    // Line 1: full credit (keeps original quantity/unit_price)
    let cn_line1 = &credit_note.line_items[1];
    assert_eq!(
        cn_line1.amount_subtotal, -2000,
        "CN line 1 subtotal should be -2000"
    );
    assert_eq!(cn_line1.tax_amount, -200, "CN line 1 tax should be -200");
    assert_eq!(
        cn_line1.amount_total, -2200,
        "CN line 1 total should be -2200 (full)"
    );

    // 8. Test validation: amount exceeds original subtotal
    let exceed_result = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![
                    CreditLineItem::Line {
                        local_id: line_ids[2].clone(),
                        quantity: dec!(100),
                    }, // Exceeds original quantity (1)
                ],
                reason: Some("Should fail - exceeds subtotal".to_string()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await;

    assert!(
        exceed_result.is_err(),
        "Should not be able to credit more than line item subtotal"
    );

    let error_message = format!("{:?}", exceed_result.unwrap_err());
    assert!(
        error_message.contains("it was invoiced for 1"),
        "Error should name the invoiced quantity, got: {}",
        error_message
    );

    // 9. Test validation: negative amount
    let negative_result = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: line_ids[2].clone(),
                    quantity: dec!(-1),
                }],
                reason: Some("Should fail - negative amount".to_string()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await;

    assert!(
        negative_result.is_err(),
        "Should not be able to credit a negative amount"
    );

    let error_message = format!("{:?}", negative_result.unwrap_err());
    assert!(
        error_message.contains("positive"),
        "Error should mention positive amount, got: {}",
        error_message
    );

    log::info!(">>> Partial amount credit note test passed!");
}

async fn mark_invoice_paid_and_settle(
    services: &meteroid_store::Services,
    store: &meteroid_store::Store,
    invoice: &meteroid_domain::Invoice,
) {
    services
        .mark_invoice_as_paid(
            common_domain::actor::Actor::System,
            TENANT_ID,
            invoice.id,
            Decimal::from(invoice.amount_due) / Decimal::from(100),
            invoice.created_at.and_utc().fixed_offset(),
            None,
        )
        .await
        .unwrap();
    run_once_invoice_orchestration(Arc::new(store.clone()), Arc::new(services.clone())).await;
}

/// Shared setup for DebtCancellation tests: one unpaid finalized invoice.
pub(crate) async fn setup_unpaid_invoice() -> (
    meteroid_it::container::MeteroidSetup,
    meteroid_store::Services,
    meteroid_store::Store,
    meteroid_domain::Invoice,
) {
    setup_unpaid_invoice_with_credit(0).await
}

/// One unpaid finalized 100.00 invoice (lines of 10, 20, 30 and 40), for a customer holding
/// `credit_cents` of invoice credit beforehand: finalize draws it.
async fn setup_unpaid_invoice_with_credit(
    credit_cents: i64,
) -> (
    meteroid_it::container::MeteroidSetup,
    meteroid_store::Services,
    meteroid_store::Store,
    meteroid_domain::Invoice,
) {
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

    let (plan_version_id, _) = create_plan_with_4_components(&mut conn).await;
    let customer_id = create_customer_with_tax(&mut conn).await;
    if credit_cents > 0 {
        crate::helpers::credit::fund(&store, TENANT_ID, customer_id, None, credit_cents).await;
    }

    let subscription = services
        .insert_subscription(
            common_domain::actor::Actor::System,
            CreateSubscription {
                currency: None,
                portal: None,
                option: None,
                subscription: SubscriptionNew {
                    customer_id,
                    plan_version_id,
                    net_terms: None,
                    invoice_memo: None,
                    start_date: NaiveDate::from_ymd_opt(2024, 4, 1).unwrap(),
                    end_date: None,
                    billing_start_date: Some(NaiveDate::from_ymd_opt(2024, 4, 1).unwrap()),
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
        .unwrap();

    services.run_invoice_deadlines().await.unwrap();

    let invoices = store
        .list_invoices(
            TENANT_ID,
            None,
            Some(subscription.id),
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                page: 0,
                per_page: None,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    let invoice = invoices[0].invoice.clone();
    assert_eq!(invoice.status, InvoiceStatusEnum::Finalized);
    assert_eq!(
        invoice.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );
    assert!(invoice.amount_due > 0);

    (setup, services, store, invoice)
}

async fn fetch_invoice(
    store: &meteroid_store::Store,
    invoice_id: common_domain::ids::InvoiceId,
) -> meteroid_domain::Invoice {
    store
        .get_invoice_by_id(TENANT_ID, invoice_id)
        .await
        .unwrap()
}

#[tokio::test]
async fn test_credit_note_debt_cancellation_full_settles_invoice() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;

    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: Some("Full debt cancellation".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(credit_note.credited_amount_cents, 0);
    assert_eq!(credit_note.refunded_amount_cents, 0);
    assert_eq!(credit_note.credit_type, CreditType::DebtCancellation);

    // Draft: invoice unchanged.
    let before = fetch_invoice(&store, invoice.id).await;
    assert_eq!(before.amount_due, invoice.amount_due);
    assert_eq!(
        before.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );

    // Finalize and verify settlement.
    store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .unwrap();

    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(after.amount_due, 0, "Invoice should be fully settled");
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Paid,
        "Invoice should be marked Paid"
    );
    assert!(after.paid_at.is_some(), "paid_at should be set");
}

/// Partial DebtCancellation leaves the invoice unpaid with reduced amount_due.
#[tokio::test]
async fn test_credit_note_debt_cancellation_partial_leaves_unpaid() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;
    let line_ids: Vec<String> = invoice
        .line_items
        .iter()
        .map(|l| l.local_id.clone())
        .collect();

    // Credit only the first line item.
    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: line_ids[0].clone(),
                    quantity: dec!(1),
                }],
                reason: Some("Partial debt cancellation".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .unwrap();

    let after = fetch_invoice(&store, invoice.id).await;
    let cn_amount = credit_note.total.unsigned_abs() as i64;
    assert_eq!(
        after.amount_due,
        invoice.amount_due - cn_amount,
        "amount_due should be reduced by the CN total"
    );
    assert!(after.amount_due > 0);
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid,
        "Invoice should still be Unpaid"
    );
}

#[tokio::test]
async fn test_credit_note_debt_cancellation_rejected_on_paid_invoice() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    mark_invoice_paid_and_settle(&services, &store, &invoice).await;

    let result = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await;

    assert!(result.is_err());
    let err = format!("{:?}", result.unwrap_err());
    assert!(
        err.contains("outstanding balance"),
        "Expected 'outstanding balance' error, got: {}",
        err
    );
}

#[tokio::test]
async fn test_credit_note_credit_to_balance_rejected_on_unpaid_invoice() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;

    let result = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await;

    assert!(result.is_err());
    let err = format!("{:?}", result.unwrap_err());
    assert!(
        err.contains("paid or partially paid"),
        "Expected 'paid or partially paid' error, got: {}",
        err
    );
}

/// Voiding a finalized DebtCancellation CN reverts the invoice payment status.
#[tokio::test]
async fn test_credit_note_debt_cancellation_void_reverts_invoice() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;

    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    let finalized = store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .unwrap();

    // Sanity: invoice should now be Paid.
    let paid = fetch_invoice(&store, invoice.id).await;
    assert_eq!(
        paid.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Paid
    );
    assert_eq!(paid.amount_due, 0);

    // Void the CN.
    store
        .void_credit_note(common_domain::actor::Actor::System, TENANT_ID, finalized.id)
        .await
        .unwrap();

    let reverted = fetch_invoice(&store, invoice.id).await;
    assert_eq!(
        reverted.amount_due, invoice.amount_due,
        "amount_due should be restored"
    );
    assert_eq!(
        reverted.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid,
        "Invoice with no payments should revert to Unpaid"
    );
    assert!(
        reverted.paid_at.is_none(),
        "paid_at should be cleared on revert"
    );
}

/// A void takes the customer and invoice before the note, as finalization does: a transaction
/// holding the customer can still lock the note while the void waits, without a deadlock.
#[tokio::test]
async fn test_credit_note_void_locks_customer_before_note() {
    use diesel_async::SimpleAsyncConnection;
    use diesel_models::run::RunQueryDsl;

    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;
    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    let finalized = store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .unwrap();

    let mut holder = store.pool.get().await.unwrap();
    holder
        .batch_execute(&format!(
            "BEGIN; SET LOCAL lock_timeout = '5s'; SELECT 1 FROM customer WHERE id = '{}' FOR UPDATE;",
            invoice.customer_id.as_uuid()
        ))
        .await
        .unwrap();

    let voiding = {
        let store = store.clone();
        let note_id = finalized.id;
        tokio::spawn(async move {
            store
                .void_credit_note(common_domain::actor::Actor::System, TENANT_ID, note_id)
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!voiding.is_finished(), "the void waits for the customer");

    diesel::sql_query(format!(
        "SELECT 1 FROM credit_note WHERE id = '{}' FOR UPDATE",
        finalized.id.as_uuid()
    ))
    .execute(&mut holder)
    .await
    .expect("the note is free while the void waits for its customer");
    holder.batch_execute("COMMIT").await.unwrap();

    voiding
        .await
        .unwrap()
        .expect("the void completes once the customer is released");
}

// =============================================================================
// Corrected invoice tests (Phase 5)
// =============================================================================

/// Helper: create a DebtCancellation CN on the unpaid invoice and finalize it.
/// After this the parent invoice is settled (Paid, amount_due=0) and has one
/// Finalized DebtCancellation credit note, ready to be reissued as a correction.
pub(crate) async fn create_and_finalize_debt_cancellation_cn(
    store: &meteroid_store::Store,
    invoice: &meteroid_domain::Invoice,
) {
    let cn = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: Some("Wrong billing amount".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    store
        .finalize_credit_note(common_domain::actor::Actor::System, TENANT_ID, cn.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn test_create_corrected_invoice_after_debt_cancellation() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let corrected = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();

    assert_eq!(corrected.status, InvoiceStatusEnum::Draft);
    assert_eq!(corrected.parent_invoice_id, Some(invoice.id));
    assert_eq!(corrected.customer_id, invoice.customer_id);
    assert_eq!(corrected.currency, invoice.currency);
    assert_eq!(
        corrected.invoice_type,
        meteroid_domain::InvoiceType::OneOff,
        "a correction is a one-time remediation, not recurring revenue"
    );
    assert!(corrected.manual);
    assert_eq!(
        corrected.subscription_id, invoice.subscription_id,
        "subscription_id should be preserved on the corrected invoice"
    );
    assert_eq!(
        corrected.plan_version_id, invoice.plan_version_id,
        "plan_version_id should be preserved"
    );
    assert_eq!(
        corrected.line_items.len(),
        invoice.line_items.len(),
        "line items count should match"
    );

    // local_ids must be regenerated (child owns its own identifiers).
    let parent_ids: std::collections::HashSet<_> = invoice
        .line_items
        .iter()
        .map(|l| l.local_id.clone())
        .collect();
    for line in &corrected.line_items {
        assert!(
            !parent_ids.contains(&line.local_id),
            "child line local_id must differ from parent's"
        );
    }
}

/// Fallback corrected-invoice flow must refuse when the parent is not fully credited.
#[tokio::test]
async fn test_create_corrected_invoice_rejected_when_parent_not_fully_credited() {
    let (_setup, services, _store, invoice) = setup_unpaid_invoice().await;

    let err = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .expect_err("should reject: parent is not fully credited");

    let msg = format!("{:?}", err);
    assert!(
        msg.contains("not fully credited"),
        "error should mention not fully credited: {}",
        msg
    );
}

#[tokio::test]
async fn test_create_corrected_invoice_rejected_when_child_already_exists() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let _first = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();

    let err = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .expect_err("second call should fail — one child per parent");

    let msg = format!("{:?}", err);
    assert!(
        msg.to_lowercase().contains("already exists"),
        "error should indicate a child already exists: {}",
        msg
    );
}

#[tokio::test]
async fn test_corrected_invoice_child_link_and_parent_link() {
    use meteroid_store::repositories::InvoiceInterface;

    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let corrected = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();

    // The repository helper should find the child from the parent.
    let child_id = store
        .find_child_invoice_id(TENANT_ID, invoice.id)
        .await
        .unwrap();
    assert_eq!(child_id, Some(corrected.id));

    // And the child's parent_invoice_id points back at the parent.
    let reloaded = fetch_invoice(&store, corrected.id).await;
    assert_eq!(reloaded.parent_invoice_id, Some(invoice.id));
}

/// The batch resolver backs the REST list endpoint: it must map only the parents that
/// actually have a correction, so an invoice that is itself a child stays absent.
#[tokio::test]
async fn test_find_child_invoice_ids_batch() {
    use meteroid_store::repositories::InvoiceInterface;

    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let corrected = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();

    let children = store
        .find_child_invoice_ids(TENANT_ID, &[invoice.id, corrected.id])
        .await
        .unwrap();

    assert_eq!(children.get(&invoice.id), Some(&corrected.id));
    assert_eq!(
        children.get(&corrected.id),
        None,
        "the corrective invoice has no correction of its own"
    );
    assert_eq!(children.len(), 1);

    let empty = store.find_child_invoice_ids(TENANT_ID, &[]).await.unwrap();
    assert!(empty.is_empty());
}

/// Partial DebtCancellation must NOT allow the fallback corrected-invoice flow:
/// the parent is not fully credited, and reissuing would double-bill.
#[tokio::test]
async fn test_corrected_invoice_rejected_after_partial_debt_cancellation() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    // Partial DC: credit only the first line item, then finalize.
    let line_id = invoice.line_items[0].local_id.clone();
    let cn = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: line_id,
                    quantity: dec!(1),
                }],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    store
        .finalize_credit_note(common_domain::actor::Actor::System, TENANT_ID, cn.id)
        .await
        .unwrap();

    // Parent should still have outstanding debt.
    let after_partial = fetch_invoice(&store, invoice.id).await;
    assert!(after_partial.amount_due > 0);

    // Fallback corrected-invoice call must refuse.
    let err = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .expect_err("should refuse: parent is not fully credited");

    let msg = format!("{:?}", err);
    assert!(
        msg.contains("not fully credited"),
        "error should mention not fully credited: {}",
        msg
    );
}

// =============================================================================
// Unified create-credit-note-with-reissue tests
// =============================================================================

#[tokio::test]
async fn test_cn_with_reissue_unpaid_full_dc_happy_path() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    let (credit_note, corrected) = services
        .create_and_finalize_credit_note_with_reissue(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: Some("Wrong billing amount".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
            true,
            meteroid_domain::enums::OperatorNoteKind::Goodwill,
        )
        .await
        .unwrap();

    let corrected = corrected.expect("reissue_as_draft=true should return a corrected draft");

    assert_eq!(
        credit_note.status,
        meteroid_domain::enums::CreditNoteStatus::Finalized
    );
    assert_eq!(credit_note.credit_type, CreditType::DebtCancellation);
    assert_eq!(credit_note.total.abs(), invoice.total);

    let parent = fetch_invoice(&store, invoice.id).await;
    assert_eq!(parent.amount_due, 0);
    assert_eq!(
        parent.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Paid
    );

    assert_eq!(corrected.status, InvoiceStatusEnum::Draft);
    assert_eq!(corrected.parent_invoice_id, Some(invoice.id));
    assert_eq!(corrected.subscription_id, invoice.subscription_id);
    assert_eq!(corrected.invoice_type, meteroid_domain::InvoiceType::OneOff);
    assert!(corrected.manual);
    assert_eq!(corrected.line_items.len(), invoice.line_items.len());

    let child_id = store
        .find_child_invoice_id(TENANT_ID, invoice.id)
        .await
        .unwrap();
    assert_eq!(child_id, Some(corrected.id));
}

#[tokio::test]
async fn test_cn_with_reissue_rejected_if_already_reissued() {
    let (_setup, services, _store, invoice) = setup_unpaid_invoice().await;

    services
        .create_and_finalize_credit_note_with_reissue(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
            true,
            meteroid_domain::enums::OperatorNoteKind::Goodwill,
        )
        .await
        .unwrap();

    // A second credit note attempt on the same (now-Paid) parent fails at the
    // per-type validation step (DC requires outstanding balance); this is the
    // correct behavior — reissue fallback is via create_corrected_invoice_from,
    // which also refuses because a child already exists.
    let err = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .expect_err("second reissue should fail: child already exists");

    let msg = format!("{:?}", err);
    assert!(
        msg.to_lowercase().contains("already exists"),
        "error should indicate child already exists: {}",
        msg
    );
}

#[tokio::test]
async fn test_cn_with_reissue_rejected_when_partial() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    // Partial DC via reissue flow: should reject at the fully-credited check.
    let line_id = invoice.line_items[0].local_id.clone();
    let err = services
        .create_and_finalize_credit_note_with_reissue(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: line_id,
                    quantity: dec!(1),
                }],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
            true,
            meteroid_domain::enums::OperatorNoteKind::Goodwill,
        )
        .await
        .expect_err("partial CN + reissue must fail");

    let msg = format!("{:?}", err);
    assert!(
        msg.contains("not fully credited"),
        "error should mention not fully credited: {}",
        msg
    );

    // Sanity: the transaction rolled back — no CN, no child invoice.
    let cns = store
        .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
        .await
        .unwrap();
    assert!(cns.is_empty(), "CN creation must have rolled back");
    let child_id = store
        .find_child_invoice_id(TENANT_ID, invoice.id)
        .await
        .unwrap();
    assert!(child_id.is_none(), "no child invoice should exist");
}

#[tokio::test]
async fn test_cn_with_reissue_paid_full_refund_happy_path() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    mark_invoice_paid_and_settle(&services, &store, &invoice).await;

    let (credit_note, corrected) = services
        .create_and_finalize_credit_note_with_reissue(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: Some("Wrong plan billed".to_string()),
                memo: None,
                credit_type: CreditType::Refund,
                custom_properties: None,
            },
            true,
            meteroid_domain::enums::OperatorNoteKind::Goodwill,
        )
        .await
        .unwrap();

    let corrected = corrected.expect("reissue_as_draft=true should return a corrected draft");

    assert_eq!(
        credit_note.status,
        meteroid_domain::enums::CreditNoteStatus::Finalized
    );
    assert_eq!(credit_note.credit_type, CreditType::Refund);
    assert_eq!(credit_note.total.abs(), invoice.total);

    // Parent stays Paid (debt was already settled); the refund CN is the remediation.
    let parent = fetch_invoice(&store, invoice.id).await;
    assert_eq!(
        parent.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Paid
    );

    assert_eq!(corrected.status, InvoiceStatusEnum::Draft);
    assert_eq!(corrected.parent_invoice_id, Some(invoice.id));
}

#[tokio::test]
async fn test_cn_with_reissue_paid_full_ctb_happy_path() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    mark_invoice_paid_and_settle(&services, &store, &invoice).await;

    let before =
        crate::helpers::credit::available(&store, TENANT_ID, invoice.customer_id, None).await;

    let (credit_note, corrected) = services
        .create_and_finalize_credit_note_with_reissue(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
            true,
            meteroid_domain::enums::OperatorNoteKind::Goodwill,
        )
        .await
        .unwrap();

    let corrected = corrected.expect("reissue_as_draft=true should return a corrected draft");

    assert_eq!(credit_note.credit_type, CreditType::CreditToBalance);

    let after =
        crate::helpers::credit::available(&store, TENANT_ID, invoice.customer_id, None).await;
    assert!(after > before, "customer balance should have increased");

    assert_eq!(corrected.status, InvoiceStatusEnum::Draft);
    assert_eq!(corrected.parent_invoice_id, Some(invoice.id));
}

// =============================================================================
// Helper functions
// =============================================================================

/// Create a plan with 4 price components for testing (totalling 100€)
async fn create_plan_with_4_components(
    conn: &mut PgConn,
) -> (PlanVersionId, Vec<PriceComponentId>) {
    use diesel_async::AsyncConnection;
    use diesel_models::errors::DatabaseErrorContainer;

    let plan_id = common_domain::ids::PlanId::new();
    let plan_version_id = common_domain::ids::PlanVersionId::new();

    let component_ids: Vec<PriceComponentId> = (0..4)
        .map(|_| common_domain::ids::PriceComponentId::new())
        .collect();

    conn.transaction(async |tx| {
        let component_ids = component_ids.clone();
        PlanRowNew {
            id: plan_id,
            name: "CreditNoteTestPlan".to_string(),
            description: Some("Plan for credit note testing".to_string()),
            tenant_id: TENANT_ID,
            product_family_id: PRODUCT_FAMILY_ID,
            plan_type: PlanTypeEnum::Standard,
            status: PlanStatusEnum::Active,
        }
        .insert(tx)
        .await?;

        PlanVersionRowNew {
            id: plan_version_id,
            is_draft_version: false,
            plan_id,
            version: 1,
            tenant_id: TENANT_ID,
            period_start_day: None,
            net_terms: 0,
            currency: "EUR".to_string(),
            billing_cycles: None,
            uses_product_pricing: true,
            tax_inclusive: false,
            credit_exhausted_rule: None,
            credit_exhausted_caps: serde_json::json!({}),
        }
        .insert(tx)
        .await?;

        PlanRowPatch {
            id: plan_id,
            tenant_id: TENANT_ID,
            name: None,
            description: None,
            active_version_id: Some(Some(plan_version_id)),
            draft_version_id: None,
            self_service_rank: None,
            issues_license: None,
        }
        .update(tx)
        .await?;

        // Create 4 components with prices: 1000, 2000, 3000, 4000 cents
        for (i, component_id) in component_ids.iter().enumerate() {
            let price = rust_decimal::Decimal::new(((i + 1) * 1000) as i64, 2);
            let product_id = common_domain::ids::ProductId::new();
            ProductRowNew {
                id: product_id,
                name: format!("Component {} Product", i + 1),
                description: None,
                tenant_id: TENANT_ID,
                product_family_id: PRODUCT_FAMILY_ID,
                catalog: true,
                tax_category_id: None,
                icon: None,
                color: None,
            }
            .insert(tx)
            .await?;

            PriceComponentRowNew {
                id: *component_id,
                name: format!("Component {}", i + 1),
                legacy_fee: Some(
                    FeeType::Rate {
                        rates: vec![TermRate {
                            price,
                            term: BillingPeriodEnum::Monthly,
                        }],
                    }
                    .try_into()
                    .unwrap(),
                ),
                plan_version_id,
                product_id: Some(product_id),
                billable_metric_id: None,
                fee_structure: None,
            }
            .insert(tx)
            .await?;
        }

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();

    (plan_version_id, component_ids)
}

/// Create a customer with custom tax rate
async fn create_customer_with_tax(conn: &mut PgConn) -> CustomerId {
    use diesel_models::customers::CustomerRowNew;

    let customer_id = CustomerId::from_proto(Uuid::new_v4().to_string()).unwrap();

    let address = Address {
        line1: Some("123 Test Street".to_string()),
        line2: None,
        city: Some("Test City".to_string()),
        country: Some(CountryCode::from_str("FR").expect("failed to parse country code")),
        state: Some("Test State".to_string()),
        zip_code: Some("12345".to_string()),
    };

    let customer_row = CustomerRowNew {
        timezone: common_domain::timezone::Timezone::UTC,
        id: customer_id,
        name: format!("Credit Note Test Customer {}", Uuid::new_v4()),
        created_at: Some(chrono::Utc::now().naive_utc()),
        tenant_id: TENANT_ID,
        alias: None,
        currency: Some("EUR".to_string()),
        invoicing_entity_id: INVOICING_ENTITY_ID,
        billing_address: Some(serde_json::to_value(&address).unwrap()),
        shipping_address: None,
        billing_email: None,
        current_payment_method_id: None,
        vat_number: Some("FR12345678901".to_string()),
        legal_number: None,
        buyer_reference: None,
        electronic_address_scheme: None,
        electronic_address: None,
        custom_taxes: serde_json::to_value(vec![CustomerTaxRate {
            tax_code: "vat".to_string(),
            name: "VAT".to_string(),
            rate: dec!(0.10), // 10% tax
        }])
        .unwrap(),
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

// =============================================================================
// Corrected invoice annexes
// =============================================================================

fn sample_annex(rows: usize) -> meteroid_domain::invoices::InvoiceAnnex {
    use meteroid_domain::invoices::{
        InvoiceAnnex, InvoiceAnnexCell, InvoiceAnnexGroup, InvoiceAnnexRow, InvoiceAnnexTable,
    };

    InvoiceAnnex {
        title: "Event detail".to_string(),
        description: Some("Billed events".to_string()),
        table: InvoiceAnnexTable {
            columns: vec!["Event".to_string(), "Quantity".to_string()],
            groups: vec![InvoiceAnnexGroup {
                heading: Some("April".to_string()),
                rows: (0..rows)
                    .map(|i| InvoiceAnnexRow {
                        cells: vec![
                            InvoiceAnnexCell::Text(format!("evt-{i}")),
                            InvoiceAnnexCell::Number(Decimal::from(i as i64 + 1)),
                        ],
                        emphasis: false,
                    })
                    .collect(),
            }],
        },
    }
}

/// Writes an annex snapshot straight onto a finalized invoice row, standing in for the
/// resolution that ran when it was issued.
async fn set_invoice_annexes(
    conn: &mut PgConn,
    invoice_id: common_domain::ids::InvoiceId,
    annexes: &[meteroid_domain::invoices::InvoiceAnnex],
) {
    use diesel::prelude::*;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::invoice;

    diesel::update(invoice::table.filter(invoice::id.eq(invoice_id)))
        .set(invoice::annexes.eq(serde_json::to_value(annexes).unwrap()))
        .execute(conn)
        .await
        .unwrap();
}

/// The events a finalized invoice details were already billed and issued, so the correction
/// inherits its parent's appendix instead of re-deriving one, and keeps whatever the operator
/// edits into it — finalization must not regenerate it.
#[tokio::test]
async fn test_corrected_invoice_inherits_and_freezes_parent_annexes() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    let mut conn = store.pool.get().await.unwrap();
    set_invoice_annexes(&mut conn, invoice.id, &[sample_annex(3)]).await;

    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let corrected = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();

    assert_eq!(
        corrected.annexes,
        vec![sample_annex(3)],
        "the correction should carry the parent's frozen appendix"
    );

    // The operator drops a row (the corresponding usage was over-billed).
    let edited = services
        .update_draft_invoice(
            corrected.id,
            TENANT_ID,
            meteroid_domain::UpdateInvoiceParams {
                memo: None,
                reference: None,
                purchase_order: None,
                due_date: None,
                line_items: None,
                discount: None,
                customer_details: None,
                invoicing_entity_id: None,
                annexes: Some(vec![sample_annex(2)]),
                custom_properties: None,
            },
        )
        .await
        .expect("annexes should be editable on a correction");

    assert_eq!(edited.invoice.annexes, vec![sample_annex(2)]);

    let finalized = services
        .finalize_invoice(common_domain::actor::Actor::System, corrected.id, TENANT_ID)
        .await
        .unwrap();

    assert_eq!(
        finalized.invoice.annexes,
        vec![sample_annex(2)],
        "finalization must issue the edited appendix, not a re-derived one"
    );
}

/// A plain (non-correction) draft, copied off a finalized invoice.
pub(crate) async fn insert_plain_draft(
    store: &meteroid_store::Store,
    from: &meteroid_domain::Invoice,
) -> meteroid_domain::Invoice {
    store
        .insert_invoice(meteroid_domain::InvoiceNew {
            status: InvoiceStatusEnum::Draft,
            tenant_id: from.tenant_id,
            customer_id: from.customer_id,
            // Standalone: a second Recurring draft would collide with the parent on the
            // one-invoice-per-subscription-period constraint.
            subscription_id: None,
            plan_version_id: from.plan_version_id,
            invoice_type: meteroid_domain::InvoiceType::OneOff,
            cycle_index: None,
            currency: from.currency.clone(),
            line_items: from.line_items.clone(),
            coupons: vec![],
            data_updated_at: None,
            invoice_date: from.invoice_date,
            billing_period_start: from.billing_period_start,
            tax_inclusive: false,
            finalized_at: None,
            subtotal: from.subtotal,
            discount: from.discount,
            tax_amount: from.tax_amount,
            total: from.total,
            amount_due: from.total,
            applied_credits: 0,
            promotional_credits: 0,
            payment_terms: PaymentTerms::following(
                from.invoice_date,
                from.payment_terms.net_terms(),
            ),
            invoice_number: "draft".to_string(),
            reference: None,
            purchase_order: None,
            memo: None,
            plan_name: from.plan_name.clone(),
            customer_details: from.customer_details.clone(),
            seller_details: from.seller_details.clone(),
            auto_advance: false,
            payment_status: meteroid_domain::InvoicePaymentStatus::Unpaid,
            tax_breakdown: from.tax_breakdown.clone(),
            manual: false,
            invoicing_entity_id: from.invoicing_entity_id,
            parent_invoice_id: None,
            consolidated_into_invoice_id: None,
            annexes: vec![],
            custom_properties: serde_json::Value::Null,
        })
        .await
        .expect("failed to insert draft invoice")
}

/// An annex edit on a plain draft takes ownership of it like a line edit: finalization issues the
/// edited appendix instead of re-deriving one that would contradict the edited lines.
#[tokio::test]
async fn test_annex_edit_on_a_plain_draft_freezes_it() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    let draft = insert_plain_draft(&store, &invoice).await;

    let edited = services
        .update_draft_invoice(
            draft.id,
            TENANT_ID,
            meteroid_domain::UpdateInvoiceParams {
                memo: None,
                reference: None,
                purchase_order: None,
                due_date: None,
                line_items: None,
                discount: None,
                customer_details: None,
                invoicing_entity_id: None,
                annexes: Some(vec![sample_annex(1)]),
                custom_properties: None,
            },
        )
        .await
        .expect("annexes should be editable on a plain draft");

    assert_eq!(edited.invoice.annexes, vec![sample_annex(1)]);
    assert!(edited.invoice.manually_edited_at.is_some());

    let finalized = services
        .finalize_invoice(common_domain::actor::Actor::System, draft.id, TENANT_ID)
        .await
        .unwrap();

    assert_eq!(finalized.invoice.annexes, vec![sample_annex(1)]);
}

/// The escape hatch: a correction whose parent carried no (or a stale) appendix can rebuild one
/// from the billed period's events on demand. Everything else keeps the inherited snapshot.
#[tokio::test]
async fn test_regenerate_annexes_on_correction_rederives_from_templates() {
    use meteroid_domain::invoice_annex_templates::{
        AnnexDefinition, AnnexTemplateNew, StaticTextDefinition,
    };
    use meteroid_testkit::annex_templates::{
        create_annex_template, set_plan_version_annex_templates,
    };

    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    let mut conn = store.pool.get().await.unwrap();
    set_invoice_annexes(&mut conn, invoice.id, &[sample_annex(3)]).await;

    let template = create_annex_template(
        &store,
        AnnexTemplateNew {
            tenant_id: TENANT_ID,
            name: "Terms".to_string(),
            definition: AnnexDefinition::StaticText(StaticTextDefinition {
                title: "Contract terms".to_string(),
                description: Some("As agreed".to_string()),
            }),
        },
    )
    .await;

    set_plan_version_annex_templates(
        &store,
        TENANT_ID,
        invoice.plan_version_id.unwrap(),
        &[template.id],
    )
    .await;

    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let corrected = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();
    assert_eq!(
        corrected.annexes,
        vec![sample_annex(3)],
        "the correction still inherits, rather than deriving, on creation"
    );

    let regenerated = services
        .regenerate_invoice_annexes(TENANT_ID, corrected.id)
        .await
        .unwrap();

    let annexes = regenerated.invoice.annexes;
    assert_eq!(annexes.len(), 1);
    assert_eq!(annexes[0].title, "Contract terms");
    assert_eq!(annexes[0].description.as_deref(), Some("As agreed"));
}

/// A hand-edited draft keeps its stored appendix through refreshes, so it gets the same rebuild
/// as a correction once the events behind it are fixed.
#[tokio::test]
async fn test_regenerate_annexes_on_a_hand_edited_draft() {
    use meteroid_domain::invoice_annex_templates::{
        AnnexDefinition, AnnexTemplateNew, StaticTextDefinition,
    };
    use meteroid_testkit::annex_templates::{
        create_annex_template, set_plan_version_annex_templates,
    };

    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    let draft = insert_plain_draft(&store, &invoice).await;
    let edited = services
        .update_draft_invoice(
            draft.id,
            TENANT_ID,
            meteroid_domain::UpdateInvoiceParams {
                memo: None,
                reference: None,
                purchase_order: None,
                due_date: None,
                line_items: None,
                discount: None,
                customer_details: None,
                invoicing_entity_id: None,
                annexes: Some(vec![sample_annex(3)]),
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    assert!(edited.invoice.manually_edited_at.is_some());

    let template = create_annex_template(
        &store,
        AnnexTemplateNew {
            tenant_id: TENANT_ID,
            name: "Terms".to_string(),
            definition: AnnexDefinition::StaticText(StaticTextDefinition {
                title: "Contract terms".to_string(),
                description: None,
            }),
        },
    )
    .await;
    set_plan_version_annex_templates(
        &store,
        TENANT_ID,
        invoice.plan_version_id.unwrap(),
        &[template.id],
    )
    .await;

    let regenerated = services
        .regenerate_invoice_annexes(TENANT_ID, draft.id)
        .await
        .expect("a plain draft can rebuild its annexes");

    let titles: Vec<_> = regenerated
        .invoice
        .annexes
        .iter()
        .map(|annex| annex.title.as_str())
        .collect();
    assert_eq!(titles, vec!["Contract terms"]);
}

/// A hand-added row must be exactly as wide as the annex has columns: the renderer flattens rows
/// into a fixed grid, so a short or long one shifts every cell after it instead of failing.
#[tokio::test]
async fn test_annex_row_width_is_enforced() {
    use meteroid_domain::invoices::{InvoiceAnnexCell, InvoiceAnnexRow};

    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;

    let mut conn = store.pool.get().await.unwrap();
    set_invoice_annexes(&mut conn, invoice.id, &[sample_annex(2)]).await;

    create_and_finalize_debt_cancellation_cn(&store, &invoice).await;

    let corrected = services
        .create_corrected_invoice_from(TENANT_ID, invoice.id)
        .await
        .unwrap();

    let with_row = |cells: Vec<InvoiceAnnexCell>| {
        let mut annex = sample_annex(2);
        annex.table.groups[0].rows.push(InvoiceAnnexRow {
            cells,
            emphasis: false,
        });
        vec![annex]
    };

    let update = |annexes| meteroid_domain::UpdateInvoiceParams {
        memo: None,
        reference: None,
        purchase_order: None,
        due_date: None,
        line_items: None,
        discount: None,
        customer_details: None,
        invoicing_entity_id: None,
        annexes: Some(annexes),
        custom_properties: None,
    };

    // Two columns, one cell: rejected.
    let err = services
        .update_draft_invoice(
            corrected.id,
            TENANT_ID,
            update(with_row(vec![InvoiceAnnexCell::Text("evt-x".to_string())])),
        )
        .await
        .expect_err("a row narrower than the table must be refused");

    assert!(
        format!("{err:?}").contains("cells but 2 columns"),
        "error should name the mismatch: {err:?}"
    );

    // Two columns, two cells: accepted.
    let accepted = with_row(vec![
        InvoiceAnnexCell::Text("evt-x".to_string()),
        InvoiceAnnexCell::Number(Decimal::from(9)),
    ]);

    let updated = services
        .update_draft_invoice(corrected.id, TENANT_ID, update(accepted.clone()))
        .await
        .expect("a row matching the column count is accepted");

    assert_eq!(updated.invoice.annexes, accepted);
    assert_eq!(updated.invoice.annexes[0].table.groups[0].rows.len(), 3);
}

#[tokio::test]
async fn test_credit_note_number_follows_entity_pattern() {
    use chrono::Datelike;

    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;

    let rejected = store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                credit_note_number_pattern: Some("AV-{YYYY}".to_string()),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await;
    assert!(
        rejected.is_err(),
        "a pattern without {{number}} must be rejected"
    );

    store
        .patch_invoicing_entity(
            common_domain::actor::Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                credit_note_number_pattern: Some("AV-{YYYY}-{number:3}".to_string()),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .unwrap();

    let draft = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    let finalized = store
        .finalize_credit_note(common_domain::actor::Actor::System, TENANT_ID, draft.id)
        .await
        .unwrap();

    assert_eq!(
        finalized.credit_note_number,
        format!("AV-{}-001", chrono::Utc::now().year())
    );
}

/// A debt cancellation written by a pod on the previous release (no `debt_cancelled_amount_cents`)
/// still cancels its whole total: the column is stated by the row itself, so finalizing settles
/// the invoice and voiding restores the exact amount due.
#[tokio::test]
async fn test_debt_cancellation_written_without_the_cancelled_amount_still_cancels_the_debt() {
    use diesel_async::SimpleAsyncConnection;

    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;
    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();

    // Re-written as the previous release inserts it: the column left at its default of 0.
    let mut conn = store.pool.get().await.unwrap();
    conn.batch_execute(&format!(
        "WITH old AS (DELETE FROM credit_note WHERE id = '{id}' RETURNING *)
         INSERT INTO credit_note
         SELECT (jsonb_populate_record(NULL::credit_note,
                    to_jsonb(old) || '{{\"debt_cancelled_amount_cents\": 0}}'::jsonb)).*
         FROM old;",
        id = credit_note.id.as_uuid()
    ))
    .await
    .unwrap();
    drop(conn);

    let stored = store
        .get_credit_note_by_id(TENANT_ID, credit_note.id)
        .await
        .unwrap();
    assert_eq!(stored.debt_cancelled_amount_cents, stored.total.abs());
    assert_eq!(stored.debt_cancelled_amount_cents, invoice.amount_due);

    let finalized = store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .unwrap();
    let settled = fetch_invoice(&store, invoice.id).await;
    assert_eq!(settled.amount_due, 0);
    assert_eq!(
        settled.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Paid
    );

    store
        .void_credit_note(common_domain::actor::Actor::System, TENANT_ID, finalized.id)
        .await
        .unwrap();
    let reverted = fetch_invoice(&store, invoice.id).await;
    assert_eq!(reverted.amount_due, invoice.amount_due);
    assert_eq!(
        reverted.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );
}

/// Starter's January (29.00 + 10.00) credited in full with the default kind and reissued, the copy
/// issued, cancelled from Jan 16: the reissue corrects the original, so only the copy gives back
/// its unused 16 of 31 days, 1497 and 516.
/// Rules: R-082, R-077
#[tokio::test]
async fn a_reissued_invoice_gives_back_only_its_unused_days() {
    use common_domain::actor::Actor;
    use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;

    let env = crate::harness::test_env_with_seed(SeedLevel::PLANS).await;
    let at = |d: u32| {
        NaiveDate::from_ymd_opt(2024, 1, d)
            .unwrap()
            .utc_and_hms_opt(1, 0, 0)
            .unwrap()
            .and_utc()
    };
    env.set_now(at(1));
    let id = crate::harness::subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let original = env.get_invoices(id).await[0].clone();
    assert_eq!(original.total, 3_900);
    env.set_now(at(5));
    let (_, copy) = env
        .services()
        .create_and_finalize_credit_note_with_reissue(
            Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: original.id,
                line_items: vec![],
                reason: Some("Wrong billing details".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
            true,
            meteroid_domain::enums::OperatorNoteKind::default(),
        )
        .await
        .expect("credit and reissue");
    let copy = copy.expect("the reissued draft");
    env.manual_finalize_invoice(copy.id)
        .await
        .expect("issue the copy");

    env.services()
        .cancel_subscription(
            Actor::System,
            id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Date(NaiveDate::from_ymd_opt(2024, 1, 16).unwrap()),
        )
        .await
        .expect("cancel mid-period");
    env.set_now(at(16));
    env.process_cycles().await;
    env.process_cycles().await;

    let lines_of = |notes: Vec<meteroid_domain::CreditNote>| {
        let mut lines: Vec<(String, i64)> = notes
            .iter()
            .flat_map(|note| note.line_items.iter())
            .map(|line| (line.name.clone(), line.amount_subtotal))
            .collect();
        lines.sort();
        lines
    };
    let on_copy = env
        .store()
        .list_credit_notes_by_invoice_id(TENANT_ID, copy.id)
        .await
        .expect("notes on the copy");
    assert_eq!(on_copy.len(), 1);
    assert_eq!(
        lines_of(on_copy),
        vec![
            ("Platform Fee".to_owned(), -1_497),
            ("Seats".to_owned(), -516)
        ]
    );
    let on_original = env
        .store()
        .list_credit_notes_by_invoice_id(TENANT_ID, original.id)
        .await
        .expect("notes on the original");
    assert_eq!(on_original.len(), 1, "the reissue's note alone");
}

/// Starter's Platform Fee row made unresolvable (its charge now claims a one-time shape its rate
/// price cannot price): the subscription still reads, the row flagged unpriced, and billing it
/// fails with billing's own error; its line cannot be credited by quantity (by amount instead),
/// while a note crediting the Seats line by quantity is still modelled, 1000 (A12).
#[tokio::test]
async fn an_unresolvable_priced_row_reads_flagged_and_refuses_billing_and_quantity_credits() {
    use common_domain::actor::Actor;
    use diesel_models::run::RunQueryDsl;
    use meteroid_domain::errors::StoreError;
    use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

    let env = crate::harness::test_env_with_seed(SeedLevel::PLANS).await;
    env.set_now(
        NaiveDate::from_ymd_opt(2024, 1, 1)
            .unwrap()
            .utc_and_hms_opt(1, 0, 0)
            .unwrap()
            .and_utc(),
    );
    let id = crate::harness::subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let january = env.get_invoices(id).await[0].clone();
    diesel::sql_query(
        "UPDATE price_component SET fee_structure = jsonb_build_object('type', 'OneTime') \
         WHERE id = $1",
    )
    .bind::<diesel::sql_types::Uuid, _>(COMP_STARTER_PLATFORM_FEE_ID.as_uuid())
    .execute(&mut env.conn().await)
    .await
    .expect("the charge's shape broken");

    let details = env
        .store()
        .get_subscription_details(TENANT_ID, id)
        .await
        .expect("a subscription with an unresolvable priced row still reads");
    let platform = details
        .price_components
        .iter()
        .find(|c| c.name == "Platform Fee")
        .expect("the platform fee shown");
    assert_eq!(details.unpriced_rows, vec![platform.id.as_uuid()]);
    let refused = env
        .services()
        .compute_upcoming_invoice(&details)
        .await
        .expect_err("billing an unresolvable priced row is an error");
    assert!(
        matches!(
            refused.downcast_ref::<meteroid_store::services::evaluate::load::FactsError>(),
            Some(meteroid_store::services::evaluate::load::FactsError::UnpricedFee { .. })
        ),
        "{refused:?}"
    );

    let line_of = |name: &str| {
        january
            .line_items
            .iter()
            .find(|line| line.name == name)
            .expect("the line")
            .local_id
            .clone()
    };
    let by_quantity = env
        .store()
        .create_credit_note(
            Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: january.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: line_of("Platform Fee"),
                    quantity: dec!(1),
                }],
                reason: Some("The platform fee refunded".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .expect_err("an unresolvable line is not credited by quantity");
    assert!(
        matches!(
            by_quantity.current_context(),
            StoreError::InvalidArgument(why) if why.contains("no longer resolves")
        ),
        "{by_quantity:?}"
    );

    let seats = january
        .line_items
        .iter()
        .find(|line| line.name == "Seats")
        .expect("the seats line")
        .local_id
        .clone();
    let note = env
        .store()
        .create_credit_note(
            Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: january.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: seats,
                    quantity: dec!(1),
                }],
                reason: Some("One seat too many".to_string()),
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .expect("the seats line is still credited");
    assert_eq!(note.subtotal, -1_000);
}

// =============================================================================
// Notes and voids decided by the invoice's account
// =============================================================================

async fn credit_of(store: &meteroid_store::Store, customer_id: CustomerId) -> i64 {
    crate::helpers::credit::available(store, TENANT_ID, customer_id, None).await
}

/// A collection committed toward the invoice and not settled yet: a charge in flight.
async fn collection_in_flight(
    store: &meteroid_store::Store,
    invoice: &meteroid_domain::Invoice,
    amount: i64,
) {
    let mut conn = store.pool.get().await.unwrap();
    diesel_models::payments::PaymentTransactionRowNew {
        id: common_domain::ids::PaymentTransactionId::new(),
        tenant_id: TENANT_ID,
        invoice_id: Some(invoice.id),
        provider_transaction_id: Some("pi_in_flight".to_string()),
        amount,
        currency: invoice.currency.clone(),
        payment_method_id: None,
        status: diesel_models::enums::PaymentStatusEnum::Pending,
        payment_type: diesel_models::enums::PaymentTypeEnum::Payment,
        error_type: None,
        processed_at: None,
        checkout_session_id: None,
        pending_plan_version_id: None,
        next_action: None,
        initiated_by_customer_id: None,
        pending_provider_intent_id: None,
        pending_connection_id: None,
        parent_transaction_id: None,
        credit_note_id: None,
        refund_mode: None,
        reversal_reason: None,
    }
    .insert(&mut conn)
    .await
    .expect("insert the in-flight collection");
}

async fn pay_part(
    services: &meteroid_store::Services,
    store: &meteroid_store::Store,
    invoice: &meteroid_domain::Invoice,
    amount: Decimal,
) -> meteroid_domain::payment_transactions::PaymentTransaction {
    let payment = services
        .add_manual_payment_transaction(
            common_domain::actor::Actor::System,
            TENANT_ID,
            invoice.id,
            amount,
            invoice.created_at.and_utc().fixed_offset(),
            None,
        )
        .await
        .unwrap();
    run_once_invoice_orchestration(Arc::new(store.clone()), Arc::new(services.clone())).await;
    payment
}

/// The account's example: a 100.00 invoice that drew 30.00 of credit, then got 20.00 in cash,
/// 50.00 still due. Returns the invoice and its settled payment.
async fn invoice_paid_partly_with_credits() -> (
    meteroid_it::container::MeteroidSetup,
    meteroid_store::Services,
    meteroid_store::Store,
    meteroid_domain::Invoice,
    meteroid_domain::payment_transactions::PaymentTransaction,
) {
    let (setup, services, store, invoice) = setup_unpaid_invoice_with_credit(3_000).await;
    assert_eq!(invoice.total, 10_000);
    assert_eq!(invoice.applied_credits, 3_000);
    assert_eq!(invoice.amount_due, 7_000);

    let payment = pay_part(&services, &store, &invoice, dec!(20.00)).await;

    let invoice = fetch_invoice(&store, invoice.id).await;
    assert_eq!(invoice.amount_due, 5_000);
    assert_eq!(
        invoice.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::PartiallyPaid
    );
    assert_eq!(credit_of(&store, invoice.customer_id).await, 0);
    (setup, services, store, invoice, payment)
}

/// A Refund note crediting `amounts` (line subtotal, cents credited on it) of the invoice.
async fn draft_refund_note(
    store: &meteroid_store::Store,
    invoice: &meteroid_domain::Invoice,
    amounts: &[(i64, i64)],
) -> meteroid_domain::StoreResult<meteroid_domain::CreditNote> {
    let line_items = amounts
        .iter()
        .map(|(line_subtotal, amount_cents)| CreditLineItem::Amount {
            local_id: invoice
                .line_items
                .iter()
                .find(|l| l.amount_subtotal == *line_subtotal)
                .expect("line with that subtotal")
                .local_id
                .clone(),
            amount_cents: *amount_cents,
        })
        .collect();
    store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items,
                reason: None,
                memo: None,
                credit_type: CreditType::Refund,
                custom_properties: None,
            },
        )
        .await
}

async fn finalize_note(
    store: &meteroid_store::Store,
    note: &meteroid_domain::CreditNote,
) -> meteroid_domain::CreditNote {
    store
        .finalize_credit_note(common_domain::actor::Actor::System, TENANT_ID, note.id)
        .await
        .unwrap()
}

async fn refund_offline(
    services: &meteroid_store::Services,
    payment: &meteroid_domain::payment_transactions::PaymentTransaction,
    credit_note_id: common_domain::ids::CreditNoteId,
    amount: i64,
) -> meteroid_domain::StoreResult<meteroid_domain::payment_transactions::PaymentTransaction> {
    services
        .record_offline_refund(
            common_domain::actor::Actor::System,
            TENANT_ID,
            meteroid_store::services::OfflineRefundCommand {
                parent_transaction_id: payment.id,
                amount,
                credit_note_id: Some(credit_note_id),
                refund_date: chrono::Utc::now().naive_utc(),
                reference: None,
                reason: None,
            },
        )
        .await
}

/// Credit goes back first: a 20.00 note returns 20.00 of the 30.00 drawn and no cash. The invoice
/// now bills 80.00 against 10.00 of credit and 20.00 of cash: 50.00 is still due. Split in
/// proportion to the total, it returned 6.00 of credit, promised 14.00 of cash and due read 30.00.
/// Rules: R-126, R-125
#[tokio::test]
async fn test_refund_note_returns_credits_first_and_keeps_amount_due() {
    let (_setup, _services, store, invoice, _payment) = invoice_paid_partly_with_credits().await;

    let draft = draft_refund_note(&store, &invoice, &[(4_000, 2_000)])
        .await
        .unwrap();
    assert_eq!(draft.total, -2_000);
    assert_eq!(
        (draft.credited_amount_cents, draft.refunded_amount_cents),
        (2_000, 0),
        "the draft is split credits first"
    );
    let note = finalize_note(&store, &draft).await;

    assert_eq!(note.credited_amount_cents, 2_000, "credits go back first");
    assert_eq!(note.refunded_amount_cents, 0, "no cash is owed back");
    assert_eq!(note.debt_cancelled_amount_cents, 0);
    assert_eq!(credit_of(&store, invoice.customer_id).await, 2_000);

    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(
        after.amount_due, 5_000,
        "80.00 - 10.00 of credit - 20.00 of cash"
    );
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::PartiallyPaid
    );
    let refunds = store
        .get_credit_note_refunds(TENANT_ID, note.id)
        .await
        .unwrap();
    assert_eq!(refunds.refundable_cents, 0, "nothing to refund in cash");
}

/// A full Refund note would promise back 70.00 of cash on a 20.00 payment: refused, the unpaid
/// part is a debt cancellation. A 50.00 note returns the 30.00 of credit and exactly the 20.00 paid,
/// and no refund draws more on it.
/// Rules: R-126
#[tokio::test]
async fn test_refund_note_cash_never_exceeds_cash_paid() {
    let (_setup, services, store, invoice, payment) = invoice_paid_partly_with_credits().await;

    let err = draft_refund_note(&store, &invoice, &[])
        .await
        .expect_err("a 100.00 refund on 30.00 of credit and 20.00 of cash must be refused");
    assert!(
        format!("{err:?}").contains("DebtCancellation"),
        "unexpected error: {err:?}"
    );

    let draft = draft_refund_note(&store, &invoice, &[(4_000, 4_000), (1_000, 1_000)])
        .await
        .unwrap();
    assert_eq!(draft.total, -5_000);
    let note = finalize_note(&store, &draft).await;
    assert_eq!(note.credited_amount_cents, 3_000);
    assert_eq!(
        note.refunded_amount_cents, 2_000,
        "capped at the 20.00 paid"
    );
    assert_eq!(note.debt_cancelled_amount_cents, 0);
    assert_eq!(credit_of(&store, invoice.customer_id).await, 3_000);

    // The promised cash leaves the invoice with the note: 50.00 billed, nothing paying it.
    let promised = fetch_invoice(&store, invoice.id).await;
    assert_eq!(promised.amount_due, 5_000);
    assert_eq!(
        promised.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );
    let refunds = store
        .get_credit_note_refunds(TENANT_ID, note.id)
        .await
        .unwrap();
    assert_eq!(refunds.refundable_cents, 2_000);

    let err = refund_offline(&services, &payment, note.id, 2_001)
        .await
        .expect_err("more than the note allows");
    assert!(
        format!("{err:?}").contains("exceeds"),
        "unexpected error: {err:?}"
    );
    refund_offline(&services, &payment, note.id, 2_000)
        .await
        .unwrap();

    let refunds = store
        .get_credit_note_refunds(TENANT_ID, note.id)
        .await
        .unwrap();
    assert_eq!(
        (
            refunds.refundable_cents,
            refunds.refunded_cents,
            refunds.pending_cents
        ),
        (0, 2_000, 0)
    );
    assert_eq!(credit_of(&store, invoice.customer_id).await, 3_000);
    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(after.amount_due, 5_000, "the unpaid 50.00 is still owed");
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );
}

/// Two partial notes cross from credit to cash: 20.00 (all credit), then 30.00 (the last 10.00 of
/// credit and the 20.00 paid). A third note finds nothing left to give back. What is due never
/// moves: each note takes off the invoice what it gives back.
/// Rules: R-126
#[tokio::test]
async fn test_successive_refund_notes_cross_from_credits_to_cash() {
    let (_setup, services, store, invoice, payment) = invoice_paid_partly_with_credits().await;

    let first = draft_refund_note(&store, &invoice, &[(4_000, 2_000)])
        .await
        .unwrap();
    let first = finalize_note(&store, &first).await;
    assert_eq!(
        (first.credited_amount_cents, first.refunded_amount_cents),
        (2_000, 0)
    );
    assert_eq!(fetch_invoice(&store, invoice.id).await.amount_due, 5_000);

    let second = draft_refund_note(&store, &invoice, &[(3_000, 3_000)])
        .await
        .unwrap();
    let second = finalize_note(&store, &second).await;
    assert_eq!(
        (second.credited_amount_cents, second.refunded_amount_cents),
        (1_000, 2_000),
        "the 10.00 of credit left, then cash"
    );
    assert_eq!(credit_of(&store, invoice.customer_id).await, 3_000);
    assert_eq!(
        fetch_invoice(&store, invoice.id).await.amount_due,
        5_000,
        "50.00 billed, nothing left paying it"
    );

    let err = draft_refund_note(&store, &invoice, &[(1_000, 1_000)])
        .await
        .expect_err("no credit and no refundable cash left");
    assert!(
        format!("{err:?}").contains("DebtCancellation"),
        "unexpected error: {err:?}"
    );

    refund_offline(&services, &payment, second.id, 2_000)
        .await
        .unwrap();
    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(
        after.amount_due, 5_000,
        "the refund pays out what the note already took off"
    );
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );
}

/// A draft DebtCancellation note is checked against what the invoice owed when drafted. A payment
/// landing before its finalization shrinks that, and the note is then refused rather than cancel
/// more than is due.
/// Rules: R-126
#[tokio::test]
async fn test_debt_cancellation_rechecked_when_payment_lands_before_finalize() {
    let (_setup, services, store, invoice) = setup_unpaid_invoice().await;
    assert_eq!(
        invoice.amount_due, 10_000,
        "10 + 20 + 30 + 40 EUR of components"
    );

    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(credit_note.total, -10_000);
    assert_eq!(credit_note.debt_cancelled_amount_cents, 10_000);

    pay_part(&services, &store, &invoice, dec!(30.00)).await;
    assert_eq!(fetch_invoice(&store, invoice.id).await.amount_due, 7_000);

    let err = store
        .finalize_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            credit_note.id,
        )
        .await
        .expect_err("cancelling 100.00 of a 70.00 debt must be refused");
    assert!(
        format!("{err:?}").contains("cannot cancel more than the invoice's amount due"),
        "unexpected error: {err:?}"
    );

    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(after.amount_due, 7_000);
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::PartiallyPaid
    );
    let note = store
        .get_credit_note_by_id(TENANT_ID, credit_note.id)
        .await
        .unwrap();
    assert_eq!(note.status, meteroid_domain::enums::CreditNoteStatus::Draft);
}

/// Voiding a DebtCancellation note raises what is owed. A collection in flight is already
/// collecting the lower amount, so the void is refused and the invoice keeps what it owes.
/// Rules: R-126
#[tokio::test]
async fn test_debt_cancellation_void_refused_while_payment_in_flight() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice().await;
    let cancelled_line = &invoice.line_items[0];

    let credit_note = store
        .create_credit_note(
            common_domain::actor::Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: invoice.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: cancelled_line.local_id.clone(),
                    quantity: dec!(1),
                }],
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    let finalized = finalize_note(&store, &credit_note).await;
    assert_eq!(
        finalized.debt_cancelled_amount_cents,
        cancelled_line.amount_total
    );

    let owed = invoice.amount_due - cancelled_line.amount_total;
    assert_eq!(fetch_invoice(&store, invoice.id).await.amount_due, owed);

    collection_in_flight(&store, &invoice, owed).await;

    let err = store
        .void_credit_note(common_domain::actor::Actor::System, TENANT_ID, finalized.id)
        .await
        .expect_err("voiding under a collection in flight must be refused");
    assert!(
        format!("{err:?}").contains("while a payment is in flight"),
        "unexpected error: {err:?}"
    );

    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(after.amount_due, owed);
    assert_eq!(
        after.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );
    let note = store
        .get_credit_note_by_id(TENANT_ID, finalized.id)
        .await
        .unwrap();
    assert_eq!(
        note.status,
        meteroid_domain::enums::CreditNoteStatus::Finalized
    );
}

/// A collection in flight is collecting the invoice: voiding it would leave the money landing on a
/// void invoice, so the void is refused and the credit it drew stays drawn.
/// Rules: R-128
#[tokio::test]
async fn test_void_refused_while_payment_in_flight() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice_with_credit(3_000).await;
    assert_eq!(invoice.applied_credits, 3_000);
    collection_in_flight(&store, &invoice, invoice.amount_due).await;

    let err = store
        .void_invoice(common_domain::actor::Actor::System, invoice.id, TENANT_ID)
        .await
        .expect_err("voiding under a collection in flight must be refused");
    assert!(
        format!("{err:?}").contains("while a payment is in flight"),
        "unexpected error: {err:?}"
    );

    let after = fetch_invoice(&store, invoice.id).await;
    assert_eq!(after.status, InvoiceStatusEnum::Finalized);
    assert_eq!(after.amount_due, 7_000);
    assert_eq!(credit_of(&store, invoice.customer_id).await, 0);
    assert!(
        store
            .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
            .await
            .unwrap()
            .is_empty(),
        "no void note"
    );
}

/// A 100.00 invoice drawing 30.00 of credit, 20.00 of it refunded by a note (credits first): the
/// void gives back the 10.00 still on the invoice, never the 30.00 again. Before, a void reversed
/// what it took as every draw.
/// Rules: R-128, R-126
#[tokio::test]
async fn test_void_after_a_credits_first_refund_returns_only_the_credit_left() {
    let (_setup, _services, store, invoice) = setup_unpaid_invoice_with_credit(3_000).await;
    assert_eq!(invoice.applied_credits, 3_000);
    assert_eq!(credit_of(&store, invoice.customer_id).await, 0);

    let draft = draft_refund_note(&store, &invoice, &[(4_000, 2_000)])
        .await
        .unwrap();
    let refund = finalize_note(&store, &draft).await;
    assert_eq!(
        (
            refund.credited_amount_cents,
            refund.refunded_amount_cents,
            refund.debt_cancelled_amount_cents
        ),
        (2_000, 0, 0),
        "nothing was paid in cash: the note returns credit only"
    );
    assert_eq!(credit_of(&store, invoice.customer_id).await, 2_000);
    let refunded = fetch_invoice(&store, invoice.id).await;
    assert_eq!(
        refunded.amount_due, 7_000,
        "80.00 billed, 10.00 of credit left"
    );
    assert_eq!(
        refunded.payment_status,
        meteroid_domain::enums::InvoicePaymentStatus::Unpaid
    );

    let voided = store
        .void_invoice(common_domain::actor::Actor::System, invoice.id, TENANT_ID)
        .await
        .unwrap()
        .invoice;
    assert_eq!(voided.status, InvoiceStatusEnum::Void);
    assert_eq!(
        credit_of(&store, invoice.customer_id).await,
        3_000,
        "20.00 from the note, the 10.00 left from the void"
    );

    let notes = store
        .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
        .await
        .unwrap();
    assert_eq!(notes.len(), 2);
    let void_note = notes
        .iter()
        .find(|note| note.id != refund.id)
        .expect("the void note");
    assert_eq!(void_note.total, -8_000, "what the invoice still billed");
    assert_eq!(
        (
            void_note.credited_amount_cents,
            void_note.refunded_amount_cents,
            void_note.debt_cancelled_amount_cents
        ),
        (0, 0, 0),
        "the void returns the draws itself"
    );
}
