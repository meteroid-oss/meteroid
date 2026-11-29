//! Kafka and ClickHouse shared by every test process of the machine, as the test Postgres is: a
//! container each per test was two containers and their network setup per test.
//!
//! A test holds one of a pool of migrated ClickHouse databases, emptied when taken: migrating one
//! takes ~5 s, most of a metering test. The database's topic goes with it (early migrations name
//! it, so it is part of their checksums); the test's own consumer group starts at its end.
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use metering::config::Config;
use rdkafka::ClientConfig;
use rdkafka::admin::{AdminClient, AdminOptions};
use rdkafka::client::DefaultClientContext;
use rdkafka::consumer::{BaseConsumer, CommitMode, Consumer};
use rdkafka::{Offset, TopicPartitionList};
use tokio::sync::OnceCell;

use super::clickhouse::{self, HttpPort, TcpPort};
use super::config::Infra;
use super::container::{CLICKHOUSE_CLUSTER_CONFIG, CLICKHOUSE_NAMED_COLLECTION_USERS, NETWORK};
use super::kafka;
use crate::helpers::network::free_local_port;
use crate::meteroid_it::container::{docker, machine_lock};

const REDPANDA: &str = "meteroid-test-redpanda";
const CLICKHOUSE: &str = "meteroid-test-clickhouse";
/// Prefixes the consumer group of a test: `{prefix}{pid}_{n}`.
const PREFIX: &str = "it_";
/// Prefixes the pooled databases and their topics: `{prefix}{migrations fingerprint}_{slot}`.
const POOL_PREFIX: &str = "itpool_";
const POOL_SLOTS: usize = 64;

static NEXT: AtomicU32 = AtomicU32::new(0);
static CONTAINERS: OnceCell<Containers> = OnceCell::const_new();

#[derive(Clone, Copy)]
struct Containers {
    kafka_port: u16,
    clickhouse_http: HttpPort,
    clickhouse_tcp: TcpPort,
}

/// A test's share of the Kafka and ClickHouse containers.
pub struct SharedMetering {
    pub kafka_port: u16,
    pub clickhouse_http: HttpPort,
    pub clickhouse_tcp: TcpPort,
    pub database: String,
    pub topic: String,
    pub consumer_group: String,
    /// Locked while the test holds the database; a killed process releases it.
    _slot: std::fs::File,
}

pub async fn shared_metering() -> SharedMetering {
    let containers = *CONTAINERS
        .get_or_init(|| async {
            let containers = tokio::task::spawn_blocking(start_containers)
                .await
                .expect("The shared Kafka and ClickHouse start panicked");
            clickhouse::wait_for_ok(containers.clickhouse_http)
                .await
                .expect("ClickHouse not ready");
            containers
        })
        .await;

    let (slot, database) = take_pooled_database();
    empty_database(containers.clickhouse_http, &database).await;

    let topic = database.clone();
    kafka::create_topic(containers.kafka_port, &topic)
        .await
        .unwrap_or_else(|e| panic!("Could not create the topic {topic}: {e}"));
    let consumer_group = format!(
        "{PREFIX}{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let (port, from) = (
        containers.kafka_port,
        (topic.clone(), consumer_group.clone()),
    );
    tokio::task::spawn_blocking(move || start_at_the_end(port, &from.0, &from.1))
        .await
        .expect("the consumer group's start panicked")
        .unwrap_or_else(|e| panic!("Could not start {consumer_group} at the end of {topic}: {e}"));

    SharedMetering {
        kafka_port: containers.kafka_port,
        clickhouse_http: containers.clickhouse_http,
        clickhouse_tcp: containers.clickhouse_tcp,
        database,
        topic,
        consumer_group,
        _slot: slot,
    }
}

/// Commits `group`'s offsets at the end of `topic`: the events of earlier tests are not its own.
fn start_at_the_end(kafka_port: u16, topic: &str, group: &str) -> anyhow::Result<()> {
    let consumer: BaseConsumer = ClientConfig::new()
        .set("bootstrap.servers", format!("127.0.0.1:{kafka_port}"))
        .set("group.id", group)
        .create()?;
    let timeout = Duration::from_secs(5);
    let metadata = consumer.fetch_metadata(Some(topic), timeout)?;
    let mut offsets = TopicPartitionList::new();
    for partition in metadata.topics()[0].partitions() {
        let (_, high) = consumer.fetch_watermarks(topic, partition.id(), timeout)?;
        offsets.add_partition_offset(topic, partition.id(), Offset::Offset(high))?;
    }
    consumer.commit(&offsets, CommitMode::Sync)?;
    Ok(())
}

/// A free database of the pool, migrated by an earlier test or by this test's metering server.
fn take_pooled_database() -> (std::fs::File, String) {
    let fingerprint = migrations_fingerprint();
    for slot in 0..POOL_SLOTS {
        let database = format!("{POOL_PREFIX}{fingerprint}_{slot}");
        let path = std::env::temp_dir().join(format!("meteroid-test-{database}.lock"));
        let lock = std::fs::File::create(&path)
            .unwrap_or_else(|e| panic!("Could not open {}: {e}", path.display()));
        if lock.try_lock().is_ok() {
            return (lock, database);
        }
    }
    panic!("all {POOL_SLOTS} pooled ClickHouse databases are in use")
}

/// The metering migrations: a database migrated by others is a database of its own.
fn migrations_fingerprint() -> String {
    use sha2::{Digest, Sha256};

    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../metering/migrations/refinery"
    );
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("the metering migrations")
        .map(|entry| entry.expect("a metering migration").path())
        .collect();
    files.sort();
    let mut hasher = Sha256::new();
    for file in files {
        hasher.update(file.file_name().unwrap().as_encoded_bytes());
        hasher.update(std::fs::read(&file).expect("a metering migration"));
    }
    hasher.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Created if new, else the previous test's rows deleted; its migrations stay.
async fn empty_database(port: HttpPort, database: &str) {
    let server = clickhouse::server_client(port);
    server
        .query(&format!("CREATE DATABASE IF NOT EXISTS {database}"))
        .execute()
        .await
        .unwrap_or_else(|e| panic!("Could not create the ClickHouse database {database}: {e}"));
    let tables: Vec<String> = server
        .query(
            "SELECT name FROM system.tables WHERE database = ? \
             AND engine NOT IN ('MaterializedView', 'Distributed', 'View', 'Null') \
             AND NOT startsWith(name, 'refinery_schema_history')",
        )
        .bind(database)
        .fetch_all()
        .await
        .unwrap_or_else(|e| panic!("Could not list the tables of {database}: {e}"));
    for table in tables {
        server
            .query(&format!("TRUNCATE TABLE {database}.`{table}` SYNC"))
            .execute()
            .await
            .unwrap_or_else(|e| panic!("Could not empty {database}.{table}: {e}"));
    }
}

impl SharedMetering {
    /// A metering server on this test's database, topic and consumer group.
    pub fn config(&self, meteroid_port: u16, metering_port: u16) -> Config {
        super::config::config(
            meteroid_port,
            metering_port,
            Infra {
                clickhouse_http_port: self.clickhouse_http,
                clickhouse_tcp_port: self.clickhouse_tcp,
                database: self.database.clone(),
                kafka_port: self.kafka_port,
                kafka_internal_addr: format!("{REDPANDA}:29092"),
                kafka_raw_topic: self.topic.clone(),
                kafka_consumer_group: self.consumer_group.clone(),
            },
        )
    }

    /// A client of this test's database.
    pub fn clickhouse(&self) -> ::clickhouse::Client {
        clickhouse::server_client(self.clickhouse_http).with_database(&self.database)
    }

    /// Every event sent to this test's topic so far was handled by its metering server.
    pub async fn wait_until_consumed(&self) -> anyhow::Result<()> {
        kafka::wait_until_consumed_by(self.kafka_port, &self.topic, &self.consumer_group).await
    }
}

impl Drop for SharedMetering {
    fn drop(&mut self) {
        let containers = Containers {
            kafka_port: self.kafka_port,
            clickhouse_http: self.clickhouse_http,
            clickhouse_tcp: self.clickhouse_tcp,
        };
        let group = self.consumer_group.clone();
        let deleted = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime to delete the test's consumer group")
                .block_on(delete_group(containers.kafka_port, group))
        })
        .join();
        if deleted.is_err() {
            log::warn!(
                "Could not delete the consumer group {}",
                self.consumer_group
            );
        }
    }
}

async fn delete_group(kafka_port: u16, group: String) {
    let admin: Result<AdminClient<DefaultClientContext>, _> = ClientConfig::new()
        .set("bootstrap.servers", format!("127.0.0.1:{kafka_port}"))
        .create();
    let deleted = match admin {
        Ok(admin) => admin
            .delete_groups(&[&group], &AdminOptions::new())
            .await
            .map(drop),
        Err(e) => Err(e),
    };
    if let Err(e) = deleted {
        log::debug!("Could not delete the consumer group {group}: {e}");
    }
}

fn start_containers() -> Containers {
    let _lock = machine_lock("meteroid-test-metering");
    let _ = docker(&["network", "create", NETWORK]);
    let kafka_port = redpanda_port();
    let (clickhouse_http, clickhouse_tcp) = clickhouse_ports();
    Containers {
        kafka_port,
        clickhouse_http,
        clickhouse_tcp,
    }
}

fn running(name: &str) -> bool {
    docker(&["inspect", "-f", "{{.State.Running}}", name]).as_deref() == Some("true")
}

fn host_port(name: &str, port: &str) -> Option<u16> {
    docker(&["port", name, port])?
        .lines()
        .next()?
        .rsplit_once(':')?
        .1
        .parse()
        .ok()
}

/// The broker advertises its host port, so the port is picked before it starts.
fn redpanda_port() -> u16 {
    if running(REDPANDA) {
        return host_port(REDPANDA, "9092/tcp").expect("the shared Redpanda's port");
    }
    for _ in 0..5 {
        let _ = docker(&["rm", "-f", REDPANDA]);
        let port = free_local_port().expect("a free port for Redpanda");
        let publish = format!("127.0.0.1:{port}:9092");
        let advertise = format!(
            "--advertise-kafka-addr=INTERNAL://{REDPANDA}:29092,EXTERNAL://127.0.0.1:{port}"
        );
        let image = format!("{}:{}", kafka::CONTAINER_NAME, kafka::CONTAINER_VERSION);
        #[rustfmt::skip]
        let run = [
            "run", "-d", "--name", REDPANDA, "--network", NETWORK, "-p", &publish, &image,
            "redpanda", "start", "--overprovisioned", "--smp", "1", "--memory", "1G",
            "--reserve-memory=0M", "--node-id=1", "--check=false",
            "--max-networking-io-control-blocks=1000",
            "--kafka-addr=INTERNAL://0.0.0.0:29092,EXTERNAL://0.0.0.0:9092", &advertise,
            "--set", "redpanda.disable_metrics=true", "--set", "redpanda.enable_admin_api=false",
            "--set", "redpanda.developer_mode=true",
        ];
        if docker(&run).is_some() {
            wait_for_log(REDPANDA, "Successfully started Redpanda!");
            log::info!("Started the shared test Redpanda on port {port}");
            return port;
        }
    }
    panic!("Could not start {REDPANDA}: is Docker running?")
}

fn clickhouse_ports() -> (HttpPort, TcpPort) {
    if !running(CLICKHOUSE) {
        let _ = docker(&["rm", "-f", CLICKHOUSE]);
        let image = format!(
            "{}:{}",
            clickhouse::CONTAINER_NAME,
            clickhouse::CONTAINER_VERSION
        );
        #[rustfmt::skip]
        let create = [
            "create", "--name", CLICKHOUSE, "--network", NETWORK,
            "-p", "127.0.0.1::8123", "-p", "127.0.0.1::9000",
            "-e", "CLICKHOUSE_USER=default", "-e", "CLICKHOUSE_PASSWORD=default", &image,
        ];
        docker(&create)
            .unwrap_or_else(|| panic!("Could not create {CLICKHOUSE}: is Docker running?"));
        let config_dir = std::env::temp_dir().join(CLICKHOUSE);
        std::fs::create_dir_all(&config_dir).expect("the ClickHouse config directory");
        for (file, contents, target) in [
            (
                "cluster.xml",
                CLICKHOUSE_CLUSTER_CONFIG,
                "config.d/cluster.xml",
            ),
            (
                "users.xml",
                CLICKHOUSE_NAMED_COLLECTION_USERS,
                "users.d/named_collection_control.xml",
            ),
        ] {
            let path = config_dir.join(file);
            std::fs::write(&path, contents).expect("the ClickHouse config file");
            let source = path.to_string_lossy();
            let target = format!("{CLICKHOUSE}:/etc/clickhouse-server/{target}");
            docker(&["cp", &source, &target])
                .unwrap_or_else(|| panic!("Could not copy {file} into {CLICKHOUSE}"));
        }
        docker(&["start", CLICKHOUSE]).unwrap_or_else(|| panic!("Could not start {CLICKHOUSE}"));
        log::info!("Started the shared test ClickHouse");
    }
    let http = host_port(CLICKHOUSE, "8123/tcp").expect("the shared ClickHouse's HTTP port");
    let tcp = host_port(CLICKHOUSE, "9000/tcp").expect("the shared ClickHouse's TCP port");
    (HttpPort(http), TcpPort(tcp))
}

fn wait_for_log(container: &str, line: &str) {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let logs = Command::new("docker").args(["logs", container]).output();
        if let Ok(logs) = logs
            && (String::from_utf8_lossy(&logs.stdout).contains(line)
                || String::from_utf8_lossy(&logs.stderr).contains(line))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{container} never logged {line:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}
