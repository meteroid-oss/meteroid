//! Usage for `evaluate`, in two passes: the first lists the windows it needs, they are read through
//! the store's usage client, the second prices them. Run inside `transaction_reading_usage_first`
//! the reads are planned before its locks: a pass not served them is redone.

use billing_core::evaluate::{Evaluation, UsageNeed, evaluate};
use billing_core::pricer::{Usage, UsageRead, UsageReads};
use chrono::{DateTime, Utc};
use error_stack::Report;

use super::load::LoadedFacts;
use super::pricer::StorePricer;
use crate::services::clients::usage::UsageClient;
use crate::services::served_usage::ServedUsage;
use crate::store::PgConn;
use meteroid_domain::StoreResult;
use meteroid_domain::UsagePeriod;
use meteroid_domain::errors::StoreError;
use std::collections::HashMap;

/// The usage windows evaluating `loaded` at `now` reads, before any is read.
pub fn plan_usage(loaded: &LoadedFacts, now: DateTime<Utc>) -> StoreResult<Vec<UsageNeed>> {
    Ok(evaluate(&loaded.facts, now, None, &StorePricer)
        .map_err(crate::services::invoice_lines::fees::pricing_error)?
        .usage_needed)
}

/// One window's usage per group as metering returns it, before the metric's conversion, which
/// the pricer applies; an empty window reads nothing, as `fetch_usage` does.
pub async fn read_one(
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    read: &UsageRead,
) -> StoreResult<Usage> {
    let metric = loaded
        .metrics
        .iter()
        .find(|metric| metric.id == read.metric)
        .ok_or_else(|| {
            Report::new(StoreError::ValueNotFound(format!(
                "metric with id {}",
                read.metric
            )))
        })?;
    let period = UsagePeriod {
        start: read.window.from.naive_utc(),
        end: read.window.until.naive_utc(),
    };
    if period.end <= period.start {
        return Ok(Vec::new());
    }
    let usage = client
        .fetch_usage(&loaded.tenant_id, &loaded.customer_id, metric, period)
        .await?;
    Ok(usage
        .data
        .into_iter()
        .map(|group| (group.dimensions.into_iter().collect(), group.value))
        .collect())
}

/// When metering answered each read.
pub type ReadTimes = HashMap<UsageRead, DateTime<Utc>>;

/// Reads `needs` through `client`, the same client and filters `fetch_usage` reads with; a
/// volume agreement member's peers are read on `conn` when a pooled window is still open.
pub async fn read_usage(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    needs: &[UsageNeed],
) -> StoreResult<UsageReads> {
    Ok(read_usage_timed(conn, client, None, loaded, needs).await?.0)
}

/// [`read_usage`] with when metering answered each read: `served`'s own time for a read it
/// serves, made before the caller's transaction, else now.
pub(crate) async fn read_usage_timed(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    served: Option<&ServedUsage>,
    loaded: &LoadedFacts,
    needs: &[UsageNeed],
) -> StoreResult<(UsageReads, ReadTimes)> {
    let mut reads = UsageReads::new();
    let mut times = ReadTimes::new();
    for need in needs {
        if reads.contains(&need.read) {
            continue;
        }
        let usage = read_one(client, loaded, &need.read).await?;
        let served_at = served.and_then(|served| {
            let metric = loaded.metrics.iter().find(|m| m.id == need.read.metric)?;
            let period = UsagePeriod {
                start: need.read.window.from.naive_utc(),
                end: need.read.window.until.naive_utc(),
            };
            served.read_at(&loaded.tenant_id, &loaded.customer_id, metric, &period)
        });
        times.insert(need.read, served_at.unwrap_or_else(common_clock::now));
        reads.insert(need.read, usage);
    }
    let needed: Vec<UsageRead> = needs.iter().map(|need| need.read).collect();
    crate::services::volume_agreements::serve_bases(conn, client, loaded, &mut reads, &needed)
        .await?;
    Ok((reads, times))
}

/// `evaluate` at `now` with the usage of every window it needs, read through `client`.
pub async fn evaluate_reading_usage(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    now: DateTime<Utc>,
) -> StoreResult<Evaluation> {
    let needs = plan_usage(loaded, now)?;
    let reads = read_usage(conn, client, loaded, &needs).await?;
    evaluate(&loaded.facts, now, Some(&reads), &StorePricer)
        .map_err(crate::services::invoice_lines::fees::pricing_error)
}

/// What a usage line was priced over, to read its usage again grouped by its metric's
/// breakdown key: its metric, the window its charges read, and its rates by dimension.
pub(super) struct BreakdownRead {
    metric: common_domain::ids::BillableMetricId,
    /// Its metric's conversion, for the subscription's currency.
    factor: Option<i32>,
    window: billing_core::pricer::UsageWindow,
    rated: Option<billing_core::pricing::CardRates>,
}

impl BreakdownRead {
    /// None for a line of no usage fee, or of usage read over no window.
    pub(super) fn of(
        charges: &[&billing_core::evaluate::Charge],
        fee: &super::pricer::StoreFee,
    ) -> Option<Self> {
        let meteroid_domain::SubscriptionFee::Usage { metric_id, .. } = &fee.fee else {
            return None;
        };
        let windows = charges.iter().filter_map(|charge| charge.usage);
        let from = windows.clone().map(|window| window.from).min()?;
        let until = windows.map(|window| window.until).max()?;
        Some(BreakdownRead {
            metric: *metric_id,
            factor: fee.conversion.factor,
            window: billing_core::pricer::UsageWindow { from, until },
            rated: fee
                .rate_card
                .clone()
                .map(|card| billing_core::pricing::CardRates {
                    on: fee.timezone_history.day_of(from),
                    ..card
                }),
        })
    }
}

/// Breaks each usage line down by its metric's breakdown key, the breakdown
/// read apart from the usage it was priced on. A breakdown bills nothing, so a line it cannot
/// be read for goes out without it.
pub(super) async fn attach_breakdowns(
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    lines: &mut [(meteroid_domain::LineItem, Option<BreakdownRead>)],
) {
    for (line, read) in lines.iter_mut() {
        let Some(read) = read else {
            continue;
        };
        let Some(metric) = loaded
            .metrics
            .iter()
            .find(|metric| metric.id == read.metric)
        else {
            continue;
        };
        let Some(key) = metric.usage_breakdown_key.as_deref() else {
            continue;
        };
        let period = UsagePeriod {
            start: read.window.from.naive_utc(),
            end: read.window.until.naive_utc(),
        };
        if period.end <= period.start {
            continue;
        }
        match client
            .fetch_usage_grouped_by(&loaded.tenant_id, &loaded.customer_id, metric, key, period)
            .await
        {
            Ok(usage) => {
                line.usage_breakdown = crate::services::invoice_lines::component::line_breakdown(
                    line.group_by_dimensions.as_ref(),
                    read.factor,
                    key,
                    read.rated.as_ref(),
                    &usage.data,
                );
            }
            Err(error) => log::warn!(
                "Billing metric {} without its usage breakdown: {error:?}",
                metric.id
            ),
        }
    }
}
