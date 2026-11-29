//! Which workflow runs caused an event (ADR-0016 §6). An action runs inside [`scope`]; every
//! event the store publishes meanwhile carries the chain in its pgmq headers, so the workflow
//! matcher can refuse a recursion.

use common_domain::ids::{WorkflowId, WorkflowRunId};
use common_domain::pgmq::Headers;
use serde::{Deserialize, Serialize};
use std::future::Future;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginLink {
    pub workflow_id: WorkflowId,
    pub run_id: WorkflowRunId,
}

/// The pgmq header holding the chain, on outbox events and on any other message.
pub const HEADER: &str = "workflow_origin";

tokio::task_local! {
    static ORIGIN: Vec<OriginLink>;
}

/// Runs `fut` with `chain` (oldest run first) as the origin of the events it publishes.
pub async fn scope<F: Future>(chain: Vec<OriginLink>, fut: F) -> F::Output {
    ORIGIN.scope(chain, fut).await
}

pub fn current() -> Vec<OriginLink> {
    ORIGIN.try_with(Clone::clone).unwrap_or_default()
}

/// A task-local is not inherited by a spawned task: spawn handler work through this.
pub fn spawn_in_origin<F>(fut: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(scope(current(), fut))
}

/// Headers carrying the current origin, for a message that has no headers of its own.
pub fn headers() -> Option<Headers> {
    let chain = current();
    if chain.is_empty() {
        return None;
    }
    let mut headers = serde_json::Map::new();
    headers.insert(HEADER.to_string(), serde_json::to_value(chain).ok()?);
    Some(Headers(serde_json::Value::Object(headers)))
}

/// The chain a message's headers carry, whatever else they hold.
pub fn of_headers(headers: Option<&Headers>) -> Vec<OriginLink> {
    headers
        .and_then(|headers| headers.0.get(HEADER))
        .and_then(|chain| serde_json::from_value(chain.clone()).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[tokio::test]
    async fn a_spawned_task_and_a_plain_message_keep_the_origin() {
        let link = OriginLink {
            workflow_id: WorkflowId::new(),
            run_id: WorkflowRunId::new(),
        };
        let (spawned, headers) = scope(vec![link], async {
            (
                spawn_in_origin(async { current() }).await.unwrap(),
                headers(),
            )
        })
        .await;
        assert_eq!(spawned, vec![link]);
        assert_eq!(of_headers(headers.as_ref()), vec![link]);
        assert!(super::headers().is_none());
        assert!(tokio::spawn(async { current() }).await.unwrap().is_empty());
    }
}
