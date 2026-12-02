use chrono::Duration;
use tonic::{Request, Response, Status};

use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain::home_attention::{AttentionRow, HomeAttention};
use meteroid_domain::home_rows::HomeRows;
use meteroid_grpc::meteroid::api::stats::v1 as grpc;
use meteroid_grpc::meteroid::api::stats::v1::home_attention_response as attention;
use meteroid_grpc::meteroid::api::webhooks::out::v1::webhooks_service_server;
use meteroid_grpc_mapping::invoices::mapping::invoices::finalize_failure_reason_domain_to_server;
use meteroid_grpc_mapping::redaction::secret_hint;
use meteroid_grpc_mapping::shared::mapping::datetime::chrono_to_timestamp;
use meteroid_grpc_mapping::utils::caller_permissions;
use meteroid_middleware::server::auth::route_access::permits;
use meteroid_store::clients::usage::{RejectedEventReason, RejectedEventsSummary};
use meteroid_store::repositories::TenantInterface;
use meteroid_store::repositories::home_attention::HomeAttentionInterface;

use super::StatsServiceComponents;

const REJECTED_EVENTS_WINDOW_HOURS: i64 = 24;

/// Open to every member: each row is read only for the members who can read its data.
pub(super) async fn home_attention(
    c: &StatsServiceComponents,
    request: Request<grpc::HomeAttentionRequest>,
) -> Result<Response<grpc::HomeAttentionResponse>, Status> {
    let tenant_id = request.tenant()?;
    let rows = HomeRows::<AttentionRow>::readable_with(&caller_permissions(&request));
    // An endpoint URL can be a bearer secret: in full only for who may edit the endpoint.
    let reveal_webhook_url = permits(
        &caller_permissions(&request),
        webhooks_service_server::SERVICE_NAME,
        "UpdateWebhookEndpoint",
    );

    let reporting = c
        .store
        .get_reporting_currency_by_tenant_id(tenant_id)
        .await
        .map_err(|e| Status::internal(format!("Failed to resolve reporting currency: {e}")))?;

    let now = common_clock::now();
    let rejected_since = now - Duration::hours(REJECTED_EVENTS_WINDOW_HOURS);
    let usage_client = c.services.usage_clients();
    let (home, rejected) = tokio::join!(c.store.home_attention(tenant_id, now, &rows), async {
        if !rows.contains(AttentionRow::RejectedEvents) {
            return None;
        }
        // Home must render while metering is unreachable.
        let summary = usage_client
            .rejected_events_summary(&tenant_id, rejected_since)
            .await
            .unwrap_or_else(|e| {
                log::warn!("rejected events of tenant {tenant_id} unavailable for Home: {e:?}");
                RejectedEventsSummary::default()
            });
        Some(summary)
    });
    let home =
        home.map_err(|e| Status::internal(format!("Failed to fetch what needs attention: {e}")))?;

    Ok(Response::new(to_response(
        reporting.code.to_string(),
        home,
        rejected.as_ref(),
        &rows,
        reveal_webhook_url,
    )))
}

fn to_response(
    currency: String,
    home: HomeAttention,
    rejected: Option<&RejectedEventsSummary>,
    rows: &HomeRows<AttentionRow>,
    reveal_webhook_url: bool,
) -> grpc::HomeAttentionResponse {
    let HomeAttention {
        at_stake,
        failed_payments,
        overdue,
        blocked_drafts,
        failing_webhooks,
        quotes_awaiting_signature,
        trials_ending,
        cancelling,
    } = home;

    grpc::HomeAttentionResponse {
        currency,
        at_stake: at_stake.unwrap_or(0),
        failed_payments: failed_payments.map(|failed_payments| attention::FailedPayments {
            invoices: failed_payments.invoices,
            amount: failed_payments.amount,
            next_retry_at: failed_payments.next_retry_at.map(chrono_to_timestamp),
        }),
        overdue: overdue.map(|overdue| attention::Overdue {
            invoices: overdue.invoices,
            amount: overdue.amount,
            buckets: overdue
                .buckets
                .into_iter()
                .map(|bucket| attention::AgeBucket {
                    min_days: bucket.bound.min_days,
                    max_days: bucket.bound.max_days,
                    invoices: bucket.invoices,
                    amount: bucket.amount,
                })
                .collect(),
        }),
        blocked_drafts: blocked_drafts.map(|blocked_drafts| attention::BlockedDrafts {
            invoices: blocked_drafts.invoices,
            reasons: blocked_drafts
                .reasons
                .into_iter()
                .map(|(reason, invoices)| attention::BlockedReason {
                    reason: finalize_failure_reason_domain_to_server(reason) as i32,
                    invoices,
                })
                .collect(),
        }),
        rejected_events: rejected.map(rejected_events_to_server),
        failing_webhooks: failing_webhooks.map(|failing_webhooks| {
            let oldest = failing_webhooks.oldest;
            attention::FailingWebhooks {
                endpoints: failing_webhooks.endpoints,
                failing_since: oldest
                    .as_ref()
                    .and_then(|endpoint| endpoint.failing_since)
                    .map(chrono_to_timestamp),
                endpoint_id: oldest.as_ref().map(|endpoint| endpoint.id.as_proto()),
                endpoint_url: oldest.map(|endpoint| {
                    if reveal_webhook_url {
                        endpoint.url
                    } else {
                        secret_hint(&endpoint.url)
                    }
                }),
            }
        }),
        quotes_awaiting_signature: quotes_awaiting_signature.map(|quotes| {
            attention::QuotesAwaitingSignature {
                quotes: quotes.quotes,
                arr: quotes.arr,
                oldest_sent_at: quotes.oldest_sent_at.map(chrono_to_timestamp),
            }
        }),
        trials_ending: trials_ending.map(|trials_ending| attention::TrialsEnding {
            within_days: trials_ending.within_days,
            subscriptions: trials_ending.subscriptions,
            without_payment_method: trials_ending.without_payment_method,
        }),
        cancelling: cancelling.map(|cancelling| attention::Cancelling {
            subscriptions: cancelling.subscriptions,
            mrr: cancelling.mrr,
        }),
        withheld: rows
            .withheld()
            .into_iter()
            .map(|row| attention_row_to_server(row) as i32)
            .collect(),
    }
}

fn attention_row_to_server(row: AttentionRow) -> grpc::HomeAttentionRowKey {
    match row {
        AttentionRow::AtStake => grpc::HomeAttentionRowKey::AtStake,
        AttentionRow::FailedPayments => grpc::HomeAttentionRowKey::FailedPayments,
        AttentionRow::Overdue => grpc::HomeAttentionRowKey::Overdue,
        AttentionRow::BlockedDrafts => grpc::HomeAttentionRowKey::BlockedDrafts,
        AttentionRow::RejectedEvents => grpc::HomeAttentionRowKey::RejectedEvents,
        AttentionRow::FailingWebhooks => grpc::HomeAttentionRowKey::FailingWebhooks,
        AttentionRow::QuotesAwaitingSignature => grpc::HomeAttentionRowKey::QuotesAwaitingSignature,
        AttentionRow::TrialsEnding => grpc::HomeAttentionRowKey::TrialsEnding,
        AttentionRow::Cancelling => grpc::HomeAttentionRowKey::Cancelling,
    }
}

fn rejected_events_to_server(rejected: &RejectedEventsSummary) -> attention::RejectedEvents {
    let top = rejected.by_reason.first();
    attention::RejectedEvents {
        events: i64::try_from(rejected.total).unwrap_or(i64::MAX),
        top_reason: top.map(|(reason, _)| rejected_event_reason_to_server(*reason) as i32),
        top_reason_events: top.map_or(0, |(_, events)| i64::try_from(*events).unwrap_or(i64::MAX)),
    }
}

fn rejected_event_reason_to_server(reason: RejectedEventReason) -> grpc::RejectedEventReason {
    match reason {
        RejectedEventReason::UnknownCustomer => grpc::RejectedEventReason::UnknownCustomer,
        RejectedEventReason::InvalidTimestamp => grpc::RejectedEventReason::InvalidTimestamp,
        RejectedEventReason::InvalidEvent => grpc::RejectedEventReason::InvalidEvent,
        RejectedEventReason::Other => grpc::RejectedEventReason::Other,
    }
}
