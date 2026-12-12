use common_config::auth::InternalAuthConfig;
use common_config::common::CommonConfig;
use envconfig::Envconfig;
use secrecy::SecretString;
use std::net::SocketAddr;

pub use metric_core::config::ClickhouseConfig;

#[cfg(feature = "kafka")]
use kafka::config::KafkaConnectionConfig;
#[cfg(feature = "kafka")]
use rdkafka::ClientConfig;

#[derive(Envconfig, Clone)]
pub struct Config {
    #[envconfig(from = "METERING_API_LISTEN_ADDRESS", default = "127.0.0.1:8080")]
    pub listen_addr: SocketAddr,

    #[envconfig(from = "METEROID_API_EXTERNAL_URL", default = "http://127.0.0.1:50061")]
    pub meteroid_endpoint: String,

    #[cfg(feature = "kafka")]
    #[envconfig(nested)]
    pub kafka: KafkaConfig,

    /// `kafka`, or `clickhouse` to write events straight to ClickHouse (single node, no Kafka).
    #[envconfig(from = "METERING_INGEST_SINK", default = "kafka")]
    pub ingest_sink: IngestSink,

    #[cfg(feature = "clickhouse")]
    #[envconfig(nested)]
    pub clickhouse: ClickhouseConfig,

    #[cfg(feature = "clickhouse")]
    #[envconfig(nested)]
    pub consumer: ConsumerConfig,

    #[cfg(feature = "kafka")]
    #[envconfig(nested)]
    pub archive: ArchiveConfig,

    #[envconfig(nested)]
    pub common: CommonConfig,

    #[envconfig(nested)]
    pub internal_auth: InternalAuthConfig,

    /// Dates events in billing's present, which meteroid's test clock may have moved.
    #[envconfig(from = "TEST_CLOCK_ENABLED", default = "false")]
    pub test_clock: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngestSink {
    Kafka,
    Clickhouse,
}

impl std::str::FromStr for IngestSink {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "kafka" => Ok(IngestSink::Kafka),
            "clickhouse" => Ok(IngestSink::Clickhouse),
            other => Err(format!(
                "unknown ingest sink {other:?}, expected kafka or clickhouse"
            )),
        }
    }
}

#[cfg(feature = "clickhouse")]
#[derive(Envconfig, Clone, Debug)]
pub struct ConsumerConfig {
    /// `auto` is a majority of replicas. `1` resumes writes during a replica outage on two
    /// replicas, at the risk of duplicates.
    #[envconfig(from = "CLICKHOUSE_CONSUMER_INSERT_QUORUM", default = "auto")]
    pub insert_quorum: String,

    #[envconfig(
        from = "CLICKHOUSE_CONSUMER_INSERT_QUORUM_TIMEOUT_MS",
        default = "30000"
    )]
    pub insert_quorum_timeout_ms: u64,

    /// How long a failed insert is retried with the same batch before the consumer restarts.
    #[envconfig(
        from = "CLICKHOUSE_CONSUMER_INSERT_RETRY_BUDGET_MS",
        default = "240000"
    )]
    pub insert_retry_budget_ms: u64,

    /// How long a batch fills before it is flushed, unless it fills up first.
    #[envconfig(from = "CLICKHOUSE_CONSUMER_FLUSH_INTERVAL_MS", default = "500")]
    pub flush_interval_ms: u64,

    /// Also the connector's (`ClickhouseConnector::init`).
    #[envconfig(nested)]
    pub tables: EventTablesConfig,
}

/// The local tables the consumer writes and the change lookup reads. `event_voids_local` is
/// `metric_core::sql::EVENT_VOIDS_TABLE`, shared with the readers.
#[cfg(feature = "clickhouse")]
#[derive(Envconfig, Clone, Debug)]
pub struct EventTablesConfig {
    #[envconfig(
        from = "CLICKHOUSE_RAW_EVENTS_LOCAL_TABLE",
        default = "raw_events_local_v2"
    )]
    pub raw_events_local_table: String,

    #[envconfig(from = "CLICKHOUSE_EVENT_IDS_LOCAL_TABLE", default = "event_ids_local")]
    pub event_ids_local_table: String,
}

#[cfg(feature = "kafka")]
#[derive(Envconfig, Clone, Debug)]
pub struct KafkaConfig {
    // TODO if using clickhouse kafka table engine with auth or schema, we need to pass the auth data through clickhouse server xml config as well
    #[envconfig(nested)]
    pub kafka_connection: KafkaConnectionConfig,

    // used by clickhouse kafka table engine
    #[envconfig(from = "KAFKA_INTERNAL_ADDR", default = "redpanda:29092")]
    pub kafka_internal_addr: String,

    #[envconfig(from = "KAFKA_RAW_TOPIC", default = "meteroid-events-raw")]
    pub kafka_raw_topic: String,

    /// The group the ClickHouse sink consumes the raw topic as.
    #[envconfig(from = "KAFKA_CONSUMER_GROUP", default = "clickhouse-events-raw")]
    pub kafka_consumer_group: String,

    #[envconfig(from = "KAFKA_PRODUCER_LINGER_MS", default = "20")]
    pub kafka_producer_linger_ms: u32, // Maximum time between producer batches during low traffic

    #[envconfig(from = "KAFKA_PRODUCER_QUEUE_MIB", default = "400")]
    pub kafka_producer_queue_mib: u32,

    #[envconfig(from = "KAFKA_MESSAGE_TIMEOUT_MS", default = "20000")]
    pub kafka_message_timeout_ms: u32,

    #[envconfig(from = "KAFKA_COMPRESSION_CODEC", default = "none")]
    pub kafka_compression_codec: String, // none, gzip, snappy, lz4, zstd
}

/// Copies the raw topic to object storage, for disaster recovery (ADR-0027).
#[cfg(feature = "kafka")]
#[derive(Envconfig, Clone, Debug)]
pub struct ArchiveConfig {
    /// `s3://bucket/prefix` or `file:///path`; unset, nothing is archived.
    #[envconfig(from = "EVENTS_ARCHIVE_URL")]
    pub url: Option<String>,

    #[envconfig(from = "EVENTS_ARCHIVE_S3_ENDPOINT")]
    pub s3_endpoint: Option<String>,

    #[envconfig(from = "EVENTS_ARCHIVE_S3_REGION")]
    pub s3_region: Option<String>,

    #[envconfig(from = "EVENTS_ARCHIVE_S3_ACCESS_KEY_ID")]
    pub s3_access_key_id: Option<String>,

    #[envconfig(from = "EVENTS_ARCHIVE_S3_SECRET_ACCESS_KEY")]
    pub s3_secret_access_key: Option<SecretString>,

    /// The archive's recovery point: events reach the bucket at most this late.
    #[envconfig(from = "EVENTS_ARCHIVE_FLUSH_SECONDS", default = "60")]
    pub flush_seconds: u64,

    #[envconfig(from = "EVENTS_ARCHIVE_MAX_BATCH_MIB", default = "16")]
    pub max_batch_mib: usize,
}

#[cfg(feature = "kafka")]
impl ArchiveConfig {
    pub fn disabled() -> Self {
        ArchiveConfig {
            url: None,
            s3_endpoint: None,
            s3_region: None,
            s3_access_key_id: None,
            s3_secret_access_key: None,
            flush_seconds: 60,
            max_batch_mib: 16,
        }
    }
}

#[cfg(feature = "kafka")]
impl KafkaConfig {
    pub fn to_client_config(&self) -> ClientConfig {
        let mut client_config = self.kafka_connection.to_client_config();

        client_config.set("linger.ms", self.kafka_producer_linger_ms.to_string());
        client_config.set(
            "message.timeout.ms",
            self.kafka_message_timeout_ms.to_string(),
        );
        client_config.set("compression.codec", self.kafka_compression_codec.clone());
        client_config.set(
            "queue.buffering.max.kbytes",
            (self.kafka_producer_queue_mib * 1024).to_string(),
        );
        client_config.set("enable.idempotence", "true");

        client_config
    }
}
