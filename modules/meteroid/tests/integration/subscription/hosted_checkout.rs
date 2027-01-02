//! GoCardless hosted-checkout flow: ONE combined mandate+payment Billing Request
//! collects the first payment together with the mandate.
//!
//! Lifecycle under test:
//!   1. `initiate_hosted_checkout` → Pending checkout tx (invoice_id NULL,
//!      checkout_session_id set, RedirectToUrl next_action), session AwaitingPayment.
//!      Re-invocation reuses the SAME tx/redirect (one attempt, no second BR).
//!   2. `billing_requests.fulfilled` → `on_hosted_checkout_fulfilled` (the exact
//!      seam the webhook dispatcher calls after fetching the BR snapshot from the
//!      GoCardless API — which is why the test drives it directly): mandate
//!      attached as a payment method, subscription created/activated in-flight,
//!      first invoice Finalized + Processing, the still-Pending tx LINKED to it.
//!   3. `payments.confirmed` (real GoCardless fixture through the real GC parser
//!      and production dispatcher) → tx Settled, invoice Processing → Paid.
//!   4. `payments.failed` after in-flight activation → tx Failed, invoice reopens
//!      as Errored (collectible, on the dunning ladder), subscription stays Active.
//!
//! Every webhook leg is re-delivered to prove redelivery idempotency.

use chrono::NaiveDate;
use http::HeaderMap;
use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, SubscriptionAssertExt, TestEnv, subscription, test_env};

use meteroid::api_rest::webhooks::event_handler::handle_normalized_event;
use meteroid_domain::PaymentStatusEnum;
use meteroid_domain::checkout_sessions::{
    CheckoutCompletionResult, CheckoutSession, CheckoutSessionStatus, CheckoutType,
};
use meteroid_domain::connectors::{
    Connector, ConnectorConfig, CredentialState, GocardlessEnvironment, GocardlessPublicData,
    GocardlessSensitiveData, PaymentConnectorConfig, PaymentProviderConfig,
};
use meteroid_domain::enums::{InvoicePaymentStatus, InvoiceStatusEnum};
use meteroid_domain::payment_transactions::PaymentNextAction;
use meteroid_domain::{CreateCheckoutSession, PaymentTransaction};
use meteroid_store::adapters::payment::events::NormalizedEventKind;
use meteroid_store::adapters::payment::initialize_payment_connector;
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;

use common_domain::ids::{
    BaseId, CheckoutSessionId, ConnectorId, PaymentTransactionId, SubscriptionId,
};
use common_domain::timezone::{UtcDay, UtcDayOf};

/// The provider payment id GoCardless creates for the combined BR's
/// payment_request — shared between the test and the webhook fixtures
/// (`links.payment` / `links.payment_request_payment`).
const HOSTED_PAYMENT_ID: &str = "PM_HOSTED_CK_001";

/// A GoCardless connector domain object. Only identity (tenant/provider) and the
/// parser matter here: fixtures go through the REAL GoCardless `parse_event`, and
/// the dispatcher resolves transactions within `connector.tenant_id`. No row is
/// needed in the DB and no API credentials are used (parse is offline).
fn gocardless_connector() -> Connector {
    Connector {
        status: meteroid_domain::enums::ConnectorStatusEnum::Active,
        credentials: CredentialState::Unverified,
        webhook_route: None,
        id: ConnectorId::new(),
        created_at: chrono::Utc::now().naive_utc(),
        tenant_id: TENANT_ID,
        alias: "gocardless-hosted-checkout-test".to_string(),
        // Webhook parsing never calls the API, but a stored connector always carries credentials.
        config: ConnectorConfig::Payment(PaymentConnectorConfig::configured(
            PaymentProviderConfig::Gocardless(
                GocardlessPublicData {
                    creditor_id: Some("CR000TEST0001".to_string()),
                    environment: GocardlessEnvironment::Sandbox,
                },
                GocardlessSensitiveData {
                    access_token: "fake_token".to_string().into(),
                    webhook_secret: "fake_secret".to_string().into(),
                },
            ),
        )),
    }
}

/// Parse a raw GoCardless webhook body with the real GC adapter and run it
/// through the production dispatcher, then drain the outbox so settlement /
/// failure orchestration runs — the same path the HTTP webhook route drives
/// (minus signature verification, unit-tested per adapter).
async fn deliver_gocardless_webhook(env: &TestEnv, payload: &str) {
    let connector = gocardless_connector();
    let connector_impl =
        initialize_payment_connector(&connector).expect("gocardless connector init");

    let event = connector_impl
        .parse_event(payload.as_bytes(), &HeaderMap::new())
        .expect("parse_event ok")
        .expect("an event was produced");

    handle_normalized_event(
        event,
        &connector,
        connector_impl.as_ref(),
        env.store().clone(),
        env.services(),
    )
    .await
    .expect("dispatcher handled the event");

    env.run_outbox_and_orchestration().await;
}

/// `payments.confirmed` for the hosted first payment, carrying our ids in
/// `resource_metadata` exactly as GoCardless echoes the payment_request metadata.
fn confirmed_payload(tx_id: PaymentTransactionId) -> String {
    include_str!("../fixtures/webhooks/gocardless/hosted_checkout_payment_confirmed.json")
        .replace("{{TENANT_ID}}", &TENANT_ID.as_base62())
        .replace("{{TRANSACTION_ID}}", &tx_id.as_base62())
}

/// `payments.failed` (insufficient funds) for the hosted first payment.
fn failed_payload(tx_id: PaymentTransactionId) -> String {
    include_str!("../fixtures/webhooks/gocardless/hosted_checkout_payment_failed.json")
        .replace("{{TENANT_ID}}", &TENANT_ID.as_base62())
        .replace("{{TRANSACTION_ID}}", &tx_id.as_base62())
}

/// Raw payment_transaction row (the domain object ghosts `next_action` to None,
/// so persistence assertions read the row directly).
async fn tx_row(
    env: &TestEnv,
    tx_id: PaymentTransactionId,
) -> diesel_models::payments::PaymentTransactionRow {
    let mut conn = env.conn().await;
    diesel_models::payments::PaymentTransactionRow::get_by_id(&mut conn, tx_id, TENANT_ID)
        .await
        .expect("get payment transaction row")
}

async fn session(env: &TestEnv, id: CheckoutSessionId) -> CheckoutSession {
    env.store()
        .get_checkout_session(TENANT_ID, id)
        .await
        .expect("get checkout session")
}

/// A SelfServe checkout session for Uber on the LeetCode plan ($35/mo, EUR), opened on the day it
/// starts.
async fn create_selfserve_session(env: &TestEnv) -> CheckoutSession {
    create_selfserve_session_on(env, PLAN_VERSION_1_LEETCODE_ID).await
}

async fn create_selfserve_session_on(
    env: &TestEnv,
    plan_version_id: common_domain::ids::PlanVersionId,
) -> CheckoutSession {
    let start = NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
    env.set_now(start.utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    env.store()
        .create_checkout_session(CreateCheckoutSession {
            tenant_id: TENANT_ID,
            customer_id: CUST_UBER_ID,
            plan_version_id,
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

/// Call `initiate_hosted_checkout` and unwrap the AwaitingPayment result into
/// `(transaction, redirect_url)`, asserting the redirect is a RedirectToUrl.
async fn initiate(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    amount_minor: i64,
) -> (PaymentTransaction, String) {
    initiate_with_coupon(env, session_id, amount_minor, None).await
}

async fn initiate_with_coupon(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    amount_minor: i64,
    coupon_code: Option<&str>,
) -> (PaymentTransaction, String) {
    let result = env
        .services()
        .initiate_hosted_checkout(
            TENANT_ID,
            session_id,
            CUST_UBER_CONNECTION_ID,
            amount_minor,
            "EUR".to_string(),
            coupon_code.map(str::to_string),
            None, // rail
            None, // return_url
        )
        .await
        .expect("initiate_hosted_checkout succeeds");

    match result {
        CheckoutCompletionResult::TopUpCompleted { .. } => {
            panic!("subscription checkout returned a top-up")
        }
        CheckoutCompletionResult::AwaitingPayment {
            transaction,
            next_action,
        } => {
            let url = match next_action {
                Some(PaymentNextAction::RedirectToUrl { url }) => url,
                other => panic!("hosted checkout must return a RedirectToUrl, got {other:?}"),
            };
            (transaction, url)
        }
        CheckoutCompletionResult::Completed { .. } => {
            panic!("hosted checkout is asynchronous; it must never complete inline")
        }
    }
}

/// Assert the initiated state: ONE Pending checkout tx anchoring the hosted
/// attempt (invoice_id NULL, session id set, redirect persisted), session
/// AwaitingPayment — and that a re-click reuses that same attempt instead of
/// minting a second Billing Request / transaction.
async fn assert_initiated_and_idempotent(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    tx: &PaymentTransaction,
    url: &str,
    amount_minor: i64,
) {
    assert_eq!(tx.status, PaymentStatusEnum::Pending);
    assert_eq!(tx.amount, amount_minor);
    assert_eq!(
        tx.invoice_id, None,
        "no invoice exists yet — materialization happens at fulfillment"
    );
    assert_eq!(tx.checkout_session_id, Some(session_id));
    assert_eq!(
        tx.provider_transaction_id, None,
        "the BR id must not be stored as a payment id (reconciliation would probe it)"
    );
    assert!(!url.is_empty(), "redirect URL drives the hosted flow");

    assert_eq!(
        session(env, session_id).await.status,
        CheckoutSessionStatus::AwaitingPayment
    );

    // The redirect is persisted on the row so a re-click can re-hydrate it.
    let row = tx_row(env, tx.id).await;
    assert!(
        row.next_action.is_some(),
        "next_action must be persisted on the pending checkout transaction"
    );

    // Re-invocation (double click / back button): SAME transaction, SAME
    // redirect, still exactly one attempt — never a second Billing Request.
    let (tx2, url2) = initiate(env, session_id, amount_minor).await;
    assert_eq!(tx2.id, tx.id, "re-initiate returns the SAME transaction");
    assert_eq!(url2, url, "re-initiate re-hydrates the SAME redirect URL");
    assert_eq!(
        env.get_transactions_by_checkout_session(session_id)
            .await
            .len(),
        1,
        "still exactly one checkout transaction after re-initiate"
    );
}

/// Drive `billing_requests.fulfilled` for the combined BR: in production the
/// dispatcher fetches the BR from the GoCardless API, upserts the mandate as a
/// payment method and calls this seam with the created payment id
/// (`links.payment_request_payment`). The API fetch can't run offline, so the
/// test seeds the SEPA method and enters at the seam.
async fn fulfill(env: &TestEnv, session_id: CheckoutSessionId) {
    env.services()
        .on_hosted_checkout_fulfilled(
            TENANT_ID,
            session_id,
            CUST_UBER_SEPA_METHOD_ID,
            Some(HOSTED_PAYMENT_ID.to_string()),
            None,
        )
        .await
        .expect("on_hosted_checkout_fulfilled succeeds");
}

/// Assert the in-flight materialized state after `billing_requests.fulfilled`:
/// subscription ACTIVE, first invoice Finalized+Processing with its FULL
/// amount_due (funds not landed yet), the pre-created tx linked and still
/// Pending, session Completed. Returns `(invoice_id, total)`.
async fn assert_materialized_in_flight(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    sub_id: SubscriptionId,
    tx_id: PaymentTransactionId,
    expected_total: i64,
) -> common_domain::ids::InvoiceId {
    // Session completed and bound to the subscription.
    let sess = session(env, session_id).await;
    assert_eq!(sess.status, CheckoutSessionStatus::Completed);
    assert_eq!(sess.subscription_id, Some(sub_id));

    // Subscription activated in-flight.
    let sub = env.get_subscription(sub_id).await;
    assert!(
        sub.activated_at.is_some(),
        "fulfillment must activate the subscription (activated_at set)"
    );
    sub.assert().is_active().has_pending_checkout(false);

    // First invoice: contractual document finalized, payment in flight.
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_processing()
        .has_total(expected_total)
        .has_amount_due(expected_total); // amount_due only drops on real settlement

    // The pre-created tx is linked to that invoice, still Pending, now carrying
    // the provider payment id and the attached method; the redirect is consumed.
    let row = tx_row(env, tx_id).await;
    assert_eq!(row.invoice_id, Some(invoices[0].id));
    assert_eq!(
        row.status,
        diesel_models::enums::PaymentStatusEnum::Pending,
        "fulfillment accepts the payment; only payments.confirmed settles it"
    );
    assert_eq!(
        row.provider_transaction_id.as_deref(),
        Some(HOSTED_PAYMENT_ID),
        "tx must be re-keyed to the created payment (links.payment_request_payment)"
    );
    assert_eq!(row.payment_method_id, Some(CUST_UBER_SEPA_METHOD_ID));
    assert!(
        row.next_action.is_none(),
        "the redirect must be cleared once the hosted flow is fulfilled"
    );

    invoices[0].id
}

/// Settle via `payments.confirmed` (twice — redelivery must be a no-op) and
/// assert invoice Paid with zero due and the tx Settled.
async fn confirm_and_assert_paid(
    env: &TestEnv,
    sub_id: SubscriptionId,
    tx_id: PaymentTransactionId,
) {
    deliver_gocardless_webhook(env, &confirmed_payload(tx_id)).await;

    let row = tx_row(env, tx_id).await;
    assert_eq!(row.status, diesel_models::enums::PaymentStatusEnum::Settled);
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices.assert().invoice_at(0).is_finalized_paid();
    invoices.assert().invoice_at(0).has_amount_due(0);

    // Redelivered payments.confirmed: still Paid, amount_due stays 0.
    deliver_gocardless_webhook(env, &confirmed_payload(tx_id)).await;
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().invoice_at(0).is_finalized_paid();
    invoices.assert().invoice_at(0).has_amount_due(0);
    assert_eq!(
        tx_row(env, tx_id).await.status,
        diesel_models::enums::PaymentStatusEnum::Settled
    );
}

// =============================================================================
// SelfServe: initiate → fulfilled (subscription created in-flight) → confirmed
// =============================================================================

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_selfserve_lifecycle(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    let sess = create_selfserve_session(&env).await;

    // 1. Initiate: one Pending anchored attempt + redirect; re-click reuses it.
    let (tx, url) = initiate(&env, sess.id, 3500).await;
    assert_initiated_and_idempotent(&env, sess.id, &tx, &url, 3500).await;

    // 2. Fulfilled: subscription + invoice materialized in-flight.
    fulfill(&env, sess.id).await;
    let sub_id = session(&env, sess.id)
        .await
        .subscription_id
        .expect("SelfServe fulfillment creates and binds the subscription");
    assert_materialized_in_flight(&env, sess.id, sub_id, tx.id, 3500).await;

    // Draining the pipeline (PDF, auto-charge orchestration) must not mint a
    // second charge: the linked Pending tx owns the invoice.
    env.run_outbox_and_orchestration().await;
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        1,
        "orchestration must not auto-charge an invoice owned by an in-flight payment"
    );
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .is_finalized_processing();

    // Redelivered fulfilled webhook: a no-op (tx already linked, session done).
    fulfill(&env, sess.id).await;
    env.get_invoices(sub_id).await.assert().has_count(1);
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        1
    );

    // 3. payments.confirmed settles: Processing → Paid (redelivery-safe).
    confirm_and_assert_paid(&env, sub_id, tx.id).await;

    // Late fulfilled redelivery after settlement is still a no-op.
    fulfill(&env, sess.id).await;
    env.get_invoices(sub_id).await.assert().has_count(1);
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .is_finalized_paid();
}

// =============================================================================
// SubscriptionActivation: existing OnCheckout subscription activates in-flight
// =============================================================================

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_activation_lifecycle(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    // An OnCheckout subscription auto-creates a SubscriptionActivation session.
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID) // $35/month
        .start_date(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;

    env.get_subscription(sub_id)
        .await
        .assert()
        .is_pending_activation()
        .has_pending_checkout(true);

    let sess = env
        .store()
        .get_checkout_session_by_subscription(TENANT_ID, sub_id)
        .await
        .expect("activation checkout session auto-created");
    assert_eq!(sess.checkout_type, CheckoutType::SubscriptionActivation);

    let (tx, url) = initiate(&env, sess.id, 3500).await;
    assert_initiated_and_idempotent(&env, sess.id, &tx, &url, 3500).await;

    // Not activated while the customer is still in the hosted flow.
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_pending_activation();
    env.get_invoices(sub_id).await.assert().assert_empty();

    fulfill(&env, sess.id).await;
    assert_materialized_in_flight(&env, sess.id, sub_id, tx.id, 3500).await;

    // Redelivered fulfilled: no double bill / re-activation.
    fulfill(&env, sess.id).await;
    env.get_invoices(sub_id).await.assert().has_count(1);
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        1
    );

    confirm_and_assert_paid(&env, sub_id, tx.id).await;
}

// =============================================================================
// payments.failed after in-flight activation: the invoice reopens for dunning,
// the subscription keeps its access (dunning-policy decision), tx is Failed.
// =============================================================================

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_first_payment_failure_reopens_invoice(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    let sess = env
        .store()
        .get_checkout_session_by_subscription(TENANT_ID, sub_id)
        .await
        .expect("activation checkout session auto-created");

    let (tx, _) = initiate(&env, sess.id, 3500).await;
    fulfill(&env, sess.id).await;
    let invoice_id = assert_materialized_in_flight(&env, sess.id, sub_id, tx.id, 3500).await;

    // Drain the finalize/PDF pipeline NOW, while the Pending tx still fences the
    // invoice from auto-charge — production timing: orchestration runs promptly,
    // the bank's failure webhook arrives days later.
    env.run_outbox_and_orchestration().await;
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        1,
        "the in-flight payment must fence the invoice from auto-charge"
    );

    // The bank bounces the first debit.
    deliver_gocardless_webhook(&env, &failed_payload(tx.id)).await;
    // Failure orchestration (Errored + dunning) runs off the outbox event.
    env.run_outbox_and_orchestration().await;

    let row = tx_row(&env, tx.id).await;
    assert_eq!(row.status, diesel_models::enums::PaymentStatusEnum::Failed);

    // No money moved: the invoice is a collectible document again — visibly
    // errored, full amount due, on the dunning ladder. Never Processing/Paid.
    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .invoice_at(0)
        .has_status(InvoiceStatusEnum::Finalized)
        .has_payment_status(InvoicePaymentStatus::Errored)
        .has_amount_due(3500);

    let retries = env.pending_payment_retries(sub_id, invoice_id).await;
    assert_eq!(
        retries, 1,
        "the failed first collection schedules exactly one dunning retry"
    );

    // Access is not revoked by the failed collection in this iteration.
    env.get_subscription(sub_id).await.assert().is_active();

    // Redelivered failure: same terminal state, no stacked retries.
    deliver_gocardless_webhook(&env, &failed_payload(tx.id)).await;
    env.run_outbox_and_orchestration().await;
    let invoices = env.get_invoices(sub_id).await;
    invoices
        .assert()
        .invoice_at(0)
        .has_payment_status(InvoicePaymentStatus::Errored)
        .has_amount_due(3500);
    assert_eq!(env.pending_payment_retries(sub_id, invoice_id).await, 1);
}

// A hosted first payment that fails before fulfillment (declined, expired or cancelled) leaves the
// session reopenable: "Open checkout" and the customer's retry both find it and start a new
// attempt.
#[rstest]
#[tokio::test]
async fn test_hosted_checkout_failure_before_fulfillment_keeps_session_retryable(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    let sess = env
        .store()
        .get_checkout_session_by_subscription(TENANT_ID, sub_id)
        .await
        .expect("activation checkout session auto-created");

    let (tx, _) = initiate(&env, sess.id, 3500).await;
    deliver_gocardless_webhook(&env, &failed_payload(tx.id)).await;
    env.run_outbox_and_orchestration().await;

    assert_eq!(
        tx_row(&env, tx.id).await.status,
        diesel_models::enums::PaymentStatusEnum::Failed
    );
    env.get_invoices(sub_id).await.assert().assert_empty();

    let reopened = env
        .store()
        .get_checkout_session_by_subscription(TENANT_ID, sub_id)
        .await
        .expect("a failed hosted attempt keeps the session reachable from the subscription");
    assert_eq!(reopened.id, sess.id);
    assert_eq!(reopened.status, CheckoutSessionStatus::Created);
    assert!(reopened.can_complete());

    let (retry_tx, _) = initiate(&env, sess.id, 3500).await;
    assert_ne!(retry_tx.id, tx.id, "the retry mints a fresh attempt");
    assert_eq!(retry_tx.status, PaymentStatusEnum::Pending);
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        2
    );
    assert_eq!(
        session(&env, sess.id).await.status,
        CheckoutSessionStatus::AwaitingPayment
    );
}

// The failure is processed from the outbox, so it can arrive after the customer retried. It must
// not disrupt the retry: the session stays AwaitingPayment on the new attempt.
#[rstest]
#[tokio::test]
async fn test_hosted_checkout_late_failure_event_keeps_retry_in_flight(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    let sess = env
        .store()
        .get_checkout_session_by_subscription(TENANT_ID, sub_id)
        .await
        .expect("activation checkout session auto-created");

    let (first, _) = initiate(&env, sess.id, 3500).await;
    // The webhook consolidates the row as Failed; its outbox event is NOT processed yet.
    deliver_gocardless_webhook(&env, &failed_payload(first.id)).await;
    assert_eq!(
        tx_row(&env, first.id).await.status,
        diesel_models::enums::PaymentStatusEnum::Failed
    );

    // The customer retries before orchestration catches up.
    let (retry, url) = initiate(&env, sess.id, 3500).await;
    assert_ne!(retry.id, first.id);
    assert_eq!(
        session(&env, sess.id).await.status,
        CheckoutSessionStatus::AwaitingPayment
    );

    // The stale failure lands now: the in-flight retry keeps the session as it is.
    env.run_outbox_and_orchestration().await;
    assert_eq!(
        session(&env, sess.id).await.status,
        CheckoutSessionStatus::AwaitingPayment
    );

    // Another click resumes the retry instead of cancelling it and creating a third.
    let (again, url_again) = initiate(&env, sess.id, 3500).await;
    assert_eq!(again.id, retry.id);
    assert_eq!(url_again, url);
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        2
    );
}

// =============================================================================
// PlanChange (free trial → no-trial plan): the hosted first payment upgrades the
// plan in-flight; payments.confirmed closes the new plan's first invoice.
// =============================================================================

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_plan_change_from_free_trial(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    // Trial must still be running at fulfillment time: the deferred (webhook)
    // plan-change path recomputes at the CURRENT date, not the stored change_date.
    let today = chrono::Utc::now().utc_day();

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID) // $49/mo, 14d free trial
        .start_date(today)
        .on_start()
        .trial_days(14)
        .auto_charge()
        .create(env.services())
        .await;

    env.get_subscription(sub_id)
        .await
        .assert()
        .is_trial_active();
    env.get_invoices(sub_id).await.assert().assert_empty();

    let customer_id = env.get_subscription(sub_id).await.customer_id;
    let sess = env
        .services()
        .create_plan_change_checkout_session(
            TENANT_ID,
            sub_id,
            PLAN_VERSION_STARTER_ID, // €29 + €10 = €39/mo, no trial
            customer_id,
            None,
            today,
        )
        .await
        .expect("create plan change checkout session");
    assert_eq!(sess.checkout_type, CheckoutType::PlanChange);

    let (tx, url) = initiate(&env, sess.id, 3900).await;
    assert_initiated_and_idempotent(&env, sess.id, &tx, &url, 3900).await;

    fulfill(&env, sess.id).await;

    // Free-trial upgrade: no proration adjustment — the new plan's first full
    // period is billed, Processing, linked to the pre-created tx.
    let sub = env.get_subscription(sub_id).await;
    assert_eq!(sub.plan_version_id, PLAN_VERSION_STARTER_ID);
    sub.assert().is_active();
    assert_eq!(
        session(&env, sess.id).await.status,
        CheckoutSessionStatus::Completed
    );

    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_processing()
        .has_total(3900)
        .has_amount_due(3900);

    let row = tx_row(&env, tx.id).await;
    assert_eq!(row.invoice_id, Some(invoices[0].id));
    assert_eq!(row.status, diesel_models::enums::PaymentStatusEnum::Pending);

    // Redelivered fulfilled is a no-op on a completed session.
    fulfill(&env, sess.id).await;
    env.get_invoices(sub_id).await.assert().has_count(1);

    confirm_and_assert_paid(&env, sub_id, tx.id).await;
}

// =============================================================================
// Fixture shape: the combined mandate+payment `billing_requests.fulfilled` event
// normalizes to MandateSetupCompleted carrying the BR id — the trigger through
// which the production dispatcher fetches the BR (metadata + created payment)
// and reaches `on_hosted_checkout_fulfilled`.
// =============================================================================

#[rstest]
#[tokio::test]
async fn test_combined_billing_request_fulfilled_parses_to_mandate_setup_completed(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    drop(env); // parse-only check; the fixture must still be a valid GC envelope

    let payload = include_str!(
        "../fixtures/webhooks/gocardless/hosted_checkout_billing_request_fulfilled.json"
    )
    .replace("{{CUSTOMER_ID}}", &CUST_UBER_ID.as_base62())
    .replace("{{CONNECTION_ID}}", &CUST_UBER_CONNECTION_ID.as_base62())
    .replace(
        "{{CHECKOUT_SESSION_ID}}",
        &CheckoutSessionId::new().as_base62(),
    );

    let connector = gocardless_connector();
    let connector_impl =
        initialize_payment_connector(&connector).expect("gocardless connector init");

    let event = connector_impl
        .parse_event(payload.as_bytes(), &HeaderMap::new())
        .expect("parse ok")
        .expect("event produced");

    assert_eq!(event.provider_event_type, "billing_requests.fulfilled");
    match event.kind {
        NormalizedEventKind::MandateSetupCompleted { provider_intent_id } => {
            assert_eq!(
                provider_intent_id, "BRQ000HOSTED0001",
                "the BR id is the intent the dispatcher completes against the GC API"
            );
        }
        other => panic!("expected MandateSetupCompleted, got {other:?}"),
    }
}

// =============================================================================
// Nothing due today (a free trial): the hosted flow only sets up the mandate, and
// fulfillment completes the checkout as a zero-amount one with that method.
// =============================================================================

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_with_nothing_due_activates_on_the_saved_method(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;

    let sess = create_selfserve_session_on(&env, PLAN_VERSION_PAID_FREE_TRIAL_ID).await;

    let (tx, url) = initiate(&env, sess.id, 0).await;
    assert_initiated_and_idempotent(&env, sess.id, &tx, &url, 0).await;

    // A mandate-only fulfillment: no payment was created at the provider.
    let fulfill_setup_only = || async {
        env.services()
            .on_hosted_checkout_fulfilled(TENANT_ID, sess.id, CUST_UBER_SEPA_METHOD_ID, None, None)
            .await
            .expect("on_hosted_checkout_fulfilled succeeds");
    };
    fulfill_setup_only().await;

    let completed = session(&env, sess.id).await;
    assert_eq!(completed.status, CheckoutSessionStatus::Completed);
    let sub_id = completed
        .subscription_id
        .expect("the checkout creates the subscription");
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_trial_active()
        .has_pending_checkout(false);
    assert!(
        env.get_invoices(sub_id)
            .await
            .iter()
            .all(|invoice| invoice.amount_due == 0),
        "nothing is charged today"
    );

    // The €0 anchor carried no payment: retired, not swept, never settled.
    let row = tx_row(&env, tx.id).await;
    assert_eq!(
        row.status,
        diesel_models::enums::PaymentStatusEnum::Cancelled
    );
    assert_eq!(row.error_type.as_deref(), Some("setup_only_checkout"));
    assert_eq!(row.pending_provider_intent_id, None);
    assert_eq!(row.provider_transaction_id, None);
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        1,
        "no charge is made for a checkout with nothing due"
    );

    let customer = diesel_models::customers::CustomerRow::find_by_id(
        &mut env.conn().await,
        &CUST_UBER_ID,
        &TENANT_ID,
    )
    .await
    .expect("customer");
    assert_eq!(
        customer.current_payment_method_id,
        Some(CUST_UBER_SEPA_METHOD_ID),
        "the method set up in the hosted flow bills the subscription"
    );

    // Redelivered fulfillment: a no-op.
    fulfill_setup_only().await;
    assert_eq!(session(&env, sess.id).await.subscription_id, Some(sub_id));
    assert_eq!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .len(),
        1
    );
}

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_refuses_a_negative_amount(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let sess = create_selfserve_session(&env).await;
    let refused = env
        .services()
        .initiate_hosted_checkout(
            TENANT_ID,
            sess.id,
            CUST_UBER_CONNECTION_ID,
            -1,
            "EUR".to_string(),
            None,
            None,
            None,
        )
        .await;
    assert!(refused.is_err());
    assert!(
        env.get_transactions_by_checkout_session(sess.id)
            .await
            .is_empty()
    );
}

/// A mandate-only fulfillment: nothing was due, so the provider created no payment.
async fn fulfill_setup_only(env: &TestEnv, session_id: CheckoutSessionId) {
    env.services()
        .on_hosted_checkout_fulfilled(TENANT_ID, session_id, CUST_UBER_SEPA_METHOD_ID, None, None)
        .await
        .expect("on_hosted_checkout_fulfilled succeeds");
}

/// The €0 anchor carried no payment: retired, and no other transaction was made.
async fn assert_anchor_retired(
    env: &TestEnv,
    session_id: CheckoutSessionId,
    tx_id: PaymentTransactionId,
) {
    let row = tx_row(env, tx_id).await;
    assert_eq!(
        row.status,
        diesel_models::enums::PaymentStatusEnum::Cancelled
    );
    assert_eq!(row.error_type.as_deref(), Some("setup_only_checkout"));
    assert_eq!(row.pending_provider_intent_id, None);
    let transactions = env.get_transactions_by_checkout_session(session_id).await;
    assert_eq!(
        transactions.len(),
        1,
        "nothing is charged: {transactions:?}"
    );
}

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_activation_with_nothing_due(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;
    let free = env.create_percentage_coupon("HOSTED-ACT-100", 100).await;

    let sub_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 3, 1).unwrap())
        .on_checkout()
        .no_trial()
        .auto_charge()
        .coupon(free)
        .create(env.services())
        .await;
    let sess = env
        .store()
        .get_checkout_session_by_subscription(TENANT_ID, sub_id)
        .await
        .expect("activation checkout session auto-created");
    assert_eq!(sess.checkout_type, CheckoutType::SubscriptionActivation);

    let (tx, url) = initiate(&env, sess.id, 0).await;
    assert_initiated_and_idempotent(&env, sess.id, &tx, &url, 0).await;
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_pending_activation();

    fulfill_setup_only(&env, sess.id).await;

    assert_eq!(
        session(&env, sess.id).await.status,
        CheckoutSessionStatus::Completed
    );
    env.get_subscription(sub_id)
        .await
        .assert()
        .is_active()
        .has_pending_checkout(false);
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_paid()
        .has_amount_due(0);
    assert_anchor_retired(&env, sess.id, tx.id).await;

    fulfill_setup_only(&env, sess.id).await;
    env.get_invoices(sub_id).await.assert().has_count(1);
    assert_anchor_retired(&env, sess.id, tx.id).await;
}

#[rstest]
#[tokio::test]
async fn test_hosted_checkout_with_a_full_coupon_entered_at_payment(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    env.seed_uber_sepa_payment_method().await;
    env.create_percentage_coupon("HOSTED-PAY-100", 100).await;

    let sess = create_selfserve_session(&env).await;

    // The code entered on the payment step is kept on the session, and the zero-amount completion
    // prices the checkout with it.
    let (tx, _) = initiate_with_coupon(&env, sess.id, 0, Some("HOSTED-PAY-100")).await;
    assert_eq!(tx.amount, 0);

    fulfill_setup_only(&env, sess.id).await;

    let completed = session(&env, sess.id).await;
    assert_eq!(completed.status, CheckoutSessionStatus::Completed);
    let sub_id = completed
        .subscription_id
        .expect("the checkout creates the subscription");
    env.get_subscription(sub_id).await.assert().is_active();
    let invoices = env.get_invoices(sub_id).await;
    invoices.assert().has_count(1);
    invoices
        .assert()
        .invoice_at(0)
        .is_finalized_paid()
        .has_amount_due(0)
        .has_coupons_count(1);
    assert_anchor_retired(&env, sess.id, tx.id).await;
}
