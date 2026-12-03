use crate::config::KafkaConnectionConfig;
use rdkafka::ClientContext;
use rdkafka::consumer::{
    BaseConsumer, Consumer, ConsumerContext, DefaultConsumerContext, Rebalance, StreamConsumer,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Raised on every rebalance, so a batching loop drops its batch. Under eager assignment
/// (librdkafka's default) every partition restarts from its committed offset, so the dropped
/// messages come back to whichever consumer now owns them.
#[derive(Default)]
pub struct RebalanceFlag(Arc<AtomicBool>);

impl RebalanceFlag {
    pub fn raised(&self) -> Arc<AtomicBool> {
        self.0.clone()
    }
}

impl ClientContext for RebalanceFlag {}

impl ConsumerContext for RebalanceFlag {
    fn post_rebalance(&self, _: &BaseConsumer<Self>, rebalance: &Rebalance<'_>) {
        if let Rebalance::Assign(_) | Rebalance::Revoke(_) = rebalance {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}

pub fn create_kafka_consumer(
    conn_config: &KafkaConnectionConfig,
    topics: &[&str],
    group_id: &str,
) -> StreamConsumer {
    create_kafka_consumer_with_context(conn_config, topics, group_id, DefaultConsumerContext)
}

pub fn create_kafka_consumer_with_context<C: ConsumerContext + 'static>(
    conn_config: &KafkaConnectionConfig,
    topics: &[&str],
    group_id: &str,
    context: C,
) -> StreamConsumer<C> {
    let mut client_config = conn_config.to_client_config();

    // todo allow configs passed from outside
    let consumer: StreamConsumer<C> = client_config
        .set("auto.offset.reset", "earliest")
        .set("group.id", group_id)
        .set("enable.partition.eof", "false")
        .set("session.timeout.ms", "6000")
        .set("enable.auto.commit", "false")
        .create_with_context(context)
        .expect("Failed to create Kafka consumer");

    consumer
        .subscribe(topics)
        .expect("Failed to subscribe to Kafka topics");

    log::info!(
        "Kafka consumer created and subscribed to topics '{}' with group ID '{}'",
        topics.join(", "),
        group_id
    );

    consumer
}
