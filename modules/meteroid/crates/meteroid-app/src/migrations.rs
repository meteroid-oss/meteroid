use common_domain::ids::BaseId;
use diesel::Connection;
use diesel::RunQueryDsl;
use diesel::connection::SimpleConnection;
use diesel::dsl::sql;
use diesel::migration::{Migration, MigrationSource};
use diesel::pg::Pg;
use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};
use diesel_async::AsyncPgConnection;
use diesel_async::async_connection_wrapper::AsyncConnectionWrapper;
use diesel_migrations::MigrationHarness;
use meteroid_store::store::{PgConn, PgPool};
use std::error::Error;
use std::sync::LazyLock;
use std::time::Duration;
use thiserror::Error;

mod diesel_migrations_source {
    use diesel_migrations::{EmbeddedMigrations, embed_migrations};
    pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../../migrations/diesel");
}

/// Moves databases migrated by the legacy public repository onto this migration history.
const OSS_BRIDGE_SQL: &str = include_str!("../../../migrations/bridge/oss_bridge.sql");
// What the bridge can change: version rows, the Connect schema and the two re-applied migrations.
const BRIDGE_STATE: &str = r#"SELECT count(*),
        to_regclass('connect_oauth_app') IS NOT NULL,
        EXISTS (SELECT 1 FROM pg_attribute WHERE attrelid = to_regclass('"user"')
                AND attname = 'preferences' AND NOT attisdropped),
        to_regclass('idx_entity_activity_user_created') IS NOT NULL
    FROM __diesel_schema_migrations"#;

const MIGRATIONS_TABLE_EXISTS: &str =
    "SELECT to_regclass('__diesel_schema_migrations') IS NOT NULL";

// The one-argument (bigint) form, as the bridge's own pg_advisory_xact_lock.
const TRY_LOCK: &str = "SELECT pg_try_advisory_lock(hashtext('meteroid.migrations'))";
const UNLOCK: &str = "SELECT pg_advisory_unlock(hashtext('meteroid.migrations'))";
const LOCK_RETRY: Duration = Duration::from_millis(500);
// Versions of the legacy public repository no migration here has; the bridge keeps their rows.
const PUBLIC_ONLY_VERSIONS: &[&str] = &[
    "202603272117360000",
    "20260611000000",
    "20260611120000",
    "20260611120001",
    "20260630120000",
    "20260820000004",
    "20260821000001",
    "20260827220329",
];
const APPLIED_VERSIONS: &str = "SELECT version FROM __diesel_schema_migrations";
// The migrations call uuidv7(), built into PostgreSQL 18.
const MIN_SERVER_VERSION_NUM: i32 = 180000;
const UPGRADE_GUIDE: &str = "https://docs.meteroid.com/self-hosting/upgrading-to-2-0";
// Pending migrations that drop a queue with its messages, its consumer gone (0.19 to 1.0.0-rc3).
const DROPPED_QUEUES: &[(&str, &str)] = &[
    ("202602022117360000", "billable_metric_sync"),
    ("20260712130000", "outbox_event"),
];

type Conn = AsyncConnectionWrapper<AsyncPgConnection>;
// The pooled connection itself: the conversion of pending changes runs on it, in its transaction.
type ReleaseConn = AsyncConnectionWrapper<PgConn>;

/// The release billing from facts: `billing_on_facts` adds and backfills, then the changes still
/// pending as scheduled events are written as facts, then `billing_legacy_dropped` retires what
/// they replace; all in one transaction, so a pod of the release before sees its own schema or
/// the final one, never one in between.
const RELEASE_FIRST: &str = "20261116171538";
const RELEASE_LAST: &str = "20261116171749";
// Later migrations adding what today's code reads of the tables the conversion writes: applied
// before it, so the conversion runs against the schema it was built for.
const READ_BY_THE_CONVERSION: &[&str] = &[
    // The pricing model, charges owning their fee structure, catalog codes and a subscription's
    // updated_at: the conversion loads plans, components, add-ons and subscriptions.
    "20261129191537",
];
// A lock held by a long transaction of a running pod fails the release instead of queueing every
// later query behind it; the whole release is retried. No statement or transaction timeout of the
// role or database cancels a long backfill, which is not retried.
const RELEASE_LOCK_TIMEOUT: &str = "SET LOCAL lock_timeout = '5s'; SET LOCAL statement_timeout = 0; \
     SET LOCAL transaction_timeout = 0";
// The first migration of the release the preflight checks, which reads the schema of v2.3.3 on.
const CHECKED_FROM: &str = "20261129191537";
// First, every table the release's backfills read: a running pod's write waits for the commit
// instead of landing between two backfills' snapshots. Tables already gone are skipped.
const RELEASE_TABLES_LOCKED: &str = r#"DO $$
DECLARE
    locked TEXT;
BEGIN
    SELECT string_agg(format('%I', name), ', ') INTO locked
    FROM unnest(ARRAY['subscription', 'subscription_event', 'subscription_component',
                      'subscription_add_on', 'slot_transaction', 'scheduled_event', 'invoice',
                      'applied_coupon', 'subscription_adjustment',
                      'subscription_adjustment_component', 'customer_credit_grant', 'price',
                      'checkout_session', 'purchase_link']) AS name
    WHERE to_regclass(name) IS NOT NULL;
    EXECUTE 'LOCK TABLE ' || locked || ' IN ACCESS EXCLUSIVE MODE';
END $$"#;
// Nullable columns of entitlements v2 the conversion selects, added bare: that migration converts data
// written in the final schema, so it cannot run before the conversion; it adds them `IF NOT EXISTS`.
const COLUMNS_THE_CONVERSION_READS: &str = "
    ALTER TABLE customer ADD COLUMN IF NOT EXISTS timezone TEXT NOT NULL DEFAULT 'UTC';
    ALTER TABLE customer ADD COLUMN IF NOT EXISTS timezone_history JSONB NULL;
    CREATE OR REPLACE FUNCTION billing_day(tz TEXT, at TIMESTAMPTZ) RETURNS DATE
        LANGUAGE sql STABLE STRICT PARALLEL SAFE
    AS $$ SELECT (at AT TIME ZONE tz)::date $$;
    CREATE OR REPLACE FUNCTION customer_zone_in_history(timezone TEXT, history JSONB, at TIMESTAMPTZ)
        RETURNS TEXT
        LANGUAGE sql STABLE PARALLEL SAFE
    AS $$
        SELECT coalesce(
            (SELECT e ->> 'timezone' FROM jsonb_array_elements(history) e
             WHERE (e ->> 'valid_until')::timestamptz > at
             ORDER BY (e ->> 'valid_until')::timestamptz
             LIMIT 1),
            timezone)
    $$;
    CREATE OR REPLACE FUNCTION customer_zone_at(timezone TEXT, history JSONB, at TIMESTAMPTZ)
        RETURNS TEXT
        LANGUAGE sql STABLE PARALLEL SAFE
    AS $$
        SELECT CASE WHEN history IS NULL THEN timezone
                    ELSE customer_zone_in_history(timezone, history, at) END
    $$;
    ALTER TABLE subscription ADD COLUMN IF NOT EXISTS resource_id UUID;
    ALTER TABLE subscription ADD COLUMN IF NOT EXISTS sold_via TEXT;
    ALTER TABLE subscription ADD COLUMN IF NOT EXISTS currency_provisional BOOLEAN NOT NULL
        DEFAULT FALSE;
    ALTER TABLE subscription ADD COLUMN IF NOT EXISTS usage_from TIMESTAMP;
    ALTER TABLE plan ADD COLUMN IF NOT EXISTS trial_offer_id UUID;
    ALTER TABLE subscription_trial ADD COLUMN IF NOT EXISTS trial_plan_id UUID,
        ADD COLUMN IF NOT EXISTS trial_offer_id UUID,
        ADD COLUMN IF NOT EXISTS end_action TEXT NOT NULL DEFAULT 'CONVERT',
        ADD COLUMN IF NOT EXISTS outcome TEXT,
        ADD COLUMN IF NOT EXISTS ended_at TIMESTAMP,
        ADD COLUMN IF NOT EXISTS without_card TEXT NOT NULL DEFAULT 'AWAIT_PAYMENT',
        ADD COLUMN IF NOT EXISTS without_card_plan_version_id UUID,
        ADD COLUMN IF NOT EXISTS without_card_option TEXT;
    ALTER TABLE coupon ADD COLUMN IF NOT EXISTS offer_id UUID;
    ALTER TABLE quote ADD COLUMN IF NOT EXISTS trial_free BOOLEAN,
        ADD COLUMN IF NOT EXISTS trial_plan_id UUID,
        ADD COLUMN IF NOT EXISTS trial_end_action TEXT NOT NULL DEFAULT 'CONVERT';
    ALTER TABLE quote ADD COLUMN IF NOT EXISTS resource_id UUID;
    ALTER TABLE plan ADD COLUMN IF NOT EXISTS sold_for_resource_type_id UUID;
    ALTER TABLE plan ADD COLUMN IF NOT EXISTS pricing_unlisted BOOLEAN NOT NULL DEFAULT FALSE;
    ALTER TABLE plan ADD COLUMN IF NOT EXISTS pricing_custom_prices JSONB NOT NULL DEFAULT '[]';
    ALTER TABLE billable_metric ADD COLUMN IF NOT EXISTS attributed_to_type_id UUID,
        ADD COLUMN IF NOT EXISTS attribution_property TEXT;
    ALTER TABLE billable_metric ADD COLUMN IF NOT EXISTS counts_money BOOLEAN NOT NULL
        DEFAULT FALSE;
    ALTER TABLE billable_metric ADD COLUMN IF NOT EXISTS money_in_minor_units BOOLEAN NOT NULL
        DEFAULT FALSE;
    ALTER TABLE subscription_component ADD COLUMN IF NOT EXISTS usage_from TIMESTAMPTZ;
    ALTER TABLE subscription_add_on ADD COLUMN IF NOT EXISTS usage_from TIMESTAMPTZ;
    ALTER TABLE applied_coupon ADD COLUMN IF NOT EXISTS discounts_until DATE;
    ALTER TABLE coupon ADD COLUMN IF NOT EXISTS charge_kinds TEXT[],
        ADD COLUMN IF NOT EXISTS charge_product_ids UUID[];
    ALTER TABLE applied_coupon ADD COLUMN IF NOT EXISTS charge_kinds TEXT[],
        ADD COLUMN IF NOT EXISTS charge_product_ids UUID[];
    ALTER TABLE subscription ADD COLUMN IF NOT EXISTS store_committed_at TIMESTAMPTZ NOT NULL
        DEFAULT clock_timestamp();
    DO $$ BEGIN
        -- Created after the conversion on a database that predates offers.
        IF to_regclass('offer_application') IS NOT NULL THEN
            ALTER TABLE offer_application ADD COLUMN IF NOT EXISTS ends_on DATE,
                ADD COLUMN IF NOT EXISTS phase_id UUID;
        END IF;
    END $$;
    DO $$ BEGIN
        IF to_regclass('subscription_ending') IS NOT NULL THEN
            ALTER TABLE subscription_ending
                ADD COLUMN IF NOT EXISTS keeps_advance BOOLEAN NOT NULL DEFAULT FALSE;
        END IF;
        -- Rollouts' marks on what they wrote, on databases that have phases and terms.
        IF to_regclass('subscription_phase') IS NOT NULL THEN
            ALTER TABLE subscription_phase ADD COLUMN IF NOT EXISTS rollout_id UUID;
        END IF;
        IF to_regclass('subscription_term') IS NOT NULL THEN
            ALTER TABLE subscription_term ADD COLUMN IF NOT EXISTS renewal_terms JSONB,
                ADD COLUMN IF NOT EXISTS renewal_rollout_id UUID;
        END IF;
    END $$;";
const RELEASE_ATTEMPTS: u32 = 120;
const RELEASE_RETRY: Duration = Duration::from_secs(5);

/// The operators' preflight of entitlements v2, whose BLOCKS checks the startup runs too.
const ENTITLEMENTS_PREFLIGHT: &str =
    include_str!("../../../migrations/preflight/entitlements_v2.sql");
const ENTITLEMENTS_PREFLIGHT_PATH: &str =
    "modules/meteroid/migrations/preflight/entitlements_v2.sql";
// Where the preflight's second statement, the checks, starts.
const PREFLIGHT_CHECKS_MARKER: &str = "-- The checks.";
// Each BLOCKS check of the preflight and the migration that raises on its rows.
const BLOCKING_CHECKS: &[(i32, &str)] = &[
    (1, ENTITLEMENTS_V2),
    (2, ENTITLEMENTS_V2),
    (3, ENTITLEMENTS_V2),
    (4, ENTITLEMENTS_V2),
    (9, ENTITLEMENTS_V2),
    (11, ENTITLEMENTS_V2),
    (17, ENTITLEMENTS_V2),
];
// The migration of entitlements v2: its sections raise on the rows of every BLOCKS check.
const ENTITLEMENTS_V2: &str = "20261129191723";
// The migration dropping plan ramps (`schedule`) with their rows.
const RAMPS_DROPPED: &str = "20261129191852";
const DROPPED_RAMPS: &str = "SELECT count(*), count(DISTINCT plan_version_id) FROM schedule";

static PREFLIGHT_CHECKS: LazyLock<String> = LazyLock::new(|| {
    preflight_checks_query(ENTITLEMENTS_PREFLIGHT).expect("the preflight's checks statement")
});

/// Runs the legacy-OSS bridge then the pending migrations, serialized across processes.
pub async fn run(pool: &PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let mut conn: ReleaseConn = AsyncConnectionWrapper::from(pool.get().await?);
    let runtime = tokio::runtime::Handle::current();

    tokio::task::spawn_blocking(move || -> Result<(), DieselMigrationError> {
        let ran = migrate(&mut conn, &runtime);
        if let Err(error) = conn.batch_execute(UNLOCK) {
            tracing::warn!(%error, "Could not release the migration lock");
        }
        // Closed rather than pooled: nothing it held outlives the run.
        drop(PgConn::take(conn.into_inner()));
        ran
    })
    .await??;

    Ok(())
}

fn migrate(
    conn: &mut ReleaseConn,
    runtime: &tokio::runtime::Handle,
) -> Result<(), DieselMigrationError> {
    check_server_version(conn)?;
    acquire_lock(conn)?;
    check_dropped_queues(conn)?;
    bridge(conn)?;
    check_no_unknown_migrations(conn)?;

    let mut applied = retried(conn, "Migrations before the facts release", |conn| {
        apply(conn, |version| version < RELEASE_FIRST)
    })?;
    if pending_in_release(conn)? {
        applied.extend(retried(conn, "The facts release", |conn| {
            apply_release(conn, runtime)
        })?);
    }
    applied.extend(retried(
        conn,
        "The release migrations",
        apply_after_release,
    )?);

    if applied.is_empty() {
        tracing::info!("Migrations up to date");
    } else {
        for migration in &applied {
            tracing::info!("Migration applied: {}", migration);
        }
    }
    if let Ok(mut all) = conn.applied_migrations() {
        all.sort();
        if let Some(last) = all.last() {
            tracing::info!("Latest migration: {}", last);
        }
    }
    Ok(())
}

/// The release's pending migrations and the conversion of the pending changes, all or nothing.
fn apply_release(
    conn: &mut ReleaseConn,
    runtime: &tokio::runtime::Handle,
) -> Result<Vec<String>, DieselMigrationError> {
    conn.transaction(|conn| {
        conn.batch_execute(RELEASE_LOCK_TIMEOUT)?;
        conn.batch_execute(RELEASE_TABLES_LOCKED)?;
        let mut applied = apply(conn, |version| {
            version < RELEASE_LAST || READ_BY_THE_CONVERSION.contains(&version)
        })?;
        conn.batch_execute(COLUMNS_THE_CONVERSION_READS)?;
        let conversion = runtime
            .block_on(
                meteroid_store::services::facts::pending::write_pending_scheduled_changes(conn),
            )
            .map_err(|error| DieselMigrationError::PendingChanges(format!("{error:?}")))?
            .map_err(|unwritten| {
                DieselMigrationError::LiveChangesUnwritten(
                    unwritten
                        .0
                        .iter()
                        .map(|(id, tenant, why)| {
                            format!("{} (tenant {}): {why}", id.as_uuid(), tenant.as_uuid())
                        })
                        .collect::<Vec<_>>()
                        .join("; "),
                )
            })?;
        if conversion.written > 0 {
            tracing::info!(
                written = conversion.written,
                "Pending scheduled changes written as facts"
            );
        }
        if !conversion.cancelled.is_empty() {
            tracing::error!(
                cancelled = ?conversion.cancelled,
                "Pending scheduled changes not written as facts were cancelled"
            );
        }
        applied.extend(apply(conn, |version| version <= RELEASE_LAST)?);
        // The later releases too, unless one of their migrations runs outside a transaction.
        if pending_after_release(conn)?
            .iter()
            .all(|migration| migration.metadata().run_in_transaction())
        {
            applied.extend(apply_after_release(conn)?);
        }
        Ok(applied)
    })
}

/// The pending migrations after the facts release, in order.
fn pending_after_release(
    conn: &mut ReleaseConn,
) -> Result<Vec<Box<dyn Migration<Pg>>>, DieselMigrationError> {
    let pending = conn
        .pending_migrations(diesel_migrations_source::MIGRATIONS)
        .map_err(DieselMigrationError::ApplyError)?;
    Ok(pending
        .into_iter()
        .filter(|migration| migration.name().version().to_string().as_str() > RELEASE_LAST)
        .collect())
}

/// Every pending migration after the facts release, in one transaction: a data check or a lock
/// timeout midway rolls all of them back. A migration opting out of transactions (a `CREATE INDEX
/// CONCURRENTLY`) runs on its own, between the transactions of those before and after it. The data
/// checks run before the first migration of the release, on the schema they were written for.
fn apply_after_release(conn: &mut ReleaseConn) -> Result<Vec<String>, DieselMigrationError> {
    let pending = pending_after_release(conn)?;
    let versions = pending
        .iter()
        .map(|migration| migration.name().version().to_string())
        .collect::<Vec<_>>();
    let mut checked = false;
    let mut applied = Vec::new();
    let batches = pending
        .chunk_by(|a, b| a.metadata().run_in_transaction() && b.metadata().run_in_transaction());
    for batch in batches {
        let ran = if batch[0].metadata().run_in_transaction() {
            conn.transaction(|conn| {
                conn.batch_execute(RELEASE_LOCK_TIMEOUT)?;
                apply_in_order(conn, batch, &versions, &mut checked)
            })?
        } else {
            apply_in_order(conn, batch, &versions, &mut checked)?
        };
        applied.extend(ran);
    }
    Ok(applied)
}

/// Applies `migrations` in order, the release's data checks before the first one they cover.
fn apply_in_order(
    conn: &mut ReleaseConn,
    migrations: &[Box<dyn Migration<Pg>>],
    pending: &[String],
    checked: &mut bool,
) -> Result<Vec<String>, DieselMigrationError> {
    let mut applied = Vec::new();
    for migration in migrations {
        if !*checked && migration.name().version().to_string().as_str() >= CHECKED_FROM {
            check_release_data(conn, pending)?;
            *checked = true;
        }
        conn.run_migration(migration.as_ref())
            .map_err(DieselMigrationError::ApplyError)?;
        applied.push(migration.name().to_string());
    }
    Ok(applied)
}

/// Runs `step` again while it fails on a lock a running process held past the timeout: each step
/// rolls back what it did not commit, so the next attempt starts where the last one stopped.
fn retried<T>(
    conn: &mut ReleaseConn,
    what: &str,
    mut step: impl FnMut(&mut ReleaseConn) -> Result<T, DieselMigrationError>,
) -> Result<T, DieselMigrationError> {
    let mut attempt = 1;
    loop {
        match step(conn) {
            Err(error) if attempt < RELEASE_ATTEMPTS && waited_on_a_lock(&error) => {
                tracing::warn!(%error, attempt, "{what} waited on a lock; retried");
                attempt += 1;
                std::thread::sleep(RELEASE_RETRY);
            }
            ran => return ran,
        }
    }
}

/// The preflight's BLOCKS checks, for the migrations still pending: refuses, listing the rows,
/// before any of them runs. A database without tenants has nothing to check.
fn check_release_data(
    conn: &mut ReleaseConn,
    pending: &[String],
) -> Result<(), DieselMigrationError> {
    let is_pending = |version: &str| pending.iter().any(|p| p == version);
    if is_pending(RAMPS_DROPPED) {
        warn_dropped_ramps(conn)?;
    }
    if !BLOCKING_CHECKS
        .iter()
        .any(|(_, version)| is_pending(version))
    {
        return Ok(());
    }
    let has_tenants: bool = sql::<Bool>("SELECT EXISTS (SELECT 1 FROM tenant)")
        .get_result(conn)
        .map_err(DieselMigrationError::Status)?;
    if !has_tenants {
        return Ok(());
    }
    let findings: Vec<PreflightFinding> = diesel::sql_query(PREFLIGHT_CHECKS.as_str())
        .load(conn)
        .map_err(DieselMigrationError::Preflight)?;
    let (blocking, other): (Vec<_>, Vec<_>) = findings
        .into_iter()
        .partition(|finding| finding.blocks(&is_pending));
    for finding in &other {
        tracing::warn!(
            check = finding.check_no,
            verdict = %finding.verdict,
            tenant = %finding.tenant,
            rows = finding.found,
            "Entitlements v2 preflight finding, see {ENTITLEMENTS_PREFLIGHT_PATH}"
        );
    }
    if blocking.is_empty() {
        return Ok(());
    }
    Err(DieselMigrationError::ReleaseDataRefused(
        blocking
            .iter()
            .map(PreflightFinding::describe)
            .collect::<Vec<_>>()
            .join("; "),
    ))
}

/// Plan ramps were never billed nor shown; the release drops them with their table.
fn warn_dropped_ramps(conn: &mut ReleaseConn) -> Result<(), DieselMigrationError> {
    let table_exists: bool = sql::<Bool>("SELECT to_regclass('schedule') IS NOT NULL")
        .get_result(conn)
        .map_err(DieselMigrationError::Status)?;
    if !table_exists {
        return Ok(());
    }
    let (ramps, plan_versions): (i64, i64) = sql::<(BigInt, BigInt)>(DROPPED_RAMPS)
        .get_result(conn)
        .map_err(DieselMigrationError::Status)?;
    if ramps > 0 {
        tracing::warn!(
            ramps,
            plan_versions,
            "Plan ramps (`schedule`) are dropped by this release; trials_to_offers.sql lists them"
        );
    }
    Ok(())
}

/// A row of the preflight's checks, per check and tenant.
#[derive(Debug, diesel::QueryableByName)]
struct PreflightFinding {
    #[diesel(sql_type = Integer)]
    check_no: i32,
    #[diesel(sql_type = Text)]
    verdict: String,
    #[diesel(sql_type = Nullable<Text>)]
    tenant_id: Option<String>,
    #[diesel(sql_type = Text)]
    tenant: String,
    #[diesel(sql_type = Text)]
    environment: String,
    #[diesel(sql_type = BigInt)]
    found: i64,
    #[diesel(sql_type = Text)]
    sample_ids: String,
    #[diesel(sql_type = Text)]
    sample_details: String,
}

impl PreflightFinding {
    /// A BLOCKS row of a check whose migration is pending; an unknown BLOCKS check always blocks.
    fn blocks(&self, is_pending: &impl Fn(&str) -> bool) -> bool {
        self.verdict == "BLOCKS"
            && BLOCKING_CHECKS
                .iter()
                .find(|(check, _)| *check == self.check_no)
                .is_none_or(|(_, version)| is_pending(version))
    }

    fn describe(&self) -> String {
        format!(
            "check {} (tenant {} {}, {}): {} row(s), ids [{}], e.g. {}",
            self.check_no,
            self.tenant,
            self.tenant_id.as_deref().unwrap_or("-"),
            self.environment,
            self.found,
            self.sample_ids,
            self.sample_details,
        )
    }
}

/// The preflight's checks statement, its rows' arrays as text, for its BLOCKS checks only: each
/// other check's branch, constant `check_no` false, is planned away with the CTEs only it reads.
fn preflight_checks_query(preflight: &str) -> Option<String> {
    let checks = &preflight[preflight.find(PREFLIGHT_CHECKS_MARKER)?..];
    let checks = checks.trim_end().strip_suffix(';')?;
    let blocking = BLOCKING_CHECKS
        .iter()
        .map(|(check, _)| check.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "SELECT check_no, verdict, tenant_id::text AS tenant_id, coalesce(tenant, '') AS tenant,
                coalesce(environment, '') AS environment, found,
                coalesce(array_to_string(sample_ids, ', '), '') AS sample_ids,
                coalesce(array_to_string(sample_details, ' | '), '') AS sample_details
         FROM ({checks}
         ) AS preflight
         WHERE check_no IN ({blocking})"
    ))
}

fn pending_in_release(conn: &mut ReleaseConn) -> Result<bool, DieselMigrationError> {
    let pending = conn
        .pending_migrations(diesel_migrations_source::MIGRATIONS)
        .map_err(DieselMigrationError::ApplyError)?;
    Ok(pending.iter().any(|migration| {
        let version = migration.name().version().to_string();
        (RELEASE_FIRST..=RELEASE_LAST).contains(&version.as_str())
    }))
}

/// A lock a running pod held past the timeout, or a deadlock with one: the release is retried.
fn waited_on_a_lock(error: &DieselMigrationError) -> bool {
    if matches!(
        error,
        DieselMigrationError::ReleaseDataRefused(_) | DieselMigrationError::LiveChangesUnwritten(_)
    ) {
        return false;
    }
    let error = error.to_string();
    error.contains("lock timeout") || error.contains("deadlock detected")
}

/// Applies, in order, the pending migrations whose version `run` accepts; their versions.
fn apply<C>(conn: &mut C, run: impl Fn(&str) -> bool) -> Result<Vec<String>, DieselMigrationError>
where
    C: MigrationHarness<Pg>,
{
    let pending = conn
        .pending_migrations(diesel_migrations_source::MIGRATIONS)
        .map_err(DieselMigrationError::ApplyError)?;
    let mut applied = Vec::new();
    for migration in pending {
        let version = migration.name().version().to_string();
        if !run(&version) {
            continue;
        }
        conn.run_migration(&migration)
            .map_err(DieselMigrationError::ApplyError)?;
        applied.push(migration.name().to_string());
    }
    Ok(applied)
}

/// The migrations of this binary the database has not applied, by name. Writes nothing.
pub async fn pending(pool: &PgPool) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let conn = PgConn::take(pool.get().await?);
    let mut conn: Conn = AsyncConnectionWrapper::from(conn);

    let pending =
        tokio::task::spawn_blocking(move || -> Result<Vec<String>, DieselMigrationError> {
            let table_exists: bool = sql::<Bool>(MIGRATIONS_TABLE_EXISTS)
                .get_result(&mut conn)
                .map_err(DieselMigrationError::Status)?;
            // `pending_migrations` would create the version table on a fresh database.
            let names = if table_exists {
                conn.pending_migrations(diesel_migrations_source::MIGRATIONS)
                    .map(|migrations| migration_names(&migrations))
            } else {
                MigrationSource::<Pg>::migrations(&diesel_migrations_source::MIGRATIONS)
                    .map(|migrations| migration_names(&migrations))
            };
            names.map_err(DieselMigrationError::ApplyError)
        })
        .await??;

    Ok(pending)
}

fn migration_names<M: Migration<Pg> + ?Sized>(migrations: &[Box<M>]) -> Vec<String> {
    migrations.iter().map(|m| m.name().to_string()).collect()
}

/// Refuses before anything is written: on an older server the migrations would stop halfway.
fn check_server_version(conn: &mut ReleaseConn) -> Result<(), DieselMigrationError> {
    let (num, version): (i32, String) = sql::<(Integer, Text)>(
        "SELECT current_setting('server_version_num')::int, current_setting('server_version')",
    )
    .get_result(conn)
    .map_err(DieselMigrationError::ServerVersion)?;
    supported_server_version(num, &version)
}

fn supported_server_version(num: i32, version: &str) -> Result<(), DieselMigrationError> {
    if num < MIN_SERVER_VERSION_NUM {
        return Err(DieselMigrationError::UnsupportedPostgres(
            version.to_string(),
        ));
    }
    Ok(())
}

/// Refuses before anything is written while a queue a pending migration drops holds messages.
fn check_dropped_queues(conn: &mut ReleaseConn) -> Result<(), DieselMigrationError> {
    for (version, queue) in DROPPED_QUEUES {
        // Separate statements: a query naming a missing table fails at parse time.
        let queue_exists: bool =
            sql::<Bool>(&format!("SELECT to_regclass('pgmq.q_{queue}') IS NOT NULL"))
                .get_result(conn)
                .map_err(DieselMigrationError::Status)?;
        if !queue_exists {
            continue;
        }
        let history_exists: bool = sql::<Bool>(MIGRATIONS_TABLE_EXISTS)
            .get_result(conn)
            .map_err(DieselMigrationError::Status)?;
        if history_exists {
            let applied: bool = sql::<Bool>(&format!(
                "SELECT EXISTS (SELECT 1 FROM __diesel_schema_migrations WHERE version = '{version}')"
            ))
            .get_result(conn)
            .map_err(DieselMigrationError::Status)?;
            if applied {
                continue;
            }
        }
        let messages: i64 = sql::<BigInt>(&format!("SELECT count(*) FROM pgmq.q_{queue}"))
            .get_result(conn)
            .map_err(DieselMigrationError::Status)?;
        if messages > 0 {
            return Err(DieselMigrationError::QueueNotDrained(
                queue.to_string(),
                messages,
            ));
        }
    }
    Ok(())
}

/// Refuses before anything is written when a newer version migrated the database: this one would
/// serve a schema it was not built for. A debug build only warns, its database migrated by other
/// branches.
fn check_no_unknown_migrations(conn: &mut ReleaseConn) -> Result<(), DieselMigrationError> {
    let history_exists: bool = sql::<Bool>(MIGRATIONS_TABLE_EXISTS)
        .get_result(conn)
        .map_err(DieselMigrationError::Status)?;
    if !history_exists {
        return Ok(());
    }
    let applied: Vec<String> = sql::<Text>(APPLIED_VERSIONS)
        .load(conn)
        .map_err(DieselMigrationError::Status)?;
    let embedded: Vec<String> =
        MigrationSource::<Pg>::migrations(&diesel_migrations_source::MIGRATIONS)
            .map_err(DieselMigrationError::ApplyError)?
            .iter()
            .map(|migration| migration.name().version().to_string())
            .collect();
    let unknown = unknown_versions(&applied, &embedded);
    if unknown.is_empty() {
        return Ok(());
    }
    if cfg!(debug_assertions) {
        tracing::warn!(
            ?unknown,
            "The database holds migrations this build does not have"
        );
        return Ok(());
    }
    Err(unknown_migrations(&unknown))
}

/// Versions all older than the release's first were applied by a pre-release build (a `main` or
/// nightly one), never by a release: no version can upgrade that schema.
fn unknown_migrations(unknown: &[String]) -> DieselMigrationError {
    let listed = unknown.join(", ");
    if unknown
        .iter()
        .all(|version| version.as_str() < CHECKED_FROM)
    {
        DieselMigrationError::PreReleaseMigrations(listed)
    } else {
        DieselMigrationError::UnknownMigrations(listed)
    }
}

/// The applied versions neither embedded nor kept by the legacy bridge, in order.
fn unknown_versions(applied: &[String], embedded: &[String]) -> Vec<String> {
    let mut unknown: Vec<String> = applied
        .iter()
        .filter(|version| {
            !embedded.contains(*version) && !PUBLIC_ONLY_VERSIONS.contains(&version.as_str())
        })
        .cloned()
        .collect();
    unknown.sort();
    unknown
}

/// Polls instead of blocking in pg_advisory_lock: a session waiting inside a statement holds a
/// snapshot, which a `CREATE INDEX CONCURRENTLY` run by the lock holder would wait for (deadlock).
fn acquire_lock(conn: &mut ReleaseConn) -> Result<(), DieselMigrationError> {
    let mut logged = false;
    loop {
        let acquired: bool = sql::<Bool>(TRY_LOCK)
            .get_result(conn)
            .map_err(DieselMigrationError::Lock)?;
        if acquired {
            return Ok(());
        }
        if !logged {
            tracing::info!("Waiting for another process to finish running migrations");
            logged = true;
        }
        std::thread::sleep(LOCK_RETRY);
    }
}

fn bridge(conn: &mut ReleaseConn) -> Result<(), DieselMigrationError> {
    let before = bridge_state(conn).map_err(DieselMigrationError::Bridge)?;
    conn.batch_execute(OSS_BRIDGE_SQL)
        .map_err(DieselMigrationError::Bridge)?;

    // The bridge returns without writing on a fresh database, so there is nothing to compare.
    if let Some(before) = before
        && let Some(after) = bridge_state(conn).map_err(DieselMigrationError::Bridge)?
        && after != before
    {
        tracing::info!(
            mapped_versions = after.versions - before.versions,
            connect_schema_created = !before.connect && after.connect,
            user_preferences_added = !before.user_preferences && after.user_preferences,
            user_actor_index_created = !before.user_actor_index && after.user_actor_index,
            "Legacy OSS migration history moved onto the current history"
        );
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct BridgeState {
    versions: i64,
    connect: bool,
    user_preferences: bool,
    user_actor_index: bool,
}

/// `None` when Diesel's version table does not exist yet (fresh database).
fn bridge_state(conn: &mut ReleaseConn) -> diesel::QueryResult<Option<BridgeState>> {
    let table_exists: bool = sql::<Bool>(MIGRATIONS_TABLE_EXISTS).get_result(conn)?;
    if !table_exists {
        return Ok(None);
    }
    let (versions, connect, user_preferences, user_actor_index): (i64, bool, bool, bool) =
        sql::<(BigInt, Bool, Bool, Bool)>(BRIDGE_STATE).get_result(conn)?;
    Ok(Some(BridgeState {
        versions,
        connect,
        user_preferences,
        user_actor_index,
    }))
}

#[derive(Debug, Error)]
pub enum DieselMigrationError {
    #[error("Migration lock: {0}")]
    Lock(#[source] diesel::result::Error),
    #[error(
        "Meteroid needs PostgreSQL 18 or later, and this server runs {0}. Nothing was changed: upgrade PostgreSQL first, see {UPGRADE_GUIDE}"
    )]
    UnsupportedPostgres(String),
    #[error(
        "{1} message(s) wait in the `{0}` queue, which this version removes. Nothing was changed: start your previous version until the queue is empty, then upgrade, see {UPGRADE_GUIDE}"
    )]
    QueueNotDrained(String, i64),
    #[error(
        "The database holds migration(s) {0} this version does not have: a newer version, or a pre-release build, migrated it, and this one cannot run on its schema. Nothing was changed: start the version that migrated it, or restore the backup taken before that upgrade, see modules/meteroid/migrations/UPGRADING.md"
    )]
    UnknownMigrations(String),
    #[error(
        "The database holds migration(s) {0} this version does not have, all older than this release's: a pre-release build migrated it, and no release can upgrade it. Nothing was changed: restore the database's 2.3.x backup and upgrade that, or reset it, see modules/meteroid/migrations/UPGRADING.md"
    )]
    PreReleaseMigrations(String),
    #[error("PostgreSQL version: {0}")]
    ServerVersion(#[source] diesel::result::Error),
    #[error("Legacy OSS migration bridge: {0}")]
    Bridge(#[source] diesel::result::Error),
    #[error("Migration status: {0}")]
    Status(#[source] diesel::result::Error),
    #[error("ApplyError: {0}")]
    ApplyError(#[source] Box<dyn Error + Send + Sync>),
    #[error("Pending scheduled changes: {0}")]
    PendingChanges(String),
    #[error(
        "Scheduled changes of live tenants (active, in production or development) cannot be carried over to this version: {0}. Nothing was changed: on your previous version, cancel each listed change or its subscription, then upgrade again, or contact support"
    )]
    LiveChangesUnwritten(String),
    #[error("Release migrations: {0}")]
    Release(#[source] diesel::result::Error),
    #[error("Release data checks ({ENTITLEMENTS_PREFLIGHT_PATH}): {0}")]
    Preflight(#[source] diesel::result::Error),
    #[error(
        "The data checks of {ENTITLEMENTS_PREFLIGHT_PATH} found rows this version's migrations refuse: {0}. Nothing was changed: on your previous version, fix each listed row as that check's header in the file says, then upgrade again, see modules/meteroid/migrations/UPGRADING.md"
    )]
    ReleaseDataRefused(String),
}

impl From<diesel::result::Error> for DieselMigrationError {
    fn from(error: diesel::result::Error) -> Self {
        DieselMigrationError::Release(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_18_and_later_are_supported() {
        assert!(supported_server_version(180000, "18.0").is_ok());
        assert!(supported_server_version(180003, "18.3").is_ok());
        assert!(supported_server_version(190001, "19.1").is_ok());
    }

    #[test]
    fn older_servers_are_refused_with_their_version() {
        let error = supported_server_version(170004, "17.4").unwrap_err();
        assert!(matches!(
            error,
            DieselMigrationError::UnsupportedPostgres(_)
        ));
        assert!(error.to_string().contains("this server runs 17.4"));
    }

    fn finding(check_no: i32, verdict: &str) -> PreflightFinding {
        PreflightFinding {
            check_no,
            verdict: verdict.to_owned(),
            tenant_id: Some("0190a1b2-0000-7000-8000-000000000001".to_owned()),
            tenant: "Acme".to_owned(),
            environment: "PRODUCTION".to_owned(),
            found: 2,
            sample_ids:
                "0190a1b2-0000-7000-8000-0000000000aa, 0190a1b2-0000-7000-8000-0000000000bb"
                    .to_owned(),
            sample_details: "default of feature f1 naming feature f2".to_owned(),
        }
    }

    #[test]
    fn the_preflight_checks_are_read_as_one_statement() {
        let query = PREFLIGHT_CHECKS.as_str();
        assert!(query.contains("FROM (-- The checks."), "{query}");
        assert!(query.contains("\nWITH RECURSIVE applied AS"), "{query}");
        assert!(query.contains(") AS preflight\n"), "{query}");
        assert!(
            !query.contains("c.tenant_id;"),
            "its own statement end is cut"
        );
    }

    #[test]
    fn the_startup_reads_the_blocks_checks_only() {
        let query = PREFLIGHT_CHECKS.as_str();
        assert!(
            query
                .trim_end()
                .ends_with("WHERE check_no IN (1, 2, 3, 4, 9, 11, 17)"),
            "{query}"
        );
    }

    #[test]
    fn versions_a_newer_version_applied_are_unknown() {
        fn owned(versions: &[&str]) -> Vec<String> {
            versions.iter().map(|v| v.to_string()).collect()
        }
        let embedded = owned(&["20261129191537", "20261129191648"]);
        assert!(unknown_versions(&embedded, &embedded).is_empty());
        assert!(
            unknown_versions(&owned(&["20261129191537", "20260611000000"]), &embedded).is_empty(),
            "a legacy public version the bridge keeps"
        );
        assert_eq!(
            unknown_versions(
                &owned(&["20270102000001", "20261129191537", "20270101000002"]),
                &embedded
            ),
            owned(&["20270101000002", "20270102000001"])
        );
    }

    #[test]
    fn a_version_after_the_release_names_a_newer_version_or_a_pre_release_build() {
        let error = unknown_migrations(&["20260801000001".to_owned(), "20270101000002".to_owned()]);
        assert!(
            matches!(error, DieselMigrationError::UnknownMigrations(_)),
            "{error}"
        );
        let message = error.to_string();
        assert!(
            message.contains("a newer version, or a pre-release build, migrated it"),
            "{message}"
        );
        assert!(message.contains("Nothing was changed"), "{message}");
    }

    #[test]
    fn versions_all_before_the_release_name_a_pre_release_build() {
        let error = unknown_migrations(&["20260801000001".to_owned(), "20261001120000".to_owned()]);
        assert!(
            matches!(error, DieselMigrationError::PreReleaseMigrations(_)),
            "{error}"
        );
        let message = error.to_string();
        assert!(
            message.contains("a pre-release build migrated it"),
            "{message}"
        );
        assert!(
            message.contains("restore the database's 2.3.x backup and upgrade that, or reset it"),
            "{message}"
        );
        assert!(
            message.contains("20260801000001, 20261001120000"),
            "{message}"
        );
    }

    #[test]
    fn each_blocks_check_of_the_preflight_names_the_migration_raising_on_it() {
        let verdicts = &ENTITLEMENTS_PREFLIGHT[ENTITLEMENTS_PREFLIGHT
            .find("verdicts (check_no, verdict)")
            .expect("the verdicts")..];
        assert_eq!(verdicts.matches("'BLOCKS')").count(), BLOCKING_CHECKS.len());
        for (check, _) in BLOCKING_CHECKS {
            assert!(
                verdicts.contains(&format!("({check}, 'BLOCKS')")),
                "check {check}"
            );
        }
    }

    #[test]
    fn a_blocks_row_refuses_only_while_its_migration_is_pending() {
        let owner = finding(11, "BLOCKS");
        assert!(owner.blocks(&|version: &str| version == ENTITLEMENTS_V2));
        assert!(!owner.blocks(&|version: &str| version == RAMPS_DROPPED));
        assert!(!finding(5, "BLOCKS LATER").blocks(&|_: &str| true));
        assert!(!finding(16, "CHANGES").blocks(&|_: &str| true));
        assert!(
            finding(99, "BLOCKS").blocks(&|_: &str| false),
            "a new check blocks"
        );
    }

    #[test]
    fn a_refusal_lists_its_rows_and_is_not_retried() {
        let refused = DieselMigrationError::ReleaseDataRefused(finding(11, "BLOCKS").describe());
        let message = refused.to_string();
        assert!(message.contains("check 11 (tenant Acme"), "{message}");
        assert!(
            message.contains("0190a1b2-0000-7000-8000-0000000000bb"),
            "{message}"
        );
        assert!(message.contains("naming feature f2"), "{message}");
        assert!(message.contains("Nothing was changed"), "{message}");
        assert!(!waited_on_a_lock(
            &DieselMigrationError::ReleaseDataRefused("a tenant named lock timeout".to_owned())
        ));
        assert!(waited_on_a_lock(&DieselMigrationError::ApplyError(
            "canceling statement due to lock timeout".into()
        )));
    }

    /// Each migration from version `first` on: its name, its `up.sql`, whether it runs in a
    /// transaction.
    fn migrations_from(first: &str) -> Vec<(String, String, bool)> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations/diesel");
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).expect("the migrations directory") {
            let path = entry.expect("a migration").path();
            if !path.is_dir() {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let version = name.split('_').next().unwrap().replace('-', "");
            if version.as_str() < first {
                continue;
            }
            let up = std::fs::read_to_string(path.join("up.sql")).expect("its up.sql");
            let in_transaction = std::fs::read_to_string(path.join("metadata.toml"))
                .map(|metadata| !metadata.contains("run_in_transaction = false"))
                .unwrap_or(true);
            found.push((name, up, in_transaction));
        }
        found.sort();
        found
    }

    #[test]
    fn every_migration_since_v2_3_3_sets_a_lock_timeout() {
        let missing = migrations_from(CHECKED_FROM)
            .into_iter()
            .filter(|(_, up, in_transaction)| {
                *in_transaction && !up.contains("SET LOCAL lock_timeout")
            })
            .map(|(name, _, _)| name)
            .collect::<Vec<_>>();
        assert!(missing.is_empty(), "no lock_timeout: {missing:?}");
    }

    /// One outside a transaction would split `apply_after_release` into batches: those before it
    /// commit, so a later refusal changes something, and on a database before 2.3.0 the migrations
    /// the conversion reads commit before its data checks.
    #[test]
    fn every_release_migration_runs_in_the_release_transaction() {
        let outside = migrations_from(RELEASE_FIRST)
            .into_iter()
            .filter(|(_, _, in_transaction)| !in_transaction)
            .map(|(name, _, _)| name)
            .collect::<Vec<_>>();
        assert!(
            outside.is_empty(),
            "run_in_transaction = false: {outside:?}"
        );
    }

    /// The facts release and every later one can share one transaction, and always a session.
    #[test]
    fn the_temp_tables_and_functions_of_one_run_never_clash() {
        let mut seen = std::collections::BTreeMap::<String, String>::new();
        for (name, up, _) in migrations_from(RELEASE_FIRST) {
            for prefix in [
                "CREATE TEMP TABLE ",
                "CREATE FUNCTION pg_temp.",
                "CREATE OR REPLACE FUNCTION pg_temp.",
            ] {
                for (at, _) in up.match_indices(prefix) {
                    let temp = up[at + prefix.len()..]
                        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .next()
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(first) = seen.insert(temp.clone(), name.clone()) {
                        panic!("{temp} is created by {first} and {name}");
                    }
                }
            }
        }
        assert!(seen.contains_key("moved_trial"), "{seen:?}");
        assert!(seen.contains_key("uuid_v5"), "{seen:?}");
    }
}
