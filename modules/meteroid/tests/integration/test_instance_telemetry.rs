//! The anonymous instance report reads the database: a stable identity and usage counted in
//! production tenants only.

use common_config::instance_telemetry::InstanceTelemetryConfig;
use diesel_models::run::RunQueryDsl;
use meteroid::services::instance_telemetry::InstanceTelemetryService;
use meteroid_store::repositories::instance_telemetry::InstanceTelemetryInterface;
use meteroid_store::store::PgPool;

use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use common_domain::timezone::UtcDayOf;

async fn scalar(pool: &PgPool, sql: &str) -> i64 {
    let mut conn = pool.get().await.unwrap();
    diesel::dsl::sql::<diesel::sql_types::BigInt>(sql)
        .get_result(&mut conn)
        .await
        .unwrap()
}

async fn execute(pool: &PgPool, sql: &str) {
    let mut conn = pool.get().await.unwrap();
    diesel::sql_query(sql).execute(&mut conn).await.unwrap();
}

/// The tenant in production before its invoices are finalized: their stamp is set then, for good.
async fn in_production(setup: &meteroid_it::container::MeteroidSetup) {
    use common_domain::ids::BaseId;
    execute(
        &setup.store.pool,
        &format!(
            "UPDATE tenant SET environment = 'PRODUCTION' WHERE id = '{}'",
            crate::data::ids::TENANT_ID.as_uuid()
        ),
    )
    .await;
}

#[tokio::test]
async fn test_instance_telemetry_identity_and_usage() {
    helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::PLANS).await;
    let store = &setup.store;
    let pool = &store.pool;

    let first = store.instance_telemetry("v1.0.0").await.unwrap();
    let again = store.instance_telemetry("v2.0.0").await.unwrap();
    assert_eq!(
        first.instance_id, again.instance_id,
        "the identity is created once"
    );
    assert_eq!(again.first_version, "v1.0.0");

    let service = InstanceTelemetryService::new(
        store.clone(),
        InstanceTelemetryConfig::default(),
        "s3://key:secret@bucket/prefix".to_string(),
        vec![],
    );

    execute(pool, "UPDATE tenant SET environment = 'SANDBOX'").await;
    let sandbox_only = store
        .instance_usage(chrono::Utc::now().utc_day())
        .await
        .unwrap();
    assert_eq!(sandbox_only.tenants_live, 0);
    assert_eq!(
        sandbox_only.customers, 0,
        "sandboxes say nothing about adoption"
    );
    assert!(sandbox_only.organizations >= 1);
    assert!(sandbox_only.users >= 1);
    assert!(sandbox_only.postgres_major >= 14);

    execute(pool, "UPDATE tenant SET environment = 'PRODUCTION'").await;
    let usage = store
        .instance_usage(chrono::Utc::now().utc_day())
        .await
        .unwrap();
    let customers = scalar(
        pool,
        "SELECT count(*) FROM customer WHERE archived_at IS NULL",
    )
    .await;
    let active = scalar(
        pool,
        "SELECT count(*) FROM subscription WHERE status IN ('ACTIVE', 'TRIAL_ACTIVE')",
    )
    .await;
    assert!(customers > 0, "the seed has customers");
    assert_eq!(usage.customers, customers as u64);
    assert_eq!(usage.subscriptions_active, active as u64);
    assert!(!usage.integrations.contains(&"mock".to_string()));

    let report = service.build(&first).await.unwrap();
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["usage"]["customers"], customers);
    assert_eq!(json["infra"]["object_storage"], "s3");
    assert!(!json.to_string().contains("secret"));

    store.record_instance_telemetry_sent().await.unwrap();
    let sent = store.instance_telemetry("v1.0.0").await.unwrap();
    assert!(sent.last_sent_at.is_some());
}

#[tokio::test]
async fn a_voided_invoice_leaves_production_revenue_whether_or_not_a_note_reverses_it() {
    use common_domain::actor::Actor;
    use meteroid_store::repositories::InvoiceInterface;
    use meteroid_store::repositories::production_revenue::ProductionRevenueInterface;

    use crate::data::ids::TENANT_ID;
    use crate::helpers::invoices::{finalize, setup, taxed, taxed_draft};

    let setup = setup().await;
    in_production(&setup).await;
    let mut documents = Vec::new();
    for (name, net) in [("Kept", 10_000), ("Voided", 4_000), ("Withdrawn", 3_000)] {
        let invoice = taxed_draft(&setup, vec![taxed(name, net)], false)
            .await
            .unwrap();
        finalize(&setup, invoice.id).await.unwrap();
        documents.push(invoice.id);
    }
    setup
        .store
        .void_invoice(Actor::System, documents[1], TENANT_ID)
        .await
        .expect("voided with its note");
    execute(
        &setup.store.pool,
        &format!(
            "UPDATE invoice SET status = 'VOID', voided_at = now() WHERE id = '{}'",
            *documents[2]
        ),
    )
    .await;

    let today = common_clock::now().utc_day();
    let days = setup
        .store
        .daily_production_revenue(today, today.succ_opt().unwrap())
        .await
        .unwrap();
    let net: i64 = days.iter().map(|d| d.amount_cents).sum();
    assert_eq!(
        net, 10_000,
        "the two voids take their invoices back, the void's own note is not counted again"
    );
    let invoices: u32 = days.iter().map(|d| d.invoice_count).sum();
    let reversals: u32 = days.iter().map(|d| d.credit_note_count).sum();
    assert_eq!((invoices, reversals), (3, 2));
}

/// Invoice 100, a note of 30, then the void: the void takes back the 70 left, with or without
/// its own note, and a note voided before it gives back what it took.
#[tokio::test]
async fn a_void_after_a_partial_note_nets_the_invoice_to_zero() {
    use common_domain::actor::Actor;
    use common_domain::ids::BaseId;
    use meteroid_store::repositories::credit_notes::{
        CreateCreditNoteParams, CreditLineItem, CreditType,
    };
    use meteroid_store::repositories::production_revenue::ProductionRevenueInterface;
    use meteroid_store::repositories::{CreditNoteInterface, InvoiceInterface};

    use crate::data::ids::TENANT_ID;
    use crate::helpers::invoices::{finalize, setup, taxed, taxed_draft};

    let setup = setup().await;
    in_production(&setup).await;
    let mut documents = Vec::new();
    for name in ["Voided", "Withdrawn", "Note voided"] {
        let invoice = taxed_draft(&setup, vec![taxed(name, 10_000)], false)
            .await
            .unwrap();
        finalize(&setup, invoice.id).await.unwrap();
        let note = setup
            .store
            .create_and_finalize_credit_note(
                Actor::System,
                TENANT_ID,
                CreateCreditNoteParams {
                    invoice_id: invoice.id,
                    line_items: vec![CreditLineItem::Amount {
                        local_id: invoice.line_items[0].local_id.clone(),
                        amount_cents: 3_000,
                    }],
                    reason: Some("Partial".into()),
                    memo: None,
                    credit_type: CreditType::DebtCancellation,
                    custom_properties: None,
                },
            )
            .await
            .expect("a partial note on an unpaid invoice");
        assert_eq!(
            (note.total, note.tax_amount),
            (-3_600, -600),
            "stored negative"
        );
        documents.push((invoice.id, note.id));
    }
    setup
        .store
        .void_invoice(Actor::System, documents[0].0, TENANT_ID)
        .await
        .expect("voided with a note for what is left");
    setup
        .store
        .void_credit_note(Actor::System, TENANT_ID, documents[2].1)
        .await
        .expect("the note voided");
    for (invoice, _) in documents.iter().skip(1) {
        let sql = format!(
            "UPDATE invoice SET status = 'VOID', voided_at = now() WHERE id = '{}'",
            invoice.as_uuid()
        );
        execute(&setup.store.pool, &sql).await;
    }

    let today = common_clock::now().utc_day();
    let days = setup
        .store
        .daily_production_revenue(today, today.succ_opt().unwrap())
        .await
        .unwrap();
    let net: i64 = days.iter().map(|d| d.amount_cents).sum();
    assert_eq!(
        net, 0,
        "each invoice: +10000 - 3000 - 7000, or + 3000 - 10000 once its note is voided"
    );
    let reversals: u32 = days.iter().map(|d| d.credit_note_count).sum();
    assert_eq!(
        reversals, 6,
        "three notes counted when finalized and three voids"
    );
}

/// Days are reported once: a note voided on a later day gives its amount back on that day, and
/// a void nets the invoice by the notes standing when it happened, in either order.
#[tokio::test]
async fn a_voided_note_gives_back_on_its_void_day_and_a_later_void_nets_to_zero() {
    use common_domain::actor::Actor;
    use common_domain::ids::BaseId;
    use diesel_async::SimpleAsyncConnection;
    use meteroid_store::repositories::CreditNoteInterface;
    use meteroid_store::repositories::credit_notes::{
        CreateCreditNoteParams, CreditLineItem, CreditType,
    };
    use meteroid_store::repositories::production_revenue::ProductionRevenueInterface;

    use crate::data::ids::TENANT_ID;
    use crate::helpers::invoices::{finalize, setup, taxed, taxed_draft};

    let setup = setup().await;
    in_production(&setup).await;
    let pool = &setup.store.pool;
    let d1 = common_clock::now().utc_day() - chrono::Days::new(10);
    let day = |n: u64| d1 + chrono::Days::new(n - 1);
    let mut documents = Vec::new();
    for name in ["Note voided first", "Invoice voided first"] {
        let invoice = taxed_draft(&setup, vec![taxed(name, 10_000)], false)
            .await
            .unwrap();
        finalize(&setup, invoice.id).await.unwrap();
        let note = setup
            .store
            .create_and_finalize_credit_note(
                Actor::System,
                TENANT_ID,
                CreateCreditNoteParams {
                    invoice_id: invoice.id,
                    line_items: vec![CreditLineItem::Amount {
                        local_id: invoice.line_items[0].local_id.clone(),
                        amount_cents: 3_000,
                    }],
                    reason: Some("Partial".into()),
                    memo: None,
                    credit_type: CreditType::DebtCancellation,
                    custom_properties: None,
                },
            )
            .await
            .expect("a partial note on an unpaid invoice");
        documents.push((invoice.id.as_uuid(), note.id));
    }
    let (first, second) = (documents[0], documents[1]);
    setup
        .store
        .void_credit_note(Actor::System, TENANT_ID, first.1)
        .await
        .expect("the note voided");
    let ids = format!("'{}', '{}'", first.0, second.0);
    let sql = format!(
        "UPDATE invoice SET finalized_at = '{d1} 12:00:00' WHERE id IN ({ids}); \
         UPDATE credit_note SET finalized_at = '{d2} 12:00:00+00' WHERE invoice_id IN ({ids}); \
         UPDATE credit_note SET voided_at = '{d3} 12:00:00+00' WHERE id = '{n1}'; \
         UPDATE invoice SET status = 'VOID', voided_at = '{d5} 12:00:00' WHERE id = '{i1}'; \
         UPDATE invoice SET status = 'VOID', voided_at = '{d3} 12:00:00' WHERE id = '{i2}'; \
         UPDATE credit_note SET status = 'VOIDED', voided_at = '{d5} 12:00:00+00' \
           WHERE id = '{n2}'",
        d2 = day(2),
        d3 = day(3),
        d5 = day(5),
        i1 = first.0,
        n1 = first.1.as_uuid(),
        i2 = second.0,
        n2 = second.1.as_uuid(),
    );
    let mut conn = pool.get().await.unwrap();
    conn.batch_execute(&sql).await.unwrap();
    drop(conn);

    let net = |from: chrono::NaiveDate, to: chrono::NaiveDate| {
        let store = setup.store.clone();
        async move {
            store
                .daily_production_revenue(from, to)
                .await
                .unwrap()
                .iter()
                .map(|d| d.amount_cents)
                .sum::<i64>()
        }
    };
    assert_eq!(
        net(day(1), day(3)).await,
        20_000 - 6_000,
        "reported days 1 and 2"
    );
    assert_eq!(
        net(day(3), day(4)).await,
        3_000 - 7_000,
        "day 3: the first note given back, the second invoice voided net of its standing note"
    );
    assert_eq!(
        net(day(5), day(6)).await,
        -10_000,
        "day 5: the first invoice voided whole, the second note's void netted by its invoice's void"
    );
    assert_eq!(net(day(1), day(6)).await, 0);
}
