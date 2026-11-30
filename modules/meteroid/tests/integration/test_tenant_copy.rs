use crate::data::ids;
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use common_domain::ids::BaseId;
use diesel::QueryableByName;
use diesel::sql_types::{BigInt, Uuid as SqlUuid};
use diesel_models::run::RunQueryDsl;
use meteroid_grpc::meteroid::api;
use meteroid_grpc::meteroid::api::tenants::v1::TenantEnvironmentEnum;
use meteroid_store::Store;

#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

async fn count(store: &Store, sql: &str, tenant: uuid::Uuid) -> i64 {
    let mut conn = store.pool.get().await.unwrap();
    diesel::sql_query(sql)
        .bind::<SqlUuid, _>(tenant)
        .get_result::<Count>(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
        .n
}

/// Tables the seed fills, then tables it may leave empty.
const SEEDED: &[&str] = &[
    "product_family",
    "product",
    "billable_metric",
    "price",
    "plan",
    "plan_version",
    "invoicing_entity",
    "purchase_link",
];
const COPIED: &[&str] = &[
    "managed_quantity",
    "rate_card",
    "plan_version_option",
    "custom_property_definition",
    "invoice_annex_template",
    "quote_approval_rule",
    "add_on",
    "coupon",
    "feature",
    "credit_unit",
    "custom_tax",
    "payment_reminder_sequence",
    "dunning_policy",
];

/// Rows of the copy that still reference the source tenant.
const LEAKS: &[&str] = &[
    "SELECT count(*) AS n FROM purchase_link l JOIN plan p ON p.id = l.plan_id \
     WHERE l.tenant_id = $1 AND p.tenant_id <> l.tenant_id",
    "SELECT count(*) AS n FROM product p JOIN product_family f ON f.id = p.product_family_id \
     WHERE p.tenant_id = $1 AND f.tenant_id <> p.tenant_id",
    "SELECT count(*) AS n FROM plan p JOIN plan_version v ON v.id = p.active_version_id \
     WHERE p.tenant_id = $1 AND v.tenant_id <> p.tenant_id",
    "SELECT count(*) AS n FROM price_component c JOIN plan_version v ON v.id = c.plan_version_id \
     JOIN product p ON p.id = c.product_id WHERE v.tenant_id = $1 AND p.tenant_id <> v.tenant_id",
    "SELECT count(*) AS n FROM plan_component_price cp JOIN price_component c ON c.id = cp.plan_component_id \
     JOIN plan_version v ON v.id = c.plan_version_id JOIN price pr ON pr.id = cp.price_id \
     WHERE v.tenant_id = $1 AND pr.tenant_id <> v.tenant_id",
    "SELECT count(*) AS n FROM product p, billable_metric m \
     WHERE p.tenant_id = $1 AND m.tenant_id <> p.tenant_id \
       AND p.fee_structure::text LIKE '%' || m.id::text || '%'",
    "SELECT count(*) AS n FROM price_component c JOIN plan_version v ON v.id = c.plan_version_id, \
     billable_metric m WHERE v.tenant_id = $1 AND m.tenant_id <> v.tenant_id \
       AND c.legacy_fee::text LIKE '%' || m.id::text || '%'",
    "SELECT count(*) AS n FROM feature f JOIN credit_unit u ON u.id = f.credit_unit_id \
     WHERE f.tenant_id = $1 AND u.tenant_id <> f.tenant_id",
];

#[tokio::test]
async fn test_copy_configuration_into_a_production_tenant() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let source = ids::TENANT_ID.as_uuid();
    let source_token = "S".repeat(32);
    execute(
        &setup.store,
        &format!(
            "INSERT INTO purchase_link (id, tenant_id, plan_id, name, token) \
             VALUES ('{}', '{source}', '{}', 'Buy', '{source_token}')",
            uuid::Uuid::now_v7(),
            ids::PLAN_LEETCODE_ID.as_uuid(),
        ),
    )
    .await;
    execute(
        &setup.store,
        &format!(
            "INSERT INTO dunning_policy (tenant_id, retry_days, exhausted_action) \
             VALUES ('{source}', '{{3,7}}', 'CANCEL_SUBSCRIPTION')"
        ),
    )
    .await;
    let unit = uuid::Uuid::now_v7();
    execute(
        &setup.store,
        &format!(
            "INSERT INTO credit_unit (id, tenant_id, code, name, plural_name, precision) \
             VALUES ('{unit}', '{source}', 'EMAILS', 'Email', 'Emails', 0)"
        ),
    )
    .await;
    execute(
        &setup.store,
        &format!(
            "INSERT INTO feature (tenant_id, name, code, feature_type, kind, limit_counted_by, credit_unit_id) \
             VALUES ('{source}', 'Emails', 'emails', 'METERED', 'LIMIT', 'CREDITS', '{unit}')"
        ),
    )
    .await;

    let created = clients
        .tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "Live".to_string(),
            environment: TenantEnvironmentEnum::Production as i32,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: Some(api::tenants::v1::TenantConfigurationCopy {
                tenant_id: ids::TENANT_ID.as_base62(),
                catalog: true,
                invoicing: true,
            }),
            sandbox_template: None,
        })
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap();
    let target = common_domain::ids::TenantId::from_proto(created.id.clone())
        .unwrap()
        .as_uuid();

    for table in SEEDED.iter().chain(COPIED) {
        let sql = format!("SELECT count(*) AS n FROM {table} WHERE tenant_id = $1");
        let copied = count(&setup.store, &sql, target).await;
        assert_eq!(copied, count(&setup.store, &sql, source).await, "{table}");
        assert!(
            copied > 0 || COPIED.contains(table),
            "{table} has nothing to copy"
        );
    }
    for table in [
        "customer",
        "subscription",
        "invoice",
        "connector",
        "api_token",
    ] {
        let sql = format!("SELECT count(*) AS n FROM {table} WHERE tenant_id = $1");
        assert_eq!(count(&setup.store, &sql, target).await, 0, "{table}");
    }
    for sql in LEAKS {
        assert_eq!(count(&setup.store, sql, target).await, 0, "{sql}");
    }
    assert_eq!(
        count(
            &setup.store,
            "SELECT count(*) AS n FROM feature WHERE tenant_id = $1 AND credit_unit_id IS NOT NULL",
            target
        )
        .await,
        1,
        "the copied credit limit counts the copied unit"
    );
    assert_eq!(
        count(
            &setup.store,
            "SELECT count(*) AS n FROM purchase_link WHERE tenant_id = $1 \
             AND length(token) = 32 AND token NOT LIKE 'copy:%' AND token <> 'SSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSS'",
            target
        )
        .await,
        1,
        "the copy gets its own token"
    );
    assert_eq!(
        count(
            &setup.store,
            "SELECT count(*) AS n FROM invoicing_entity WHERE tenant_id = $1 AND is_default",
            target
        )
        .await,
        1
    );

    let copy_clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        &created.slug,
    );
    let plans = copy_clients
        .plans
        .clone()
        .list_plans(api::plans::v1::ListPlansRequest::default())
        .await
        .unwrap()
        .into_inner()
        .plans;
    assert!(!plans.is_empty());
}

#[tokio::test]
async fn test_copy_refused_from_another_organization_tenant_or_into_a_sandbox() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let request = |tenant_id: String, environment: TenantEnvironmentEnum| {
        api::tenants::v1::CreateTenantRequest {
            name: "Copy".to_string(),
            environment: environment as i32,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: Some(api::tenants::v1::TenantConfigurationCopy {
                tenant_id,
                catalog: true,
                invoicing: false,
            }),
            sandbox_template: None,
        }
    };

    let unknown = common_domain::ids::TenantId::new().as_base62();
    assert!(
        clients
            .tenants
            .clone()
            .create_tenant(request(unknown, TenantEnvironmentEnum::Development))
            .await
            .is_err()
    );
    assert!(
        clients
            .tenants
            .clone()
            .create_tenant(request(
                ids::TENANT_ID.as_base62(),
                TenantEnvironmentEnum::Sandbox
            ))
            .await
            .is_err()
    );
}

async fn execute(store: &Store, sql: &str) {
    let mut conn = store.pool.get().await.unwrap();
    diesel::sql_query(sql).execute(&mut conn).await.unwrap();
}

#[tokio::test]
async fn test_promotion_in_place() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let tenant = ids::TENANT_ID.as_uuid();
    let production =
        "SELECT count(*) AS n FROM tenant WHERE id = $1 AND environment = 'PRODUCTION'";
    let set_environment =
        |environment: TenantEnvironmentEnum| api::tenants::v1::UpdateTenantRequest {
            data: Some(api::tenants::v1::TenantUpdate {
                environment: Some(environment as i32),
                ..Default::default()
            }),
        };

    assert!(
        clients
            .tenants
            .clone()
            .update_tenant(set_environment(TenantEnvironmentEnum::Sandbox))
            .await
            .is_err(),
        "a tenant cannot become a sandbox"
    );
    clients
        .tenants
        .clone()
        .update_tenant(set_environment(TenantEnvironmentEnum::Production))
        .await
        .unwrap();
    assert_eq!(count(&setup.store, production, tenant).await, 1);
    clients
        .tenants
        .clone()
        .update_tenant(set_environment(TenantEnvironmentEnum::Staging))
        .await
        .unwrap();
    assert_eq!(count(&setup.store, production, tenant).await, 0);
}

#[tokio::test]
async fn test_copy_refused_while_an_audience_names_customers() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    execute(
        &setup.store,
        &format!(
            "INSERT INTO email_kind_audience (invoicing_entity_id, tenant_id, kind, mode, audience) \
             VALUES ('{}', '{}', 'invoice_ready', 'EXCLUDE', \
             '{{\"predicates\": [{{\"customer\": {{\"customer_ids\": [\"{}\"]}}}}]}}')",
            ids::INVOICING_ENTITY_ID.as_uuid(),
            ids::TENANT_ID.as_uuid(),
            uuid::Uuid::now_v7(),
        ),
    )
    .await;
    let copy = |invoicing: bool| api::tenants::v1::CreateTenantRequest {
        name: format!("Copy {invoicing}"),
        environment: TenantEnvironmentEnum::Development as i32,
        disable_emails: None,
        email_delivery_mode: None,
        sandbox_preset: 0,
        copy_from: Some(api::tenants::v1::TenantConfigurationCopy {
            tenant_id: ids::TENANT_ID.as_base62(),
            catalog: true,
            invoicing,
        }),
        sandbox_template: None,
    };

    let refused = clients
        .tenants
        .clone()
        .create_tenant(copy(true))
        .await
        .unwrap_err();
    assert!(
        refused.message().contains("\"invoice ready\" emails"),
        "{refused:?}"
    );
    clients
        .tenants
        .clone()
        .create_tenant(copy(false))
        .await
        .unwrap();
}

#[tokio::test]
async fn test_a_tenant_change_reaches_every_cache() {
    use meteroid_store::repositories::TenantInterface;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let environment = || async {
        setup
            .store
            .find_tenant_by_id(ids::TENANT_ID)
            .await
            .unwrap()
            .tenant
            .environment
    };
    assert_eq!(
        environment().await,
        meteroid_domain::TenantEnvironmentEnum::Development
    );

    // As another replica would: no local invalidation, only the notification.
    execute(
        &setup.store,
        &format!(
            "UPDATE tenant SET environment = 'STAGING' WHERE id = '{}'",
            ids::TENANT_ID.as_uuid()
        ),
    )
    .await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while environment().await != meteroid_domain::TenantEnvironmentEnum::Staging {
        assert!(
            std::time::Instant::now() < deadline,
            "the cached tenant never saw the change"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// The test mark of a finalized invoice is the environment it was finalized in; drafts and
/// previews follow the tenant; a tenant kept on live credentials at the upgrade prints none.
#[tokio::test]
async fn test_the_test_mark_follows_the_document() {
    use common_domain::ids::InvoiceId;
    use meteroid_store::services::customer_emails::document_test_mode;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PRODUCT).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PRODUCT)
            .await;
    let store = &setup.store;
    let (tenant, customer, entity) = (
        ids::TENANT_ID.as_uuid(),
        ids::CUST_SPOTIFY_ID.as_uuid(),
        ids::INVOICING_ENTITY_ID.as_uuid(),
    );
    let invoice = |id: uuid::Uuid, finalized_at: &str| {
        format!(
            "INSERT INTO invoice(id,tenant_id,customer_id,currency,line_items,invoice_date,\
             billing_period_start,total,net_terms,invoice_number,tax_amount,\
             customer_details,amount_due,subtotal,seller_details,invoicing_entity_id,finalized_at,created_at) \
             VALUES ('{id}','{tenant}','{customer}','EUR','[]','2026-11-01','2026-11-01',1000,30,\
             '{id}',0,'{{}}',0,0,'{{}}','{entity}',{finalized_at},now())"
        )
    };
    let set = |assignment: &str| format!("UPDATE tenant SET {assignment} WHERE id = '{tenant}'");
    async fn test_mark(store: &Store, invoice: Option<uuid::Uuid>) -> bool {
        document_test_mode(store, ids::TENANT_ID, invoice.map(InvoiceId::from))
            .await
            .unwrap()
    }
    let (finalized_in_development, draft, finalized_in_production) = (
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
        uuid::Uuid::now_v7(),
    );

    execute(store, &invoice(finalized_in_development, "now()")).await;
    execute(store, &invoice(draft, "NULL")).await;
    assert!(test_mark(store, None).await);
    assert!(test_mark(store, Some(finalized_in_development)).await);
    assert!(test_mark(store, Some(draft)).await);

    execute(store, &set("environment = 'PRODUCTION'")).await;
    assert!(
        !test_mark(store, None).await,
        "a preview follows the tenant"
    );
    assert!(
        !test_mark(store, Some(draft)).await,
        "a draft follows the tenant"
    );
    assert!(
        test_mark(store, Some(finalized_in_development)).await,
        "a test invoice stays one after the promotion"
    );

    execute(store, &invoice(finalized_in_production, "now()")).await;
    execute(store, &set("environment = 'STAGING'")).await;
    assert!(
        !test_mark(store, Some(finalized_in_production)).await,
        "a real invoice never gets the mark"
    );
    assert!(test_mark(store, None).await);

    execute(store, &set("documents_as_production = TRUE")).await;
    assert!(!test_mark(store, None).await);
    assert!(!test_mark(store, Some(finalized_in_development)).await);
}

/// Two tenants issuing real invoices for one seller (one VAT number) with one number pattern
/// would issue the same numbers: a second production tenant needs its own pattern. Entities left
/// at their defaults (no VAT number) are only warned about. The quota is counted in the
/// transaction that adds the tenant.
#[tokio::test]
async fn test_a_second_production_tenant_needs_its_own_numbering() {
    use meteroid_domain::entity_activity::Actor;
    use meteroid_domain::errors::StoreError;
    use meteroid_domain::invoicing_entities::InvoicingEntityNew;
    use meteroid_domain::{TenantEnvironmentEnum as Environment, TenantNew};
    use meteroid_store::repositories::TenantInterface;
    use meteroid_store::repositories::tenant_copy::{TenantCopyInterface, TenantCopyScope};

    const VAT: &str = "FR40303265045";
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let store = &setup.store;
    let source = ids::TENANT_ID.as_uuid();
    execute(
        store,
        &format!(
            "UPDATE invoicing_entity SET legal_name = 'Acme SAS', vat_number = '{VAT}', \
             invoice_number_pattern = 'INV-{{number}}' WHERE tenant_id = '{source}'"
        ),
    )
    .await;
    execute(
        store,
        &format!("UPDATE tenant SET environment = 'PRODUCTION' WHERE id = '{source}'"),
    )
    .await;
    let named = std::cell::Cell::new(0);
    let production = |pattern: Option<&str>, vat_number: Option<&str>| TenantNew {
        name: {
            named.set(named.get() + 1);
            format!("Live {}", named.get())
        },
        environment: Environment::Production,
        email_delivery_mode: None,
        invoicing_entity: Some(InvoicingEntityNew {
            legal_name: Some("Acme SAS".to_string()),
            invoice_number_pattern: pattern.map(str::to_string),
            vat_number: vat_number.map(str::to_string),
            ..Default::default()
        }),
    };
    let refused = |result: meteroid_domain::StoreResult<_>| {
        matches!(
            result.map(|_| ()).expect_err("refused").current_context(),
            StoreError::FailedPrecondition(_)
        )
    };

    assert!(refused(
        store
            .insert_tenant_copy(
                Actor::System,
                ids::TENANT_ID,
                production(None, None),
                ids::ORGANIZATION_ID,
                TenantCopyScope {
                    catalog: false,
                    invoicing: true,
                },
            )
            .await
            .map(|copy| copy.tenant)
    ));
    assert!(refused(
        store
            .insert_tenant(production(None, Some(VAT)), ids::ORGANIZATION_ID)
            .await
    ));
    assert!(refused(
        store
            .insert_tenant_within_quota(
                production(Some("LIVE-{number}"), Some(VAT)),
                ids::ORGANIZATION_ID,
                Some(1),
            )
            .await
    ));
    store
        .insert_tenant_within_quota(
            production(Some("LIVE-{number}"), Some(VAT)),
            ids::ORGANIZATION_ID,
            Some(2),
        )
        .await
        .expect("its own pattern, within the quota");
    store
        .insert_tenant(production(None, None), ids::ORGANIZATION_ID)
        .await
        .expect("an entity with no VAT number is only warned about");

    // A tenant kept unmarked at the upgrade issues real invoices too.
    execute(
        store,
        &format!(
            "UPDATE tenant SET environment = 'DEVELOPMENT', documents_as_production = TRUE \
             WHERE id = '{source}'"
        ),
    )
    .await;
    assert!(refused(
        store
            .insert_tenant(production(None, Some(VAT)), ids::ORGANIZATION_ID)
            .await
    ));
}
