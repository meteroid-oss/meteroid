//! An invoice's automatic collection turned off, then back on, as the billing controller runs.
use chrono::{Duration, NaiveDate};
use common_domain::ids::{InvoiceId, SubscriptionId};
use diesel_models::enums::{InvoicePaymentStatus, InvoiceStatusEnum};
use diesel_models::invoices::InvoiceRow;
use meteroid_domain::InvoicingEntityPatch;
use meteroid_domain::connectors::MockChargeBehavior;
use meteroid_domain::entity_activity::Actor;
use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;
use meteroid_store::repositories::payment_transactions::PaymentTransactionInterface;
use rstest::rstest;

use crate::data::ids::{INVOICING_ENTITY_ID, TENANT_ID, USER_ID};
use crate::harness::{TestEnv, subscription, test_env};
use common_domain::timezone::UtcDay;

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2030, 3, d).unwrap()
}

async fn subscribed(env: &TestEnv, charge: MockChargeBehavior) -> SubscriptionId {
    env.seed_payments().await;
    env.set_mock_charge_behavior(charge).await;
    env.set_now(day(1).utc_and_hms_opt(1, 0, 0).unwrap().and_utc());
    subscription()
        .start_date(day(1))
        .on_start()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await
}

async fn charges(env: &TestEnv, invoice: InvoiceId) -> usize {
    env.store()
        .list_payment_tx_by_invoice_id(TENANT_ID, invoice)
        .await
        .expect("payments")
        .len()
}

async fn row(env: &TestEnv, invoice: InvoiceId) -> InvoiceRow {
    InvoiceRow::find_by_id(&mut env.conn().await, TENANT_ID, invoice)
        .await
        .expect("invoice")
}

async fn auto_collection(env: &TestEnv, invoice: InvoiceId, enabled: bool) {
    env.services()
        .set_invoice_auto_collection(TENANT_ID, invoice, enabled)
        .await
        .expect("auto collection set");
}

/// Rules: off before a renewal, its invoice is issued and not charged, nor retried; back on, it
/// is charged at the controller's next run
#[rstest]
#[tokio::test]
async fn a_renewal_with_auto_collection_off_is_not_charged_until_it_is_on_again(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let sub = subscribed(&env, MockChargeBehavior::Succeeded).await;
    env.run_outbox_and_orchestration().await;
    env.store()
        .patch_invoicing_entity(
            Actor::User { id: USER_ID },
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                grace_period_hours: Some(24),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .expect("a grace");

    env.run_until(NaiveDate::from_ymd_opt(2030, 4, 1).unwrap())
        .await;
    let renewal = env
        .get_invoices(sub)
        .await
        .into_iter()
        .find(|invoice| invoice.status == meteroid_domain::enums::InvoiceStatusEnum::Draft)
        .expect("the renewal's draft");
    auto_collection(&env, renewal.id, false).await;

    env.run_until(NaiveDate::from_ymd_opt(2030, 4, 4).unwrap())
        .await;
    let issued = row(&env, renewal.id).await;
    assert_eq!(issued.status, InvoiceStatusEnum::Finalized);
    assert_ne!(issued.payment_status, InvoicePaymentStatus::Paid);
    assert!(issued.next_payment_attempt_at.is_none());
    assert_eq!(charges(&env, renewal.id).await, 0);

    auto_collection(&env, renewal.id, true).await;
    assert!(
        row(&env, renewal.id)
            .await
            .next_payment_attempt_at
            .is_some()
    );
    env.run_until(NaiveDate::from_ymd_opt(2030, 4, 5).unwrap())
        .await;
    let paid = row(&env, renewal.id).await;
    assert_eq!(paid.payment_status, InvoicePaymentStatus::Paid);
    assert_eq!(charges(&env, renewal.id).await, 1);
}

/// Rules: off while its charge is retried, no retry is made; back on, the retry the policy
/// planned is made
#[rstest]
#[tokio::test]
async fn retries_wait_while_auto_collection_is_off(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let sub = subscribed(&env, MockChargeBehavior::Failed).await;
    env.run_outbox_and_orchestration().await;
    let invoice = env.get_invoices(sub).await[0].id;
    assert_eq!(charges(&env, invoice).await, 1);
    assert!(row(&env, invoice).await.next_payment_attempt_at.is_some());

    auto_collection(&env, invoice, false).await;
    assert!(row(&env, invoice).await.next_payment_attempt_at.is_none());
    env.run_until(day(12)).await;
    assert_eq!(charges(&env, invoice).await, 1);

    env.set_mock_charge_behavior(MockChargeBehavior::Succeeded)
        .await;
    auto_collection(&env, invoice, true).await;
    let planned = row(&env, invoice).await.next_payment_attempt_at;
    assert!(
        planned.is_some_and(|at| at <= env.now().naive_utc()),
        "the retry planned on day 4 is due: {planned:?}"
    );
    env.advance(Duration::minutes(1));
    env.run_until(day(13)).await;
    let paid = row(&env, invoice).await;
    assert_eq!(paid.payment_status, InvoicePaymentStatus::Paid);
    assert_eq!(charges(&env, invoice).await, 2);
}
