//! ClickHouse cluster migration runner (refinery-core backend, native client).
use clickhouse::Client;
use refinery_core::Migration;
use refinery_core::traits::r#async::{AsyncMigrate, AsyncQuery, AsyncTransaction};
use serde::Deserialize;
use std::marker::PhantomData;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::time::sleep;

#[derive(Error, Debug)]
pub enum MigrationError {
    #[error("ClickHouse error: {0}")]
    ClickHouse(#[from] clickhouse::error::Error),
    #[error("Migration execution failed: {0}")]
    Execution(String),
}

// Replicate refinery_core's private `Migration` memory layout so an applied migration can be reconstructed via transmute (no public constructor).
#[allow(dead_code)]
enum State {
    Applied,
    Unapplied,
}

#[allow(dead_code)]
enum TypeInner {
    Versioned,
    Unversioned,
}

#[allow(dead_code)]
struct MigrationInner {
    state: State,
    name: String,
    checksum: u64,
    version: i32,
    prefix: TypeInner,
    sql: Option<String>,
    applied_on: Option<time::OffsetDateTime>,
}

impl MigrationInner {
    fn applied(
        version: i32,
        name: String,
        applied_on: time::OffsetDateTime,
        checksum: u64,
    ) -> MigrationInner {
        MigrationInner {
            state: State::Applied,
            name,
            checksum,
            version,
            prefix: TypeInner::Versioned,
            sql: None,
            applied_on: Some(applied_on),
        }
    }
}

impl From<MigrationInner> for Migration {
    fn from(inner: MigrationInner) -> Self {
        assert_eq!(size_of::<Migration>(), size_of::<MigrationInner>());
        unsafe { std::mem::transmute(inner) }
    }
}

#[derive(Debug, Deserialize, clickhouse::Row)]
struct AppliedMigration {
    version: i32,
    name: String,
    applied_on: String,
    checksum: String,
}

impl AppliedMigration {
    #[allow(clippy::wrong_self_convention)]
    fn to_migration(self) -> Result<Migration, MigrationError> {
        let applied_on = time::OffsetDateTime::parse(
            &self.applied_on,
            &time::format_description::well_known::Rfc3339,
        )
        .map_err(|e| {
            MigrationError::Execution(format!("Failed to parse applied_on time: {}", e))
        })?;

        let checksum = self
            .checksum
            .parse::<u64>()
            .map_err(|e| MigrationError::Execution(format!("Failed to parse checksum: {}", e)))?;

        Ok(MigrationInner::applied(self.version, self.name, applied_on, checksum).into())
    }
}

pub trait ClusterName: Send + Sync {
    fn cluster_name() -> String;
}

/// Split on top-level `;` only, skipping string literals, quoted identifiers and comments (which are dropped).
fn split_sql_statements(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut chars = sql.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' | '`' => {
                // Copy the quoted span verbatim, honoring `\x` and doubled-quote escapes.
                current.push(c);
                while let Some(n) = chars.next() {
                    current.push(n);
                    if n == '\\' {
                        if let Some(e) = chars.next() {
                            current.push(e);
                        }
                    } else if n == c {
                        if chars.peek() == Some(&c) {
                            current.push(chars.next().unwrap());
                        } else {
                            break;
                        }
                    }
                }
            }
            '-' if chars.peek() == Some(&'-') => {
                // Line comment: drop through end of line (the newline is preserved).
                chars.next();
                while let Some(&n) = chars.peek() {
                    if n == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                // Block comment: drop through `*/`, leaving a space as a token separator.
                chars.next();
                let mut prev = '\0';
                for n in chars.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                current.push(' ');
            }
            ';' => {
                let stmt = current.trim();
                if !stmt.is_empty() {
                    statements.push(stmt.to_string());
                }
                current.clear();
            }
            _ => current.push(c),
        }
    }

    let tail = current.trim();
    if !tail.is_empty() {
        statements.push(tail.to_string());
    }

    statements
}

pub struct ClusterMigration<T: ClusterName> {
    client: Client,
    database_rename: Option<(String, String)>,
    _t: PhantomData<T>,
}

impl<T: ClusterName> ClusterMigration<T> {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            database_rename: None,
            _t: Default::default(),
        }
    }

    /// Runs migrations that name the database `from` (`from.table`, and `Distributed`'s database
    /// argument `, 'from',`) against `to`, as test servers holding a database per test do. A
    /// cluster of the same name is left alone. Checksums are of the migrations as written.
    pub fn renaming_database(mut self, from: &str, to: &str) -> Self {
        self.database_rename = (from != to).then(|| (from.to_owned(), to.to_owned()));
        self
    }

    fn statement(&self, statement: String) -> String {
        match &self.database_rename {
            None => statement,
            Some((from, to)) => statement
                .replace(&format!("{from}."), &format!("{to}."))
                .replace(&format!(", '{from}',"), &format!(", '{to}',")),
        }
    }
}

#[async_trait::async_trait]
impl<TR: ClusterName> AsyncTransaction for ClusterMigration<TR> {
    type Error = MigrationError;

    async fn execute<'a, T: Iterator<Item = &'a str> + Send>(
        &mut self,
        queries: T,
    ) -> Result<usize, Self::Error> {
        let handle = lock(self.client.clone(), "refinery_exec", &TR::cluster_name()).await?;

        let mut count = 0;
        for query in queries {
            if query.is_empty() {
                continue;
            }
            count += 1;
            for statement in split_sql_statements(query) {
                let statement = self.statement(statement);
                self.client.query(&statement).execute().await.map_err(|e| {
                    MigrationError::Execution(format!("Failed to execute query: {}", e))
                })?;
            }
        }

        handle.unlock().await?;
        Ok(count)
    }
}

#[async_trait::async_trait]
impl<T: ClusterName> AsyncQuery<Vec<Migration>> for ClusterMigration<T> {
    async fn query(
        &mut self,
        query: &str,
    ) -> Result<Vec<Migration>, <Self as AsyncTransaction>::Error> {
        let applied: Vec<AppliedMigration> =
            self.client.query(query).fetch_all().await.map_err(|e| {
                MigrationError::Execution(format!("Failed to query migrations: {}", e))
            })?;

        applied.into_iter().map(|m| m.to_migration()).collect()
    }
}

impl<T: ClusterName> AsyncMigrate for ClusterMigration<T> {
    fn assert_migrations_table_query(migration_table_name: &str) -> String {
        let local_table = format!("{migration_table_name}_local");
        let cluster = T::cluster_name();
        format!(
            r"CREATE TABLE IF NOT EXISTS {local_table} ON CLUSTER '{cluster}'(
                version INT,
                name String,
                applied_on String,
                checksum String
            ) Engine=ReplicatedMergeTree('/clickhouse/tables/{{cluster}}/{{database}}/{local_table}', '{{replica}}')
            ORDER BY version;
            CREATE TABLE IF NOT EXISTS {migration_table_name} ON CLUSTER '{cluster}'(
                version INT,
                name String,
                applied_on String,
                checksum String
            ) ENGINE = Distributed('{cluster}', currentDatabase(), '{local_table}', rand());",
            cluster = cluster,
            local_table = local_table,
            migration_table_name = migration_table_name
        )
    }
}

/// How often a process waiting for a lock says so in the logs.
const REPORT_WAIT_EVERY: Duration = Duration::from_secs(60);

/// How long a cluster-wide lock is held for, and waited for.
#[derive(Clone, Copy, Debug)]
struct LockTiming {
    /// How often the holder renews the lock while it works.
    renew_every: Duration,
    /// A lock not renewed for this long belongs to a holder that died: a waiter takes it over.
    lease: Duration,
    /// How long a process waits for a lock whose holder keeps renewing it, before giving up.
    wait_limit: Duration,
    poll_every: Duration,
}

impl Default for LockTiming {
    fn default() -> Self {
        Self {
            renew_every: Duration::from_secs(10),
            lease: Duration::from_secs(60),
            wait_limit: Duration::from_secs(30 * 60),
            poll_every: Duration::from_millis(250),
        }
    }
}

/// Waits for the cluster-wide lock `name`. Its holder renews it while it works, however long
/// that takes; a waiter takes it over only once it has gone a lease without renewal.
pub async fn lock(
    client: Client,
    name: &str,
    cluster: &str,
) -> Result<ClickhouseLockHandle, MigrationError> {
    lock_with(client, name, cluster, LockTiming::default()).await
}

async fn lock_with(
    client: Client,
    name: &str,
    cluster: &str,
    timing: LockTiming,
) -> Result<ClickhouseLockHandle, MigrationError> {
    let lock = ClickhouseLock {
        table: format!("_lock_{name}"),
        cluster: cluster.to_string(),
        owner: uuid::Uuid::new_v4().simple().to_string(),
        client,
    };
    let start = Instant::now();
    // When the wait was last logged: once at the start, then every `REPORT_WAIT_EVERY`.
    let mut reported: Option<Instant> = None;
    loop {
        // Read before creating: a failed `CREATE … ON CLUSTER` is a task in the cluster's DDL
        // queue, and a waiter must not add one every poll.
        let created = match lock.state(&lock.table).await? {
            None => lock.create(&lock.table).await?,
            Some(holder) if holder.idle >= timing.lease => {
                lock.take_over(&holder, timing.lease).await?;
                continue;
            }
            Some(holder) => {
                if reported.is_none_or(|at| at.elapsed() >= REPORT_WAIT_EVERY) {
                    log::info!(
                        "Waiting for the lock {} for {:?}: held by {}, renewed {:?} ago",
                        lock.table,
                        start.elapsed(),
                        holder.owner,
                        holder.idle
                    );
                    reported = Some(Instant::now());
                }
                false
            }
        };
        if created {
            if reported.is_some() {
                log::info!(
                    "Took the lock {} after waiting {:?}",
                    lock.table,
                    start.elapsed()
                );
            }
            return Ok(ClickhouseLockHandle::held(lock, timing.renew_every));
        }
        if start.elapsed() > timing.wait_limit {
            return Err(MigrationError::Execution(format!(
                "Gave up waiting for the lock {} after {:?}: its holder is still working",
                lock.table, timing.wait_limit
            )));
        }
        sleep(timing.poll_every).await;
    }
}

/// A lock table: its comment names the process holding it, and its metadata time is when the
/// holder last renewed it. Every name in the statements below comes from code (the lock's
/// name) or is a hex id, never from input.
#[derive(Clone)]
struct ClickhouseLock {
    table: String,
    cluster: String,
    /// Hex, so it can name a table.
    owner: String,
    client: Client,
}

struct Holder {
    owner: String,
    idle: Duration,
}

impl ClickhouseLock {
    /// Creates `table` naming this process. False when it already exists.
    async fn create(&self, table: &str) -> Result<bool, MigrationError> {
        let query = format!(
            "CREATE TABLE {table} ON CLUSTER '{}' (i Int64) ENGINE = Null COMMENT '{}'",
            self.cluster, self.owner
        );
        match self.client.query(&query).execute().await {
            Ok(_) => Ok(true),
            Err(e) if e.to_string().contains("already exists") => Ok(false),
            Err(e) => Err(MigrationError::Execution(format!(
                "Failed to create the lock table {table}: {e}"
            ))),
        }
    }

    /// Who created or last renewed `table`, and how long ago by the server's clock. Reads
    /// one row of this node's `system.tables`, by database and name.
    async fn state(&self, table: &str) -> Result<Option<Holder>, MigrationError> {
        let row = self
            .client
            .query(
                "SELECT comment, toUInt64(greatest(0, dateDiff('second', metadata_modification_time, now()))) \
                 FROM system.tables WHERE database = currentDatabase() AND name = ?",
            )
            .bind(table)
            .with_setting("max_execution_time", "10")
            .fetch_optional::<(String, u64)>()
            .await
            .map_err(|e| {
                MigrationError::Execution(format!("Failed to read the lock table {table}: {e}"))
            })?;
        Ok(row.map(|(owner, idle)| Holder {
            owner,
            idle: Duration::from_secs(idle),
        }))
    }

    async fn drop_table(&self, table: &str) -> Result<(), MigrationError> {
        let query = format!(
            "DROP TABLE IF EXISTS {table} ON CLUSTER '{}' SYNC",
            self.cluster
        );
        self.client.query(&query).execute().await.map_err(|e| {
            MigrationError::Execution(format!("Failed to drop the lock table {table}: {e}"))
        })
    }

    async fn is_held_by(&self, owner: &str) -> Result<bool, MigrationError> {
        Ok(self
            .state(&self.table)
            .await?
            .is_some_and(|h| h.owner == owner))
    }

    /// Drops the lock if `owner` still holds it, so a process never drops a lock another one
    /// took after it.
    async fn drop_if_owned_by(&self, owner: &str) -> Result<(), MigrationError> {
        if self.is_held_by(owner).await? {
            self.drop_table(&self.table).await?;
        }
        Ok(())
    }

    /// Takes the lock away from a holder that stopped renewing it. Waiters notice together:
    /// only the one that creates the holder's takeover ticket drops the lock, so no other
    /// waiter's late drop can remove the lock taken after it.
    async fn take_over(&self, stale: &Holder, lease: Duration) -> Result<(), MigrationError> {
        let stale_owner: String = stale
            .owner
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let ticket = format!("{}_takeover_{stale_owner}", self.table);
        if !self.create(&ticket).await? {
            // A waiter that died while taking over leaves its ticket: cleared after a lease.
            if let Some(left) = self.state(&ticket).await?
                && left.idle >= lease
            {
                self.drop_table(&ticket).await?;
            }
            return Ok(());
        }
        log::warn!(
            "Taking over the lock {}: its holder has not renewed it for {:?}",
            self.table,
            stale.idle
        );
        let released = self.drop_if_owned_by(&stale.owner).await;
        let cleared = self.drop_table(&ticket).await;
        released.and(cleared)
    }

    /// Updates the lock's metadata time. False once another process holds it. Does not wait
    /// for the replicas to apply it: one that is down would otherwise hold the renewal past
    /// the lease, and the live ones still record it.
    async fn renew(&self) -> Result<bool, MigrationError> {
        if !self.is_held_by(&self.owner).await? {
            return Ok(false);
        }
        let query = format!(
            "ALTER TABLE {} ON CLUSTER '{}' MODIFY COMMENT '{}'",
            self.table, self.cluster, self.owner
        );
        self.client
            .query(&query)
            .with_setting("distributed_ddl_task_timeout", "0")
            .execute()
            .await
            .map_err(|e| {
                MigrationError::Execution(format!("Failed to renew the lock {}: {e}", self.table))
            })?;
        Ok(true)
    }
}

pub struct ClickhouseLockHandle {
    lock: Option<ClickhouseLock>,
    renewal: Option<Renewal>,
}

/// The task renewing a held lock, stopped between two renewals, never during one.
struct Renewal {
    stop: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl Renewal {
    fn start(lock: ClickhouseLock, every: Duration) -> Self {
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(async move {
            loop {
                // Ends the wait early once stopped (or once the handle is gone).
                if tokio::time::timeout(every, stopped.changed()).await.is_ok() {
                    return;
                }
                match lock.renew().await {
                    Ok(true) => {}
                    Ok(false) => {
                        log::error!("Lost the lock {}: another process took it over", lock.table);
                        return;
                    }
                    Err(e) => log::warn!("{e}"),
                }
            }
        });
        Self { stop, task }
    }

    /// Returns once the last renewal is sent, so a release that follows comes after it.
    async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

impl ClickhouseLockHandle {
    fn held(lock: ClickhouseLock, renew_every: Duration) -> Self {
        Self {
            renewal: Some(Renewal::start(lock.clone(), renew_every)),
            lock: Some(lock),
        }
    }

    pub async fn unlock(mut self) -> Result<(), MigrationError> {
        if let Some(renewal) = self.renewal.take() {
            renewal.stop().await;
        }
        match self.lock.take() {
            Some(lock) => lock.drop_if_owned_by(&lock.owner).await,
            None => Ok(()),
        }
    }
}

/// A handle dropped without `unlock` (an error on the way) still releases the lock.
impl Drop for ClickhouseLockHandle {
    fn drop(&mut self) {
        let renewal = self.renewal.take();
        if let Some(lock) = self.lock.take() {
            tokio::spawn(async move {
                if let Some(renewal) = renewal {
                    renewal.stop().await;
                }
                if let Err(e) = lock.drop_if_owned_by(&lock.owner).await {
                    log::error!("{e}");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ClusterMigration, ClusterName, split_sql_statements};
    use clickhouse::Client;
    use rstest::rstest;

    #[rstest]
    #[case(
        "CREATE TABLE a (x Int64); CREATE TABLE b (y Int64);",
        &["CREATE TABLE a (x Int64)", "CREATE TABLE b (y Int64)"]
    )]
    #[case(
        "INSERT INTO t VALUES ('a;b', '--not-a-comment'); SELECT 1;",
        &["INSERT INTO t VALUES ('a;b', '--not-a-comment')", "SELECT 1"]
    )]
    #[case(
        "SELECT 'it''s; fine', 'esc\\'; still'; SELECT 2;",
        &["SELECT 'it''s; fine', 'esc\\'; still'", "SELECT 2"]
    )]
    #[case(
        "CREATE TABLE a (x Int64) /* drop; this */ ENGINE = Null;",
        &["CREATE TABLE a (x Int64)   ENGINE = Null"]
    )]
    #[case("SELECT 1;\n-- trailing comment only\n", &["SELECT 1"])]
    fn split_sql_exact(#[case] sql: &str, #[case] expected: &[&str]) {
        assert_eq!(split_sql_statements(sql), expected);
    }

    #[test]
    fn ignores_semicolon_inside_line_comment() {
        let sql = "CREATE TABLE a (\n  x Int64,\n  -- re-derives a trailing window; latest wins\n  y Int64\n);";
        let out = split_sql_statements(sql);
        assert_eq!(out.len(), 1);
        assert!(out[0].starts_with("CREATE TABLE a ("));
        assert!(out[0].ends_with("y Int64\n)"));
        assert!(!out[0].contains("trailing window"));
    }

    #[test]
    fn protects_dashes_in_zookeeper_path_string() {
        let sql = "CREATE TABLE t ON CLUSTER 'c' (x Int64) ENGINE = ReplicatedMergeTree('/clickhouse/tables/{cluster}/{database}/t', '{replica}');";
        let out = split_sql_statements(sql);
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("/clickhouse/tables/{cluster}/{database}/t"));
    }

    struct Meteroid;
    impl ClusterName for Meteroid {
        fn cluster_name() -> String {
            "meteroid".to_owned()
        }
    }

    fn renamed(statement: &str, to: &str) -> String {
        let client = Client::default();
        ClusterMigration::<Meteroid>::new(client)
            .renaming_database("meteroid", to)
            .statement(statement.to_owned())
    }

    #[test]
    fn a_renamed_database_keeps_the_cluster_of_its_name() {
        let sql = "CREATE TABLE IF NOT EXISTS meteroid.raw_events ON CLUSTER 'meteroid' (x Int64) \
                   ENGINE = Distributed('meteroid', 'meteroid', 'raw_events_local', rand())";
        assert_eq!(
            renamed(sql, "it_1_0"),
            "CREATE TABLE IF NOT EXISTS it_1_0.raw_events ON CLUSTER 'meteroid' (x Int64) \
             ENGINE = Distributed('meteroid', 'it_1_0', 'raw_events_local', rand())"
        );
        assert_eq!(renamed(sql, "meteroid"), sql);
    }
}
