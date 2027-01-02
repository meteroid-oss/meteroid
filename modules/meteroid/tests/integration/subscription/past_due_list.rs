//! Which subscriptions a list reads as past due: an open invoice billing them overdue from the
//! day after its due date, or one whose last payment failed; a consolidated invoice counts for
//! the subscriptions whose invoices went into it.
use std::collections::HashSet;

use chrono::NaiveDate;
use common_domain::ids::{BaseId, InvoiceId, SubscriptionId};
use common_domain::timezone::Timezone;
use diesel_models::run::RunQueryDsl;
use meteroid_domain::payment_terms::PaymentTerms;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, m, d).unwrap()
}

/// Starter from Jan 1, its first invoice finalized and unpaid.
async fn billed(env: &TestEnv) -> (SubscriptionId, InvoiceId) {
    let sub = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let invoice = env.get_invoices(sub).await[0].id;
    (sub, invoice)
}

async fn sql(env: &TestEnv, statement: String) {
    diesel::sql_query(statement)
        .execute(&mut env.conn().await)
        .await
        .expect("the fixture");
}

/// Makes the invoice due on `due`, stored as the invoice's terms store it.
async fn due_on(env: &TestEnv, invoice: InvoiceId, due: NaiveDate) {
    sql(
        env,
        format!(
            "UPDATE invoice SET due_at = '{}' WHERE id = '{}'",
            PaymentTerms::following(due, 0).due_at(),
            invoice.as_uuid()
        ),
    )
    .await;
}

/// On Mar 10: due today is not late yet, due yesterday is; a failed payment makes an invoice due
/// later past due; a voided invoice owes nothing; an invoice consolidated into another counts
/// through that one, which bills no subscription of its own.
#[rstest]
#[tokio::test]
async fn a_list_reads_past_due_as_the_subscription_does(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let today = day(3, 10);
    let (due_today, invoice) = billed(&env).await;
    due_on(&env, invoice, today).await;
    let (overdue, invoice) = billed(&env).await;
    due_on(&env, invoice, day(3, 9)).await;
    let (failed, invoice) = billed(&env).await;
    due_on(&env, invoice, day(4, 1)).await;
    sql(
        &env,
        format!(
            "INSERT INTO payment_transaction (id, tenant_id, invoice_id, amount, currency, status, \
               payment_type, store_committed_at, created_at, amount_refunded, amount_reversed, \
               amount_disputed, amount_reversed_excess, refund_excess) \
             VALUES ('{}', '{}', '{}', 3900, 'EUR', 'FAILED', 'PAYMENT', now(), now(), 0, 0, 0, 0, 0)",
            uuid::Uuid::now_v7(),
            TENANT_ID.as_uuid(),
            invoice.as_uuid()
        ),
    )
    .await;
    let (voided, invoice) = billed(&env).await;
    due_on(&env, invoice, day(3, 1)).await;
    sql(
        &env,
        format!(
            "UPDATE invoice SET status = 'VOID', voided_at = now() WHERE id = '{}'",
            invoice.as_uuid()
        ),
    )
    .await;
    let (member, member_invoice) = billed(&env).await;
    let (parent_sub, parent) = billed(&env).await;
    due_on(&env, parent, day(3, 1)).await;
    sql(
        &env,
        format!(
            "UPDATE invoice SET subscription_id = NULL WHERE id = '{}'",
            parent.as_uuid()
        ),
    )
    .await;
    sql(
        &env,
        format!(
            "UPDATE invoice SET consolidated_into_invoice_id = '{}' WHERE id = '{}'",
            parent.as_uuid(),
            member_invoice.as_uuid()
        ),
    )
    .await;

    let past_due: HashSet<SubscriptionId> = env
        .services()
        .past_due_subscriptions(
            TENANT_ID,
            &[due_today, overdue, failed, voided, member, parent_sub],
            Timezone::UTC.start_of(today),
        )
        .await
        .expect("the past-due subscriptions")
        .into_iter()
        .collect();
    assert_eq!(past_due, HashSet::from([overdue, failed, member]));
}
