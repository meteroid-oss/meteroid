//! Which saved method a subscription charges, and removing one: the default first whatever its
//! type, then the newest card, then the newest direct debit; an expired card never.

use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerPaymentMethodId, SubscriptionId};
use meteroid_domain::StoreResult;
use meteroid_domain::customer_payment_methods::ResolvedPaymentMethod;
use meteroid_domain::errors::StoreError;
use meteroid_domain::{CustomerPaymentMethodNew, PaymentMethodTypeEnum};
use meteroid_store::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;

fn uber_card(external_id: &str, exp_year: i32) -> CustomerPaymentMethodNew {
    CustomerPaymentMethodNew {
        id: CustomerPaymentMethodId::new(),
        tenant_id: TENANT_ID,
        customer_id: CUST_UBER_ID,
        connection_id: CUST_UBER_CONNECTION_ID,
        external_payment_method_id: external_id.to_string(),
        payment_method_type: PaymentMethodTypeEnum::Card,
        account_number_hint: None,
        card_brand: Some("visa".to_string()),
        card_last4: Some("4242".to_string()),
        card_exp_month: Some(12),
        card_exp_year: Some(exp_year),
        fingerprint: None,
        saved_for_payment: false,
    }
}

async fn resolved(env: &TestEnv, subscription_id: SubscriptionId) -> ResolvedPaymentMethod {
    env.store()
        .resolve_payment_method_for_subscription(TENANT_ID, subscription_id)
        .await
        .expect("resolve payment method")
}

async fn uber_default(env: &TestEnv) -> Option<CustomerPaymentMethodId> {
    env.store()
        .find_customer_by_id(CUST_UBER_ID, TENANT_ID)
        .await
        .expect("customer")
        .current_payment_method_id
}

async fn remove(env: &TestEnv, id: CustomerPaymentMethodId, guarded: bool) -> StoreResult<()> {
    env.store()
        .remove_payment_method(Actor::System, TENANT_ID, CUST_UBER_ID, id, guarded)
        .await
}

#[rstest]
#[tokio::test]
async fn the_default_wins_whatever_its_type(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_card_and_direct_debit_same_provider().await;
    env.seed_customer_payment_methods().await;
    env.seed_uber_sepa_payment_method().await;
    let sub = subscription().auto_charge().create(env.services()).await;

    assert_eq!(
        resolved(&env, sub).await,
        ResolvedPaymentMethod::CustomerPaymentMethod(CUST_UBER_SEPA_METHOD_ID)
    );
}

#[rstest]
#[tokio::test]
async fn an_expired_card_is_never_charged(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let store = env.store();
    let expired = store
        .upsert_payment_method(uber_card("pm_expired", 2020))
        .await
        .unwrap();
    crate::data::payment::set_customer_default_payment_method(env.pool(), CUST_UBER_ID, expired.id)
        .await;
    let older = store
        .upsert_payment_method(uber_card("pm_older", 2031))
        .await
        .unwrap();
    let newest = store
        .upsert_payment_method(uber_card("pm_newest", 2031))
        .await
        .unwrap();
    let sub = subscription().auto_charge().create(env.services()).await;

    assert_eq!(uber_default(&env).await, Some(expired.id));
    assert_eq!(
        resolved(&env, sub).await,
        ResolvedPaymentMethod::CustomerPaymentMethod(newest.id),
        "not the expired default, nor the older card {}",
        older.id
    );
}

#[rstest]
#[tokio::test]
async fn removing_the_default_promotes_the_newest_usable_method(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let store = env.store();
    let newest = store
        .upsert_payment_method(uber_card("pm_newest", 2031))
        .await
        .unwrap();
    store
        .upsert_payment_method(uber_card("pm_expired", 2020))
        .await
        .unwrap();
    assert_eq!(uber_default(&env).await, Some(CUST_UBER_PAYMENT_METHOD_ID));

    remove(&env, CUST_UBER_PAYMENT_METHOD_ID, false)
        .await
        .unwrap();
    assert_eq!(uber_default(&env).await, Some(newest.id));
    let archived = store
        .get_payment_method_by_id(&TENANT_ID, &CUST_UBER_PAYMENT_METHOD_ID)
        .await
        .unwrap();
    assert!(archived.archived_at.is_some());

    // Only the expired card is left: the default is cleared, never pointed at it.
    remove(&env, newest.id, false).await.unwrap();
    assert_eq!(uber_default(&env).await, None);

    // Removing it again is a no-op.
    remove(&env, newest.id, false).await.unwrap();
}

#[rstest]
#[tokio::test]
async fn a_method_of_another_customer_is_not_found(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;

    let err = remove(&env, CUST_SPOTIFY_PAYMENT_METHOD_ID, false)
        .await
        .unwrap_err();
    assert!(matches!(
        err.current_context(),
        StoreError::ValueNotFound(_)
    ));
}

#[rstest]
#[tokio::test]
async fn the_portal_keeps_the_last_method_of_an_automatically_charged_subscription(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.seed_payments().await;
    subscription().auto_charge().create(env.services()).await;

    let err = remove(&env, CUST_UBER_PAYMENT_METHOD_ID, true)
        .await
        .unwrap_err();
    assert!(matches!(
        err.current_context(),
        StoreError::FailedPrecondition(_)
    ));
    assert_eq!(uber_default(&env).await, Some(CUST_UBER_PAYMENT_METHOD_ID));

    // With another card on file the subscription is still covered.
    let other = env
        .store()
        .upsert_payment_method(uber_card("pm_other", 2031))
        .await
        .unwrap();
    remove(&env, CUST_UBER_PAYMENT_METHOD_ID, true)
        .await
        .unwrap();
    assert_eq!(uber_default(&env).await, Some(other.id));

    // The merchant can still remove the last one.
    remove(&env, other.id, false).await.unwrap();
    assert_eq!(uber_default(&env).await, None);
}

#[rstest]
#[tokio::test]
async fn the_portal_removes_the_last_method_when_nothing_charges_it(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    subscription().no_auto_charge().create(env.services()).await;

    remove(&env, CUST_UBER_PAYMENT_METHOD_ID, true)
        .await
        .unwrap();
    assert_eq!(uber_default(&env).await, None);
}

#[rstest]
#[tokio::test]
async fn a_method_revoked_at_the_provider_promotes_the_next_one(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.seed_payments().await;
    let other = env
        .store()
        .upsert_payment_method(uber_card("pm_other", 2031))
        .await
        .unwrap();

    env.store()
        .detach_payment_method_by_external_id(TENANT_ID, "mock_pm_uber_card")
        .await
        .unwrap();
    assert_eq!(uber_default(&env).await, Some(other.id));
}
