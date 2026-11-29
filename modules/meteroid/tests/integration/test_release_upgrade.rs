//! A v2.3.3 database upgraded by this binary: the preflight's BLOCKS checks refuse before anything
//! is written, every migration since v2.3.3 commits or rolls back together, and a lock held past
//! the timeout is retried instead of failing the start.
use meteroid::migrations;
use meteroid_store::store::{PgConfig, diesel_make_pg_pool};
use meteroid_testkit::release::{AtV233, FIRST_AFTER_V2_3_3, at_v2_3_3, catalog, server};
use std::time::{Duration, Instant};
use tokio_postgres::Client;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

async fn run(url: &str) -> Result<(), Box<dyn std::error::Error>> {
    migrations::run(&diesel_make_pg_pool(PgConfig::new(url.to_owned()))?).await
}

async fn applied_since_v2_3_3(db: &Client) -> Result<i64, tokio_postgres::Error> {
    db.query_one(
        &format!(
            "SELECT count(*) AS n FROM __diesel_schema_migrations
             WHERE version >= '{FIRST_AFTER_V2_3_3}'"
        ),
        &[],
    )
    .await
    .map(|row| row.get::<_, i64>("n"))
}

async fn invoice_issued_at_dropped(db: &Client) -> Result<bool, tokio_postgres::Error> {
    db.query_one(
        "SELECT NOT EXISTS (SELECT 1 FROM information_schema.columns
                            WHERE table_name = 'invoice' AND column_name = 'issued_at') AS dropped",
        &[],
    )
    .await
    .map(|row| row.get::<_, bool>("dropped"))
}

/// A feature default naming another feature beside the feature's own default (preflight check
/// 11): entitlement_feature_owner would fail validating its constraint after the migrations before
/// it ran. The start refuses first, naming the row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_blocks_row_refuses_the_upgrade_with_nothing_written() -> TestResult {
    let (_container, base_url) = server("release-upgrade").await;
    let AtV233 { url, db, tenant } = at_v2_3_3(&base_url).await?;
    let (calls, seats, row, own) = (
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
        Uuid::now_v7(),
    );
    db.batch_execute(&format!(
        "INSERT INTO feature (id, tenant_id, name, code, feature_type)
         VALUES ('{calls}', '{tenant}', 'Calls', 'calls', 'BOOLEAN'),
                ('{seats}', '{tenant}', 'Seats', 'seats', 'BOOLEAN');
         INSERT INTO entitlement (id, tenant_id, feature_id, entity_id, entity_type, mode, value)
         VALUES ('{row}', '{tenant}', '{calls}', '{seats}', 'FEATURE', 'OVERRIDE',
                 '{{\"type\": \"boolean\", \"enabled\": true}}'),
                ('{own}', '{tenant}', '{calls}', '{calls}', 'FEATURE', 'OVERRIDE',
                 '{{\"type\": \"boolean\", \"enabled\": false}}');"
    ))
    .await?;
    let before = catalog(&db).await;

    let error = run(&url)
        .await
        .expect_err("the upgrade refuses")
        .to_string();
    assert!(
        error.contains("check 11") && error.contains(&row.to_string()),
        "names the check and the row: {error}"
    );
    assert!(error.contains("Nothing was changed"), "{error}");
    assert_eq!(catalog(&db).await, before, "v2.3.3's schema, as it was");
    assert_eq!(applied_since_v2_3_3(&db).await?, 0, "no migration recorded");

    db.batch_execute(&format!("DELETE FROM entitlement WHERE id = '{row}'"))
        .await?;
    run(&url).await?;
    assert!(applied_since_v2_3_3(&db).await? > 0);
    assert!(invoice_issued_at_dropped(&db).await?);
    Ok(())
}

/// The release's drop of `invoice.issued_at` fails on a view reading it, many migrations after
/// the first: none of them stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_failing_midway_leaves_v2_3_3s_schema() -> TestResult {
    let (_container, base_url) = server("release-upgrade").await;
    let at = at_v2_3_3(&base_url).await?;
    at.db
        .batch_execute("CREATE VIEW invoice_issued AS SELECT id, issued_at FROM invoice")
        .await?;
    let before = catalog(&at.db).await;

    let error = run(&at.url)
        .await
        .expect_err("the release fails")
        .to_string();
    assert!(error.contains("issued_at"), "{error}");
    assert_eq!(catalog(&at.db).await, before, "v2.3.3's schema, as it was");
    assert_eq!(
        applied_since_v2_3_3(&at.db).await?,
        0,
        "no migration recorded"
    );
    Ok(())
}

/// A transaction holding `invoice` past every migration's lock timeout: the start waits for it
/// and retries, then applies the release.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_held_past_the_timeout_is_retried() -> TestResult {
    let (_container, base_url) = server("release-upgrade").await;
    let at = at_v2_3_3(&base_url).await?;
    let holder = meteroid_testkit::release::client(&at.url).await;
    holder
        .batch_execute("BEGIN; LOCK TABLE invoice IN ACCESS EXCLUSIVE MODE")
        .await?;
    let held = Duration::from_secs(12);
    let release = tokio::spawn(async move {
        tokio::time::sleep(held).await;
        holder.batch_execute("COMMIT").await
    });

    let started = Instant::now();
    run(&at.url).await?;
    assert!(started.elapsed() >= held, "waited for the lock");
    release.await??;
    assert!(invoice_issued_at_dropped(&at.db).await?);
    Ok(())
}

const FULL_GRAPH: &str = include_str!("fixtures/full_graph_fixture.sql");
const FIXTURE_SUBSCRIPTION: &str = "10000000-0000-0000-0000-00000000000a";

/// What a sync client reads of the fixture's subscription: its updated_at, its activity stamp.
async fn subscription_stamps(db: &Client) -> Result<(String, String), tokio_postgres::Error> {
    db.query_one(
        &format!(
            "SELECT coalesce(s.updated_at::text, '') AS updated_at,
                    coalesce(a.updated_at::text, '') AS activity
             FROM subscription s
             LEFT JOIN subscription_activity a ON a.subscription_id = s.id
             WHERE s.id = '{FIXTURE_SUBSCRIPTION}'"
        ),
        &[],
    )
    .await
    .map(|row| (row.get("updated_at"), row.get("activity")))
}

/// The `sold_via`, applied-coupon commit-marker and off-plan add-ons backfills, replayed on a
/// subscription with a coupon: none is a change a sync client sees (`updated_after`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_release_backfills_leave_subscriptions_unchanged_for_sync_clients() -> TestResult {
    let database = crate::meteroid_it::container::create_test_database().await;
    database.skip_credit_invariants("the full-graph fixture holds one row per table");
    let db = meteroid_testkit::release::client(&database.url).await;
    db.batch_execute(FULL_GRAPH).await?;
    db.batch_execute(&format!(
        "UPDATE subscription SET imported_at = now() WHERE id = '{FIXTURE_SUBSCRIPTION}'"
    ))
    .await?;
    let before = subscription_stamps(&db).await?;
    assert!(
        !before.1.is_empty(),
        "the fixture's writes are its activity"
    );

    let off_plan_column = "ALTER TABLE applied_coupon ADD COLUMN off_plan_add_on_ids UUID[];";
    let off_plan_backfill = meteroid_testkit::release::migration_part(
        include_str!("../../migrations/diesel/2026-11-29-191852_subscription_lifecycle/up.sql"),
        "retention_and_dunning",
    )
    .split_once(off_plan_column)
    .and_then(|(_, rest)| rest.split_once("-- ── Cancellation email"))
    .map(|(backfill, _)| backfill)
    .expect("the off-plan add-ons backfill");
    let replay = [
        "BEGIN;",
        meteroid_testkit::release::migration_part(
            include_str!(
                "../../migrations/diesel/2026-11-29-192149_workflows_and_intelligence/down.sql"
            ),
            "intelligence_sql",
        ),
        meteroid_testkit::release::migration_part(
            include_str!(
                "../../migrations/diesel/2026-11-29-191852_subscription_lifecycle/down.sql"
            ),
            "contract_terms",
        ),
        "ALTER TABLE applied_coupon DROP COLUMN off_plan_add_on_ids;",
        off_plan_column,
        off_plan_backfill,
        meteroid_testkit::release::migration_part(
            include_str!("../../migrations/diesel/2026-11-29-191852_subscription_lifecycle/up.sql"),
            "contract_terms",
        ),
        meteroid_testkit::release::migration_part(
            include_str!(
                "../../migrations/diesel/2026-11-29-192149_workflows_and_intelligence/up.sql"
            ),
            "intelligence_sql",
        ),
        "COMMIT;",
    ]
    .join("\n");
    db.batch_execute(&replay).await?;

    assert_eq!(subscription_stamps(&db).await?, before);
    let backfilled = db
        .query_one(
            &format!(
                "SELECT s.sold_via, bool_and(c.store_committed_at IS NOT NULL) AS stamped
                 FROM subscription s JOIN applied_coupon c ON c.subscription_id = s.id
                 WHERE s.id = '{FIXTURE_SUBSCRIPTION}' GROUP BY s.sold_via"
            ),
            &[],
        )
        .await?;
    assert_eq!(
        backfilled.get::<_, Option<String>>("sold_via").as_deref(),
        Some("IMPORT")
    );
    assert!(backfilled.get::<_, bool>("stamped"));
    let off_plan = db
        .query_one(
            &format!(
                "SELECT bool_and(off_plan_add_on_ids IS NOT NULL) AS read
                 FROM applied_coupon WHERE subscription_id = '{FIXTURE_SUBSCRIPTION}'"
            ),
            &[],
        )
        .await?;
    assert!(off_plan.get::<_, bool>("read"), "the coupon's add-ons read");
    for trigger in ["trg_subscription_touch", "trg_applied_coupon_touch"] {
        let touch = db
            .query_one(
                &format!(
                    "SELECT tgenabled::text AS enabled FROM pg_trigger WHERE tgname = '{trigger}'"
                ),
                &[],
            )
            .await?;
        assert_eq!(
            touch.get::<_, String>("enabled"),
            "O",
            "{trigger} enabled again"
        );
    }
    Ok(())
}
