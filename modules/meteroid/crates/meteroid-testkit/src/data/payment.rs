//! Payment seed data for integration tests.
//!
//! This module contains seed functions that create payment-related test data.
//! For TestEnv helper methods, see `harness/payments.rs`.

use diesel_async::AsyncConnection;
use diesel_models::connectors::ConnectorRowNew;
use diesel_models::customer_connection::CustomerConnectionRow;
use diesel_models::customer_payment_methods::CustomerPaymentMethodRowNew;
use diesel_models::customers::CustomerRowPatch;
use diesel_models::enums::{ConnectorProviderEnum, ConnectorTypeEnum, PaymentMethodTypeEnum};
use diesel_models::errors::DatabaseErrorContainer;
use diesel_models::invoicing_entities::InvoicingEntityRowProvidersPatch;
use meteroid_domain::connectors::{
    MockChargeBehavior, MockPublicData, MockReconcileStatus, MockRefundBehavior, ProviderData,
};
use meteroid_store::store::PgPool;

use crate::data::ids;

// =============================================================================
// Connector Seeds
// =============================================================================

/// An encrypted empty mock secret blob, under the same key `meteroid_it::config` gives the
/// test store. Every configured connector stores one, so seeded mocks do too.
fn mock_sensitive() -> String {
    meteroid_domain::connectors::ProviderSensitiveData::Mock(
        meteroid_domain::connectors::MockSensitiveData {},
    )
    .encrypt(&secrecy::SecretString::from(
        "00000000000000000000000000000000".to_string(),
    ))
    .expect("encrypt the mock secret blob")
}

/// The connector `data` column for a mock connector, as the store itself writes it: the typed
/// config, serialized. Spelling the JSON by hand would survive a renamed field and silently stop
/// configuring anything.
fn mock_data(config: MockPublicData) -> serde_json::Value {
    serde_json::to_value(ProviderData::Mock(config)).expect("serialize the mock connector config")
}

/// Seeds a mock payment provider connector for testing payment flows.
pub async fn run_mock_payment_provider_seed(pool: &PgPool, fail_payment_intent: bool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        let mock_data = mock_data(MockPublicData {
            fail_payment_intent,
            ..Default::default()
        });

        ConnectorRowNew {
            id: ids::MOCK_CONNECTOR_ID,
            tenant_id: ids::TENANT_ID,
            alias: "mock-payment-provider".to_string(),
            connector_type: ConnectorTypeEnum::PaymentProvider,
            provider: ConnectorProviderEnum::Mock,
            data: Some(mock_data),
            // The mock has no secrets, but every configured connector stores a blob.
            sensitive: Some(mock_sensitive()),
            status: diesel_models::enums::ConnectorStatusEnum::Active,
            account: None,
            webhook_route: Some(diesel_models::enums::ConnectorWebhookRouteEnum::ConnectorId),
        }
        .insert(tx)
        .await?;

        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: Some(Some(ids::MOCK_CONNECTOR_ID)),
            direct_debit_provider_id: None,
            bank_account_id: None,
        }
        .patch_invoicing_entity_providers(tx, ids::TENANT_ID)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Updates the mock payment provider's fail_payment_intent flag.
pub async fn update_mock_payment_provider_fail(pool: &PgPool, fail_payment_intent: bool) {
    use diesel_models::connectors::ConnectorRowPatch;

    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    let mock_data = mock_data(MockPublicData {
        fail_payment_intent,
        ..Default::default()
    });

    ConnectorRowPatch {
        id: ids::MOCK_CONNECTOR_ID,
        alias: None,
        sensitive: None,
        account: None,
        updated_at: None,
        data: Some(Some(mock_data)),
    }
    .patch(&mut conn, ids::TENANT_ID)
    .await
    .expect("Failed to update mock payment provider");
}

/// Change one field of the mock connector's config, preserving the others so a
/// test can pin a charge behavior AND a reconcile status without either
/// silently resetting the other.
async fn patch_mock_config(pool: &PgPool, patch: impl FnOnce(&mut MockPublicData)) {
    use diesel_models::connectors::{ConnectorRow, ConnectorRowPatch};

    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    let stored =
        ConnectorRow::get_connector_by_id(&mut conn, ids::MOCK_CONNECTOR_ID, ids::TENANT_ID)
            .await
            .expect("mock connector must be seeded")
            .data
            .map(|data| {
                serde_json::from_value::<ProviderData>(data).expect("stored mock connector config")
            });

    let mut mock = match stored {
        Some(ProviderData::Mock(config)) => config,
        _ => MockPublicData::default(),
    };
    mock.fail_payment_intent = false;
    mock.fail_setup_intent = false;
    patch(&mut mock);

    ConnectorRowPatch {
        id: ids::MOCK_CONNECTOR_ID,
        alias: None,
        sensitive: None,
        account: None,
        updated_at: None,
        data: Some(Some(mock_data(mock))),
    }
    .patch(&mut conn, ids::TENANT_ID)
    .await
    .expect("Failed to patch mock connector config");
}

/// Sets the mock payment provider's `charge_behavior`, controlling what
/// `charge_off_session` returns.
pub async fn set_mock_charge_behavior(pool: &PgPool, charge_behavior: MockChargeBehavior) {
    patch_mock_config(pool, |mock| mock.charge_behavior = Some(charge_behavior)).await;
}

/// Sets what the provider reports to the reconciliation sweep.
pub async fn set_mock_reconcile_status(pool: &PgPool, reconcile_status: MockReconcileStatus) {
    patch_mock_config(pool, |mock| mock.reconcile_status = Some(reconcile_status)).await;
}

/// Sets the mock payment provider's `refund_behavior`, controlling what `refund` returns.
pub async fn set_mock_refund_behavior(pool: &PgPool, refund_behavior: MockRefundBehavior) {
    patch_mock_config(pool, |mock| mock.refund_behavior = Some(refund_behavior)).await;
}

/// Seeds a second mock payment provider connector for testing provider switching.
pub async fn run_mock_payment_provider_2_seed(pool: &PgPool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        let mock_data = mock_data(MockPublicData::default());

        ConnectorRowNew {
            id: ids::MOCK_CONNECTOR_2_ID,
            tenant_id: ids::TENANT_ID,
            alias: "mock-payment-provider-2".to_string(),
            connector_type: ConnectorTypeEnum::PaymentProvider,
            provider: ConnectorProviderEnum::Mock,
            data: Some(mock_data),
            // The mock has no secrets, but every configured connector stores a blob.
            sensitive: Some(mock_sensitive()),
            status: diesel_models::enums::ConnectorStatusEnum::Active,
            account: None,
            webhook_route: Some(diesel_models::enums::ConnectorWebhookRouteEnum::ConnectorId),
        }
        .insert(tx)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Seeds a Stancer connector as the invoicing entity's card provider.
///
/// `StancerClient` makes real HTTP calls — no in-memory fake exists. As long
/// as a `CustomerConnection` row already exists, resolution never calls
/// `CustomerOps::create_customer`, so tests stay offline. Do NOT use this
/// seed in a test that exercises a from-scratch connection or an actual
/// charge — both hit the real Stancer API.
pub async fn run_stancer_provider_seed(pool: &PgPool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        // No `sensitive` ciphertext: a fake secret key would need to be
        // validly encrypted to round-trip through `Connector::from_row`.
        ConnectorRowNew {
            id: ids::STANCER_CONNECTOR_ID,
            tenant_id: ids::TENANT_ID,
            alias: "stancer-payment-provider".to_string(),
            connector_type: ConnectorTypeEnum::PaymentProvider,
            provider: ConnectorProviderEnum::Stancer,
            data: Some(serde_json::json!({ "Stancer": {} })),
            sensitive: None,
            status: diesel_models::enums::ConnectorStatusEnum::Active,
            account: None,
            webhook_route: Some(diesel_models::enums::ConnectorWebhookRouteEnum::ConnectorId),
        }
        .insert(tx)
        .await?;

        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: Some(Some(ids::STANCER_CONNECTOR_ID)),
            direct_debit_provider_id: None,
            bank_account_id: None,
        }
        .patch_invoicing_entity_providers(tx, ids::TENANT_ID)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Seeds a pre-existing customer connection + payment method for the Stancer
/// connector, so resolution finds it and never calls the real provider.
pub async fn run_customer_payment_methods_stancer_seed(pool: &PgPool) {
    let uber_connection_id = get_or_create_customer_connection(
        pool,
        ids::CUST_UBER_ID,
        ids::CUST_UBER_CONNECTION_STANCER_ID,
        ids::STANCER_CONNECTOR_ID,
        "cust_test_stancer_uber",
    )
    .await;

    create_customer_payment_method(
        pool,
        ids::CUST_UBER_ID,
        uber_connection_id,
        ids::CUST_UBER_PAYMENT_METHOD_STANCER_ID,
        "card_test_stancer_uber",
    )
    .await;
}

/// Seeds a Mollie connector without credentials: any Mollie API call fails, so a passing test
/// proves no call was made.
pub async fn run_mollie_provider_seed(pool: &PgPool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        ConnectorRowNew {
            id: ids::MOLLIE_CONNECTOR_ID,
            tenant_id: ids::TENANT_ID,
            alias: "mollie-payment-provider".to_string(),
            connector_type: ConnectorTypeEnum::PaymentProvider,
            provider: ConnectorProviderEnum::Mollie,
            data: Some(serde_json::json!({ "Mollie": {} })),
            sensitive: None,
            status: diesel_models::enums::ConnectorStatusEnum::Active,
            account: None,
            webhook_route: Some(diesel_models::enums::ConnectorWebhookRouteEnum::ConnectorId),
        }
        .insert(tx)
        .await?;

        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: Some(Some(ids::MOLLIE_CONNECTOR_ID)),
            direct_debit_provider_id: None,
            bank_account_id: None,
        }
        .patch_invoicing_entity_providers(tx, ids::TENANT_ID)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();

    get_or_create_customer_connection(
        pool,
        ids::CUST_UBER_ID,
        ids::CUST_UBER_CONNECTION_MOLLIE_ID,
        ids::MOLLIE_CONNECTOR_ID,
        "cst_test_mollie_uber",
    )
    .await;
}

// =============================================================================
// Customer Payment Methods Seeds
// =============================================================================

/// Seeds customer payment methods for Uber and Spotify using the primary provider.
pub async fn run_customer_payment_methods_seed(pool: &PgPool) {
    // Uber
    let uber_connection_id = get_or_create_customer_connection(
        pool,
        ids::CUST_UBER_ID,
        ids::CUST_UBER_CONNECTION_ID,
        ids::MOCK_CONNECTOR_ID,
        "mock_cus_uber",
    )
    .await;

    create_customer_payment_method(
        pool,
        ids::CUST_UBER_ID,
        uber_connection_id,
        ids::CUST_UBER_PAYMENT_METHOD_ID,
        "mock_pm_uber_card",
    )
    .await;

    set_customer_default_payment_method(pool, ids::CUST_UBER_ID, ids::CUST_UBER_PAYMENT_METHOD_ID)
        .await;

    // Spotify
    let spotify_connection_id = get_or_create_customer_connection(
        pool,
        ids::CUST_SPOTIFY_ID,
        ids::CUST_SPOTIFY_CONNECTION_ID,
        ids::MOCK_CONNECTOR_ID,
        "mock_cus_spotify",
    )
    .await;

    create_customer_payment_method(
        pool,
        ids::CUST_SPOTIFY_ID,
        spotify_connection_id,
        ids::CUST_SPOTIFY_PAYMENT_METHOD_ID,
        "mock_pm_spotify_card",
    )
    .await;

    set_customer_default_payment_method(
        pool,
        ids::CUST_SPOTIFY_ID,
        ids::CUST_SPOTIFY_PAYMENT_METHOD_ID,
    )
    .await;
}

/// Seeds customer payment methods for Uber using the secondary provider.
pub async fn run_customer_payment_methods_provider_2_seed(pool: &PgPool) {
    let uber_connection_id = get_or_create_customer_connection(
        pool,
        ids::CUST_UBER_ID,
        ids::CUST_UBER_CONNECTION_2_ID,
        ids::MOCK_CONNECTOR_2_ID,
        "mock_cus_uber_provider2",
    )
    .await;

    create_customer_payment_method(
        pool,
        ids::CUST_UBER_ID,
        uber_connection_id,
        ids::CUST_UBER_PAYMENT_METHOD_2_ID,
        "mock_pm_uber_card_provider2",
    )
    .await;
}

// =============================================================================
// Helper Functions (used by seeds and available for ad-hoc test setup)
// =============================================================================

/// Creates a customer connection to a provider, or returns the existing one.
pub async fn get_or_create_customer_connection(
    pool: &PgPool,
    customer_id: common_domain::ids::CustomerId,
    connection_id: common_domain::ids::CustomerConnectionId,
    connector_id: common_domain::ids::ConnectorId,
    external_customer_id: &str,
) -> common_domain::ids::CustomerConnectionId {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    // Check if connection already exists
    let existing = CustomerConnectionRow::list_connections_by_customer_id(
        &mut conn,
        &ids::TENANT_ID,
        &customer_id,
    )
    .await
    .expect("Failed to list connections")
    .into_iter()
    .find(|c| c.connector_id == connector_id);

    if let Some(existing_conn) = existing {
        return existing_conn.id;
    }

    // Create new connection
    conn.transaction(async |tx| {
        CustomerConnectionRow {
            id: connection_id,
            customer_id,
            connector_id,
            supported_payment_types: Some(vec![
                Some(PaymentMethodTypeEnum::Card),
                Some(PaymentMethodTypeEnum::DirectDebitSepa),
            ]),
            external_customer_id: external_customer_id.to_string(),
        }
        .insert(tx)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();

    connection_id
}

/// Creates a customer payment method.
pub async fn create_customer_payment_method(
    pool: &PgPool,
    customer_id: common_domain::ids::CustomerId,
    connection_id: common_domain::ids::CustomerConnectionId,
    payment_method_id: common_domain::ids::CustomerPaymentMethodId,
    external_payment_method_id: &str,
) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        CustomerPaymentMethodRowNew {
            id: payment_method_id,
            tenant_id: ids::TENANT_ID,
            customer_id,
            connection_id,
            external_payment_method_id: external_payment_method_id.to_string(),
            payment_method_type: PaymentMethodTypeEnum::Card,
            account_number_hint: None,
            card_brand: Some("mock_visa".to_string()),
            card_last4: Some("4242".to_string()),
            card_exp_month: Some(12),
            card_exp_year: Some(2030),
            fingerprint: None,
        }
        .upsert(tx)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Creates a SEPA direct debit payment method, i.e. one whose charges settle days later.
pub async fn create_customer_sepa_payment_method(
    pool: &PgPool,
    customer_id: common_domain::ids::CustomerId,
    connection_id: common_domain::ids::CustomerConnectionId,
    payment_method_id: common_domain::ids::CustomerPaymentMethodId,
    external_payment_method_id: &str,
) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        CustomerPaymentMethodRowNew {
            id: payment_method_id,
            tenant_id: ids::TENANT_ID,
            customer_id,
            connection_id,
            external_payment_method_id: external_payment_method_id.to_string(),
            payment_method_type: PaymentMethodTypeEnum::DirectDebitSepa,
            account_number_hint: Some("1234".to_string()),
            card_brand: None,
            card_last4: None,
            card_exp_month: None,
            card_exp_year: None,
            fingerprint: None,
        }
        .upsert(tx)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Sets the default payment method for a customer.
pub async fn set_customer_default_payment_method(
    pool: &PgPool,
    customer_id: common_domain::ids::CustomerId,
    payment_method_id: common_domain::ids::CustomerPaymentMethodId,
) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    CustomerRowPatch {
        id: customer_id,
        current_payment_method_id: Some(Some(payment_method_id)),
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
        electronic_address_scheme: None,
        electronic_address: None,
        tax_status: None,
        exemption_reason: None,
        custom_taxes: None,
        vat_number_format_valid: None,
        connected_account_id: None,
        vat_number_validation_status: None,
        vat_number_checked_at: None,
        vat_number_vies_check: None,
        custom_properties: None,
        preferred_locales: None,
        customer_type: None,
        first_name: None,
        last_name: None,
    }
    .update(&mut conn, ids::TENANT_ID)
    .await
    .expect("Failed to set customer default payment method");
}

// =============================================================================
// Direct Debit and Bank Transfer Seeds
// =============================================================================

/// Seeds a mock provider as direct debit only (no card).
pub async fn run_direct_debit_provider_seed(pool: &PgPool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        let mock_data = mock_data(MockPublicData::default());

        ConnectorRowNew {
            id: ids::MOCK_CONNECTOR_ID,
            tenant_id: ids::TENANT_ID,
            alias: "mock-dd-provider".to_string(),
            connector_type: ConnectorTypeEnum::PaymentProvider,
            provider: ConnectorProviderEnum::Mock,
            data: Some(mock_data),
            // The mock has no secrets, but every configured connector stores a blob.
            sensitive: Some(mock_sensitive()),
            status: diesel_models::enums::ConnectorStatusEnum::Active,
            account: None,
            webhook_route: Some(diesel_models::enums::ConnectorWebhookRouteEnum::ConnectorId),
        }
        .insert(tx)
        .await?;

        // Set only direct_debit_provider, NOT card_provider
        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: None,
            direct_debit_provider_id: Some(Some(ids::MOCK_CONNECTOR_ID)),
            bank_account_id: None,
        }
        .patch_invoicing_entity_providers(tx, ids::TENANT_ID)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Seeds same mock provider for both card and direct debit.
pub async fn run_card_and_dd_same_provider_seed(pool: &PgPool) {
    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        let mock_data = mock_data(MockPublicData::default());

        ConnectorRowNew {
            id: ids::MOCK_CONNECTOR_ID,
            tenant_id: ids::TENANT_ID,
            alias: "mock-card-and-dd-provider".to_string(),
            connector_type: ConnectorTypeEnum::PaymentProvider,
            provider: ConnectorProviderEnum::Mock,
            data: Some(mock_data),
            // The mock has no secrets, but every configured connector stores a blob.
            sensitive: Some(mock_sensitive()),
            status: diesel_models::enums::ConnectorStatusEnum::Active,
            account: None,
            webhook_route: Some(diesel_models::enums::ConnectorWebhookRouteEnum::ConnectorId),
        }
        .insert(tx)
        .await?;

        // Same provider for both card and DD
        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: Some(Some(ids::MOCK_CONNECTOR_ID)),
            direct_debit_provider_id: Some(Some(ids::MOCK_CONNECTOR_ID)),
            bank_account_id: None,
        }
        .patch_invoicing_entity_providers(tx, ids::TENANT_ID)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Seeds a bank account for bank transfer testing.
pub async fn run_bank_account_seed(pool: &PgPool) {
    use common_domain::country::CountryCode;
    use diesel_models::bank_accounts::BankAccountRowNew;
    use diesel_models::enums::BankAccountFormat;

    let mut conn = pool
        .get()
        .await
        .expect("couldn't get db connection from pool");

    conn.transaction(async |tx| {
        BankAccountRowNew {
            id: ids::TEST_BANK_ACCOUNT_ID,
            tenant_id: ids::TENANT_ID,
            currency: "EUR".to_string(),
            country: CountryCode::default(), // FR
            bank_name: "Test Bank".to_string(),
            format: BankAccountFormat::IbanBicSwift,
            account_numbers: "FR7630006000011234567890189".to_string(),
        }
        .insert(tx)
        .await?;

        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: None,
            direct_debit_provider_id: None,
            bank_account_id: Some(Some(ids::TEST_BANK_ACCOUNT_ID)),
        }
        .patch_invoicing_entity_providers(tx, ids::TENANT_ID)
        .await?;

        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .unwrap();
}

/// Inserts an active payment connector as-is, skipping the provider credential check that
/// `connect_payment_provider` makes over the network.
pub async fn insert_test_payment_connector(
    store: &meteroid_store::Store,
    alias: &str,
    credentials: meteroid_domain::connectors::PaymentProviderConfig,
    status: meteroid_domain::enums::ConnectorStatusEnum,
) -> meteroid_domain::StoreResult<meteroid_domain::connectors::Connector> {
    use meteroid_domain::connectors::{
        Connector, ConnectorConfig, ConnectorNew, PaymentConnectorConfig,
    };

    let row = ConnectorNew {
        tenant_id: ids::TENANT_ID,
        alias: alias.to_string(),
        config: ConnectorConfig::Payment(PaymentConnectorConfig::configured(credentials)),
        status,
        account: None,
        webhook_route: Some(meteroid_domain::enums::ConnectorWebhookRouteEnum::ConnectorId),
    }
    .to_row(&store.settings.crypt_key)?;
    let mut conn = store.pool.get().await.expect("db connection");
    let inserted = row.insert(&mut conn).await.expect("insert connector");
    Connector::from_row(&store.settings.crypt_key, inserted)
}
