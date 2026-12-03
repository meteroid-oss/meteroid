use chrono::{DateTime, Utc};
use common_domain::identifiers::validate_code;
use common_domain::ids::{BaseId, CustomerId, TenantId};
use metering_grpc::meteroid::metering::v1::event::CustomerId as ProtoCustomerId;
use metering_grpc::meteroid::metering::v1::{Event, IngestFailure};
use opentelemetry::KeyValue;
use std::collections::HashMap;
use std::sync::Arc;
use tonic::Status;

use crate::cache::CUSTOMER_ID_CACHE;
use crate::domain::RejectionReason;
use crate::ingest::clock::billing_offset;
use crate::ingest::domain::{EventKind, FailedEvent, RawEvent};
use crate::ingest::errors::IngestError;
use crate::ingest::rejections::RejectionCounter;
use crate::ingest::sinks::Sink;
use common_grpc::middleware::client::LayeredClientService;
use meteroid_grpc::meteroid::internal::v1::internal_service_client::InternalServiceClient;
use meteroid_grpc::meteroid::internal::v1::{
    ResolveCustomerAliasesRequest, ResolveCustomerAliasesResponse,
};

pub struct IngestResult {
    pub failures: Vec<IngestFailure>,
}

pub struct EventProcessor {
    pub internal_client: InternalServiceClient<LayeredClientService>,
    pub sink: Arc<dyn Sink + Send + Sync>,
    rejections: Arc<RejectionCounter>,
    test_clock: bool,
}

impl EventProcessor {
    pub fn new(
        internal_client: InternalServiceClient<LayeredClientService>,
        sink: Arc<dyn Sink + Send + Sync>,
        rejections: Arc<RejectionCounter>,
        test_clock: bool,
    ) -> Self {
        Self {
            internal_client,
            sink,
            rejections,
            test_clock,
        }
    }

    pub async fn billing_offset(&self) -> Result<chrono::Duration, Status> {
        billing_offset(&self.internal_client, self.test_clock).await
    }

    pub async fn process_events(
        &self,
        events: Vec<Event>,
        tenant_id: TenantId,
        allow_backfilling: bool,
        fail_on_error: bool,
        keep_last: bool,
    ) -> Result<IngestResult, Status> {
        if events.is_empty() {
            return Err(Status::invalid_argument("No events provided"));
        }

        if events.len() > 500 {
            return Err(Status::invalid_argument(format!(
                "Too many events provided: {}. Maximum is 500",
                events.len()
            )));
        }

        let events_count = events.len();

        tracing::info!(
            "Processing {} events for tenant {}",
            events_count,
            tenant_id
        );

        let mut failed_events = vec![];
        let mut resolved = vec![];

        let mut unresolved_by_alias: HashMap<String, Vec<(Event, DateTime<Utc>, usize)>> =
            HashMap::new();
        // An id naming no customer is kept as sent, as before ids were resolved.
        let mut id_fallbacks: HashMap<String, CustomerId> = HashMap::new();

        let ingested_at = Utc::now();
        let now = ingested_at + self.billing_offset().await?;
        let stamp = |event, customer_id, ts, position| {
            to_domain_event(
                event,
                customer_id,
                tenant_id,
                ts,
                ingested_at,
                position,
                keep_last,
            )
        };

        for (position, event) in events.into_iter().enumerate() {
            match validate_event(&event, &now, allow_backfilling) {
                Ok((id, ts)) => match id {
                    ProtoCustomerId::MeteroidCustomerId(id) => match CustomerId::from_proto(&id) {
                        // A `cus_…` may be another system's id the customer holds as its alias
                        // (a Stripe id): resolved like one, the id winning.
                        Ok(customer_id) if id.starts_with(CustomerId::PREFIX) => {
                            match CUSTOMER_ID_CACHE.get(&(tenant_id, id.clone())) {
                                Some(meteroid_id) => {
                                    resolved.push(stamp(event, meteroid_id, ts, position))
                                }
                                None => {
                                    id_fallbacks.insert(id.clone(), customer_id);
                                    unresolved_by_alias
                                        .entry(id)
                                        .or_default()
                                        .push((event, ts, position));
                                }
                            }
                        }
                        Ok(customer_id) => resolved.push(stamp(event, customer_id, ts, position)),
                        Err(e) => failed_events.push(FailedEvent {
                            event,
                            reason: e.to_string(),
                            kind: RejectionReason::UnknownCustomer,
                        }),
                    },
                    ProtoCustomerId::ExternalCustomerAlias(alias) => {
                        let from_cache = CUSTOMER_ID_CACHE.get(&(tenant_id, alias.clone()));
                        match from_cache {
                            Some(meteroid_id) => {
                                resolved.push(stamp(event, meteroid_id, ts, position))
                            }
                            None => {
                                unresolved_by_alias
                                    .entry(alias)
                                    .or_default()
                                    .push((event, ts, position));
                            }
                        }
                    }
                },
                Err((kind, reason)) => {
                    failed_events.push(FailedEvent {
                        event,
                        reason,
                        kind,
                    });
                }
            }
        }

        if fail_on_error && !failed_events.is_empty() {
            return Ok(IngestResult {
                failures: self.reject(tenant_id, now, failed_events),
            });
        }

        if !unresolved_by_alias.is_empty() {
            let unresolved_aliases: Vec<String> = unresolved_by_alias.keys().cloned().collect();

            tracing::info!(
                "Resolving {} customer aliases for {} unresolved events",
                unresolved_aliases.len(),
                unresolved_by_alias.values().map(Vec::len).sum::<usize>()
            );

            let res = match self
                .internal_client
                .clone()
                .resolve_customer_aliases(ResolveCustomerAliasesRequest {
                    tenant_id: tenant_id.as_proto(),
                    aliases: unresolved_aliases.clone(),
                })
                .await
            {
                Ok(res) => res.into_inner(),
                // Ids are kept as sent rather than refused while they cannot be resolved.
                Err(e)
                    if unresolved_aliases
                        .iter()
                        .all(|raw| id_fallbacks.contains_key(raw)) =>
                {
                    tracing::warn!("Unable to resolve customer ids, kept as sent: {e}");
                    ResolveCustomerAliasesResponse {
                        customers: vec![],
                        unresolved_aliases,
                    }
                }
                Err(e) => {
                    return Err(Status::internal("Unable to resolve external ids")
                        .set_source(Arc::new(e))
                        .clone());
                }
            };

            for unresolved_alias in res.unresolved_aliases {
                if let Some(events_for_alias) = unresolved_by_alias.remove(&unresolved_alias) {
                    if let Some(customer_id) = id_fallbacks.get(&unresolved_alias) {
                        for (event, ts, position) in events_for_alias {
                            resolved.push(stamp(event, *customer_id, ts, position));
                        }
                        continue;
                    }
                    for (event, _, _) in events_for_alias {
                        failed_events.push(FailedEvent {
                            event,
                            reason: format!("Unable to resolve customer alias: {unresolved_alias}"),
                            kind: RejectionReason::UnknownCustomer,
                        });
                    }
                }
            }

            for customer in res.customers {
                let customer_id = CustomerId::from_proto(customer.local_id.clone())?;

                CUSTOMER_ID_CACHE.insert((tenant_id, customer.alias.clone()), customer_id);

                if let Some(events_for_alias) = unresolved_by_alias.remove(&customer.alias) {
                    tracing::debug!(
                        "Resolved alias {} to customer {}, processing {} events",
                        customer.alias,
                        customer_id,
                        events_for_alias.len()
                    );

                    for (event, ts, position) in events_for_alias {
                        resolved.push(stamp(event, customer_id, ts, position));
                    }
                }
            }

            // Defensive: aliases neither resolved nor reported as unresolved (shouldn't happen).
            for (alias, events_for_alias) in unresolved_by_alias {
                tracing::warn!(
                    "Alias {} was not in resolved or unresolved lists, marking {} events as failed",
                    alias,
                    events_for_alias.len()
                );
                for (event, _, _) in events_for_alias {
                    failed_events.push(FailedEvent {
                        event,
                        reason: format!("Customer alias not found in resolution response: {alias}"),
                        kind: RejectionReason::UnknownCustomer,
                    });
                }
            }

            if fail_on_error && !failed_events.is_empty() {
                return Ok(IngestResult {
                    failures: self.reject(tenant_id, now, failed_events),
                });
            }
        }

        // Alias lookups put events out of order; Kafka order is what the consumer's first-wins uses.
        resolved.sort_by_key(|event| event.ingested_at);

        let default_attributes = &[KeyValue::new("tenant_id", tenant_id.as_proto())];

        tracing::info!(
            "Sending {} resolved events to sink (originally {} events, {} failed validation)",
            resolved.len(),
            events_count,
            failed_events.len()
        );

        let sink_result = self
            .sink
            .send(resolved, default_attributes)
            .await
            .map_err(|e| {
                Status::internal("Unable to send events")
                    .set_source(Arc::new(e))
                    .clone()
            })?;

        let mut failures = self.reject(tenant_id, now, failed_events);
        let sink_failures = sink_result.len();
        self.rejections.record(
            tenant_id,
            now,
            sink_result.iter().map(|rec| sink_rejection(&rec.error)),
        );
        failures.extend(sink_result.into_iter().map(|rec| IngestFailure {
            event_id: rec.event.id,
            reason: rec.error.to_string(),
        }));

        if sink_failures > 0 {
            tracing::error!("{sink_failures} event(s) failed to reach the sink");
        }

        Ok(IngestResult { failures })
    }

    /// Queues an amend or a void, keyed like the event so it applies in order with its copies.
    pub async fn enqueue_change(&self, change: RawEvent) -> Result<(), Status> {
        let attributes = &[KeyValue::new("tenant_id", change.tenant_id.as_proto())];
        let failed = self
            .sink
            .send(vec![change], attributes)
            .await
            .map_err(|e| {
                Status::internal("Unable to send the change")
                    .set_source(Arc::new(e))
                    .clone()
            })?;
        match failed.into_iter().next() {
            Some(record) => Err(Status::unavailable(format!(
                "Unable to send the change: {}",
                record.error
            ))),
            None => Ok(()),
        }
    }

    /// Counts the refused events, then reports them to the caller.
    fn reject(
        &self,
        tenant_id: TenantId,
        now: DateTime<Utc>,
        events: Vec<FailedEvent>,
    ) -> Vec<IngestFailure> {
        self.rejections
            .record(tenant_id, now, events.iter().map(|e| e.kind));
        events
            .into_iter()
            .map(|e| IngestFailure {
                event_id: e.event.id,
                reason: e.reason,
            })
            .collect()
    }
}

fn sink_rejection(error: &IngestError) -> RejectionReason {
    match error {
        IngestError::EventTooBig => RejectionReason::InvalidEvent,
        IngestError::RetryableSinkError | IngestError::NonRetryableSinkError => {
            RejectionReason::Other
        }
    }
}

/// `ingested_at` is the wall clock plus the event's position in the request, so copies sent in one
/// request never tie and "first" and "last" stay well defined.
fn to_domain_event(
    event: Event,
    customer_id: CustomerId,
    tenant_id: TenantId,
    ts: DateTime<Utc>,
    ingested_at: DateTime<Utc>,
    position: usize,
    keep_last: bool,
) -> RawEvent {
    RawEvent {
        id: event.id,
        code: event.code,
        customer_id,
        tenant_id,
        timestamp: ts.naive_utc(),
        ingested_at: (ingested_at + chrono::Duration::nanoseconds(position as i64)).naive_utc(),
        properties: event.properties,
        keep_last,
        kind: EventKind::Event,
    }
}

/// How far back a backfilled event may be dated.
///
/// Raw events are partitioned by month, and ClickHouse rejects an insert that touches more than
/// 100 partitions. A consumer batch mixes every tenant's events, so the window has to stay well
/// under that for one tenant's old events not to fail everyone's batch.
const MAX_BACKFILL_AGE: chrono::Months = chrono::Months::new(13);

pub fn validate_event(
    event: &Event,
    now: &DateTime<Utc>,
    allow_backfill: bool,
) -> Result<(ProtoCustomerId, DateTime<Utc>), (RejectionReason, String)> {
    validate_code(&event.code).map_err(|e| (RejectionReason::InvalidEvent, e.to_string()))?;

    let customer = event.customer_id.as_ref().ok_or_else(|| {
        (
            RejectionReason::InvalidEvent,
            "No customer provided".to_string(),
        )
    })?;

    let ts = if event.timestamp.is_empty() {
        *now
    } else {
        validate_timestamp(&event.timestamp, now, allow_backfill)
            .map_err(|e| (RejectionReason::InvalidTimestamp, e))?
    };

    Ok((customer.clone(), ts))
}

pub fn validate_timestamp(
    timestamp: &str,
    now: &DateTime<Utc>,
    allow_backfill: bool,
) -> Result<DateTime<Utc>, String> {
    let ts = DateTime::parse_from_rfc3339(timestamp)
        .map_err(|e| format!("Invalid timestamp format: {e}"))?
        .to_utc();
    let diff = ts - *now;

    if diff > chrono::Duration::hours(1) {
        return Err(format!("Timestamp is too far in the future : {diff}"));
    }

    let oldest_allowed = if allow_backfill {
        *now - MAX_BACKFILL_AGE
    } else {
        *now - chrono::Duration::days(1)
    };
    if ts < oldest_allowed {
        return Err(format!("Timestamp is too far in the past : {diff}"));
    }

    Ok(ts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::errors::IngestError;
    use crate::ingest::sinks::FailedRecord;
    use common_config::auth::InternalAuthConfig;
    use common_grpc::middleware::client::build_layered_client_service;
    use meteroid_grpc::meteroid::internal::v1::internal_service_server::{
        InternalService, InternalServiceServer,
    };
    use meteroid_grpc::meteroid::internal::v1::{
        GetBillingClockRequest, GetBillingClockResponse, ListBillableMetricsRequest,
        ListBillableMetricsResponse, ReportApiKeyUsageRequest, ReportApiKeyUsageResponse,
        ResolveApiKeyRequest, ResolveApiKeyResponse, ResolveCustomerAliasesResponse, ResolvedId,
    };
    use tokio::sync::Mutex;
    use tonic::transport::Endpoint;
    use tonic::transport::server::TcpIncoming;
    use uuid::Uuid;

    const STRIPE_ID: &str = "cus_NffrFeUfNV2Hib";
    const AHEAD_OF_THE_WALL_CLOCK: chrono::Duration = chrono::Duration::days(90);

    struct AliasResolver;

    #[tonic::async_trait]
    impl InternalService for AliasResolver {
        async fn resolve_customer_aliases(
            &self,
            request: tonic::Request<ResolveCustomerAliasesRequest>,
        ) -> Result<tonic::Response<ResolveCustomerAliasesResponse>, Status> {
            // Every alias is customer 7's, and so is a Stripe id; no `cus_` id is a customer's.
            let (ids, aliases): (Vec<String>, Vec<String>) = request
                .into_inner()
                .aliases
                .into_iter()
                .partition(|raw| raw.starts_with("cus_") && raw != STRIPE_ID);
            let customers = aliases
                .into_iter()
                .map(|alias| ResolvedId {
                    alias,
                    local_id: CustomerId::from(Uuid::from_u128(7)).as_proto(),
                })
                .collect();
            Ok(tonic::Response::new(ResolveCustomerAliasesResponse {
                customers,
                unresolved_aliases: ids,
            }))
        }

        async fn resolve_api_key(
            &self,
            _: tonic::Request<ResolveApiKeyRequest>,
        ) -> Result<tonic::Response<ResolveApiKeyResponse>, Status> {
            Err(Status::unimplemented("unused"))
        }

        async fn report_api_key_usage(
            &self,
            _: tonic::Request<ReportApiKeyUsageRequest>,
        ) -> Result<tonic::Response<ReportApiKeyUsageResponse>, Status> {
            Err(Status::unimplemented("unused"))
        }

        async fn list_billable_metrics(
            &self,
            _: tonic::Request<ListBillableMetricsRequest>,
        ) -> Result<tonic::Response<ListBillableMetricsResponse>, Status> {
            Err(Status::unimplemented("unused"))
        }

        async fn get_billing_clock(
            &self,
            _: tonic::Request<GetBillingClockRequest>,
        ) -> Result<tonic::Response<GetBillingClockResponse>, Status> {
            Ok(tonic::Response::new(GetBillingClockResponse {
                offset_micros: AHEAD_OF_THE_WALL_CLOCK.num_microseconds().unwrap(),
            }))
        }
    }

    #[derive(Default)]
    struct CapturingSink(Mutex<Vec<RawEvent>>);

    #[tonic::async_trait]
    impl Sink for CapturingSink {
        async fn send(
            &self,
            events: Vec<RawEvent>,
            _: &[KeyValue],
        ) -> Result<Vec<FailedRecord>, IngestError> {
            self.0.lock().await.extend(events);
            Ok(vec![])
        }
    }

    fn internal_client() -> InternalServiceClient<LayeredClientService> {
        let incoming = TcpIncoming::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = incoming.local_addr().unwrap();
        tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(InternalServiceServer::new(AliasResolver))
                .serve_with_incoming(incoming),
        );
        let channel = Endpoint::from_shared(format!("http://{addr}"))
            .unwrap()
            .connect_lazy();
        InternalServiceClient::new(build_layered_client_service(
            channel,
            &InternalAuthConfig {
                hmac_secret: "secret".to_string().into(),
            },
        ))
    }

    fn event(id: &str, customer: ProtoCustomerId) -> Event {
        Event {
            id: id.to_string(),
            code: "calls".to_string(),
            customer_id: Some(customer),
            timestamp: String::new(),
            properties: HashMap::new(),
        }
    }

    fn event_at(timestamp: DateTime<Utc>) -> Event {
        let customer =
            ProtoCustomerId::MeteroidCustomerId(CustomerId::from(Uuid::from_u128(8)).as_proto());
        Event {
            timestamp: timestamp.to_rfc3339(),
            ..event("0", customer)
        }
    }

    #[test]
    fn a_backfilled_event_is_accepted_up_to_the_backfill_age() {
        let now = Utc::now();
        let inside = now - MAX_BACKFILL_AGE + chrono::Duration::minutes(1);

        assert!(validate_event(&event_at(inside), &now, true).is_ok());
        assert!(validate_event(&event_at(inside), &now, false).is_err());
    }

    #[test]
    fn a_backfilled_event_older_than_the_backfill_age_is_rejected() {
        let now = Utc::now();
        let outside = now - MAX_BACKFILL_AGE - chrono::Duration::minutes(1);

        assert!(validate_event(&event_at(outside), &now, true).is_err());
    }

    #[test]
    fn a_timestamp_clickhouse_cannot_store_is_rejected() {
        let now = Utc::now();
        let year_one = Event {
            timestamp: "0001-01-01T00:00:00Z".to_string(),
            ..event_at(now)
        };

        assert!(validate_event(&year_one, &now, true).is_err());
    }

    #[test]
    fn the_backfill_window_stays_under_the_clickhouse_partition_limit() {
        let now = Utc::now();
        let oldest = now - MAX_BACKFILL_AGE;
        let newest = now + chrono::Duration::hours(1);
        let months = |t: DateTime<Utc>| {
            use chrono::Datelike;
            t.year() * 12 + t.month() as i32
        };

        assert!(months(newest) - months(oldest) + 1 < 100);
    }

    #[tokio::test]
    async fn events_reach_the_sink_in_request_order_across_alias_resolution() {
        let sink = Arc::new(CapturingSink::default());
        let processor = EventProcessor::new(internal_client(), sink.clone(), Arc::default(), false);
        let direct =
            || ProtoCustomerId::MeteroidCustomerId(CustomerId::from(Uuid::from_u128(8)).as_proto());
        let alias = || ProtoCustomerId::ExternalCustomerAlias(Uuid::now_v7().to_string());

        let events = vec![
            event("0", alias()),
            event("1", direct()),
            event("2", alias()),
            event("3", direct()),
        ];
        let result = processor
            .process_events(
                events,
                TenantId::from(Uuid::from_u128(1)),
                false,
                true,
                true,
            )
            .await
            .unwrap();
        assert!(result.failures.is_empty());

        let sent = sink.0.lock().await;
        let sent_order: Vec<&str> = sent.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(sent_order, ["0", "1", "2", "3"]);
        assert!(sent.iter().all(|e| e.keep_last));

        let start = sent[0].ingested_at;
        for (position, event) in sent.iter().enumerate() {
            assert_eq!(
                event.ingested_at - start,
                chrono::Duration::nanoseconds(position as i64)
            );
        }
    }

    #[tokio::test]
    async fn a_stripe_id_held_as_an_alias_names_its_customer_and_an_unknown_id_is_kept() {
        let sink = Arc::new(CapturingSink::default());
        let processor = EventProcessor::new(internal_client(), sink.clone(), Arc::default(), false);
        let unknown = CustomerId::from(Uuid::from_u128(8));
        let events = vec![
            event(
                "stripe",
                ProtoCustomerId::MeteroidCustomerId(STRIPE_ID.to_string()),
            ),
            event(
                "id",
                ProtoCustomerId::MeteroidCustomerId(unknown.as_proto()),
            ),
        ];
        let result = processor
            .process_events(
                events,
                TenantId::from(Uuid::from_u128(2)),
                false,
                true,
                false,
            )
            .await
            .unwrap();
        assert!(result.failures.is_empty());

        let sent = sink.0.lock().await;
        let customers: Vec<(&str, CustomerId)> = sent
            .iter()
            .map(|e| (e.id.as_str(), e.customer_id))
            .collect();
        assert_eq!(
            customers,
            [
                ("stripe", CustomerId::from(Uuid::from_u128(7))),
                ("id", unknown)
            ]
        );
    }

    #[tokio::test]
    async fn refused_events_are_counted_by_reason() {
        let sink = Arc::new(CapturingSink::default());
        let rejections = Arc::new(RejectionCounter::default());
        let processor =
            EventProcessor::new(internal_client(), sink.clone(), rejections.clone(), false);
        let tenant_id = TenantId::from(Uuid::from_u128(3));
        let direct =
            || ProtoCustomerId::MeteroidCustomerId(CustomerId::from(Uuid::from_u128(8)).as_proto());
        let events = vec![
            event("ok", direct()),
            Event {
                code: String::new(),
                ..event("no-code", direct())
            },
            Event {
                timestamp: "yesterday".to_string(),
                ..event("bad-timestamp", direct())
            },
            event(
                "bad-id",
                ProtoCustomerId::MeteroidCustomerId("not-an-id".to_string()),
            ),
        ];

        let result = processor
            .process_events(events, tenant_id, false, false, false)
            .await
            .unwrap();
        assert_eq!(result.failures.len(), 3);
        assert_eq!(sink.0.lock().await.len(), 1);

        let mut counted: Vec<(RejectionReason, u64)> = rejections
            .take()
            .into_iter()
            .map(|((tenant, _, reason), count)| {
                assert_eq!(tenant, tenant_id);
                (reason, count)
            })
            .collect();
        counted.sort();
        assert_eq!(
            counted,
            [
                (RejectionReason::UnknownCustomer, 1),
                (RejectionReason::InvalidTimestamp, 1),
                (RejectionReason::InvalidEvent, 1),
            ]
        );
    }

    #[tokio::test]
    async fn on_a_test_clock_events_are_dated_in_billing_time_and_stamped_in_wall_time() {
        let direct =
            || ProtoCustomerId::MeteroidCustomerId(CustomerId::from(Uuid::from_u128(8)).as_proto());
        let billing_now = Utc::now() + AHEAD_OF_THE_WALL_CLOCK;
        let events = || {
            vec![
                Event {
                    timestamp: billing_now.to_rfc3339(),
                    ..event("dated", direct())
                },
                event("undated", direct()),
            ]
        };
        let tenant_id = TenantId::from(Uuid::from_u128(4));

        let on_the_wall_clock = EventProcessor::new(
            internal_client(),
            Arc::new(CapturingSink::default()),
            Arc::default(),
            false,
        );
        let result = on_the_wall_clock
            .process_events(events(), tenant_id, false, false, false)
            .await
            .unwrap();
        assert_eq!(result.failures.len(), 1, "dated ahead of the wall clock");

        let sink = Arc::new(CapturingSink::default());
        let on_a_test_clock =
            EventProcessor::new(internal_client(), sink.clone(), Arc::default(), true);
        let result = on_a_test_clock
            .process_events(events(), tenant_id, false, true, false)
            .await
            .unwrap();
        assert!(result.failures.is_empty());

        let sent = sink.0.lock().await;
        let undated = sent.iter().find(|e| e.id == "undated").unwrap();
        assert!((undated.timestamp - billing_now.naive_utc()).abs() < chrono::Duration::minutes(1));
        assert!(
            sent.iter()
                .all(|e| Utc::now().naive_utc() - e.ingested_at < chrono::Duration::minutes(1))
        );
    }
}
