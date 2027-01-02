//! Stancer hosted checkout with nothing due today, against a stand-in Stancer API: the hosted
//! page only saves the card (a 0-amount intent that captures nothing), and the checkout
//! completes from the customer's return or, when the return is lost, from the sweeper.

use chrono::NaiveDate;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{SubscriptionAssertExt, TestEnv, test_env};

use common_domain::ids::{BaseId, CheckoutSessionId, CustomerConnectionId, PaymentTransactionId};
use common_domain::timezone::UtcDay;
use diesel_models::customers::CustomerRow;
use diesel_models::payments::PaymentTransactionRow;
use meteroid_domain::checkout_sessions::{
    CheckoutCompletionResult, CheckoutSession, CheckoutSessionStatus, CheckoutType,
};
use meteroid_domain::payment_transactions::PaymentNextAction;
use meteroid_domain::{ConnectionTypeEnum, CreateCheckoutSession};
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;
use meteroid_store::services::{HostedPaymentSweepOutcome, HostedReturnOutcome};

/// A self-serve checkout on a plan with a 14-day free trial: nothing is due today.
async fn nothing_due_session(env: &TestEnv) -> CheckoutSession {
    let start = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    env.set_now(start.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    env.store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id: PLAN_VERSION_PAID_FREE_TRIAL_ID,
            option: None,
            billing_start_date: Some(start),
            billing_day_anchor: Some(1),
            net_terms: None,
            offer: Default::default(),
            trial: Default::default(),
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
        .expect("create checkout session")
}

/// Starts the hosted checkout and returns its anchor transaction and the Stancer intent.
async fn initiate(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    connection_id: CustomerConnectionId,
) -> (PaymentTransactionId, String) {
    let result = env
        .services()
        .initiate_hosted_checkout(
            TENANT_ID,
            session_id,
            connection_id,
            0,
            "EUR".to_string(),
            None,
            Some(ConnectionTypeEnum::Card),
            Some("https://portal.example.invalid/checkout".to_string()),
        )
        .await
        .expect("a hosted checkout with nothing due starts");
    let CheckoutCompletionResult::AwaitingPayment {
        transaction,
        next_action: Some(PaymentNextAction::RedirectToUrl { url }),
    } = result
    else {
        panic!("the customer is sent to the hosted page, got {result:?}");
    };
    assert_eq!(transaction.amount, 0);

    let row = PaymentTransactionRow::get_by_id(&mut env.conn().await, transaction.id, TENANT_ID)
        .await
        .expect("anchor transaction");
    let intent_id = row
        .pending_provider_intent_id
        .expect("the intent is kept for the sweeper");

    let intent = env.stancer_intent(&intent_id);
    assert_eq!(intent.amount(), 0);
    assert!(
        !intent.captures(),
        "nothing due: the hosted page only saves the card"
    );
    assert_eq!(
        intent.metadata("meteroid.checkout_session_id"),
        Some(session_id.as_base62().as_str())
    );
    assert_eq!(
        intent.metadata("meteroid.transaction_id"),
        Some(transaction.id.as_base62().as_str())
    );
    assert!(url.ends_with(&intent_id));

    (transaction.id, intent_id)
}

async fn assert_activated_on_the_saved_card(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    tx_id: PaymentTransactionId,
) {
    let session = env
        .store()
        .get_checkout_session(TENANT_ID, session_id)
        .await
        .expect("session");
    assert_eq!(session.status, CheckoutSessionStatus::Completed);
    let sub_id = session.subscription_id.expect("subscription created");
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_trial_active();

    let row = PaymentTransactionRow::get_by_id(&mut env.conn().await, tx_id, TENANT_ID)
        .await
        .expect("anchor transaction");
    assert_eq!(
        row.status,
        diesel_models::enums::PaymentStatusEnum::Cancelled
    );
    assert_eq!(row.error_type.as_deref(), Some("setup_only_checkout"));
    assert_eq!(row.pending_provider_intent_id, None);
    assert_eq!(row.provider_transaction_id, None);
    assert_eq!(
        env.get_transactions_by_checkout_session(session_id)
            .await
            .len(),
        1,
        "nothing is charged"
    );

    let customer = CustomerRow::find_by_id(&mut env.conn().await, &CUST_UBER_ID, &TENANT_ID)
        .await
        .expect("customer");
    let method = diesel_models::customer_payment_methods::CustomerPaymentMethodRow::get_by_id(
        &mut env.conn().await,
        &TENANT_ID,
        &customer
            .current_payment_method_id
            .expect("the saved card bills the subscription"),
    )
    .await
    .expect("payment method");
    assert!(method.external_payment_method_id.starts_with("card_"));
}

#[rstest]
#[tokio::test]
async fn test_stancer_checkout_with_nothing_due_activates_on_return(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let connection_id = env.seed_stancer_api().await;
    let session = nothing_due_session(&env).await;

    let (tx_id, intent_id) = initiate(&env, session.id, connection_id).await;

    // Back before the card is saved: nothing to complete yet.
    let early = env
        .services()
        .complete_hosted_return(connection_id, Some(intent_id.clone()))
        .await
        .expect("return handled");
    assert!(
        matches!(early, HostedReturnOutcome::Processing),
        "{early:?}"
    );

    env.stancer_customer_completes(&intent_id);
    let outcome = env
        .services()
        .complete_hosted_return(connection_id, Some(intent_id.clone()))
        .await
        .expect("return handled");
    assert!(
        matches!(outcome, HostedReturnOutcome::Completed),
        "{outcome:?}"
    );
    assert_activated_on_the_saved_card(&env, session.id, tx_id).await;

    // A refreshed return page changes nothing.
    let again = env
        .services()
        .complete_hosted_return(connection_id, Some(intent_id))
        .await
        .expect("return handled");
    assert!(matches!(again, HostedReturnOutcome::Completed), "{again:?}");
    assert_activated_on_the_saved_card(&env, session.id, tx_id).await;
}

#[rstest]
#[tokio::test]
async fn test_stancer_checkout_with_nothing_due_activates_from_the_sweeper(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_payments().await;
    let connection_id = env.seed_stancer_api().await;
    let session = nothing_due_session(&env).await;

    let (tx_id, intent_id) = initiate(&env, session.id, connection_id).await;
    env.stancer_customer_completes(&intent_id);

    // The customer never comes back: the sweeper finds the attempt and completes it.
    let pending = |env: &TestEnv| {
        let services = env.services().clone();
        async move {
            services
                .list_pending_hosted_payments(
                    chrono::Utc::now() + chrono::Duration::days(3650),
                    None,
                    1000,
                )
                .await
                .expect("pending hosted payments")
                .into_iter()
                .find(|item| item.transaction_id == tx_id)
        }
    };
    let item = pending(&env).await.expect("the attempt is swept");
    let swept = env
        .services()
        .sweep_hosted_payment(&item, item.created_at - chrono::Duration::hours(1))
        .await
        .expect("sweep");
    assert_eq!(swept, HostedPaymentSweepOutcome::Completed);
    assert_activated_on_the_saved_card(&env, session.id, tx_id).await;
    assert!(
        pending(&env).await.is_none(),
        "a completed attempt is no longer swept"
    );
}
