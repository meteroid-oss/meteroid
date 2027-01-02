//! Metering doubles for the ingestion endpoints: what a batch hands metering, as metering takes
//! it.
use crate::helpers::rest_v2::{Fixture, fixture_with_usage};
use common_domain::ids::{CustomerId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use metering_grpc::meteroid::metering::v1::event::CustomerId as EventCustomer;
use meteroid::module::Modules;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::{BillableMetric, UsagePeriod};
use meteroid_store::clients::usage::{
    EventSearchOptions, EventSearchResult, IngestEventsFailure, IngestEventsRequest,
    IngestEventsResult, MockUsageClient, UsageClient, UsageData, WindowedUsageData,
};
use rust_decimal::Decimal;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Metering that takes every event but those whose id starts with `bad`, reported one by one; as
/// metering does, a batch with one is taken whole or not at all (`fail_on_error`), its failures
/// answered either way. An event whose id starts with `late` finds metering not answering in time.
pub struct Ingesting {
    pub inner: MockUsageClient,
    pub ingested: Mutex<Vec<String>>,
    /// Each ingested event's customer as metering is handed it: `id:<id>` or `alias:<alias>`.
    pub customers: Mutex<Vec<String>>,
    /// Each ingested event's properties as metering is handed them.
    pub properties: Mutex<Vec<HashMap<String, String>>>,
}

#[async_trait::async_trait]
impl UsageClient for Ingesting {
    async fn fetch_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.inner
            .fetch_usage(tenant_id, customer_id, metric, period)
            .await
    }

    async fn fetch_usage_grouped_by(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        group_by: &str,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.inner
            .fetch_usage_grouped_by(tenant_id, customer_id, metric, group_by, period)
            .await
    }

    async fn fetch_total_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<Decimal> {
        self.inner
            .fetch_total_usage(tenant_id, customer_id, metric, period)
            .await
    }

    async fn fetch_windowed_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
        timezone_history: &TimezoneHistory,
    ) -> StoreResult<WindowedUsageData> {
        self.inner
            .fetch_windowed_usage(tenant_id, customer_id, metric, period, timezone_history)
            .await
    }

    async fn fetch_usage_summary(
        &self,
        tenant_id: &TenantId,
        customer_id: Option<&CustomerId>,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.inner
            .fetch_usage_summary(tenant_id, customer_id, metric, period)
            .await
    }

    async fn search_events(
        &self,
        tenant_id: &TenantId,
        options: EventSearchOptions,
    ) -> StoreResult<EventSearchResult> {
        self.inner.search_events(tenant_id, options).await
    }

    async fn ingest_events(
        &self,
        _tenant_id: &TenantId,
        request: IngestEventsRequest,
    ) -> StoreResult<IngestEventsResult> {
        if request
            .events
            .iter()
            .any(|event| event.id.starts_with("late"))
        {
            // What the metering client reports when its deadline passes.
            return Err(error_stack::Report::new(tonic::Status::deadline_exceeded(
                "ingest_events timed out",
            ))
            .change_context(StoreError::MeteringServiceError));
        }
        let (refused, taken): (Vec<_>, Vec<_>) = request
            .events
            .into_iter()
            .partition(|event| event.id.starts_with("bad"));
        let failures: Vec<IngestEventsFailure> = refused
            .into_iter()
            .map(|event| IngestEventsFailure {
                event_id: event.id,
                reason: "refused".to_owned(),
            })
            .collect();
        if request.fail_on_error && !failures.is_empty() {
            return Ok(IngestEventsResult { failures });
        }
        self.customers
            .lock()
            .unwrap()
            .extend(taken.iter().map(|event| match &event.customer_id {
                Some(EventCustomer::MeteroidCustomerId(id)) => format!("id:{id}"),
                Some(EventCustomer::ExternalCustomerAlias(alias)) => format!("alias:{alias}"),
                None => "none".to_owned(),
            }));
        self.properties
            .lock()
            .unwrap()
            .extend(taken.iter().map(|event| event.properties.clone()));
        self.ingested
            .lock()
            .unwrap()
            .extend(taken.into_iter().map(|event| event.id));
        Ok(IngestEventsResult { failures })
    }
}

impl Ingesting {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: MockUsageClient::noop(),
            ingested: Mutex::new(Vec::new()),
            customers: Mutex::new(Vec::new()),
            properties: Mutex::new(Vec::new()),
        })
    }

    /// A REST v2 fixture whose metering is `self`, serving the edition `modules`.
    pub async fn fixture(self: &Arc<Self>, modules: Modules) -> Fixture {
        fixture_with_usage(self.clone(), modules).await
    }
}
