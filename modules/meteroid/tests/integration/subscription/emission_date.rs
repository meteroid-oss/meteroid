//! Emission-date stamping at finalization.
//!
//! A draft anchors on `billing_period_start`; finalizing it stamps `invoice_date` with the
//! actual emission day and rebases `due_at` on it, so a draft that outlived its period (grace,
//! catch-up billing of a past start date) is not issued already overdue. Backdated
//! subscriptions (historical imports) keep their period dates.

use chrono::NaiveDate;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, TestEnv, subscription, test_env};
use common_domain::timezone::UtcDayOf;
use meteroid_domain::UpdateInvoiceParams;

/// Catch-up billing of a past period finalizes with today's date and J+net_terms due date.
#[rstest]
#[tokio::test]
async fn test_finalization_stamps_emission_date(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Fires the scheduled finalization of the cycle-0 invoice (its period is long past).
    env.process_cycles().await;

    let today = chrono::Utc::now().utc_day();
    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|i| i.billing_period_start == start_date)
        .expect("invoice for the first period");

    assert!(!invoice.can_edit(), "invoice should be finalized");
    assert_eq!(
        invoice.invoice_date, today,
        "finalized invoice carries the emission date, not the period start"
    );
    let due = invoice.due_date();
    assert_eq!(
        due,
        today + chrono::Duration::days(i64::from(invoice.payment_terms.net_terms())),
        "due date is rebased on the emission date"
    );
}

/// Historical imports (`backdate_invoices`) keep period dating end to end.
#[rstest]
#[tokio::test]
async fn test_backdated_subscription_keeps_period_dates(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .backdate_invoices()
        .create(env.services())
        .await;

    env.process_cycles().await;

    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|i| i.billing_period_start == start_date)
        .expect("invoice for the first period");

    assert!(!invoice.can_edit(), "invoice should be finalized");
    assert_eq!(
        invoice.invoice_date, start_date,
        "backdated invoice keeps its period date"
    );
    assert_eq!(
        invoice.finalized_at.expect("finalized_at").utc_day(),
        start_date,
        "finalized_at is backdated too"
    );
}

/// A due date overridden on a draft is kept when the draft is issued later, its net terms counted
/// from the issue day to it.
/// Rules: R-218
#[rstest]
#[tokio::test]
async fn test_an_overridden_due_date_survives_finalization(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
    let period_2_start = NaiveDate::from_ymd_opt(2024, 2, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        // Its drafts wait for a manual finalize, so the draft shows as issued today.
        .no_auto_advance()
        .create(env.services())
        .await;

    env.process_cycles().await;

    let draft = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|i| i.billing_period_start == period_2_start)
        .expect("invoice for the second period");
    assert!(draft.can_edit(), "invoice should still be a draft");

    let overridden_on = chrono::Utc::now().utc_day();
    let overridden_due = overridden_on + chrono::Duration::days(60);
    env.services()
        .update_draft_invoice(
            draft.id,
            TENANT_ID,
            UpdateInvoiceParams {
                due_date: Some(Some(overridden_due)),
                ..Default::default()
            },
        )
        .await
        .expect("update draft due date");

    common_clock::test::advance(chrono::Duration::days(5));
    env.manual_finalize_invoice(draft.id)
        .await
        .expect("finalize draft");

    let invoice = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|i| i.billing_period_start == period_2_start)
        .expect("invoice for the second period");

    assert!(!invoice.can_edit(), "invoice should be finalized");
    let issued_on = overridden_on + chrono::Duration::days(5);
    assert_eq!(invoice.invoice_date, issued_on);
    assert_eq!(
        invoice.due_date(),
        overridden_due,
        "issued later, it keeps the overridden date"
    );
    assert_eq!(
        invoice.payment_terms.net_terms(),
        55,
        "its terms are counted from the issue day"
    );
}

/// Several past periods finalized the same day must coexist: the duplicate-billing
/// backstop keys on the billing period, not the (now shared) emission date.
#[rstest]
#[tokio::test]
async fn test_catch_up_billing_finalizes_all_periods_same_day(#[future] test_env: TestEnv) {
    let env = test_env.await;

    let start_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(start_date)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    // Three cycles of catch-up billing, all finalizing today.
    env.process_cycles().await;
    env.process_cycles().await;
    env.process_cycles().await;

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(4);

    let today = chrono::Utc::now().utc_day();
    let finalized: Vec<_> = (0..invoices.len())
        .filter(|i| !invoices[*i].can_edit())
        .collect();
    assert!(
        finalized.len() >= 3,
        "several periods finalized the same day"
    );
    for i in finalized {
        invoices.assert().invoice_at(i).has_invoice_date(today);
    }

    // Each finalized invoice settles a distinct period.
    let mut periods: Vec<_> = invoices.iter().map(|i| i.billing_period_start).collect();
    periods.sort();
    periods.dedup();
    assert_eq!(periods.len(), invoices.len(), "one invoice per period");
}
