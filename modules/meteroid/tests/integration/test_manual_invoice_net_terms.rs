//! A manual invoice's net terms follow the due date typed on it, and fall back to its invoicing
//! entity's terms when it has none, so the payment terms it states agree with its due date
//! (R-218).
use chrono::{Duration, NaiveDate};
use meteroid_domain::{Invoice, UpdateInvoiceParams};
use meteroid_store::services::{ManualInvoice, ManualInvoiceLine};
use rstest::rstest;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{TestEnv, test_env};

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
}

async fn manual_invoice(env: &TestEnv, due_date: Option<NaiveDate>) -> Invoice {
    env.services()
        .create_manual_invoice(
            TENANT_ID,
            ManualInvoice {
                customer_id: CUST_SPOTIFY_ID,
                currency: "EUR".to_string(),
                invoice_date: day(),
                due_date,
                lines: vec![ManualInvoiceLine {
                    name: "Workshop".to_string(),
                    description: None,
                    quantity: Some(dec!(1)),
                    unit_price: Some(dec!(300)),
                    tax_rate: dec!(0),
                    start_date: day(),
                    end_date: day(),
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
            },
        )
        .await
        .expect("a manual invoice")
}

async fn set_due_date(env: &TestEnv, invoice: &Invoice, due_date: Option<NaiveDate>) -> Invoice {
    env.services()
        .update_draft_invoice(
            invoice.id,
            TENANT_ID,
            UpdateInvoiceParams {
                due_date: Some(due_date),
                ..Default::default()
            },
        )
        .await
        .expect("the due date edited")
        .invoice
}

/// Rules: R-218
#[rstest]
#[tokio::test]
async fn the_net_terms_follow_the_due_date(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let defaulted = manual_invoice(&env, None).await;
    let entity_terms = defaulted.payment_terms.net_terms();
    assert_eq!(
        defaulted.due_date(),
        day() + Duration::days(i64::from(entity_terms)),
        "no due date typed: due the entity's terms after its invoice date"
    );

    let invoice = manual_invoice(&env, Some(day() + Duration::days(60))).await;
    assert_eq!(
        invoice.payment_terms.net_terms(),
        60,
        "the typed due date sets the terms"
    );

    let invoice = set_due_date(&env, &invoice, Some(day() + Duration::days(45))).await;
    assert_eq!(
        invoice.payment_terms.net_terms(),
        45,
        "an edited due date moves them"
    );

    let invoice = set_due_date(&env, &invoice, None).await;
    assert_eq!(
        invoice.payment_terms.net_terms(),
        entity_terms,
        "a cleared due date falls back to the entity's terms"
    );
    assert_eq!(
        invoice.due_date(),
        day() + Duration::days(i64::from(entity_terms))
    );

    let invoice = set_due_date(&env, &invoice, Some(day() + Duration::days(60))).await;
    env.manual_finalize_invoice(invoice.id)
        .await
        .expect("the invoice finalized");
    let issued = env.get_detailed_invoice(invoice.id).await;
    assert_eq!(
        issued.invoice.payment_terms.net_terms(),
        60,
        "the issued invoice keeps them"
    );
}
