//! A tenant must not read or change another tenant's rows by passing their ids.
//!
//! The seeded tenant (`TENANT_ID`) owns the targeted rows; a second tenant created in each test
//! plays the caller.

use chrono::Utc;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, ConnectorId, CustomerId, QuoteId, StoredDocumentId, TenantId};
use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use error_stack::Report;
use rstest::rstest;

use meteroid_domain::accounting::{ProductAccounting, TaxRate, TaxRateNew};
use meteroid_domain::coupons::CouponStatusPatch;
use meteroid_domain::entitlements::{FeatureKind, FeatureNew, FeatureUpdate};
use meteroid_domain::enums::{
    CustomerType, QuoteStatusEnum, StoredObjectKindEnum, TenantEnvironmentEnum,
};
use meteroid_domain::errors::StoreError;
use meteroid_domain::pgmq::PgmqQueue;
use meteroid_domain::quotes::QuoteNew;
use meteroid_domain::stored_object::StoredObjectNew;
use meteroid_domain::tenants::TenantNew;
use meteroid_domain::{
    CustomerNew, CustomerPatch, CustomerTaxStatus, InvoicingEntityNew, InvoicingEntityPatch,
    InvoicingEntityProvidersPatch, SubscriptionActivationCondition,
};
use meteroid_store::repositories::accounting::AccountingInterface;
use meteroid_store::repositories::coupons::{CouponInterface, CouponInterfaceAuto};
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use meteroid_store::repositories::invoicing_entities::{
    InvoicingEntityInterface, InvoicingEntityInterfaceAuto,
};
use meteroid_store::repositories::pgmq::PgmqInterface;
use meteroid_store::repositories::quotes::QuotesInterface;
use meteroid_store::repositories::stored_object::StoredObjectInterface;
use meteroid_store::repositories::{CustomersInterface, InvoiceInterface, TenantInterface};

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};

/// A second tenant in the seeded organization, with its default invoicing entity.
async fn other_tenant(env: &TestEnv) -> (TenantId, common_domain::ids::InvoicingEntityId) {
    let tenant = env
        .store()
        .insert_tenant(
            TenantNew {
                name: "Other".to_string(),
                environment: TenantEnvironmentEnum::Development,
                email_delivery_mode: None,
                invoicing_entity: None,
            },
            ORGANIZATION_ID,
        )
        .await
        .expect("other tenant");
    let entity = env
        .store()
        .get_invoicing_entity(tenant.id, None)
        .await
        .expect("other tenant invoicing entity");
    (tenant.id, entity.id)
}

fn is_not_found<T: std::fmt::Debug>(res: &Result<T, Report<StoreError>>) -> bool {
    matches!(
        res.as_ref().map_err(|e| e.current_context()),
        Err(StoreError::ValueNotFound(_))
    )
}

fn is_invalid_argument<T: std::fmt::Debug>(res: &Result<T, Report<StoreError>>) -> bool {
    matches!(
        res.as_ref().map_err(|e| e.current_context()),
        Err(StoreError::InvalidArgument(_))
    )
}

#[rstest]
#[tokio::test]
async fn test_update_tax_rate_of_other_tenant_is_not_found(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, other_entity) = other_tenant(&env).await;

    let victim = store
        .insert_custom_tax(
            TENANT_ID,
            TaxRateNew {
                invoicing_entity_id: INVOICING_ENTITY_ID,
                name: "Victim tax".to_string(),
                tax_code: "VICTIM".to_string(),
                tax_category_id: None,
                rules: vec![],
            },
        )
        .await
        .expect("victim tax");

    let res = store
        .update_custom_tax(
            other,
            TaxRate {
                id: victim.id,
                invoicing_entity_id: other_entity,
                name: "Hijacked".to_string(),
                tax_code: "HIJACKED".to_string(),
                tax_category_id: None,
                rules: vec![],
            },
        )
        .await;
    assert!(is_not_found(&res), "expected NotFound, got {res:?}");

    let taxes = store
        .list_custom_taxes_by_invoicing_entity_id(TENANT_ID, INVOICING_ENTITY_ID)
        .await
        .expect("list victim taxes");
    let unchanged = taxes
        .iter()
        .find(|t| t.id == victim.id)
        .expect("victim tax");
    assert_eq!(unchanged.name, "Victim tax");
    assert_eq!(unchanged.tax_code, "VICTIM");

    // The owner can still update it.
    let updated = store
        .update_custom_tax(
            TENANT_ID,
            TaxRate {
                name: "Renamed".to_string(),
                ..unchanged.clone()
            },
        )
        .await
        .expect("owner update");
    assert_eq!(updated.name, "Renamed");
}

#[rstest]
#[tokio::test]
async fn test_coupon_status_of_other_tenant_is_not_found(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, _) = other_tenant(&env).await;

    let coupon_id = env.create_fixed_coupon("VICTIM", 10, "EUR").await;

    let res = store
        .update_coupon_status(
            Actor::User { id: USER_ID },
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: other,
                archived_at: Some(Some(Utc::now().naive_utc())),
                disabled: Some(true),
            },
        )
        .await;
    assert!(is_not_found(&res), "expected NotFound, got {res:?}");

    let coupon = store
        .get_coupon_by_id(TENANT_ID, coupon_id)
        .await
        .expect("victim coupon");
    assert!(coupon.archived_at.is_none());
    assert!(!coupon.disabled);
}

#[rstest]
#[tokio::test]
async fn test_invoicing_entity_rejects_bank_account_of_other_tenant(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, other_entity) = other_tenant(&env).await;
    crate::data::payment::run_bank_account_seed(env.pool()).await;

    let res = store
        .patch_invoicing_entity_providers(
            Actor::User { id: USER_ID },
            InvoicingEntityProvidersPatch {
                id: other_entity,
                card_provider_id: None,
                direct_debit_provider_id: None,
                bank_account_id: Some(Some(TEST_BANK_ACCOUNT_ID)),
            },
            other,
        )
        .await;
    assert!(res.is_err(), "expected an error, got {res:?}");

    let providers = store
        .resolve_providers_by_id(other, other_entity)
        .await
        .expect("providers");
    assert!(providers.bank_account.is_none());
}

fn quote_new(tenant_id: TenantId, customer_id: CustomerId) -> QuoteNew {
    QuoteNew {
        id: QuoteId::new(),
        status: QuoteStatusEnum::Draft,
        tenant_id,
        customer_id,
        plan_version_id: PLAN_VERSION_NOTION_ID,
        currency: "EUR".to_string(),
        quote_number: "Q-CROSS-0001".to_string(),
        trial_duration_days: None,
        trial_free: None,
        trial_plan_id: None,
        trial_end_action: Default::default(),
        billing_start_date: None,
        billing_end_date: None,
        billing_day_anchor: None,
        activation_condition: SubscriptionActivationCondition::OnStart,
        valid_until: None,
        expires_at: None,
        internal_notes: None,
        cover_image: None,
        overview: None,
        terms_and_services: None,
        net_terms: 30,
        attachments: vec![],
        pdf_document_id: None,
        sharing_key: None,
        recipients: vec![],
        resource_id: None,
        auto_advance_invoices: true,
        charge_automatically: false,
        invoice_memo: None,
        create_subscription_on_acceptance: false,
        payment_methods_config: None,
        custom_properties: serde_json::Value::Null,
        entitlements: vec![],
        owner_id: None,
        template_id: None,
        display_options: Default::default(),
        sections: vec![],
        signature_level: Default::default(),
        consent_text: None,
        countersigners: vec![],
        hubspot_deal_id: None,
        max_discount_percent: None,
        allow_questions: true,
        allow_change_requests: true,
        allow_decline: true,
        plan_option: None,
        offer: None,
    }
}

#[rstest]
#[tokio::test]
async fn test_quote_rejects_customer_of_other_tenant(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, _) = other_tenant(&env).await;

    let quote = quote_new(other, CUST_SPOTIFY_ID);
    let quote_id = quote.id;
    let res = store
        .insert_quote_with_details(
            quote,
            vec![],
            vec![],
            vec![],
            vec![],
            None,
            None,
            Actor::System,
        )
        .await;
    assert!(
        is_invalid_argument(&res),
        "expected InvalidArgument, got {res:?}"
    );

    let res = store.get_quote_by_id(other, quote_id).await;
    assert!(res.is_err(), "the quote must not have been stored");
}

#[rstest]
#[tokio::test]
async fn test_subscription_rejects_plan_version_of_other_tenant(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let (other, _) = other_tenant(&env).await;

    let customer = env
        .store()
        .insert_customer(
            Actor::System,
            CustomerNew {
                timezone: None,
                name: "Other customer".to_string(),
                customer_type: CustomerType::Company,
                first_name: None,
                last_name: None,
                alias: None,
                billing_email: None,
                invoicing_emails: vec![],
                phone: None,
                currency: Some("EUR".to_string()),
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                force_created_date: None,
                tax_status: CustomerTaxStatus::Taxable,
                exemption_reason: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: vec![],
                connected_account_id: None,
                custom_properties: serde_json::Value::Null,
                preferred_locales: vec![],
            },
            other,
        )
        .await
        .expect("other customer");

    let request = subscription()
        .customer(customer.id)
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .manual()
        .request();
    let res = env
        .services()
        .insert_subscription(Actor::User { id: USER_ID }, request, other)
        .await;
    assert!(is_not_found(&res), "expected NotFound, got {res:?}");
}

#[rstest]
#[tokio::test]
async fn test_feature_rejects_product_of_other_tenant(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, _) = other_tenant(&env).await;
    let feature = |product_id| FeatureNew {
        group: None,
        tenant_id: other,
        product_id,
        name: "Feature".to_string(),
        code: "feature".to_string(),
        description: None,
        kind: FeatureKind::Boolean,
        unit: None,
        level_type_id: None,
        policy: None,
        default: None,
        custom_properties: serde_json::Value::Null,
    };

    let res = store
        .create_feature(Actor::System, feature(Some(PRODUCT_SEATS_ID)))
        .await;
    assert!(
        is_invalid_argument(&res),
        "expected InvalidArgument, got {res:?}"
    );

    let created = store
        .create_feature(Actor::System, feature(None))
        .await
        .expect("feature without product");
    let res = store
        .update_feature(
            created.id,
            other,
            FeatureUpdate {
                product_id: Some(Some(PRODUCT_SEATS_ID)),
                ..Default::default()
            },
        )
        .await;
    assert!(
        is_invalid_argument(&res),
        "expected InvalidArgument, got {res:?}"
    );

    let unchanged = store.get_feature(created.id, other).await.expect("feature");
    assert!(unchanged.product.is_none());
}

#[rstest]
#[tokio::test]
async fn test_product_accounting_of_other_tenant_is_not_returned(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, _) = other_tenant(&env).await;

    store
        .upsert_product_accounting(
            TENANT_ID,
            ProductAccounting {
                product_id: PRODUCT_SEATS_ID,
                invoicing_entity_id: INVOICING_ENTITY_ID,
                product_code: Some("SEATS".to_string()),
                ledger_account_code: Some("7000".to_string()),
            },
        )
        .await
        .expect("victim product accounting");

    let mut conn = env.conn().await;
    let foreign = store
        .list_product_tax_configuration_by_product_ids_and_invoicing_entity_id_grouped(
            &mut conn,
            other,
            vec![PRODUCT_SEATS_ID],
            INVOICING_ENTITY_ID,
        )
        .await
        .expect("list as other tenant");
    assert!(foreign.is_empty());

    let own = store
        .list_product_tax_configuration_by_product_ids_and_invoicing_entity_id_grouped(
            &mut conn,
            TENANT_ID,
            vec![PRODUCT_SEATS_ID],
            INVOICING_ENTITY_ID,
        )
        .await
        .expect("list as owner");
    assert_eq!(own.len(), 1);
}

#[rstest]
#[tokio::test]
async fn test_product_accounting_for_other_tenant_product_is_not_found(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let store = env.store();
    let (other, other_entity) = other_tenant(&env).await;

    let res = store
        .upsert_product_accounting(
            other,
            ProductAccounting {
                product_id: PRODUCT_SEATS_ID,
                invoicing_entity_id: other_entity,
                product_code: Some("STOLEN".to_string()),
                ledger_account_code: Some("6000".to_string()),
            },
        )
        .await;
    assert!(is_not_found(&res), "expected ValueNotFound, got {res:?}");

    let mut conn = env.conn().await;
    let written = store
        .list_product_tax_configuration_by_product_ids_and_invoicing_entity_id_grouped(
            &mut conn,
            other,
            vec![PRODUCT_SEATS_ID],
            other_entity,
        )
        .await
        .expect("list as other tenant");
    assert!(written.is_empty());
}

#[rstest]
#[tokio::test]
async fn test_customer_rejects_invoicing_entity_of_other_tenant(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (_, other_entity) = other_tenant(&env).await;

    let res = store
        .patch_customer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            CustomerPatch {
                id: CUST_UBER_ID,
                invoicing_entity_id: Some(other_entity),
                name: None,
                alias: None,
                billing_email: None,
                invoicing_emails: None,
                phone: None,
                currency: None,
                billing_address: None,
                shipping_address: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: None,
                current_payment_method_id: None,
                tax_status: None,
                exemption_reason: None,
                connected_account_id: None,
                custom_properties: None,
                preferred_locales: None,
                customer_type: None,
                first_name: None,
                last_name: None,
                scheduled_timezone_change: None,
            },
        )
        .await;
    assert!(is_not_found(&res), "expected NotFound, got {res:?}");

    let customer = store
        .find_customer_by_id(CUST_UBER_ID, TENANT_ID)
        .await
        .expect("customer");
    assert_eq!(customer.invoicing_entity_id, INVOICING_ENTITY_ID);
}

async fn stored_object(
    env: &TestEnv,
    tenant_id: TenantId,
    kind: StoredObjectKindEnum,
) -> StoredDocumentId {
    let id = StoredDocumentId::new();
    env.store()
        .record_stored_object(StoredObjectNew {
            id,
            tenant_id,
            kind,
            key: format!("{tenant_id}/{}", id.as_uuid()),
        })
        .await
        .expect("stored object");
    id
}

#[rstest]
#[tokio::test]
async fn test_invoicing_entity_logo_must_be_an_own_logo(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let (other, _) = other_tenant(&env).await;
    let other_logo = stored_object(&env, other, StoredObjectKindEnum::ImageLogo).await;
    let own_pdf = stored_object(&env, TENANT_ID, StoredObjectKindEnum::InvoicePdf).await;
    let own_logo = stored_object(&env, TENANT_ID, StoredObjectKindEnum::ImageLogo).await;

    let create = |logo_id| {
        store.create_invoicing_entity(
            InvoicingEntityNew {
                logo_attachment_id: Some(logo_id),
                ..Default::default()
            },
            TENANT_ID,
            ORGANIZATION_ID,
        )
    };
    let patch = |logo_id| {
        store.patch_invoicing_entity(
            Actor::User { id: USER_ID },
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                logo_attachment_id: Some(Some(logo_id)),
                ..Default::default()
            },
            TENANT_ID,
        )
    };

    for refused in [other_logo, own_pdf] {
        let res = create(refused).await;
        assert!(is_invalid_argument(&res), "expected a refusal, got {res:?}");
        let res = patch(refused).await;
        assert!(is_invalid_argument(&res), "expected a refusal, got {res:?}");
    }
    let created = create(own_logo).await.expect("own logo");
    assert_eq!(created.logo_attachment_id, Some(own_logo));
    patch(own_logo).await.expect("own logo");
}

#[rstest]
#[tokio::test]
async fn test_pennylane_sync_skips_invoices_of_other_tenant(#[future] test_env: TestEnv) {
    use diesel_models::connectors::ConnectorRowNew;
    use diesel_models::enums::{ConnectorProviderEnum, ConnectorStatusEnum, ConnectorTypeEnum};

    let env = test_env.await;
    let store = env.store();
    let (other, _) = other_tenant(&env).await;
    let subscription_id = subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let invoice_id = env.get_invoices(subscription_id).await[0].id;
    for tenant_id in [TENANT_ID, other] {
        ConnectorRowNew {
            id: ConnectorId::new(),
            tenant_id,
            alias: "pennylane".to_string(),
            connector_type: ConnectorTypeEnum::Accounting,
            provider: ConnectorProviderEnum::Pennylane,
            data: None,
            sensitive: None,
            status: ConnectorStatusEnum::Active,
            account: None,
            webhook_route: None,
        }
        .insert(&mut env.conn().await)
        .await
        .expect("connector");
    }
    let queued = || async {
        store
            .pgmq_read(
                PgmqQueue::PennylaneSync,
                MessageReadQty(10),
                MessageReadVtSec(0),
            )
            .await
            .expect("queue")
            .len()
    };

    // Whether an empty batch is an error is not the point: nothing may be queued.
    let _ = store
        .sync_invoices_to_pennylane(vec![invoice_id], other)
        .await;
    assert_eq!(queued().await, 0);

    store
        .sync_invoices_to_pennylane(vec![invoice_id], TENANT_ID)
        .await
        .expect("own invoice");
    assert_eq!(queued().await, 1);
}
