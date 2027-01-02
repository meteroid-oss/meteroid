//! A one-off invoice is taxed by its customer's tax status as a subscription's would be: an exempt
//! or reverse-charge customer pays no tax and its invoice states the exemption, one with custom
//! rates pays those, any other the rate typed on each line.
use common_domain::actor::Actor;
use common_domain::ids::CustomerId;
use meteroid_domain::{
    CustomerPatch, CustomerTaxRate, CustomerTaxStatus, Invoice, TaxExemptionType,
};
use meteroid_store::repositories::customers::CustomersInterface;
use rstest::rstest;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{TestEnv, test_env};

fn day() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()
}

fn tax_patch(
    id: CustomerId,
    tax_status: CustomerTaxStatus,
    exemption_reason: Option<&str>,
    custom_taxes: Vec<CustomerTaxRate>,
) -> CustomerPatch {
    CustomerPatch {
        scheduled_timezone_change: None,
        id,
        name: None,
        alias: None,
        billing_email: None,
        invoicing_emails: None,
        phone: None,
        currency: None,
        billing_address: None,
        shipping_address: None,
        invoicing_entity_id: None,
        vat_number: None,
        legal_number: None,
        buyer_reference: None,
        electronic_address: None,
        custom_taxes: Some(custom_taxes),
        current_payment_method_id: None,
        tax_status: Some(tax_status),
        exemption_reason: Some(exemption_reason.map(str::to_string)),
        connected_account_id: None,
        custom_properties: None,
        preferred_locales: None,
        customer_type: None,
        first_name: None,
        last_name: None,
    }
}

/// 300.00 typed at 20%.
async fn workshop(env: &TestEnv, tax_inclusive: bool) -> Invoice {
    env.services()
        .create_manual_invoice(
            TENANT_ID,
            meteroid_store::services::ManualInvoice {
                customer_id: CUST_SPOTIFY_ID,
                currency: "EUR".to_string(),
                invoice_date: day(),
                due_date: None,
                lines: vec![meteroid_store::services::ManualInvoiceLine {
                    name: "Workshop".to_string(),
                    description: None,
                    quantity: Some(dec!(1)),
                    unit_price: Some(dec!(300)),
                    tax_rate: dec!(0.2),
                    start_date: day(),
                    end_date: day(),
                    sub_lines: vec![],
                }],
                discount: None,
                tax_inclusive,
                reference: None,
                purchase_order: None,
                memo: None,
                customer_details: None,
                annexes: vec![],
                custom_properties: serde_json::Value::Null,
            },
        )
        .await
        .expect("a one-off invoice")
}

async fn set_tax(
    env: &TestEnv,
    tax_status: CustomerTaxStatus,
    exemption_reason: Option<&str>,
    custom_taxes: Vec<CustomerTaxRate>,
) {
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            tax_patch(CUST_SPOTIFY_ID, tax_status, exemption_reason, custom_taxes),
        )
        .await
        .expect("the customer's tax status");
}

#[rstest]
#[case::exempt(CustomerTaxStatus::Exempt, TaxExemptionType::TaxExempt)]
#[case::reverse_charge(CustomerTaxStatus::ReverseCharge, TaxExemptionType::ReverseCharge)]
#[tokio::test]
async fn an_exempt_customer_pays_no_tax_and_its_invoice_says_why(
    #[case] status: CustomerTaxStatus,
    #[case] exemption: TaxExemptionType,
) {
    let env = test_env().await;
    let mention = "Steuerbefreit nach § 4 Nr. 22 UStG";
    set_tax(&env, status, Some(mention), vec![]).await;

    for tax_inclusive in [false, true] {
        let invoice = workshop(&env, tax_inclusive).await;
        assert_eq!(invoice.tax_amount, 0, "{tax_inclusive}");
        assert_eq!(invoice.total, 30_000, "{tax_inclusive}");
        assert_eq!(invoice.line_items[0].tax_rate, dec!(0));
        assert_eq!(
            invoice.tax_breakdown.len(),
            1,
            "{:?}",
            invoice.tax_breakdown
        );
        let row = &invoice.tax_breakdown[0];
        assert_eq!(row.exemption_type, Some(exemption.clone()));
        assert_eq!(row.exemption_reason.as_deref(), Some(mention));
        assert_eq!((row.taxable_amount, row.tax_amount), (30_000, 0));
    }
}

#[tokio::test]
async fn custom_rates_replace_the_typed_rate() {
    let env = test_env().await;
    let rates = vec![
        CustomerTaxRate {
            tax_code: "GST-ACC".to_string(),
            name: "GST".to_string(),
            rate: dec!(0.05),
        },
        CustomerTaxRate {
            tax_code: "QST-ACC".to_string(),
            name: "QST".to_string(),
            rate: dec!(0.09975),
        },
    ];
    set_tax(&env, CustomerTaxStatus::Taxable, None, rates).await;

    // 5% of 30000 is 1500, 9.975% is 2992.5, rounded to 2993.
    let invoice = workshop(&env, false).await;
    assert_eq!(invoice.tax_amount, 1_500 + 2_993);
    assert_eq!(invoice.total, 30_000 + 4_493);
    let rows: Vec<_> = invoice
        .tax_breakdown
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.tax_amount,
                row.tax_reference.as_deref(),
                row.exemption_type.clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("GST", 1_500, Some("GST-ACC"), None),
            ("QST", 2_993, Some("QST-ACC"), None)
        ]
    );
}

#[tokio::test]
async fn a_taxable_customer_pays_the_typed_rate() {
    let env = test_env().await;
    let invoice = workshop(&env, false).await;
    assert_eq!(invoice.tax_amount, 6_000);
    assert_eq!(invoice.total, 36_000);
    assert_eq!(invoice.tax_breakdown.len(), 1);
    assert_eq!(invoice.tax_breakdown[0].tax_rate, dec!(0.2));
    assert_eq!(invoice.tax_breakdown[0].exemption_type, None);
}
