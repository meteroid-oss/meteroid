use envconfig::Envconfig;

use crate::metering_it::clickhouse::{HttpPort, TcpPort};
use common_config::auth::InternalAuthConfig;
use common_config::common::CommonConfig;
use common_config::telemetry::TelemetryConfig;
use kafka::config::KafkaConnectionConfig;
use metering::config::{
    ArchiveConfig, ClickhouseConfig, Config, ConsumerConfig, EventTablesConfig, IngestSink,
    KafkaConfig,
};

/// A metering server on its own Kafka and ClickHouse containers.
pub fn mocked_config(
    meteroid_port: u16,
    metering_port: u16,
    clickhouse_http_port: HttpPort,
    clickhouse_tcp_port: TcpPort,
    kafka_port: u16,
    kafka_raw_topic: String,
) -> Config {
    config(
        meteroid_port,
        metering_port,
        Infra {
            clickhouse_http_port,
            clickhouse_tcp_port,
            database: "meteroid".to_string(),
            kafka_port,
            kafka_internal_addr: format!("{}:29092", super::container::redpanda_name(kafka_port)),
            kafka_raw_topic,
            kafka_consumer_group: "clickhouse-events-raw".to_string(),
        },
    )
}

pub(super) struct Infra {
    pub clickhouse_http_port: HttpPort,
    pub clickhouse_tcp_port: TcpPort,
    pub database: String,
    pub kafka_port: u16,
    pub kafka_internal_addr: String,
    pub kafka_raw_topic: String,
    pub kafka_consumer_group: String,
}

pub(super) fn config(meteroid_port: u16, metering_port: u16, infra: Infra) -> Config {
    let Infra {
        clickhouse_http_port,
        clickhouse_tcp_port,
        database,
        kafka_port,
        kafka_internal_addr,
        kafka_raw_topic,
        kafka_consumer_group,
    } = infra;
    Config {
        clickhouse: ClickhouseConfig {
            database,
            http_address: format!("http://127.0.0.1:{clickhouse_http_port}"),
            tcp_address: format!("127.0.0.1:{clickhouse_tcp_port}"),
            username: "default".to_string(),
            password: "default".to_string(),
            cluster_name: "meteroid".to_string(),
            raw_events_table: "raw_events_v2".to_string(),
        },
        consumer: ConsumerConfig {
            insert_quorum: "auto".to_string(),
            insert_quorum_timeout_ms: 30_000,
            insert_retry_budget_ms: 240_000,
            // A test waits for each batch it sends: production's 500 ms is most of its time.
            flush_interval_ms: 50,
            tables: EventTablesConfig {
                raw_events_local_table: "raw_events_local_v2".to_string(),
                event_ids_local_table: "event_ids_local".to_string(),
            },
        },
        archive: ArchiveConfig::disabled(),
        listen_addr: format!("127.0.0.1:{}", metering_port).parse().unwrap(),
        meteroid_endpoint: format!("http://127.0.0.1:{}", meteroid_port),
        common: CommonConfig {
            telemetry: TelemetryConfig::init_from_env().unwrap(),
        },
        internal_auth: InternalAuthConfig {
            hmac_secret: "secret".to_string().into(),
        },
        test_clock: false,
        ingest_sink: IngestSink::Kafka,
        kafka: KafkaConfig {
            kafka_connection: KafkaConnectionConfig {
                bootstrap_servers: Some(format!("127.0.0.1:{}", kafka_port)),
                security_protocol: None,
                sasl_mechanism: None,
                sasl_username: None,
                sasl_password: None,
            },
            kafka_internal_addr,
            kafka_raw_topic,
            kafka_consumer_group,
            kafka_producer_linger_ms: 5,
            kafka_producer_queue_mib: 400,
            kafka_message_timeout_ms: 20000,
            kafka_compression_codec: "none".to_string(),
        },
    }
}
