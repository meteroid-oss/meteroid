//! Metering read before a transaction takes its row locks. A pass is served the reads made before
//! it and records the others (answered empty); one that recorded a read never commits: the reads run
//! unlocked and the next pass, re-reading every row under its locks, is served them by exact query.
//! The last pass, or the one after a read failed, fails the reads it is not served, so the work
//! handles them where it handles a failing metering read.

use crate::services::Services;
use crate::services::clients::usage::{
    EventSearchOptions, EventSearchResult, IngestEventsRequest, IngestEventsResult, UsageClient,
    UsageData, WindowedUsageData,
};
use crate::store::PgConn;
use chrono::{DateTime, NaiveDateTime, Utc};
use common_domain::ids::{BillableMetricId, CustomerId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::{BillableMetric, UsagePeriod, UsageScope};
use rust_decimal::Decimal;
use scoped_futures::{ScopedBoxFuture, ScopedFutureExt};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The passes a transaction reading metering took, by its call site: work whose usage is planned
/// before the transaction takes one.
static USAGE_PASSES: std::sync::LazyLock<opentelemetry::metrics::Counter<u64>> =
    std::sync::LazyLock::new(|| {
        common_logging::GLOBAL_METER
            .u64_counter("billing_usage_passes")
            .with_description("Transactions reading metering, by call site and passes taken")
            .build()
    });

fn record_passes(entry: &std::panic::Location<'static>, passes: usize) {
    USAGE_PASSES.add(
        1,
        &[
            common_logging::KeyValue::new("entry", format!("{}:{}", entry.file(), entry.line())),
            common_logging::KeyValue::new("passes", passes as i64),
        ],
    );
}

/// Passes before giving up on work that keeps asking for metering it has not read.
const MAX_USAGE_PASSES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct UsageRead {
    tenant_id: TenantId,
    customer_id: CustomerId,
    metric_id: BillableMetricId,
    metric_updated_at: Option<NaiveDateTime>,
    scope: UsageScope,
    period: UsagePeriod,
    group_by: Option<String>,
}

impl UsageRead {
    fn of(
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: &UsagePeriod,
        group_by: Option<&str>,
    ) -> Self {
        Self {
            tenant_id: *tenant_id,
            customer_id: *customer_id,
            metric_id: metric.id,
            metric_updated_at: metric.updated_at,
            scope: metric.usage_scope.clone(),
            period: period.clone(),
            group_by: group_by.map(str::to_owned),
        }
    }
}

enum Missed {
    Usage(UsageRead, Box<BillableMetric>),
    Events(TenantId, EventSearchOptions),
}

/// The metering reads made so far, by query.
#[derive(Default, Clone)]
pub(crate) struct UsageReads {
    /// Each with when metering answered it.
    usage: HashMap<UsageRead, (UsageData, DateTime<Utc>)>,
    events: Vec<(TenantId, EventSearchOptions, EventSearchResult)>,
}

impl UsageReads {
    async fn read(&mut self, client: &dyn UsageClient, missed: Vec<Missed>) -> StoreResult<()> {
        for missed in missed {
            match missed {
                Missed::Usage(read, metric) => {
                    if self.usage.contains_key(&read) {
                        continue;
                    }
                    let data = match &read.group_by {
                        None => {
                            client
                                .fetch_usage(
                                    &read.tenant_id,
                                    &read.customer_id,
                                    &metric,
                                    read.period.clone(),
                                )
                                .await?
                        }
                        Some(group_by) => {
                            client
                                .fetch_usage_grouped_by(
                                    &read.tenant_id,
                                    &read.customer_id,
                                    &metric,
                                    group_by,
                                    read.period.clone(),
                                )
                                .await?
                        }
                    };
                    self.usage.insert(read, (data, common_clock::now()));
                }
                Missed::Events(tenant_id, mut options) => {
                    // An annex pages through the events: the pages after the one missed are read
                    // with it, else each pass would discover one more page.
                    while self.events_of(&tenant_id, &options).is_none() {
                        let found = client.search_events(&tenant_id, options.clone()).await?;
                        let last = options.limit == 0
                            || (found.events.len() as u32) < options.limit
                            || options.offset.saturating_add(options.limit)
                                >= crate::services::annexes::MAX_EVENTS;
                        self.events.push((tenant_id, options.clone(), found));
                        if last {
                            break;
                        }
                        options.offset = options.offset.saturating_add(options.limit);
                    }
                }
            }
        }
        Ok(())
    }

    fn events_of(
        &self,
        tenant_id: &TenantId,
        options: &EventSearchOptions,
    ) -> Option<&EventSearchResult> {
        self.events
            .iter()
            .find(|(tenant, read, _)| tenant == tenant_id && read == options)
            .map(|(_, _, found)| found)
    }
}

/// What a pass answers for a read it was not served.
enum Unserved {
    Record,
    /// The first unserved read gets the failure that ended the reads, if any.
    Fail(Mutex<Option<Report<StoreError>>>),
}

/// Serves the reads made before a pass; records the others, answering them empty, or fails them.
pub(crate) struct ServedUsage {
    reads: UsageReads,
    unserved: Unserved,
    missed: Mutex<Vec<Missed>>,
}

impl ServedUsage {
    fn new(reads: UsageReads, unserved: Unserved) -> Self {
        Self {
            reads,
            unserved,
            missed: Mutex::default(),
        }
    }

    fn record(&self, missed: Missed) -> StoreResult<()> {
        let failure = match &self.unserved {
            Unserved::Record => {
                self.missed
                    .lock()
                    .map_err(|_| Report::new(StoreError::InvoiceComputationError))?
                    .push(missed);
                return Ok(());
            }
            Unserved::Fail(failure) => failure.lock().ok().and_then(|mut failure| failure.take()),
        };
        Err(failure.unwrap_or_else(|| {
            Report::new(StoreError::InvoiceComputationError)
                .attach("work under row locks kept reading metering it had not read")
        }))
    }

    fn serve(&self, read: UsageRead, metric: &BillableMetric) -> StoreResult<UsageData> {
        if let Some((data, _)) = self.reads.usage.get(&read) {
            return Ok(data.clone());
        }
        let period = read.period.clone();
        self.record(Missed::Usage(read, Box::new(metric.clone())))?;
        Ok(UsageData {
            data: Vec::new(),
            period,
        })
    }

    /// When metering answered the `fetch_usage` this serves for these arguments.
    pub(crate) fn read_at(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: &UsagePeriod,
    ) -> Option<DateTime<Utc>> {
        self.reads
            .usage
            .get(&UsageRead::of(tenant_id, customer_id, metric, period, None))
            .map(|(_, at)| *at)
    }

    fn take_missed(&self) -> StoreResult<Vec<Missed>> {
        self.missed
            .lock()
            .map(|mut missed| std::mem::take(&mut *missed))
            .map_err(|_| Report::new(StoreError::InvoiceComputationError))
    }

    /// Fails when the pass read metering not read before it: what it computed must not commit.
    pub(crate) fn ensure_served(&self) -> StoreResult<()> {
        let missed = self
            .missed
            .lock()
            .map_err(|_| Report::new(StoreError::InvoiceComputationError))?
            .len();
        if missed == 0 {
            Ok(())
        } else {
            Err(Report::new(StoreError::InvoiceComputationError)
                .attach(format!("{missed} metering reads this pass was not served")))
        }
    }
}

fn unserved() -> Report<StoreError> {
    Report::new(StoreError::InvoiceComputationError)
        .attach("work under row locks reads metering only as usage totals or events")
}

#[async_trait::async_trait]
impl UsageClient for ServedUsage {
    async fn fetch_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.serve(
            UsageRead::of(tenant_id, customer_id, metric, &period, None),
            metric,
        )
    }

    async fn fetch_usage_grouped_by(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        group_by: &str,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.serve(
            UsageRead::of(tenant_id, customer_id, metric, &period, Some(group_by)),
            metric,
        )
    }

    async fn fetch_total_usage(
        &self,
        _tenant_id: &TenantId,
        _customer_id: &CustomerId,
        _metric: &BillableMetric,
        _period: UsagePeriod,
    ) -> StoreResult<Decimal> {
        Err(unserved())
    }

    async fn fetch_windowed_usage(
        &self,
        _tenant_id: &TenantId,
        _customer_id: &CustomerId,
        _metric: &BillableMetric,
        _period: UsagePeriod,
        _timezone_history: &TimezoneHistory,
    ) -> StoreResult<WindowedUsageData> {
        Err(unserved())
    }

    async fn fetch_usage_summary(
        &self,
        _tenant_id: &TenantId,
        _customer_id: Option<&CustomerId>,
        _metric: &BillableMetric,
        _period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        Err(unserved())
    }

    async fn search_events(
        &self,
        tenant_id: &TenantId,
        options: EventSearchOptions,
    ) -> StoreResult<EventSearchResult> {
        if let Some(found) = self.reads.events_of(tenant_id, &options) {
            return Ok(found.clone());
        }
        self.record(Missed::Events(*tenant_id, options))?;
        Ok(EventSearchResult { events: Vec::new() })
    }

    async fn ingest_events(
        &self,
        _tenant_id: &TenantId,
        _request: IngestEventsRequest,
    ) -> StoreResult<IngestEventsResult> {
        Err(unserved())
    }
}

/// Reads metering on `inner` and keeps what it read, for later work under locks to be served the
/// same (see [`Services::served_only`]).
pub(crate) struct RecordingUsage {
    inner: Arc<dyn UsageClient>,
    reads: Mutex<UsageReads>,
}

impl RecordingUsage {
    pub(crate) fn new(inner: Arc<dyn UsageClient>) -> Self {
        Self {
            inner,
            reads: Mutex::default(),
        }
    }

    /// What it read so far.
    pub(crate) fn reads(&self) -> StoreResult<UsageReads> {
        Ok(self.kept()?.clone())
    }

    fn kept(&self) -> StoreResult<std::sync::MutexGuard<'_, UsageReads>> {
        self.reads
            .lock()
            .map_err(|_| Report::new(StoreError::InvoiceComputationError))
    }
}

#[async_trait::async_trait]
impl UsageClient for RecordingUsage {
    async fn fetch_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        let read = UsageRead::of(tenant_id, customer_id, metric, &period, None);
        let data = self
            .inner
            .fetch_usage(tenant_id, customer_id, metric, period)
            .await?;
        self.kept()?
            .usage
            .insert(read, (data.clone(), common_clock::now()));
        Ok(data)
    }

    async fn fetch_usage_grouped_by(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        group_by: &str,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        let read = UsageRead::of(tenant_id, customer_id, metric, &period, Some(group_by));
        let data = self
            .inner
            .fetch_usage_grouped_by(tenant_id, customer_id, metric, group_by, period)
            .await?;
        self.kept()?
            .usage
            .insert(read, (data.clone(), common_clock::now()));
        Ok(data)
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
        let found = self.inner.search_events(tenant_id, options.clone()).await?;
        self.kept()?
            .events
            .push((*tenant_id, options, found.clone()));
        Ok(found)
    }

    async fn ingest_events(
        &self,
        tenant_id: &TenantId,
        request: IngestEventsRequest,
    ) -> StoreResult<IngestEventsResult> {
        self.inner.ingest_events(tenant_id, request).await
    }
}

/// The passes of work under row locks: each is served the metering the previous ones missed.
#[derive(Default)]
pub(crate) struct UsagePasses {
    reads: UsageReads,
    passes: usize,
    failure: Option<Report<StoreError>>,
    failing: bool,
}

impl UsagePasses {
    /// The usage the next pass reads: the last of [`MAX_USAGE_PASSES`], or the one after a read
    /// failed, fails the reads it is not served instead of recording them.
    pub(crate) fn next_pass(&mut self) -> StoreResult<Arc<ServedUsage>> {
        if self.failing {
            return Err(Report::new(StoreError::InvoiceComputationError)
                .attach("a failing pass of work under row locks recorded a metering read"));
        }
        self.passes += 1;
        self.failing = self.failure.is_some() || self.passes == MAX_USAGE_PASSES;
        let unserved = if self.failing {
            Unserved::Fail(Mutex::new(self.failure.take()))
        } else {
            Unserved::Record
        };
        Ok(Arc::new(ServedUsage::new(self.reads.clone(), unserved)))
    }

    /// True when the pass read only served metering; otherwise reads, on `client`, what it missed.
    /// A read failing is kept for the next pass, which fails on it.
    pub(crate) async fn served(
        &mut self,
        client: &dyn UsageClient,
        usage: &ServedUsage,
    ) -> StoreResult<bool> {
        let missed = usage.take_missed()?;
        if missed.is_empty() {
            return Ok(true);
        }
        if let Err(failure) = self.reads.read(client, missed).await {
            self.failure = Some(failure);
        }
        Ok(false)
    }
}

impl Services {
    /// Fails when work running on metering read before its row locks read some it was not
    /// served: called before it acts on what it computed, where acting has effects (finalizing).
    pub(in crate::services) fn ensure_usage_served(&self) -> StoreResult<()> {
        self.served
            .as_ref()
            .map_or(Ok(()), |usage| usage.ensure_served())
    }

    /// A transaction on `conn` whose work reads metering before taking its row locks (see the
    /// module). Nested in a caller's transaction it stays correct, but its reads then run under
    /// the caller's locks: it belongs where the transaction is the outermost.
    #[track_caller]
    pub(in crate::services) fn transaction_reading_usage_first<'s, 'c, 'a, R, F>(
        &'s self,
        conn: &'c mut PgConn,
        work: F,
    ) -> impl Future<Output = StoreResult<R>> + use<'s, 'c, 'a, R, F>
    where
        R: Send + 'a,
        F: for<'r> Fn(&'r Services, &'r mut PgConn) -> ScopedBoxFuture<'a, 'r, StoreResult<R>>
            + Send
            + Sync
            + 'a,
    {
        let passes = self.transaction_keeping_usage_reads(conn, work);
        async move { passes.await.map(|(result, _)| result)? }
    }

    /// [`Self::transaction_reading_usage_first`], also returning the metering its last pass was
    /// served, for later work under locks to be served the same (see [`Self::served_only`]).
    #[track_caller]
    pub(in crate::services) fn transaction_keeping_usage_reads<'s, 'c, 'a, R, F>(
        &'s self,
        conn: &'c mut PgConn,
        work: F,
    ) -> impl Future<Output = StoreResult<(StoreResult<R>, UsageReads)>> + use<'s, 'c, 'a, R, F>
    where
        R: Send + 'a,
        F: for<'r> Fn(&'r Services, &'r mut PgConn) -> ScopedBoxFuture<'a, 'r, StoreResult<R>>
            + Send
            + Sync
            + 'a,
    {
        let entry = std::panic::Location::caller();
        Box::pin(async move {
            let mut passes = UsagePasses::default();
            loop {
                let usage = passes.next_pass()?;
                let services = Services {
                    served: Some(usage.clone()),
                    ..self.reading_usage(usage.clone())
                };
                let result = self
                    .store
                    .transaction_with(conn, |conn| {
                        let (work, services, usage) = (&work, &services, &usage);
                        async move {
                            let done = work(services, conn).await;
                            usage.ensure_served()?;
                            done
                        }
                        .scope_boxed()
                    })
                    .await;
                if passes.served(self.usage_client.as_ref(), &usage).await? {
                    record_passes(entry, passes.passes);
                    return Ok((result, passes.reads));
                }
            }
        })
    }

    /// [`Self::transaction_reading_usage_first`] always rolled back: what `work` writes is a
    /// preview's, never kept; what it returns is the last pass's, the one served.
    #[track_caller]
    pub(in crate::services) fn rolled_back_reading_usage_first<'s, 'c, 'a, R, F>(
        &'s self,
        conn: &'c mut PgConn,
        work: F,
    ) -> impl Future<Output = StoreResult<R>> + use<'s, 'c, 'a, R, F>
    where
        R: Send + 'a,
        F: for<'r> Fn(&'r Services, &'r mut PgConn) -> ScopedBoxFuture<'a, 'r, StoreResult<R>>
            + Send
            + Sync
            + 'a,
    {
        Box::pin(async move {
            let kept: Mutex<Option<StoreResult<R>>> = Mutex::new(None);
            let (rolled_back, _) = self
                .transaction_keeping_usage_reads(conn, |services, conn| {
                    let (work, kept) = (&work, &kept);
                    async move {
                        *kept
                            .lock()
                            .map_err(|_| Report::new(StoreError::InvoiceComputationError))? = None;
                        let done = work(services, conn).await;
                        *kept
                            .lock()
                            .map_err(|_| Report::new(StoreError::InvoiceComputationError))? =
                            Some(done);
                        Err::<(), _>(Report::new(StoreError::FailedPrecondition(
                            "a preview is rolled back".into(),
                        )))
                    }
                    .scope_boxed()
                })
                .await?;
            let done = kept
                .lock()
                .map_err(|_| Report::new(StoreError::InvoiceComputationError))?
                .take();
            match (done, rolled_back) {
                (Some(done), Err(_)) => done,
                (None, Err(error)) => Err(error),
                (_, Ok(())) => Err(Report::new(StoreError::FailedPrecondition(
                    "a preview was not rolled back".into(),
                ))),
            }
        })
    }

    /// Services whose metering is only `reads`, made before the caller's locks: a read they do
    /// not hold fails rather than reaching metering under those locks.
    pub(in crate::services) fn served_only(&self, reads: UsageReads) -> Services {
        let usage = Arc::new(ServedUsage::new(reads, Unserved::Fail(Mutex::new(None))));
        Services {
            served: Some(usage.clone()),
            ..self.reading_usage(usage)
        }
    }
}
