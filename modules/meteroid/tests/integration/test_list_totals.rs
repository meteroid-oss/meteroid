//! List totals stop counting past a cap, so a page costs the same whatever the tenant's size.

use common_domain::actor::Actor;
use common_domain::ids::{CustomerId, TenantId};
use diesel::sql_types::{Integer, Uuid as SqlUuid};
use diesel_models::run::RunQueryDsl;
use rstest::rstest;

use meteroid_domain::PaginationRequest;
use meteroid_domain::customers::{CustomerNew, CustomerTaxStatus};
use meteroid_domain::enums::{CustomerType, TenantEnvironmentEnum};
use meteroid_domain::tenants::TenantNew;
use meteroid_store::repositories::{CustomersInterface, TenantInterface};

use crate::data::ids::*;
use crate::harness::{TestEnv, test_env};

const CUSTOMERS: i32 = 1_010;

fn page(page: u32, exact_total: bool) -> PaginationRequest {
    PaginationRequest {
        page,
        per_page: Some(25),
        exact_total,
    }
}

async fn tenant_with_customers(env: &TestEnv) -> TenantId {
    let store = env.store();
    let tenant = store
        .insert_tenant(
            TenantNew {
                name: "Totals".to_string(),
                environment: TenantEnvironmentEnum::Development,
                email_delivery_mode: Some(meteroid_domain::enums::EmailDeliveryMode::Off),
                invoicing_entity: None,
            },
            ORGANIZATION_ID,
        )
        .await
        .expect("insert tenant")
        .id;

    let seed: CustomerId = store
        .insert_customer(
            Actor::User { id: USER_ID },
            CustomerNew {
                timezone: None,
                name: "C00000".to_string(),
                alias: None,
                billing_email: None,
                invoicing_emails: vec![],
                phone: None,
                currency: Some("EUR".to_string()),
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                force_created_date: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: vec![],
                tax_status: CustomerTaxStatus::Taxable,
                exemption_reason: None,
                connected_account_id: None,
                custom_properties: serde_json::json!({}),
                preferred_locales: vec![],
                customer_type: CustomerType::Company,
                first_name: None,
                last_name: None,
            },
            tenant,
        )
        .await
        .expect("insert customer")
        .id;

    diesel::sql_query(
        "INSERT INTO customer
         SELECT (jsonb_populate_record(c, jsonb_build_object(
             'id', gen_random_uuid(), 'name', 'C' || lpad(g::text, 5, '0')))).*
         FROM customer c, generate_series(1, $2 - 1) g
         WHERE c.id = $1",
    )
    .bind::<SqlUuid, _>(seed)
    .bind::<Integer, _>(CUSTOMERS)
    .execute(&mut env.conn().await)
    .await
    .expect("copy customers");

    tenant
}

#[rstest]
#[tokio::test]
async fn test_list_totals_stop_at_the_cap(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let tenant = tenant_with_customers(&env).await;

    let list = |pagination, order_by: Option<&str>, query: Option<&str>| {
        store.list_customers_with_metrics(
            tenant,
            pagination,
            order_by.map(str::to_string),
            query.map(str::to_string),
            None,
            vec![],
            vec![],
            vec![],
        )
    };

    let first = list(page(0, false), None, None).await.unwrap();
    assert_eq!(first.items.len(), 25);
    assert_eq!(first.items[0].customer.name, "C00000");
    assert_eq!(first.items[24].customer.name, "C00024");
    assert_eq!(
        (first.total_results, first.total_is_lower_bound),
        (1_000, true)
    );
    assert_eq!(first.total_pages, 40);

    let exact = list(page(0, true), None, None).await.unwrap();
    assert_eq!(
        (exact.total_results, exact.total_is_lower_bound),
        (1_010, false)
    );

    let deep = list(page(40, false), None, None).await.unwrap();
    assert_eq!(deep.items.len(), 10);
    assert_eq!(deep.items[0].customer.name, "C01000");
    assert_eq!(
        (deep.total_results, deep.total_is_lower_bound),
        (1_010, false)
    );

    let searched = list(page(0, false), None, Some("C0100")).await.unwrap();
    assert_eq!(
        (searched.total_results, searched.total_is_lower_bound),
        (10, false)
    );

    let by_mrr = list(page(0, false), Some("mrr.desc"), None).await.unwrap();
    assert_eq!(by_mrr.items.len(), 25);
    assert_eq!(
        (by_mrr.total_results, by_mrr.total_is_lower_bound),
        (1_010, false)
    );

    let plain = store
        .list_customers(tenant, page(0, false), None, None, None)
        .await
        .unwrap();
    assert_eq!(plain.items.len(), 25);
    assert_eq!(plain.items[0].name, "C00000");
    assert_eq!(
        (plain.total_results, plain.total_is_lower_bound),
        (1_000, true)
    );

    let plain_deep = store
        .list_customers(tenant, page(40, false), None, None, None)
        .await
        .unwrap();
    assert_eq!(plain_deep.items.len(), 10);
    assert_eq!(
        (plain_deep.total_results, plain_deep.total_is_lower_bound),
        (1_010, false)
    );

    let plain_exact = store
        .list_customers(tenant, page(0, true), None, None, None)
        .await
        .unwrap();
    assert_eq!(
        (plain_exact.total_results, plain_exact.total_is_lower_bound),
        (1_010, false)
    );

    let past_the_end = store
        .list_customers(tenant, page(80, false), None, None, None)
        .await
        .unwrap();
    assert!(past_the_end.items.is_empty());
}
