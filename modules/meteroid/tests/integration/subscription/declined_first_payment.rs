//! A card saved to pay a checkout is kept only if that payment goes through: a provider keeps no
//! card whose first payment failed. A method saved earlier, and a direct debit mandate, stay.

use chrono::NaiveDate;
use rstest::rstest;

use crate::data::ids::*;
use crate::data::payment::set_customer_default_payment_method;
use crate::harness::{TestEnv, test_env};
use common_domain::ids::{BaseId, CheckoutSessionId, CustomerPaymentMethodId};
use common_domain::timezone::UtcDay;
use diesel_models::customer_payment_methods::CustomerPaymentMethodRow;
use diesel_models::enums::PaymentStatusEnum;
use meteroid_domain::checkout_sessions::{CheckoutCompletionResult, CheckoutType};
use meteroid_domain::connectors::MockChargeBehavior;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::{CreateCheckoutSession, CustomerPaymentMethodNew, PaymentMethodTypeEnum};
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;
use meteroid_store::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::services::{TestCard, is_payment_method_unusable};

fn start() -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, 15).unwrap()
}

/// The day the checkout starts, when its cards are entered and it is opened.
fn on_the_start(env: &TestEnv) {
    env.set_now(start().utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
}

/// A self-serve checkout of the $99 paid-trial plan, charged at completion.
async fn checkout(env: &TestEnv) -> CheckoutSessionId {
    env.store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_PAID_TRIAL_ID,
            option: None,
            billing_start_date: Some(start()),
            billing_day_anchor: Some(15),
            net_terms: None,
            offer: Default::default(),
            trial: meteroid_domain::trials::TrialRequest::from_days(Some(7), None),
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: None,
            components: None,
            add_ons: None,
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: None,
            cancel_url: None,
            resource_id: None,
        })
        .await
        .expect("checkout session")
        .id
}

async fn pay(
    env: &TestEnv,
    session: CheckoutSessionId,
    method: CustomerPaymentMethodId,
) -> meteroid_domain::StoreResult<CheckoutCompletionResult> {
    env.services()
        .complete_checkout(TENANT_ID, session, method, 9900, "EUR".to_string(), None)
        .await
}

/// A test-gateway card the customer enters at checkout, saved to pay it.
async fn card_entered_at_checkout(env: &TestEnv, card: TestCard) -> CustomerPaymentMethodId {
    env.services()
        .add_test_card(
            Actor::Customer { id: CUST_UBER_ID },
            TENANT_ID,
            CUST_UBER_ID,
            card,
            false,
        )
        .await
        .expect("card saved")
        .id
}

async fn method_row(env: &TestEnv, method: CustomerPaymentMethodId) -> CustomerPaymentMethodRow {
    CustomerPaymentMethodRow::get_by_id(&mut env.conn().await, &TENANT_ID, &method)
        .await
        .expect("method")
}

async fn listed(env: &TestEnv, method: CustomerPaymentMethodId) -> bool {
    env.store()
        .list_payment_methods_by_customer(&TENANT_ID, &CUST_UBER_ID)
        .await
        .expect("methods")
        .iter()
        .any(|m| m.id == method)
}

async fn default_method(env: &TestEnv) -> Option<CustomerPaymentMethodId> {
    env.store()
        .find_customer_by_id(CUST_UBER_ID, TENANT_ID)
        .await
        .expect("customer")
        .current_payment_method_id
}

/// The e2e case: "Visa •••• 0002" declined at checkout is neither listed, nor the default (a setup
/// webhook may have filled an empty one), nor chargeable again.
#[rstest]
#[tokio::test]
async fn a_card_declined_at_checkout_is_not_kept(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_mock_payment_provider(false).await;
    on_the_start(&env);
    let declined = card_entered_at_checkout(&env, TestCard::Declines).await;
    set_customer_default_payment_method(env.pool(), CUST_UBER_ID, declined).await;
    let session = checkout(&env).await;

    assert!(pay(&env, session, declined).await.is_err(), "declined");

    let txs = env.get_transactions_by_checkout_session(session).await;
    assert_eq!(txs.len(), 1);
    assert_eq!(txs[0].status, PaymentStatusEnum::Failed);
    assert!(method_row(&env, declined).await.archived_at.is_some());
    assert!(!listed(&env, declined).await);
    assert_eq!(default_method(&env).await, None);
    let retried = pay(&env, session, declined)
        .await
        .expect_err("not chargeable");
    assert!(is_payment_method_unusable(&retried));
}

#[rstest]
#[tokio::test]
async fn a_card_that_pays_at_checkout_is_kept_as_the_default(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    on_the_start(&env);
    let declined = card_entered_at_checkout(&env, TestCard::Declines).await;
    let session = checkout(&env).await;
    assert!(pay(&env, session, declined).await.is_err());

    let card = card_entered_at_checkout(&env, TestCard::Succeeds).await;
    let result = pay(&env, session, card).await.expect("paid");
    assert!(matches!(result, CheckoutCompletionResult::Completed { .. }));
    env.run_outbox_and_orchestration().await;

    assert!(method_row(&env, card).await.archived_at.is_none());
    assert!(listed(&env, card).await);
    assert_eq!(default_method(&env).await, Some(card));
    assert!(!listed(&env, declined).await);
}

/// A card saved before the checkout already counts: declined there, it stays, as on a renewal.
#[rstest]
#[tokio::test]
async fn a_card_saved_before_the_checkout_stays_when_declined(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.set_mock_payment_failure(true).await;
    on_the_start(&env);
    let session = checkout(&env).await;

    assert!(
        pay(&env, session, CUST_UBER_PAYMENT_METHOD_ID)
            .await
            .is_err()
    );

    assert!(
        method_row(&env, CUST_UBER_PAYMENT_METHOD_ID)
            .await
            .archived_at
            .is_none()
    );
    assert!(listed(&env, CUST_UBER_PAYMENT_METHOD_ID).await);
    assert_eq!(
        default_method(&env).await,
        Some(CUST_UBER_PAYMENT_METHOD_ID)
    );
}

/// A pending debit is no decline: the mandate saved for it stays, and becomes the default only once
/// it settles. Its failure days later is dunning's, not a reason to drop the mandate.
#[rstest]
#[tokio::test]
async fn a_mandate_whose_first_debit_is_pending_stays(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.set_mock_charge_behavior(MockChargeBehavior::Pending)
        .await;
    on_the_start(&env);
    let mandate = env
        .store()
        .insert_payment_method_if_not_exist(CustomerPaymentMethodNew {
            id: CustomerPaymentMethodId::new(),
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            connection_id: CUST_UBER_CONNECTION_ID,
            external_payment_method_id: "mock_pm_pending_sepa_3000_first".to_string(),
            payment_method_type: PaymentMethodTypeEnum::DirectDebitSepa,
            account_number_hint: Some("3000".to_string()),
            card_brand: None,
            card_last4: None,
            card_exp_month: None,
            card_exp_year: None,
            fingerprint: None,
            saved_for_payment: true,
        })
        .await
        .expect("mandate saved")
        .id;
    let session = checkout(&env).await;

    pay(&env, session, mandate).await.expect("debit accepted");
    env.run_outbox_and_orchestration().await;
    let txs = env.get_transactions_by_checkout_session(session).await;
    assert_eq!(txs.len(), 1);
    assert_eq!(txs[0].status, PaymentStatusEnum::Pending);
    assert!(listed(&env, mandate).await);
    assert_eq!(
        default_method(&env).await,
        Some(CUST_UBER_PAYMENT_METHOD_ID),
        "not before it settles"
    );

    env.deliver_mock_webhook(
        format!(
            r#"{{"id":"evt_fail_{tx}","kind":"payment_failed","transaction_id":"{tx}","external_id":"{external_id}"}}"#,
            tx = txs[0].id.as_base62(),
            external_id = txs[0].provider_transaction_id.clone().expect("a provider id"),
        )
        .as_bytes(),
    )
    .await;
    assert_eq!(
        env.get_transactions_by_checkout_session(session).await[0].status,
        PaymentStatusEnum::Failed
    );
    assert!(method_row(&env, mandate).await.archived_at.is_none());
    assert!(listed(&env, mandate).await);
}
