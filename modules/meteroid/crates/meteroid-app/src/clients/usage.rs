use chrono::{NaiveDateTime, Timelike};
use common_domain::ids::{CustomerId, TenantId};
use common_domain::timezone_history::{DayPiece, TimezoneHistory};
use common_grpc::middleware::client::LayeredClientService;

use crate::conversions::ProtoConv;
use error_stack::{Report, ResultExt, bail};
use metering_grpc::meteroid::metering::v1::enqueue_event_change_request::EventChangeKind;
use metering_grpc::meteroid::metering::v1::internal_events_service_client::InternalEventsServiceClient;
use metering_grpc::meteroid::metering::v1::meter::AggregationType;
use metering_grpc::meteroid::metering::v1::query_meter_request::{self, QueryWindowSize};
use metering_grpc::meteroid::metering::v1::rejected_events_summary_response::ReasonCount;
use metering_grpc::meteroid::metering::v1::usage_query_service_client::UsageQueryServiceClient;
use metering_grpc::meteroid::metering::v1::{
    DiscoverEventCodesRequest, DiscoverPropertiesRequest, DiscoverPropertyValuesRequest,
    EnqueueEventChangeRequest, Filter, InternalIngestRequest, ListCustomerFirstEventsRequest,
    ListCustomerUsageThresholdsRequest, ListTenantFirstEventsRequest, LookupEventRequest,
    PollUsageActivityRequest, ProfileEventPropertiesRequest, PropertyFilter,
    PurgeTenantsRequest as MeteringPurgeTenantsRequest, QueryMeterRequest, QueryMeterResponse,
    QueryRawEventsRequest, RejectedEventReason as MeteringRejectedEventReason,
    RejectedEventsSummaryRequest, SegmentationFilter, UsageAttribution,
    poll_usage_activity_request, property_filter,
    query_meter_response::Usage,
    query_raw_events_request::SortOrder,
    segmentation_filter,
    segmentation_filter::{
        IndependentFilters, LinkedFilters, linked_filters::LinkedDimensionValues,
    },
    usage_attribution,
};
use meteroid_domain::errors::StoreError;
use meteroid_domain::usage_costs::{MetricEvent, MetricEventCursor};
use meteroid_domain::{self as domain, StoreResult};
use meteroid_domain::{BillableMetric, UsagePeriod, UsageScope};
use meteroid_store::clients::pending_usage::{
    CustomerUsage, OriginFilter, PendingUsageRequest, PendingUsageSource,
};
use meteroid_store::clients::usage::{
    ActivityPosition, CustomerActivity, CustomerFirstIngestedEvent, DiscoveredProperty,
    EventChange, EventChangeRequest, EventCodeCount, EventPropertiesProfile, EventSearchOptions,
    EventSearchResult, GroupedUsageData, LiveEvent, MetricUsageBreakdown, MetricUsagePoint,
    MetricUsageQuery, PropertyNumericStats, PropertyProfile, PropertyValueCount,
    RejectedEventReason, RejectedEventsSummary, TenantEventScan, TenantFirstIngestedEvent,
    TenantUsageGrain, TenantUsagePoint, UsageClient, UsageData, UsageSeriesPoint,
    UsageThresholdLookup, WindowedUsageData, WindowedUsagePoint,
};
use meteroid_store::repositories::tenants::KeepLastEventsLookup;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::collections::HashMap;
use std::sync::{Arc, Once, OnceLock};
use std::time::Duration;

const GRPC_TIMEOUT: Duration = Duration::from_secs(10);

fn map_aggregation_type(agg: &domain::enums::BillingMetricAggregateEnum) -> i32 {
    (match agg {
        domain::enums::BillingMetricAggregateEnum::Count => AggregationType::Count,
        domain::enums::BillingMetricAggregateEnum::Latest => AggregationType::Latest,
        domain::enums::BillingMetricAggregateEnum::Max => AggregationType::Max,
        domain::enums::BillingMetricAggregateEnum::Min => AggregationType::Min,
        domain::enums::BillingMetricAggregateEnum::Mean => AggregationType::Mean,
        domain::enums::BillingMetricAggregateEnum::Sum => AggregationType::Sum,
        domain::enums::BillingMetricAggregateEnum::CountDistinct => AggregationType::CountDistinct,
    }) as i32
}

fn build_segmentation_filter(
    matrix: Option<domain::SegmentationMatrix>,
) -> Option<SegmentationFilter> {
    match matrix {
        Some(domain::SegmentationMatrix::Single(domain::Dimension { key, values, .. })) => {
            Some(SegmentationFilter {
                filter: Some(segmentation_filter::Filter::Independent(
                    IndependentFilters {
                        filters: vec![Filter {
                            property_name: key,
                            property_value: values,
                        }],
                    },
                )),
            })
        }
        Some(domain::SegmentationMatrix::Double {
            dimension1,
            dimension2,
        }) => Some(SegmentationFilter {
            filter: Some(segmentation_filter::Filter::Independent(
                IndependentFilters {
                    filters: vec![
                        Filter {
                            property_name: dimension1.key,
                            property_value: dimension1.values,
                        },
                        Filter {
                            property_name: dimension2.key,
                            property_value: dimension2.values,
                        },
                    ],
                },
            )),
        }),
        Some(domain::SegmentationMatrix::Linked {
            dimension1_key,
            dimension2_key,
            values,
        }) => {
            let linked_values = values
                .into_iter()
                .map(|(k, v)| (k, LinkedDimensionValues { values: v }))
                .collect();

            Some(SegmentationFilter {
                filter: Some(segmentation_filter::Filter::Linked(LinkedFilters {
                    dimension1_key,
                    dimension2_key,
                    linked_values,
                })),
            })
        }
        None => None,
    }
}

/// Translate a metric's domain filters into metering-proto `PropertyFilter`s for the rating
/// query. The four UI operators collapse to the engine's two: Equal/In → IN, NotEqual/NotIn
/// → NOT_IN (the metering compiler applies presence-required negation). No filters → empty
/// vec, which the metering query builder treats as a no-op.
fn build_property_filters(
    filters: Option<&domain::billable_metrics::MetricFilters>,
) -> Vec<PropertyFilter> {
    use domain::billable_metrics::MetricFilterOp;
    let Some(domain::billable_metrics::MetricFilters(list)) = filters else {
        return Vec::new();
    };
    list.iter()
        .map(|f| {
            let op = match f.op {
                MetricFilterOp::Equal | MetricFilterOp::In => property_filter::FilterOp::In,
                MetricFilterOp::NotEqual | MetricFilterOp::NotIn => {
                    property_filter::FilterOp::NotIn
                }
            };
            PropertyFilter {
                property: f.property.clone(),
                op: op as i32,
                values: f.values.clone(),
            }
        })
        .collect()
}

fn build_attribution(scope: &UsageScope) -> Option<UsageAttribution> {
    if scope.is_customer_wide() {
        return None;
    }
    Some(UsageAttribution {
        segments: scope
            .segments
            .iter()
            .map(|segment| usage_attribution::Segment {
                from: segment.from.map(datetime_to_timestamp),
                to: segment.until.map(datetime_to_timestamp),
                matching: segment.matching.as_ref().map(|resource| {
                    let (property, fallback_properties) = split_properties(resource);
                    usage_attribution::EventMatch {
                        property,
                        value: resource.value.clone(),
                        fallback_properties,
                    }
                }),
                excluded: segment
                    .excluded
                    .iter()
                    .map(|claim| {
                        let (property, fallback_properties) = split_properties(&claim.resource);
                        usage_attribution::EventClaim {
                            property,
                            value: claim.resource.value.clone(),
                            from: Some(datetime_to_timestamp(claim.from)),
                            to: claim.until.map(datetime_to_timestamp),
                            fallback_properties,
                        }
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// The first property read, then those read when the event lacks it.
fn split_properties(resource: &meteroid_domain::ResourceMatch) -> (String, Vec<String>) {
    let mut properties = resource.properties.iter().cloned();
    (properties.next().unwrap_or_default(), properties.collect())
}

/// What a query's attribution needs the metering service to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attributed {
    No,
    /// `aliased`: a resource read from its type's alias keys too.
    Yes {
        aliased: bool,
    },
}

impl Attributed {
    fn of(attribution: Option<&UsageAttribution>) -> Self {
        let Some(attribution) = attribution else {
            return Attributed::No;
        };
        let aliased = attribution.segments.iter().any(|segment| {
            segment
                .matching
                .as_ref()
                .is_some_and(|matching| !matching.fallback_properties.is_empty())
                || segment
                    .excluded
                    .iter()
                    .any(|claim| !claim.fallback_properties.is_empty())
        });
        Attributed::Yes { aliased }
    }
}

/// A metering service predating usage filters answers every event of the customer, and one
/// predating alias keys misses the events naming a resource by an alias (during a rolling deploy):
/// such an answer is refused rather than billed.
fn ensure_attributed(attributed: Attributed, response: &QueryMeterResponse) -> StoreResult<()> {
    match attributed {
        Attributed::Yes { .. } if !response.attribution_applied => {
            Err(Report::new(StoreError::MeteringNotReady)
                .attach("the metering service does not apply usage filters yet"))
        }
        Attributed::Yes { aliased: true } if !response.fallback_properties_applied => {
            Err(Report::new(StoreError::MeteringNotReady)
                .attach("the metering service does not read resource alias keys yet"))
        }
        Attributed::No | Attributed::Yes { .. } => Ok(()),
    }
}

/// Reads that cannot honour a subscription's usage filter refuse a metric scoped by one.
fn ensure_customer_wide(metric: &BillableMetric, read: &str) -> StoreResult<()> {
    if !metric.usage_scope.is_customer_wide() {
        bail!(StoreError::InvalidArgument(format!(
            "{read} cannot apply a subscription's usage filter"
        )));
    }
    Ok(())
}

/// A metering call that did not answer within its deadline: metering is unavailable, which a
/// caller may retry (REST reads it as `503`), as when the service enforces the deadline itself.
fn timed_out(rpc: &str) -> Report<StoreError> {
    Report::new(tonic::Status::deadline_exceeded(format!("{rpc} timed out")))
        .change_context(StoreError::MeteringServiceError)
        .attach(format!("{rpc} timed out"))
}

/// A metering service predating event discovery answers `Unimplemented`, reported as not ready so
/// callers can tell a rollout from an empty answer.
fn discovery_response<T>(
    rpc: &str,
    answer: Result<Result<tonic::Response<T>, tonic::Status>, tokio::time::error::Elapsed>,
) -> StoreResult<T> {
    match answer {
        Ok(Ok(response)) => Ok(response.into_inner()),
        Ok(Err(status)) if status.code() == tonic::Code::Unimplemented => {
            Err(Report::new(StoreError::MeteringNotReady).attach(format!(
                "{rpc}: the metering service does not serve event discovery yet"
            )))
        }
        Ok(Err(status)) => Err(Report::new(status)
            .change_context(StoreError::MeteringServiceError)
            .attach(format!("{rpc} failed"))),
        Err(_) => {
            Err(Report::new(StoreError::MeteringServiceError).attach(format!("{rpc} timed out")))
        }
    }
}

/// The metric's group key, the dimensions its rate cards key, then `group_by`, once each. Not the
/// keys of the matrix filtering it: metering groups by those already.
fn group_by_properties<'a>(
    metric: &'a BillableMetric,
    group_by: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    metric
        .usage_group_key
        .iter()
        .chain(&metric.rated_dimensions)
        .map(String::as_str)
        .chain(group_by)
        .filter(|name| {
            metric
                .complete_segmentation_matrix()
                .is_none_or(|matrix| !matrix.keys().contains(name))
        })
        .fold(Vec::<String>::new(), |mut names, name| {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
            names
        })
}

fn meter_request(
    tenant_id: &TenantId,
    keep_last_events: bool,
    customer_id: &CustomerId,
    metric: &BillableMetric,
    group_by: Option<&str>,
    window_size: QueryWindowSize,
    period: &UsagePeriod,
) -> QueryMeterRequest {
    QueryMeterRequest {
        tenant_id: tenant_id.as_proto(),
        keep_last_events,
        meter_slug: metric.id.to_string(),
        code: metric.code.clone(),
        meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
        customer_ids: vec![customer_id.to_string()],
        from: Some(datetime_to_timestamp(period.start)),
        to: Some(datetime_to_timestamp(period.end)),
        group_by_properties: group_by_properties(metric, group_by),
        window_size: window_size.into(),
        timezone: None,
        segmentation_filter: build_segmentation_filter(
            metric.complete_segmentation_matrix().cloned(),
        ),
        filters: build_property_filters(metric.filters.as_ref()),
        value_property: metric.aggregation_key.clone(),
        origin_filter: query_meter_request::OriginFilter::All.into(),
        merge_segments: false,
        attribution: build_attribution(&metric.usage_scope),
        ..Default::default()
    }
}

fn metric_usage_request(
    tenant_id: &TenantId,
    keep_last_events: bool,
    query: &MetricUsageQuery<'_>,
) -> StoreResult<QueryMeterRequest> {
    if query.period.start >= query.period.end {
        bail!(StoreError::InvalidArgument("invalid period".to_string()));
    }
    // A calendar is one customer's, whose rows metering then answers ungrouped.
    if query.calendar.is_some() && (query.customer_ids.len() != 1 || groups_by_customer(query)) {
        bail!(StoreError::InvalidArgument(
            "a calendar reads one customer, not grouped".to_string()
        ));
    }
    // Metering reads each listed customer apart; only a customer breakdown keeps them apart.
    if query.customer_ids.len() > 1 && !query.breakdown.by_customer() {
        bail!(StoreError::InvalidArgument(
            "several customers need a customer breakdown".to_string()
        ));
    }
    let metric = query.metric;
    Ok(QueryMeterRequest {
        tenant_id: tenant_id.as_proto(),
        keep_last_events,
        code: metric.code.clone(),
        meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
        customer_ids: query.customer_ids.iter().map(|id| id.as_proto()).collect(),
        from: Some(datetime_to_timestamp(query.period.start)),
        to: Some(datetime_to_timestamp(query.period.end)),
        group_by_properties: match &query.breakdown {
            MetricUsageBreakdown::Property(property) => vec![property.clone()],
            MetricUsageBreakdown::CustomerAndProperties(properties) => properties.clone(),
            MetricUsageBreakdown::None | MetricUsageBreakdown::Customer => vec![],
        },
        window_size: match query.grain {
            Some(TenantUsageGrain::Hour) => QueryWindowSize::Hour,
            Some(TenantUsageGrain::Day) => QueryWindowSize::Day,
            None => QueryWindowSize::AggregateAll,
        }
        .into(),
        timezone: None,
        segmentation_filter: build_segmentation_filter(
            metric.complete_segmentation_matrix().cloned(),
        ),
        merge_segments: true,
        filters: build_property_filters(metric.filters.as_ref()),
        value_property: metric.aggregation_key.clone(),
        origin_filter: query_meter_request::OriginFilter::All.into(),
        group_by_customer: query.breakdown.by_customer(),
        top_n: query.top_n.filter(|n| *n > 0),
        ..Default::default()
    })
}

/// Whether a metric usage query groups rows by customer, which a metering service predating
/// customer grouping cannot.
fn groups_by_customer(query: &MetricUsageQuery<'_>) -> bool {
    query.breakdown.by_customer() || query.top_n.is_some()
}

fn metric_usage_points(
    query: &MetricUsageQuery<'_>,
    response: QueryMeterResponse,
) -> StoreResult<Vec<MetricUsagePoint>> {
    // A metering service predating customer grouping answers one row across all customers.
    if groups_by_customer(query) && !response.grouping_applied {
        return Err(Report::new(StoreError::MeteringNotReady)
            .attach("the metering service does not break usage down by customer yet"));
    }
    let usages = response
        .usage
        .into_iter()
        .map(|usage| ZoneUsage {
            usage,
            whole_day: None,
        })
        .collect();
    zone_usage_points(query, usages)
}

/// A day read whole across a switch spans that day of the query's calendar.
fn zone_usage_points(
    query: &MetricUsageQuery<'_>,
    usages: Vec<ZoneUsage>,
) -> StoreResult<Vec<MetricUsagePoint>> {
    let mut points = Vec::with_capacity(usages.len());
    for ZoneUsage { usage, whole_day } in usages {
        let Some(value) = usage.value.and_then(|v| Decimal::try_from(v).ok()) else {
            continue;
        };
        let (window_start, window_end) = match (query.grain, whole_day, query.calendar) {
            (None, _, _) => (query.period.start, query.period.end),
            (Some(_), Some(day), Some(calendar)) => (
                calendar.start_of(day).naive_utc(),
                calendar.start_of(day + chrono::Days::new(1)).naive_utc(),
            ),
            (Some(_), _, _) => match (
                usage.window_start.as_ref().and_then(timestamp_to_datetime),
                usage.window_end.as_ref().and_then(timestamp_to_datetime),
            ) {
                (Some(start), Some(end)) => (start, end),
                _ => continue,
            },
        };
        let dimensions: HashMap<String, String> = usage
            .dimensions
            .into_iter()
            .filter_map(|(k, v)| v.value.filter(|s| !s.is_empty()).map(|v| (k, v)))
            .collect();
        let customer_id = match (query.breakdown.by_customer(), usage.customer_id) {
            (true, Some(id)) if !usage.other => {
                Some(CustomerId::from_proto(id).map_err(invalid_metering_id)?)
            }
            (true, _) if !usage.other => {
                return Err(Report::new(StoreError::MeteringServiceError)
                    .attach("a customer's usage row carries no customer"));
            }
            _ => None,
        };
        points.push(MetricUsagePoint {
            window_start,
            window_end,
            value: query.metric.unrounded_units(value),
            dimensions,
            customer_id,
            other: usage.other,
        });
    }
    points.sort_by_key(|p| p.window_start);
    Ok(points)
}

fn timestamp_to_datetime(ts: &prost_types::Timestamp) -> Option<NaiveDateTime> {
    chrono::DateTime::from_timestamp(ts.seconds, u32::try_from(ts.nanos).ok()?)
        .map(|dt| dt.naive_utc())
}

#[derive(Clone)]
pub struct MeteringUsageClient {
    usage_grpc_client: UsageQueryServiceClient<LayeredClientService>,
    ingest_grpc_service: InternalEventsServiceClient<LayeredClientService>,
    /// Set once the store exists (the store holds this client); shared by every clone.
    tenant_lookup: Arc<OnceLock<KeepLastEventsLookup>>,
}

/// A metering answer, `whole_day` set when it was read as one day across a timezone switch.
struct ZoneUsage {
    usage: Usage,
    whole_day: Option<chrono::NaiveDate>,
}

/// How a windowed read is cut along a customer's zones.
#[derive(Clone, Copy)]
enum ZoneCut {
    /// Each stretch in one zone, windows tumbling in it.
    Spans,
    /// Day windows: a day across a switch is read whole.
    Days,
}

impl MeteringUsageClient {
    /// Runs `request` once per stretch of the customer's zones, since metering tumbles windows in
    /// one zone; a customer that never moved takes one request.
    async fn query_by_zone(
        &self,
        request: QueryMeterRequest,
        period: &UsagePeriod,
        timezone_history: &TimezoneHistory,
        cut: ZoneCut,
        timeout: Option<Duration>,
    ) -> StoreResult<Vec<ZoneUsage>> {
        let from = period.start.and_utc();
        let until = period.end.and_utc();
        let pieces: Vec<DayPiece> = match cut {
            ZoneCut::Spans => timezone_history
                .zone_spans(from, until)
                .into_iter()
                .map(DayPiece::InZone)
                .collect(),
            ZoneCut::Days => timezone_history.day_pieces(from, until),
        };
        let mut out = Vec::new();
        for piece in pieces {
            let mut piece_request = request.clone();
            let whole_day = match piece {
                DayPiece::InZone(span) => {
                    piece_request.from = Some(datetime_to_timestamp(span.from.naive_utc()));
                    piece_request.to = Some(datetime_to_timestamp(span.until.naive_utc()));
                    piece_request.timezone = Some(span.timezone.name().to_owned());
                    None
                }
                DayPiece::Whole { day, from, until } => {
                    piece_request.from = Some(datetime_to_timestamp(from.naive_utc()));
                    piece_request.to = Some(datetime_to_timestamp(until.naive_utc()));
                    piece_request.window_size = QueryWindowSize::AggregateAll.into();
                    piece_request.timezone = None;
                    Some(day)
                }
            };
            let attributed = Attributed::of(piece_request.attribution.as_ref());
            let mut client = self.usage_grpc_client.clone();
            let call = client.query_meter(piece_request);
            let result = match timeout {
                Some(timeout) => match tokio::time::timeout(timeout, call).await {
                    Ok(result) => result,
                    Err(_) => {
                        log::error!(
                            "query_meter (windowed) timed out after {} seconds",
                            timeout.as_secs()
                        );
                        return Err(Report::new(StoreError::MeteringServiceError)
                            .attach("query_meter (windowed) timed out"));
                    }
                },
                None => call.await,
            };
            let response: QueryMeterResponse = result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to query meter (windowed)")?
                .into_inner();
            ensure_attributed(attributed, &response)?;
            out.extend(
                response
                    .usage
                    .into_iter()
                    .map(|usage| ZoneUsage { usage, whole_day }),
            );
        }
        Ok(out)
    }
    pub fn new(
        usage_grpc_client: UsageQueryServiceClient<LayeredClientService>,
        ingest_grpc_service: InternalEventsServiceClient<LayeredClientService>,
    ) -> Self {
        Self {
            usage_grpc_client,
            ingest_grpc_service,
            tenant_lookup: Arc::default(),
        }
    }

    /// Lets usage queries read the tenant's `keep_last_events`.
    pub fn bind_tenant_lookup(&self, lookup: KeepLastEventsLookup) {
        let _ = self.tenant_lookup.set(lookup);
    }

    /// Unbound (a client without a store, in tests) reads as a default tenant.
    async fn keep_last_events(&self, tenant_id: &TenantId) -> StoreResult<bool> {
        match self.tenant_lookup.get() {
            Some(lookup) => lookup.get(*tenant_id).await,
            None => {
                static UNBOUND: Once = Once::new();
                UNBOUND.call_once(|| {
                    log::error!(
                        "MeteringUsageClient has no tenant lookup bound, reading every tenant without keep-last"
                    )
                });
                Ok(false)
            }
        }
    }
}

impl MeteringUsageClient {
    /// A total within `deadline` when given (`UsageUnavailable` past it), else [`GRPC_TIMEOUT`].
    async fn total_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
        deadline: Option<Duration>,
    ) -> StoreResult<Decimal> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }

        let request = QueryMeterRequest {
            tenant_id: tenant_id.as_proto(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            meter_slug: metric.id.to_string(),
            code: metric.code.clone(),
            meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
            customer_ids: vec![customer_id.to_string()],
            from: Some(datetime_to_timestamp(period.start)),
            to: Some(datetime_to_timestamp(period.end)),
            group_by_properties: vec![],
            window_size: QueryWindowSize::AggregateAll.into(),
            timezone: None,
            segmentation_filter: build_segmentation_filter(
                metric.complete_segmentation_matrix().cloned(),
            ),
            filters: build_property_filters(metric.filters.as_ref()),
            value_property: metric.aggregation_key.clone(),
            origin_filter: query_meter_request::OriginFilter::All.into(),
            merge_segments: true,
            attribution: build_attribution(&metric.usage_scope),
            ..Default::default()
        };

        let mut client = self.usage_grpc_client.clone();
        let attributed = Attributed::of(request.attribution.as_ref());
        let timeout = deadline.unwrap_or(GRPC_TIMEOUT);
        let mut request = tonic::Request::new(request);
        if let Some(deadline) = deadline {
            // The service stops computing an answer nobody waits for any more.
            request.set_timeout(deadline);
        }
        let response: QueryMeterResponse =
            match tokio::time::timeout(timeout, client.query_meter(request)).await {
                Ok(Err(status))
                    if deadline.is_some() && status.code() == tonic::Code::DeadlineExceeded =>
                {
                    return Err(Report::new(status)
                        .change_context(StoreError::UsageUnavailable)
                        .attach("query_meter (total) not answered within its deadline"));
                }
                Ok(result) => result
                    .change_context(StoreError::MeteringServiceError)
                    .attach("Failed to query meter (total)")?
                    .into_inner(),
                Err(_) if deadline.is_some() => {
                    return Err(Report::new(StoreError::UsageUnavailable).attach(format!(
                        "query_meter (total) not answered within {} ms",
                        timeout.as_millis()
                    )));
                }
                Err(_) => {
                    log::error!(
                        "query_meter (total) timed out after {} seconds",
                        GRPC_TIMEOUT.as_secs()
                    );
                    return Err(timed_out("query_meter (total)"));
                }
            };
        ensure_attributed(attributed, &response)?;

        let rows = response
            .usage
            .into_iter()
            .map(|usage| {
                usage
                    .value
                    .and_then(|v| Decimal::try_from(v).ok())
                    .ok_or_else(|| {
                        error_stack::Report::new(StoreError::MeteringServiceError)
                            .attach("query_meter (total) returned an unreadable value")
                    })
            })
            .collect::<StoreResult<Vec<Decimal>>>()?;
        // A metering that predates `merge_segments` answers one row per segment, which add up to
        // the total only for an additive aggregation.
        let additive = matches!(
            metric.aggregation_type,
            domain::enums::BillingMetricAggregateEnum::Sum
                | domain::enums::BillingMetricAggregateEnum::Count
        );
        match rows.as_slice() {
            [] => Ok(Decimal::ZERO),
            [total] => Ok(*total),
            _ if additive => rows.into_iter().try_fold(Decimal::ZERO, |sum, row| {
                sum.checked_add(row).ok_or_else(|| {
                    error_stack::Report::new(StoreError::InvalidDecimal)
                        .attach("usage total out of range")
                })
            }),
            _ => Err(error_stack::Report::new(StoreError::MeteringServiceError)
                .attach("query_meter (total) returned one row per segment")),
        }
    }

    async fn query_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        group_by: Option<&str>,
        only: Option<(&str, &str)>,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }

        let mut request = meter_request(
            tenant_id,
            self.keep_last_events(tenant_id).await?,
            customer_id,
            metric,
            group_by,
            QueryWindowSize::AggregateAll,
            &period,
        );
        if let Some((property, value)) = only {
            request.filters.push(PropertyFilter {
                property: property.to_owned(),
                op: property_filter::FilterOp::In as i32,
                values: vec![value.to_owned()],
            });
        }

        let mut metering_client_mut = self.usage_grpc_client.clone();
        let attributed = Attributed::of(request.attribution.as_ref());
        let response: QueryMeterResponse = match tokio::time::timeout(
            GRPC_TIMEOUT,
            metering_client_mut.query_meter(request),
        )
        .await
        {
            Ok(result) => result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to query meter")?
                .into_inner(),
            Err(_) => {
                log::error!(
                    "query_meter timed out after {} seconds",
                    GRPC_TIMEOUT.as_secs()
                );
                return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                    .attach("query_meter timed out"));
            }
        };
        ensure_attributed(attributed, &response)?;

        let data: Vec<GroupedUsageData> = response
            .usage
            .into_iter()
            .filter_map(|usage| {
                let value: Decimal = usage.value.and_then(|v| v.try_into().ok())?;

                Some(GroupedUsageData {
                    value,
                    dimensions: usage
                        .dimensions
                        .into_iter()
                        .filter_map(|(k, v)| v.value.filter(|s| !s.is_empty()).map(|v| (k, v)))
                        .collect(),
                })
            })
            .collect();

        Ok(UsageData { data, period })
    }
}

#[async_trait::async_trait]
impl UsageClient for MeteringUsageClient {
    async fn fetch_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.query_usage(tenant_id, customer_id, metric, None, None, period)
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
        self.query_usage(tenant_id, customer_id, metric, Some(group_by), None, period)
            .await
    }

    async fn fetch_usage_of_group(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        group_by: &str,
        value: &str,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        self.query_usage(
            tenant_id,
            customer_id,
            metric,
            Some(group_by),
            Some((group_by, value)),
            period,
        )
        .await
    }

    async fn fetch_usage_series(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        group_by: Option<&str>,
        grain: TenantUsageGrain,
        period: UsagePeriod,
        timezone_history: &TimezoneHistory,
    ) -> StoreResult<Vec<UsageSeriesPoint>> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }

        let window_size = match grain {
            TenantUsageGrain::Hour => QueryWindowSize::Hour,
            TenantUsageGrain::Day => QueryWindowSize::Day,
        };
        let request = meter_request(
            tenant_id,
            self.keep_last_events(tenant_id).await?,
            customer_id,
            metric,
            group_by,
            window_size,
            &period,
        );
        let cut = match grain {
            TenantUsageGrain::Hour => ZoneCut::Spans,
            TenantUsageGrain::Day => ZoneCut::Days,
        };
        let answers = self
            .query_by_zone(request, &period, timezone_history, cut, Some(GRPC_TIMEOUT))
            .await?;

        Ok(answers
            .into_iter()
            .filter_map(|ZoneUsage { usage, whole_day }| {
                let value: Decimal = usage.value.and_then(|v| v.try_into().ok())?;
                let window_start = match whole_day {
                    Some(day) => timezone_history.start_of(day).naive_utc(),
                    None => usage
                        .window_start
                        .as_ref()
                        .and_then(timestamp_to_datetime)?,
                };
                Some(UsageSeriesPoint {
                    window_start,
                    value,
                    dimensions: usage
                        .dimensions
                        .into_iter()
                        .filter_map(|(k, v)| v.value.filter(|s| !s.is_empty()).map(|v| (k, v)))
                        .collect(),
                })
            })
            .collect())
    }

    async fn list_metric_events(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
        after: Option<MetricEventCursor>,
        limit: u32,
    ) -> StoreResult<Vec<MetricEvent>> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }
        ensure_customer_wide(metric, "listing a metric's events")?;

        let request = QueryRawEventsRequest {
            tenant_id: tenant_id.to_string(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            from: Some(datetime_to_timestamp(period.start)),
            to: Some(datetime_to_timestamp(period.end)),
            limit: limit.min(1000),
            offset: 0,
            search: None,
            event_codes: vec![metric.code.clone()],
            customer_ids: vec![customer_id.to_string()],
            filters: build_property_filters(metric.filters.as_ref()),
            sort_order: SortOrder::TimestampAsc as i32,
            after_timestamp_nanos: after.as_ref().map(|cursor| cursor.timestamp_nanos),
            after_id: after.map(|cursor| cursor.id),
        };

        let response = match tokio::time::timeout(
            GRPC_TIMEOUT,
            self.usage_grpc_client.clone().query_raw_events(request),
        )
        .await
        {
            Ok(result) => result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to list metric events")?
                .into_inner(),
            Err(_) => {
                log::error!(
                    "query_raw_events (metric) timed out after {} seconds",
                    GRPC_TIMEOUT.as_secs()
                );
                return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                    .attach("query_raw_events (metric) timed out"));
            }
        };

        response
            .events
            .into_iter()
            .map(|event| {
                let timestamp = chrono::DateTime::parse_from_rfc3339(&event.timestamp)
                    .map_err(|e| {
                        error_stack::Report::new(StoreError::MeteringServiceError)
                            .attach(format!("invalid event timestamp: {e}"))
                    })?
                    .naive_utc();
                Ok(MetricEvent {
                    id: event.id,
                    timestamp,
                    properties: event.properties,
                })
            })
            .collect()
    }

    async fn fetch_total_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<Decimal> {
        self.total_usage(tenant_id, customer_id, metric, period, None)
            .await
    }

    async fn fetch_total_usage_within(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
        deadline: Duration,
    ) -> StoreResult<Decimal> {
        self.total_usage(tenant_id, customer_id, metric, period, Some(deadline))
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
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }

        let request = QueryMeterRequest {
            tenant_id: tenant_id.as_proto(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            meter_slug: metric.id.to_string(),
            code: metric.code.clone(),
            meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
            customer_ids: vec![customer_id.to_string()],
            from: Some(datetime_to_timestamp(period.start)),
            to: Some(datetime_to_timestamp(period.end)),
            group_by_properties: metric
                .usage_group_key
                .as_ref()
                .map(|k| vec![k.clone()])
                .unwrap_or_default(),
            window_size: QueryWindowSize::Day.into(),
            segmentation_filter: build_segmentation_filter(
                metric.complete_segmentation_matrix().cloned(),
            ),
            filters: build_property_filters(metric.filters.as_ref()),
            value_property: metric.aggregation_key.clone(),
            origin_filter: query_meter_request::OriginFilter::All.into(),
            merge_segments: false,
            attribution: build_attribution(&metric.usage_scope),
            ..Default::default()
        };

        let answers = self
            .query_by_zone(request, &period, timezone_history, ZoneCut::Days, None)
            .await?;

        let data: Vec<WindowedUsagePoint> = answers
            .into_iter()
            .filter_map(|ZoneUsage { usage, whole_day }| {
                let value: Decimal = usage.value.and_then(|v| v.try_into().ok())?;
                let (window_start, window_end) = match whole_day {
                    Some(day) => (day, day.succ_opt()?),
                    None => (
                        usage.window_start.and_then(|ts| {
                            chrono::DateTime::from_timestamp(ts.seconds, ts.nanos as u32)
                                .map(|dt| timezone_history.day_of(dt))
                        })?,
                        usage.window_end.and_then(|ts| {
                            chrono::DateTime::from_timestamp(ts.seconds, ts.nanos as u32)
                                .map(|dt| timezone_history.day_of(dt))
                        })?,
                    ),
                };

                Some(WindowedUsagePoint {
                    window_start,
                    window_end,
                    value,
                    dimensions: usage
                        .dimensions
                        .into_iter()
                        .filter_map(|(k, v)| v.value.filter(|s| !s.is_empty()).map(|v| (k, v)))
                        .collect(),
                })
            })
            .collect();

        Ok(WindowedUsageData { data, period })
    }

    async fn count_events(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<u64> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }

        // The metric's own filters and segmentation select its events; the count ignores what it
        // aggregates.
        let request = QueryMeterRequest {
            tenant_id: tenant_id.as_proto(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            meter_slug: metric.id.to_string(),
            code: metric.code.clone(),
            meter_aggregation_type: AggregationType::Count as i32,
            customer_ids: vec![customer_id.to_string()],
            from: Some(datetime_to_timestamp(period.start)),
            to: Some(datetime_to_timestamp(period.end)),
            group_by_properties: vec![],
            window_size: QueryWindowSize::AggregateAll.into(),
            timezone: None,
            segmentation_filter: build_segmentation_filter(
                metric.complete_segmentation_matrix().cloned(),
            ),
            filters: build_property_filters(metric.filters.as_ref()),
            value_property: None,
            origin_filter: query_meter_request::OriginFilter::All.into(),
            merge_segments: true,
            attribution: build_attribution(&metric.usage_scope),
            ..Default::default()
        };

        let mut client = self.usage_grpc_client.clone();
        let attributed = Attributed::of(request.attribution.as_ref());
        let response: QueryMeterResponse =
            match tokio::time::timeout(GRPC_TIMEOUT, client.query_meter(request)).await {
                Ok(result) => result
                    .change_context(StoreError::MeteringServiceError)
                    .attach("Failed to query meter (count)")?
                    .into_inner(),
                Err(_) => {
                    return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                        .attach("query_meter (count) timed out"));
                }
            };
        ensure_attributed(attributed, &response)?;

        // One row, or one per segment from a metering that predates `merge_segments`: the events are
        // their sum. A row that does not read as a count makes the whole count unknown rather than low.
        let mut total: u64 = 0;
        for usage in response.usage {
            let count = usage
                .value
                .and_then(|v| Decimal::try_from(v).ok())
                .and_then(|v| v.to_u64())
                .ok_or_else(|| {
                    error_stack::Report::new(StoreError::MeteringServiceError)
                        .attach("query_meter (count) returned an unreadable count")
                })?;
            total = total.saturating_add(count);
        }
        Ok(total)
    }

    async fn discover_properties(
        &self,
        tenant_id: &TenantId,
        event_code: &str,
        lookback_days: u32,
        limit: u32,
    ) -> StoreResult<Vec<DiscoveredProperty>> {
        let request = DiscoverPropertiesRequest {
            tenant_id: tenant_id.as_proto(),
            event_code: event_code.to_string(),
            lookback_days,
            limit,
        };

        let mut client = self.usage_grpc_client.clone();
        let response = discovery_response(
            "discover_properties",
            tokio::time::timeout(GRPC_TIMEOUT, client.discover_properties(request)).await,
        )?;

        Ok(response
            .properties
            .into_iter()
            .map(|p| DiscoveredProperty {
                key: p.key,
                cardinality: p.cardinality,
                sample_values: p.sample_values,
                numeric_ratio: p.numeric_ratio,
            })
            .collect())
    }

    async fn discover_event_codes(
        &self,
        tenant_id: &TenantId,
        search: &str,
        limit: u32,
    ) -> StoreResult<Vec<EventCodeCount>> {
        let request = DiscoverEventCodesRequest {
            tenant_id: tenant_id.as_proto(),
            search: search.to_string(),
            limit,
        };

        let mut client = self.usage_grpc_client.clone();
        let response = discovery_response(
            "discover_event_codes",
            tokio::time::timeout(GRPC_TIMEOUT, client.discover_event_codes(request)).await,
        )?;

        Ok(response
            .codes
            .into_iter()
            .map(|c| EventCodeCount {
                code: c.code,
                count: c.count,
            })
            .collect())
    }

    async fn discover_property_values(
        &self,
        tenant_id: &TenantId,
        event_code: &str,
        property_key: &str,
        search: &str,
        limit: u32,
    ) -> StoreResult<Vec<PropertyValueCount>> {
        let request = DiscoverPropertyValuesRequest {
            tenant_id: tenant_id.as_proto(),
            event_code: event_code.to_string(),
            property_key: property_key.to_string(),
            search: search.to_string(),
            limit,
        };

        let mut client = self.usage_grpc_client.clone();
        let response = discovery_response(
            "discover_property_values",
            tokio::time::timeout(GRPC_TIMEOUT, client.discover_property_values(request)).await,
        )?;

        Ok(response
            .values
            .into_iter()
            .map(|v| PropertyValueCount {
                value: v.value,
                count: v.count,
            })
            .collect())
    }

    async fn profile_event_properties(
        &self,
        tenant_id: &TenantId,
        event_code: &str,
        from_ts: i64,
        to_ts: i64,
        top_values: u32,
        limit: u32,
    ) -> StoreResult<EventPropertiesProfile> {
        let request = ProfileEventPropertiesRequest {
            tenant_id: tenant_id.as_proto(),
            event_code: event_code.to_string(),
            from_ts,
            to_ts,
            top_values,
            limit,
        };

        let mut client = self.usage_grpc_client.clone();
        let response = discovery_response(
            "profile_event_properties",
            tokio::time::timeout(GRPC_TIMEOUT, client.profile_event_properties(request)).await,
        )?;

        let properties = response
            .properties
            .into_iter()
            .map(|p| PropertyProfile {
                key: p.key,
                event_count: p.event_count,
                coverage_ratio: p.coverage_ratio,
                cardinality: p.cardinality,
                numeric_ratio: p.numeric_ratio,
                numeric: p.numeric.map(|n| PropertyNumericStats {
                    min: n.min,
                    max: n.max,
                    avg: n.avg,
                    sum: n.sum,
                    p50: n.p50,
                    p95: n.p95,
                }),
                top_values: p
                    .top_values
                    .into_iter()
                    .map(|v| PropertyValueCount {
                        value: v.value,
                        count: v.count,
                    })
                    .collect(),
            })
            .collect();

        Ok(EventPropertiesProfile {
            total_events: response.total_events,
            properties,
        })
    }

    async fn fetch_tenant_usage(
        &self,
        tenant_id: &TenantId,
        metric: &BillableMetric,
        period: UsagePeriod,
        grain: TenantUsageGrain,
    ) -> StoreResult<Vec<TenantUsagePoint>> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }
        ensure_customer_wide(metric, "tenant-wide usage")?;

        let window_size = match grain {
            TenantUsageGrain::Hour => QueryWindowSize::Hour,
            TenantUsageGrain::Day => QueryWindowSize::Day,
        };

        let request = QueryMeterRequest {
            tenant_id: tenant_id.as_proto(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            meter_slug: metric.id.to_string(),
            code: metric.code.clone(),
            meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
            // Empty = aggregate across all customers in the tenant.
            customer_ids: vec![],
            from: Some(datetime_to_timestamp(period.start)),
            to: Some(datetime_to_timestamp(period.end)),
            // No per-dimension breakdown: a single tenant-wide series.
            group_by_properties: vec![],
            window_size: window_size.into(),
            timezone: None,
            segmentation_filter: build_segmentation_filter(
                metric.complete_segmentation_matrix().cloned(),
            ),
            filters: build_property_filters(metric.filters.as_ref()),
            value_property: metric.aggregation_key.clone(),
            origin_filter: query_meter_request::OriginFilter::All.into(),
            merge_segments: true,
            attribution: None,
            ..Default::default()
        };

        let mut client = self.usage_grpc_client.clone();
        let response: QueryMeterResponse =
            match tokio::time::timeout(GRPC_TIMEOUT, client.query_meter(request)).await {
                Ok(result) => result
                    .change_context(StoreError::MeteringServiceError)
                    .attach("Failed to query meter (tenant usage)")?
                    .into_inner(),
                Err(_) => {
                    log::error!(
                        "query_meter (tenant usage) timed out after {} seconds",
                        GRPC_TIMEOUT.as_secs()
                    );
                    return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                        .attach("query_meter (tenant usage) timed out"));
                }
            };

        let mut points: Vec<TenantUsagePoint> = response
            .usage
            .into_iter()
            .filter_map(|usage| {
                let value: Decimal = usage.value.and_then(|v| v.try_into().ok())?;
                let window_start = usage.window_start.and_then(|ts| {
                    chrono::DateTime::from_timestamp(ts.seconds, ts.nanos as u32)
                        .map(|dt| dt.naive_utc())
                })?;
                let window_end = usage.window_end.and_then(|ts| {
                    chrono::DateTime::from_timestamp(ts.seconds, ts.nanos as u32)
                        .map(|dt| dt.naive_utc())
                })?;

                Some(TenantUsagePoint {
                    window_start,
                    window_end,
                    value,
                })
            })
            .collect();

        points.sort_by_key(|p| p.window_start);

        Ok(points)
    }

    async fn query_metric_usage(
        &self,
        tenant_id: &TenantId,
        query: MetricUsageQuery<'_>,
    ) -> StoreResult<Vec<MetricUsagePoint>> {
        let request =
            metric_usage_request(tenant_id, self.keep_last_events(tenant_id).await?, &query)?;

        if let (Some(calendar), Some(grain)) = (query.calendar, query.grain) {
            let cut = match grain {
                TenantUsageGrain::Day => ZoneCut::Days,
                TenantUsageGrain::Hour => ZoneCut::Spans,
            };
            let usages = self
                .query_by_zone(request, &query.period, calendar, cut, Some(GRPC_TIMEOUT))
                .await?;
            return zone_usage_points(&query, usages);
        }

        let mut client = self.usage_grpc_client.clone();
        let response = match tokio::time::timeout(GRPC_TIMEOUT, client.query_meter(request)).await {
            Ok(result) => result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to query meter (metric usage)")?
                .into_inner(),
            Err(_) => {
                return Err(Report::new(StoreError::MeteringServiceError)
                    .attach("query_meter (metric usage) timed out"));
            }
        };

        metric_usage_points(&query, response)
    }

    async fn fetch_usage_summary(
        &self,
        tenant_id: &TenantId,
        customer_id: Option<&CustomerId>,
        metric: &BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        if period.start >= period.end {
            bail!(StoreError::InvalidArgument("invalid period".to_string()));
        }

        if customer_id.is_none() {
            ensure_customer_wide(metric, "usage across customers")?;
        }
        let customer_ids = customer_id
            .map(|id| vec![id.to_string()])
            .unwrap_or_default();

        let request = QueryMeterRequest {
            tenant_id: tenant_id.as_proto(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            meter_slug: metric.id.to_string(),
            code: metric.code.clone(),
            meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
            customer_ids,
            from: Some(datetime_to_timestamp(period.start)),
            to: Some(datetime_to_timestamp(period.end)),
            group_by_properties: metric
                .usage_group_key
                .as_ref()
                .map(|k| vec![k.clone()])
                .unwrap_or_default(),
            window_size: QueryWindowSize::AggregateAll.into(),
            timezone: None,
            segmentation_filter: build_segmentation_filter(
                metric.complete_segmentation_matrix().cloned(),
            ),
            filters: build_property_filters(metric.filters.as_ref()),
            value_property: metric.aggregation_key.clone(),
            origin_filter: query_meter_request::OriginFilter::All.into(),
            merge_segments: false,
            attribution: build_attribution(&metric.usage_scope),
            ..Default::default()
        };

        let mut metering_client_mut = self.usage_grpc_client.clone();
        let attributed = Attributed::of(request.attribution.as_ref());
        let response: QueryMeterResponse = metering_client_mut
            .query_meter(request)
            .await
            .change_context(StoreError::MeteringServiceError)
            .attach("Failed to query meter (summary)")?
            .into_inner();
        ensure_attributed(attributed, &response)?;

        let data: Vec<GroupedUsageData> = response
            .usage
            .into_iter()
            .filter_map(|usage| {
                let value: Decimal = usage.value.and_then(|v| v.try_into().ok())?;

                Some(GroupedUsageData {
                    value,
                    dimensions: usage
                        .dimensions
                        .into_iter()
                        .filter_map(|(k, v)| v.value.filter(|s| !s.is_empty()).map(|v| (k, v)))
                        .collect(),
                })
            })
            .collect();

        Ok(UsageData { data, period })
    }

    async fn search_events(
        &self,
        tenant_id: &TenantId,
        options: EventSearchOptions,
    ) -> StoreResult<EventSearchResult> {
        let metering_request = QueryRawEventsRequest {
            tenant_id: tenant_id.to_string(),
            keep_last_events: self.keep_last_events(tenant_id).await?,
            from: options.from,
            to: options.to,
            limit: options.limit.min(1000), // Cap at 1000
            offset: options.offset,
            search: options.search,
            event_codes: options.event_codes,
            customer_ids: options.customer_ids,
            filters: options.filters,
            sort_order: options.sort_order,
            after_timestamp_nanos: None,
            after_id: None,
        };

        let response = match tokio::time::timeout(
            GRPC_TIMEOUT,
            self.usage_grpc_client
                .clone()
                .query_raw_events(metering_request),
        )
        .await
        {
            Ok(result) => result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to search events")?,
            Err(_) => {
                log::error!(
                    "query_raw_events timed out after {} seconds",
                    GRPC_TIMEOUT.as_secs()
                );
                return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                    .attach("query_raw_events timed out"));
            }
        };

        let metering_response = response.into_inner();

        Ok(EventSearchResult {
            events: metering_response.events,
        })
    }

    async fn ingest_events(
        &self,
        tenant_id: &TenantId,
        request: meteroid_store::clients::usage::IngestEventsRequest,
    ) -> StoreResult<meteroid_store::clients::usage::IngestEventsResult> {
        let grpc_request = InternalIngestRequest {
            tenant_id: tenant_id.to_string(),
            events: request.events,
            allow_backfilling: request.allow_backfilling,
            fail_on_error: request.fail_on_error,
            keep_last_events: request.keep_last_events,
        };

        let response = match tokio::time::timeout(
            GRPC_TIMEOUT,
            self.ingest_grpc_service
                .clone()
                .ingest_internal(grpc_request),
        )
        .await
        {
            Ok(result) => result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to ingest events")?,
            Err(_) => {
                log::error!(
                    "ingest_events timed out after {} seconds",
                    GRPC_TIMEOUT.as_secs()
                );
                return Err(timed_out("ingest_events"));
            }
        };

        let metering_response = response.into_inner();

        Ok(meteroid_store::clients::usage::IngestEventsResult {
            failures: metering_response
                .failures
                .into_iter()
                .map(|f| meteroid_store::clients::usage::IngestEventsFailure {
                    event_id: f.event_id,
                    reason: f.reason,
                })
                .collect(),
        })
    }

    async fn lookup_event(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        event_id: &str,
    ) -> StoreResult<Vec<LiveEvent>> {
        let request = LookupEventRequest {
            tenant_id: tenant_id.as_proto(),
            customer_id: customer_id.as_proto(),
            event_id: event_id.to_string(),
        };
        let response = tokio::time::timeout(
            GRPC_TIMEOUT,
            self.usage_grpc_client.clone().lookup_event(request),
        )
        .await
        .map_err(|_| timed_out("lookup_event"))?
        .change_context(StoreError::MeteringServiceError)
        .attach("Failed to look up the event")?
        .into_inner();

        response
            .events
            .into_iter()
            .map(|event| {
                Ok(LiveEvent {
                    code: event.code,
                    timestamp: required_timestamp(event.timestamp)?,
                    properties: event.properties,
                    ingested_at: required_timestamp(event.ingested_at)?,
                })
            })
            .collect()
    }

    async fn enqueue_event_change(
        &self,
        tenant_id: &TenantId,
        request: EventChangeRequest,
    ) -> StoreResult<()> {
        let (kind, timestamp, properties) = match request.change {
            EventChange::Amend {
                timestamp,
                properties,
            } => (
                EventChangeKind::Amend,
                timestamp.and_utc().to_rfc3339(),
                properties,
            ),
            EventChange::Void => (EventChangeKind::Void, String::new(), Default::default()),
        };
        let grpc_request = EnqueueEventChangeRequest {
            tenant_id: tenant_id.as_proto(),
            customer_id: request.customer_id.as_proto(),
            event_id: request.event_id,
            kind: kind as i32,
            timestamp,
            properties,
            allow_backfilling: request.allow_backfilling,
            keep_last_events: request.keep_last_events,
            ingested_at: Some(datetime_to_timestamp(request.ingested_at)),
        };
        let result = tokio::time::timeout(
            GRPC_TIMEOUT,
            self.ingest_grpc_service
                .clone()
                .enqueue_event_change(grpc_request),
        )
        .await
        .map_err(|_| timed_out("enqueue_event_change"))?;
        match result {
            Ok(_) => Ok(()),
            Err(status) if status.code() == tonic::Code::InvalidArgument => {
                bail!(StoreError::InvalidArgument(status.message().to_string()))
            }
            Err(status) => Err(error_stack::Report::new(status)
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to enqueue the event change")),
        }
    }

    async fn purge_tenants(&self, tenant_ids: &[TenantId]) -> StoreResult<()> {
        if tenant_ids.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = tenant_ids.iter().map(|t| t.as_proto()).collect();

        let mut metering_client = self.usage_grpc_client.clone();
        metering_client
            .purge_tenants(MeteringPurgeTenantsRequest { tenant_ids: ids })
            .await
            .change_context(StoreError::MeteringServiceError)
            .attach("Failed to purge tenants metering events")?;

        Ok(())
    }

    async fn poll_usage_activity(
        &self,
        since: chrono::DateTime<chrono::Utc>,
        after: Option<ActivityPosition>,
        limit: u32,
    ) -> StoreResult<Vec<CustomerActivity>> {
        let mut client = self.usage_grpc_client.clone();

        let response = match tokio::time::timeout(
            GRPC_TIMEOUT,
            client.poll_usage_activity(PollUsageActivityRequest {
                since: Some(prost_types::Timestamp {
                    seconds: since.timestamp(),
                    nanos: since.timestamp_subsec_nanos() as i32,
                }),
                after: after.map(|after| poll_usage_activity_request::ActivityPosition {
                    last_seen_at: Some(prost_types::Timestamp {
                        seconds: after.last_seen_at.timestamp(),
                        nanos: after.last_seen_at.timestamp_subsec_nanos() as i32,
                    }),
                    tenant_id: after.tenant_id.as_proto(),
                    customer_id: after.customer_id.as_proto(),
                }),
                // One shard of one: every tenant's activity. Metering still filters by shard.
                shard_index: 0,
                shard_count: 1,
                limit,
            }),
        )
        .await
        {
            Ok(result) => result
                .change_context(StoreError::MeteringServiceError)
                .attach("Failed to poll usage activity")?
                .into_inner(),
            Err(_) => {
                return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                    .attach("poll_usage_activity timed out"));
            }
        };

        response
            .customers
            .into_iter()
            .map(|c| {
                let timestamp = |ts: Option<prost_types::Timestamp>, field: &str| {
                    ts.and_then(|ts| chrono::DateTime::from_timestamp(ts.seconds, ts.nanos as u32))
                        .ok_or_else(|| {
                            error_stack::Report::new(StoreError::MeteringServiceError)
                                .attach(format!("usage activity row without {field}"))
                        })
                };
                let last_seen_at = timestamp(c.last_seen_at, "last_seen_at")?;
                let min_event_at = timestamp(c.min_event_at, "min_event_at")?;
                Ok(CustomerActivity {
                    tenant_id: TenantId::from_proto(c.tenant_id).map_err(invalid_metering_id)?,
                    customer_id: CustomerId::from_proto(c.customer_id)
                        .map_err(invalid_metering_id)?,
                    last_seen_at,
                    min_event_at,
                })
            })
            .collect()
    }

    async fn list_tenant_first_events(
        &self,
        tenants: &[TenantEventScan],
    ) -> StoreResult<Vec<TenantFirstIngestedEvent>> {
        use metering_grpc::meteroid::metering::v1::list_tenant_first_events_request::TenantScan;

        let mut client = self.usage_grpc_client.clone();

        let response = client
            .list_tenant_first_events(ListTenantFirstEventsRequest {
                tenants: tenants
                    .iter()
                    .map(|t| TenantScan {
                        tenant_id: t.tenant_id.as_proto(),
                        from: t.from.as_ref().map(ProtoConv::as_proto),
                    })
                    .collect(),
            })
            .await
            .change_context(StoreError::MeteringServiceError)
            .attach("Failed to list tenant first events")?
            .into_inner();

        Ok(response
            .tenants
            .into_iter()
            .filter_map(|t| {
                let tenant_id = TenantId::from_proto(t.tenant_id).ok()?;
                let first_ingested_at = t.first_ingested_at.and_then(|ts| {
                    chrono::DateTime::from_timestamp(ts.seconds, ts.nanos as u32)
                        .map(|dt| dt.naive_utc())
                })?;
                Some(TenantFirstIngestedEvent {
                    tenant_id,
                    first_ingested_at,
                })
            })
            .collect())
    }

    async fn list_customer_usage_thresholds(
        &self,
        tenant_id: &TenantId,
        query: &UsageThresholdLookup,
    ) -> StoreResult<Vec<CustomerFirstIngestedEvent>> {
        use metering_grpc::meteroid::metering::v1::list_customer_usage_thresholds_request::PropertyValues;
        let mut client = self.usage_grpc_client.clone();
        let response = client
            .list_customer_usage_thresholds(ListCustomerUsageThresholdsRequest {
                tenant_id: tenant_id.as_proto(),
                customer_ids: query.customer_ids.iter().map(|id| id.as_proto()).collect(),
                event_code: query.event_code.clone(),
                filters: query
                    .filters
                    .iter()
                    .map(|(property, values)| PropertyValues {
                        property: property.clone(),
                        values: values.clone(),
                    })
                    .collect(),
                sum_property: query.sum_property.clone(),
                threshold: query.threshold,
            })
            .await
            .change_context(StoreError::MeteringServiceError)
            .attach("Failed to list customer usage thresholds")?
            .into_inner();
        Ok(response
            .customers
            .into_iter()
            .filter_map(|c| {
                let customer_id = CustomerId::from_proto(c.customer_id).ok()?;
                let first_ingested_at = chrono::DateTime::parse_from_rfc3339(&c.reached_at)
                    .ok()?
                    .naive_utc();
                Some(CustomerFirstIngestedEvent {
                    customer_id,
                    first_ingested_at,
                })
            })
            .collect())
    }

    async fn list_customer_first_events(
        &self,
        tenant_id: &TenantId,
        customer_ids: &[CustomerId],
    ) -> StoreResult<Vec<CustomerFirstIngestedEvent>> {
        let mut client = self.usage_grpc_client.clone();

        let response = client
            .list_customer_first_events(ListCustomerFirstEventsRequest {
                tenant_id: tenant_id.as_proto(),
                customer_ids: customer_ids.iter().map(|id| id.as_proto()).collect(),
            })
            .await
            .change_context(StoreError::MeteringServiceError)
            .attach("Failed to list customer first events")?
            .into_inner();

        Ok(response
            .customers
            .into_iter()
            .filter_map(|c| {
                let customer_id = CustomerId::from_proto(c.customer_id).ok()?;
                let first_ingested_at = chrono::DateTime::parse_from_rfc3339(&c.first_ingested_at)
                    .ok()?
                    .naive_utc();
                Some(CustomerFirstIngestedEvent {
                    customer_id,
                    first_ingested_at,
                })
            })
            .collect())
    }

    async fn rejected_events_summary(
        &self,
        tenant_id: &TenantId,
        since: chrono::DateTime<chrono::Utc>,
    ) -> StoreResult<RejectedEventsSummary> {
        let request = RejectedEventsSummaryRequest {
            tenant_id: tenant_id.as_proto(),
            since: Some(datetime_to_timestamp(since.naive_utc())),
        };
        let mut client = self.usage_grpc_client.clone();
        let response =
            match tokio::time::timeout(GRPC_TIMEOUT, client.rejected_events_summary(request)).await
            {
                Ok(Ok(response)) => response.into_inner(),
                // A metering service predating the count; callers can tell a rollout from no rejection.
                Ok(Err(status)) if status.code() == tonic::Code::Unimplemented => {
                    return Err(Report::new(StoreError::MeteringNotReady)
                        .attach("the metering service does not count rejected events yet"));
                }
                Ok(Err(status)) => {
                    return Err(Report::new(status)
                        .change_context(StoreError::MeteringServiceError)
                        .attach("Failed to count rejected events"));
                }
                Err(_) => return Err(timed_out("rejected_events_summary")),
            };
        Ok(summarize_rejections(response.reasons))
    }
}

/// Most frequent first; an unknown reason counts as `Other`.
fn summarize_rejections(reasons: Vec<ReasonCount>) -> RejectedEventsSummary {
    let mut by_reason: Vec<(RejectedEventReason, u64)> = Vec::new();
    for count in reasons {
        let reason = match count.reason() {
            MeteringRejectedEventReason::UnknownCustomer => RejectedEventReason::UnknownCustomer,
            MeteringRejectedEventReason::InvalidTimestamp => RejectedEventReason::InvalidTimestamp,
            MeteringRejectedEventReason::InvalidEvent => RejectedEventReason::InvalidEvent,
            MeteringRejectedEventReason::Other | MeteringRejectedEventReason::Unspecified => {
                RejectedEventReason::Other
            }
        };
        match by_reason.iter_mut().find(|(known, _)| *known == reason) {
            Some((_, total)) => *total += count.count,
            None => by_reason.push((reason, count.count)),
        }
    }
    by_reason.retain(|(_, count)| *count > 0);
    // Stable: ties keep metering's order.
    by_reason.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    RejectedEventsSummary {
        total: by_reason.iter().map(|(_, count)| count).sum(),
        by_reason,
    }
}

#[async_trait::async_trait]
impl PendingUsageSource for MeteringUsageClient {
    async fn usage_since(
        &self,
        request: PendingUsageRequest<'_>,
    ) -> StoreResult<Vec<CustomerUsage>> {
        if request.since >= request.until {
            bail!(StoreError::InvalidArgument("invalid window".to_string()));
        }
        if request.customer_ids.is_empty() {
            return Ok(vec![]);
        }

        let grpc_request = pending_usage_request(&request);

        let mut client = self.usage_grpc_client.clone();
        let attributed = Attributed::of(grpc_request.attribution.as_ref());
        let response: QueryMeterResponse =
            match tokio::time::timeout(GRPC_TIMEOUT, client.query_meter(grpc_request)).await {
                Ok(result) => result
                    .change_context(StoreError::MeteringServiceError)
                    .attach("Failed to query meter (pending usage)")?
                    .into_inner(),
                Err(_) => {
                    return Err(error_stack::Report::new(StoreError::MeteringServiceError)
                        .attach("query_meter (pending usage) timed out"));
                }
            };
        ensure_attributed(attributed, &response)?;

        let mut by_customer: HashMap<CustomerId, Vec<GroupedUsageData>> = HashMap::new();
        for usage in response.usage {
            let Some(customer_id) = usage.customer_id else {
                continue;
            };
            let customer_id = CustomerId::from_proto(customer_id).map_err(invalid_metering_id)?;
            let Some(value) = usage.value.and_then(|v| Decimal::try_from(v).ok()) else {
                continue;
            };
            let group = GroupedUsageData {
                value,
                dimensions: usage
                    .dimensions
                    .into_iter()
                    .filter_map(|(k, v)| v.value.filter(|s| !s.is_empty()).map(|v| (k, v)))
                    .collect(),
            };
            by_customer.entry(customer_id).or_default().push(group);
        }

        Ok(by_customer
            .into_iter()
            .map(|(customer_id, groups)| CustomerUsage {
                customer_id,
                groups,
            })
            .collect())
    }
}

/// The read of a live balance, grouped as the invoice reads it so a rate card prices both alike.
fn pending_usage_request(request: &PendingUsageRequest<'_>) -> QueryMeterRequest {
    let metric = request.metric;
    let origin_filter = match request.origin {
        OriginFilter::All => query_meter_request::OriginFilter::All,
    };

    QueryMeterRequest {
        tenant_id: request.tenant_id.as_proto(),
        keep_last_events: request.keep_last_events,
        meter_slug: metric.id.to_string(),
        code: metric.code.clone(),
        meter_aggregation_type: map_aggregation_type(&metric.aggregation_type),
        customer_ids: request
            .customer_ids
            .iter()
            .map(|id| id.as_proto())
            .collect(),
        from: Some(datetime_to_timestamp(request.since)),
        to: Some(datetime_to_timestamp(request.until)),
        group_by_properties: group_by_properties(
            metric,
            request.group_by.into_iter().flat_map(|g| g.split(',')),
        ),
        window_size: QueryWindowSize::AggregateAll.into(),
        timezone: None,
        segmentation_filter: build_segmentation_filter(
            metric.complete_segmentation_matrix().cloned(),
        ),
        filters: build_property_filters(metric.filters.as_ref()),
        value_property: metric.aggregation_key.clone(),
        origin_filter: origin_filter.into(),
        merge_segments: false,
        attribution: build_attribution(&metric.usage_scope),
        ..Default::default()
    }
}

fn invalid_metering_id(e: impl std::fmt::Display) -> error_stack::Report<StoreError> {
    error_stack::Report::new(StoreError::MeteringServiceError)
        .attach(format!("invalid id in metering response: {e}"))
}

fn required_timestamp(ts: Option<prost_types::Timestamp>) -> StoreResult<NaiveDateTime> {
    ts.as_ref().and_then(timestamp_to_datetime).ok_or_else(|| {
        error_stack::Report::new(StoreError::MeteringServiceError)
            .attach("metering returned an event without a valid timestamp")
    })
}

pub fn datetime_to_timestamp(dt: NaiveDateTime) -> prost_types::Timestamp {
    prost_types::Timestamp {
        seconds: dt.and_utc().timestamp(),
        nanos: dt.nanosecond() as i32,
    }
}

#[cfg(test)]
mod build_property_filters_tests {
    use super::*;
    use domain::billable_metrics::{MetricFilter, MetricFilterOp, MetricFilters};

    fn collapse(op: MetricFilterOp) -> PropertyFilter {
        let out = build_property_filters(Some(&MetricFilters(vec![MetricFilter {
            property: "model".to_string(),
            op,
            values: vec!["gpt_4".to_string()],
        }])));
        assert_eq!(out.len(), 1);
        out.into_iter().next().unwrap()
    }

    #[test]
    fn none_and_empty_yield_no_filters() {
        assert!(build_property_filters(None).is_empty());
        assert!(build_property_filters(Some(&MetricFilters(vec![]))).is_empty());
    }

    #[test]
    fn equal_and_in_collapse_to_engine_in() {
        for op in [MetricFilterOp::Equal, MetricFilterOp::In] {
            let f = collapse(op);
            assert_eq!(f.op, property_filter::FilterOp::In as i32);
            assert_eq!(f.property, "model");
            assert_eq!(f.values, vec!["gpt_4".to_string()]);
        }
    }

    #[test]
    fn not_equal_and_not_in_collapse_to_engine_not_in() {
        for op in [MetricFilterOp::NotEqual, MetricFilterOp::NotIn] {
            assert_eq!(collapse(op).op, property_filter::FilterOp::NotIn as i32);
        }
    }
}

#[cfg(test)]
mod attribution_tests {
    use super::*;
    use chrono::NaiveDate;
    use common_domain::timezone::UtcDay;
    use meteroid_domain::{ResourceMatch, ScopeSegment, UsageClaim};

    fn at(day: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day)
            .unwrap()
            .utc_and_hms_opt(0, 0, 0)
            .unwrap()
    }

    #[test]
    fn a_customer_wide_read_sends_no_attribution() {
        assert_eq!(build_attribution(&UsageScope::default()), None);
    }

    #[test]
    fn a_scoped_read_sends_its_segments() {
        let resource = ResourceMatch {
            properties: vec!["site_id".to_owned(), "site".to_owned()],
            value: "s1".to_owned(),
        };
        let attribution = build_attribution(&UsageScope {
            segments: vec![ScopeSegment {
                from: Some(at(1)),
                until: None,
                matching: None,
                excluded: vec![UsageClaim {
                    resource,
                    from: at(1),
                    until: Some(at(15)),
                }],
            }],
        })
        .unwrap();
        assert_eq!(attribution.segments.len(), 1);
        let segment = &attribution.segments[0];
        assert_eq!(segment.from, Some(datetime_to_timestamp(at(1))));
        assert_eq!(segment.to, None);
        assert_eq!(segment.matching, None);
        let claim = &segment.excluded[0];
        assert_eq!(
            (claim.property.as_str(), claim.value.as_str()),
            ("site_id", "s1")
        );
        assert_eq!(claim.fallback_properties, vec!["site".to_owned()]);
        assert_eq!(claim.to, Some(datetime_to_timestamp(at(15))));
    }

    #[test]
    fn an_answer_that_ignored_the_attribution_is_refused() {
        let plain = Attributed::Yes { aliased: false };
        let ignored = QueryMeterResponse {
            usage: vec![],
            attribution_applied: false,
            ..Default::default()
        };
        let applied = QueryMeterResponse {
            usage: vec![],
            attribution_applied: true,
            ..Default::default()
        };
        assert!(matches!(
            ensure_attributed(plain, &ignored)
                .unwrap_err()
                .current_context(),
            StoreError::MeteringNotReady
        ));
        assert!(ensure_attributed(plain, &applied).is_ok());
        assert!(ensure_attributed(Attributed::No, &ignored).is_ok());
    }

    /// A metering service predating alias keys reads the canonical key only: an answer to a read
    /// naming aliases is refused until it applies them.
    #[test]
    fn an_answer_that_ignored_the_alias_keys_is_refused() {
        let resource = ResourceMatch {
            properties: vec!["site_id".to_owned(), "site".to_owned()],
            value: "s1".to_owned(),
        };
        let scope = UsageScope {
            segments: vec![ScopeSegment {
                from: Some(at(1)),
                until: None,
                matching: Some(resource),
                excluded: vec![],
            }],
        };
        let aliased = Attributed::of(build_attribution(&scope).as_ref());
        assert_eq!(aliased, Attributed::Yes { aliased: true });
        let predating = QueryMeterResponse {
            usage: vec![],
            attribution_applied: true,
            ..Default::default()
        };
        assert!(matches!(
            ensure_attributed(aliased, &predating)
                .unwrap_err()
                .current_context(),
            StoreError::MeteringNotReady
        ));
        assert!(ensure_attributed(Attributed::Yes { aliased: false }, &predating).is_ok());
        let applied = QueryMeterResponse {
            fallback_properties_applied: true,
            ..predating
        };
        assert!(ensure_attributed(aliased, &applied).is_ok());
    }
}

#[cfg(test)]
mod metric_usage_tests {
    use super::*;
    use chrono::NaiveDate;
    use common_domain::timezone::UtcDay;
    use common_grpc::meteroid::common::v1::Decimal as ProtoDecimal;
    use metering_grpc::meteroid::metering::v1::query_meter_response::Usage;
    use meteroid_domain::MetricDefinition;
    use meteroid_domain::billable_metrics::{Dimension, SegmentationMatrix};
    use meteroid_domain::enums::BillingMetricAggregateEnum;

    fn at(day: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, day)
            .unwrap()
            .utc_and_hms_opt(0, 0, 0)
            .unwrap()
    }

    fn metric(matrix: Option<SegmentationMatrix>) -> MetricDefinition {
        MetricDefinition {
            code: "api_calls".to_owned(),
            aggregation_type: BillingMetricAggregateEnum::Sum,
            aggregation_key: Some("bytes".to_owned()),
            unit_conversion_factor: Some(1000),
            segmentation_matrix: matrix,
            filters: None,
        }
    }

    fn query<'a>(
        metric: &'a MetricDefinition,
        customers: &'a [CustomerId],
        breakdown: MetricUsageBreakdown,
        top_n: Option<u32>,
    ) -> MetricUsageQuery<'a> {
        MetricUsageQuery {
            metric,
            customer_ids: customers,
            breakdown,
            grain: None,
            top_n,
            period: UsagePeriod {
                start: at(1),
                end: at(8),
            },
            calendar: None,
        }
    }

    fn usage(customer: Option<CustomerId>, value: &str) -> Usage {
        Usage {
            other: customer.is_none(),
            customer_id: customer.map(|id| id.as_proto()),
            value: Some(ProtoDecimal {
                value: value.to_owned(),
            }),
            window_start: Some(datetime_to_timestamp(at(2))),
            window_end: Some(datetime_to_timestamp(at(3))),
            dimensions: HashMap::new(),
        }
    }

    #[test]
    fn a_customer_breakdown_asks_metering_to_group_and_cap() {
        let metric = metric(Some(SegmentationMatrix::Single(Dimension {
            key: "region".to_owned(),
            values: vec!["eu".to_owned()],
        })));
        let request = metric_usage_request(
            &TenantId::default(),
            true,
            &query(&metric, &[], MetricUsageBreakdown::Customer, Some(8)),
        )
        .unwrap();
        assert!(request.group_by_customer);
        assert_eq!(request.top_n, Some(8));
        assert!(request.merge_segments);
        assert!(request.segmentation_filter.is_some());
        assert!(request.keep_last_events);
        assert_eq!(request.window_size(), QueryWindowSize::AggregateAll);
    }

    #[test]
    fn a_customer_and_properties_breakdown_groups_by_both() {
        use common_domain::ids::BaseId;

        let metric = metric(None);
        let customers = [CustomerId::new(), CustomerId::new()];
        let request = metric_usage_request(
            &TenantId::default(),
            false,
            &query(
                &metric,
                &customers,
                MetricUsageBreakdown::CustomerAndProperties(vec![
                    "model".to_owned(),
                    "token_class".to_owned(),
                ]),
                None,
            ),
        )
        .unwrap();
        assert!(request.group_by_customer);
        assert_eq!(request.group_by_properties, vec!["model", "token_class"]);
        assert_eq!(request.customer_ids.len(), 2);
    }

    #[test]
    fn an_incomplete_matrix_restricts_nothing() {
        let metric = metric(Some(SegmentationMatrix::Single(Dimension {
            key: "region".to_owned(),
            values: vec![],
        })));
        let request = metric_usage_request(
            &TenantId::default(),
            false,
            &query(&metric, &[], MetricUsageBreakdown::None, None),
        )
        .unwrap();
        assert!(request.segmentation_filter.is_none());
    }

    #[test]
    fn several_customers_need_a_customer_breakdown() {
        let metric = metric(None);
        let customers = [
            CustomerId::from(uuid::Uuid::from_u128(1)),
            CustomerId::from(uuid::Uuid::from_u128(2)),
        ];
        let refused = metric_usage_request(
            &TenantId::default(),
            false,
            &query(&metric, &customers, MetricUsageBreakdown::None, None),
        );
        assert!(refused.is_err());
        assert!(
            metric_usage_request(
                &TenantId::default(),
                false,
                &query(&metric, &customers, MetricUsageBreakdown::Customer, None),
            )
            .is_ok()
        );
    }

    #[test]
    fn points_carry_the_converted_value_and_the_other_series() {
        let metric = metric(None);
        let customer = CustomerId::from(uuid::Uuid::from_u128(1));
        let response = QueryMeterResponse {
            usage: vec![usage(Some(customer), "2500"), usage(None, "500")],
            attribution_applied: true,
            grouping_applied: true,
            fallback_properties_applied: true,
        };
        let points = metric_usage_points(
            &query(&metric, &[], MetricUsageBreakdown::Customer, Some(1)),
            response,
        )
        .unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].customer_id, Some(customer));
        assert_eq!(points[0].value, Decimal::new(25, 1));
        assert!(!points[0].other);
        assert_eq!(points[1].customer_id, None);
        assert!(points[1].other);
        // A whole-period read spans the requested range, not the first and last event.
        assert_eq!(
            (points[0].window_start, points[0].window_end),
            (at(1), at(8))
        );
    }

    #[test]
    fn only_the_marked_row_is_other_whatever_its_label() {
        let metric = metric(None);
        let labelled = |label: &str, other: bool| {
            let mut row = usage(Some(CustomerId::from(uuid::Uuid::from_u128(1))), "1000");
            row.other = other;
            row.dimensions = [(
                "tier".to_owned(),
                metering_grpc::meteroid::metering::v1::query_meter_response::usage::DimensionValueField {
                    value: Some(label.to_owned()),
                },
            )]
            .into();
            row
        };
        let response = QueryMeterResponse {
            usage: vec![labelled("Other", false), labelled("Other", true)],
            attribution_applied: true,
            grouping_applied: true,
            fallback_properties_applied: true,
        };
        let points = metric_usage_points(
            &query(
                &metric,
                &[],
                MetricUsageBreakdown::Property("tier".to_owned()),
                Some(1),
            ),
            response,
        )
        .unwrap();
        assert_eq!(
            points.iter().map(|p| p.other).collect::<Vec<_>>(),
            vec![false, true]
        );
        assert!(points.iter().all(|p| p.customer_id.is_none()));
    }

    #[test]
    fn a_metering_service_that_ignored_the_grouping_is_refused() {
        let metric = metric(None);
        let response = QueryMeterResponse {
            usage: vec![usage(None, "3000")],
            attribution_applied: true,
            grouping_applied: false,
            fallback_properties_applied: true,
        };
        let refused = metric_usage_points(
            &query(&metric, &[], MetricUsageBreakdown::Customer, Some(5)),
            response,
        )
        .unwrap_err();
        assert!(matches!(
            refused.current_context(),
            StoreError::MeteringNotReady
        ));
    }
}

#[cfg(test)]
mod pending_usage_tests {
    use super::*;
    use chrono::NaiveDate;
    use common_domain::ids::{BaseId, BillableMetricId, ProductFamilyId};
    use common_domain::timezone::UtcDay;
    use meteroid_domain::enums::BillingMetricAggregateEnum;

    fn llm_tokens(rated_dimensions: &[&str]) -> BillableMetric {
        BillableMetric {
            id: BillableMetricId::new(),
            name: "LLM tokens".to_owned(),
            description: None,
            code: "llm_tokens".to_owned(),
            catalog_code: "llm_tokens".to_owned(),
            aggregation_type: BillingMetricAggregateEnum::Sum,
            aggregation_key: Some("tokens".to_owned()),
            unit_conversion_factor: None,
            unit_conversion_rounding: None,
            segmentation_matrix: None,
            filters: None,
            usage_group_key: None,
            usage_breakdown_key: None,
            unit_singular: None,
            unit_plural: None,
            created_at: NaiveDateTime::default(),
            updated_at: None,
            archived_at: None,
            tenant_id: TenantId::new(),
            product_family_id: ProductFamilyId::new(),
            product_id: None,
            usage_scope: Default::default(),
            rated_dimensions: rated_dimensions.iter().map(|d| (*d).to_owned()).collect(),
            attributed_to_type_id: None,
            attribution_property: None,
            measure: Default::default(),
        }
    }

    fn at(hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 27)
            .unwrap()
            .utc_and_hms_opt(hour, 0, 0)
            .unwrap()
    }

    /// The live balance was read without the rate card's keys, every call rated at its `*` rate.
    #[test]
    fn a_live_balance_read_groups_by_the_rate_cards_keys_as_the_invoice_does() {
        let metric = llm_tokens(&["model", "token_class"]);
        let tenant = TenantId::new();
        let customers = [CustomerId::new()];
        let pending = pending_usage_request(&PendingUsageRequest {
            tenant_id: &tenant,
            keep_last_events: false,
            customer_ids: &customers,
            metric: &metric,
            group_by: Some("api_key"),
            since: at(0),
            until: at(1),
            origin: OriginFilter::All,
        });
        assert_eq!(
            pending.group_by_properties,
            vec!["model", "token_class", "api_key"]
        );
        let invoiced = meter_request(
            &tenant,
            false,
            &customers[0],
            &metric,
            Some("api_key"),
            QueryWindowSize::AggregateAll,
            &UsagePeriod {
                start: at(0),
                end: at(1),
            },
        );
        assert_eq!(pending.group_by_properties, invoiced.group_by_properties);
    }

    #[test]
    fn a_pending_read_groups_by_each_of_a_comma_separated_list() {
        let metric = llm_tokens(&["model"]);
        let tenant = TenantId::new();
        let pending = pending_usage_request(&PendingUsageRequest {
            tenant_id: &tenant,
            keep_last_events: false,
            customer_ids: &[CustomerId::new()],
            metric: &metric,
            group_by: Some("api_key,model,region"),
            since: at(0),
            until: at(1),
            origin: OriginFilter::All,
        });
        assert_eq!(
            pending.group_by_properties,
            vec!["model", "api_key", "region"]
        );
    }
}

#[cfg(test)]
mod rejected_events_tests {
    use super::*;

    fn reason_count(reason: MeteringRejectedEventReason, count: u64) -> ReasonCount {
        ReasonCount {
            reason: reason.into(),
            count,
        }
    }

    #[test]
    fn reasons_are_merged_and_sorted_most_frequent_first() {
        let summary = summarize_rejections(vec![
            reason_count(MeteringRejectedEventReason::InvalidTimestamp, 24),
            reason_count(MeteringRejectedEventReason::Unspecified, 2),
            reason_count(MeteringRejectedEventReason::UnknownCustomer, 1180),
            reason_count(MeteringRejectedEventReason::Other, 3),
            reason_count(MeteringRejectedEventReason::InvalidEvent, 0),
        ]);
        assert_eq!(
            summary,
            RejectedEventsSummary {
                total: 1209,
                by_reason: vec![
                    (RejectedEventReason::UnknownCustomer, 1180),
                    (RejectedEventReason::InvalidTimestamp, 24),
                    (RejectedEventReason::Other, 5),
                ],
            }
        );
    }
}
