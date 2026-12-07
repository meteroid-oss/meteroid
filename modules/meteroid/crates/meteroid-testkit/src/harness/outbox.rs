//! What billing queued for the outside world: webhooks and customer emails.

use std::sync::Arc;

use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use meteroid::api_rest::webhooks::out_model::webhook_event_type;
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_domain::pgmq::PgmqQueue;
use meteroid_store::repositories::pgmq::PgmqInterface;

use super::TestEnv;

impl TestEnv {
    /// Every event on the `webhook_out` queue, oldest first, left on the queue.
    pub async fn webhook_out_events(&self) -> Vec<OutboxEvent> {
        self.store()
            .pgmq_read(
                PgmqQueue::WebhookOut,
                MessageReadQty(1000),
                MessageReadVtSec(0),
            )
            .await
            .expect("read webhook_out queue")
            .into_iter()
            .filter_map(|message| message.message)
            .filter_map(|message| serde_json::from_value::<OutboxEvent>(message.0).ok())
            .collect()
    }

    /// The webhook types announced for the events `keep` selects (`payment.failed`), in order.
    pub async fn webhook_out_types(&self, keep: impl Fn(&OutboxEvent) -> bool) -> Vec<String> {
        self.webhook_out_events()
            .await
            .iter()
            .filter(|event| keep(event))
            .filter_map(webhook_event_type)
            .map(|kind| kind.to_string())
            .collect()
    }

    /// The dedupe keys of the customer emails queued (`payment_failed:<tx>`), oldest first.
    pub async fn queued_email_keys(&self) -> Vec<String> {
        use diesel_models::run::RunQueryDsl;
        #[derive(diesel::QueryableByName)]
        struct Row {
            #[diesel(sql_type = diesel::sql_types::Text)]
            key: String,
        }
        diesel::sql_query(
            "SELECT coalesce(message->'CustomerEmail'->>'dedupe_key', '') AS key \
             FROM pgmq.q_send_email_request ORDER BY msg_id",
        )
        .load::<Row>(&mut self.conn().await)
        .await
        .expect("read the email queue")
        .into_iter()
        .map(|row| row.key)
        .collect()
    }

    /// The controller and the queues it feeds, run until no customer is due at the present.
    pub async fn settle(&self) {
        for _ in 0..20 {
            let customers = self.run_billing_controller().await;
            self.run_outbox_and_orchestration().await;
            if customers == 0 {
                return;
            }
        }
        panic!("billing never settled at {}", common_clock::now());
    }

    /// The hourly jobs acting on billing's date (notices, payment reminders, ...), run once now.
    pub async fn run_dated_jobs(&self) {
        meteroid::workers::misc::run_dated_jobs_once(
            &Arc::new(self.store().clone()),
            &Arc::new(self.services().clone()),
            Arc::new(crate::editions::OpenEntitlements),
        )
        .await;
    }
}
