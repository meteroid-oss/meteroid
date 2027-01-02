use crate::repositories::credit::customer_credit::normalized_currency;
use crate::repositories::subscriptions::SubscriptionInterface;
use crate::services::ServicesEdge;
use crate::services::clients::usage::{GroupedUsageData, TenantUsageGrain, UsageSeriesPoint};
use crate::services::credit::billing_windows::{
    OnMissingRate, PlannedWindow, price_window_groups, windows_at,
};
use crate::services::entitlements::USAGE_FETCH_CONCURRENCY;
use crate::services::invoice_lines::component::{
    PinnedPrices, is_usage_based_line, unrounded_units,
};
use crate::services::invoice_lines::invoice_lines::BilledSpan;
use crate::services::invoices::upcoming::upcoming_invoice_details_on;
use crate::services::usage_grouping::foldable;
use crate::store::PgConn;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use common_domain::ids::{BaseId, CustomerId, SubscriptionId, TenantId, WalletId};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::customer_credit::CustomerCreditAccountRow;
use diesel_models::query::credit_usage::{
    ConsolidatedDrafts, RecurringInvoiceCycle, list_draft_recurring_periods,
    list_recurring_invoice_cycles,
};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use futures::stream::{self, StreamExt, TryStreamExt};
use meteroid_domain::StoreResult;
use meteroid_domain::credit_outlook::UpcomingChange;
use meteroid_domain::enums::SubscriptionStatusEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::usage_costs::{WalletDailyUsage, WalletDailyUsageCost, WalletUsageSpan};
use meteroid_domain::{BillableMetric, LineItem, SubscriptionDetails, UsagePeriod};
use rust_decimal::Decimal;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_RANGE: Duration = Duration::days(93);
const MAX_BILLING_PERIOD: Duration = Duration::days(366);
/// A billing period is at most a year; the guard only stops a malformed window.
const MAX_WINDOW_DAYS: usize = 400;

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

/// `[from, to)` is ordered and 93 days at most.
pub fn validate_range(from: NaiveDateTime, to: NaiveDateTime) -> StoreResult<()> {
    if from >= to {
        return Err(invalid("`from` must be before `to`"));
    }
    if to - from > MAX_RANGE {
        return Err(invalid("the range cannot exceed 93 days"));
    }
    Ok(())
}

/// Usage in the unit it is priced in; a metric of money in minor units stays raw without a window
/// to read the currency of.
pub fn billed_units(
    metric: &BillableMetric,
    window: Option<&PlannedWindow>,
    units: Decimal,
) -> Decimal {
    let factor = window.map_or(metric.unit_conversion_factor, |window| {
        metric.conversion_factor(window.money_precision())
    });
    unrounded_units(factor, units)
}

/// The key of a group of dimensions, the same whatever their order.
pub fn rating_key(dimensions: &HashMap<String, String>) -> String {
    let mut entries = dimensions.iter().collect::<Vec<_>>();
    entries.sort();
    entries
        .into_iter()
        .map(|(key, value)| format!("{key}\u{1f}{value}"))
        .collect::<Vec<_>>()
        .join("\u{1e}")
}

impl ServicesEdge {
    /// The usage windows of the subscription's next invoice, on the basis its preview is computed
    /// on: none while it invoices nothing, the final invoice's when a stop is scheduled first.
    pub(crate) async fn next_invoice_windows(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
    ) -> StoreResult<Vec<PlannedWindow>> {
        if !matches!(
            details.subscription.status,
            SubscriptionStatusEnum::Active | SubscriptionStatusEnum::TrialActive
        ) {
            return Ok(Vec::new());
        }
        let basis = self.services.next_invoice_basis(conn, details).await?;
        let span = basis.span();
        let (billed, invoice_date, span) = match basis.change {
            Some(UpcomingChange::Ends { billed: false, .. }) => return Ok(Vec::new()),
            Some(UpcomingChange::Ends { .. }) | None => (basis.details, basis.invoice_date, span),
            // The change applies at the period's end: the usage up to it is billed as it is now.
            Some(_) => {
                let (billed, invoice_date) = upcoming_invoice_details_on(conn, details).await?;
                (billed, invoice_date, BilledSpan::Period)
            }
        };
        windows_at(
            conn,
            self.services.usage_client.as_ref(),
            &billed,
            invoice_date,
            span,
        )
        .await
    }

    /// The usage windows of the customer's upcoming invoices and of its recurring invoices dated
    /// in `[anchor_from, anchor_before + one billing period)`, derived by the invoicer's own
    /// period math.
    pub(crate) async fn customer_windows(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        anchor_from: NaiveDate,
        anchor_before: NaiveDate,
    ) -> StoreResult<Vec<PlannedWindow>> {
        let mut details = HashMap::new();
        let mut windows = Vec::new();

        let active = SubscriptionRow::find_active_by_customer(conn, customer_id, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        for subscription in active {
            let subscription_details = self
                .store
                .get_subscription_details_with_conn(conn, tenant_id, subscription.id)
                .await?;
            windows.extend(
                self.next_invoice_windows(conn, &subscription_details)
                    .await?,
            );
            details.insert(subscription.id, subscription_details);
        }

        let cycles = list_recurring_invoice_cycles(
            conn,
            tenant_id,
            customer_id,
            anchor_from,
            anchor_before + MAX_BILLING_PERIOD,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        for cycle in cycles {
            // Only invoices that pin their cycle are replayed.
            if cycle
                .cycle_index
                .and_then(|index| u32::try_from(index).ok())
                .is_none()
            {
                continue;
            }
            if let Entry::Vacant(slot) = details.entry(cycle.subscription_id) {
                slot.insert(
                    self.store
                        .get_subscription_details_with_conn(conn, tenant_id, cycle.subscription_id)
                        .await?,
                );
            }
            let subscription_details = &details[&cycle.subscription_id];
            let invoice_type: meteroid_domain::enums::InvoiceType =
                cycle.invoice_type.clone().into();
            let (anchor, span) = crate::services::invoice_lines::invoice_lines::billed_at(
                conn,
                &subscription_details.subscription.timezone_history,
                tenant_id,
                cycle.subscription_id,
                BilledSpan::of(&invoice_type),
                cycle.anchor,
            )
            .await?;
            windows.extend(
                windows_at(
                    conn,
                    self.services.usage_client.as_ref(),
                    subscription_details,
                    anchor,
                    span,
                )
                .await?,
            );
        }

        let mut seen = HashSet::new();
        windows.retain(|window| {
            seen.insert((
                window.subscription_id,
                window.sub_component_id.map(|id| id.as_uuid()),
                window.sub_add_on_id.map(|id| id.as_uuid()),
                window.metric.id,
                window.period.start,
            ))
        });
        Ok(windows)
    }
}

/// The unit prices operators pinned on the customer's draft invoices, by the period they bill.
pub async fn draft_pinned_prices(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
) -> StoreResult<HashMap<(SubscriptionId, NaiveDate), PinnedPrices>> {
    let mut pins: HashMap<(SubscriptionId, NaiveDate), PinnedPrices> = HashMap::new();
    // A consolidated draft's lines are those its parent billed, the parent naming no subscription.
    for draft in
        list_draft_recurring_periods(conn, tenant_id, customer_id, ConsolidatedDrafts::Include)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    {
        let lines = serde_json::from_value::<Vec<LineItem>>(draft.line_items).map_err(|error| {
            Report::new(StoreError::SerdeError(
                "Failed to deserialize line_items".to_owned(),
                error,
            ))
        })?;
        let mut by_period: HashMap<NaiveDate, Vec<LineItem>> = HashMap::new();
        for line in lines.into_iter().filter(is_usage_based_line) {
            by_period.entry(line.start_date).or_default().push(line);
        }
        for (period_start, lines) in by_period {
            pins.entry((draft.subscription_id, period_start))
                .or_default()
                .add_lines(&lines, draft.tax_inclusive);
        }
    }
    Ok(pins)
}

/// One billing day of a window: the usage up to `until` (the next day's start, or the window's
/// end) is what the day closes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DayCut {
    date: NaiveDate,
    until: NaiveDateTime,
}

/// The billing days `[from, to)` spans.
fn day_cuts(
    timezone_history: &TimezoneHistory,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Vec<DayCut> {
    let mut cuts = Vec::new();
    let mut date = timezone_history.day_of(from.and_utc());
    while timezone_history.start_of(date).naive_utc() < to && cuts.len() < MAX_WINDOW_DAYS {
        let next = date + Duration::days(1);
        cuts.push(DayCut {
            date,
            until: timezone_history.start_of(next).naive_utc().min(to),
        });
        date = next;
    }
    cuts
}

/// The usage a window reads as of a day's end, from its start.
#[derive(Debug, Clone)]
struct Closing {
    cut: DayCut,
    usage: Vec<GroupedUsageData>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DailyCost {
    date: NaiveDate,
    quantity: Decimal,
    amount_minor: i64,
}

fn billed_total(window: &PlannedWindow, usage: &[GroupedUsageData]) -> Decimal {
    let metric = &window.metric;
    usage
        .iter()
        .map(|group| billed_units(metric, Some(window), group.value))
        .sum()
}

/// What each day adds to the window: the price of its usage up to the day's end less the price up
/// to the day's start, both priced as the invoice prices the window. The days add up to the
/// window's price and units whatever the pricing model (tiers, volume, packages, capacity); a day
/// is negative when a volume tier lowers the rate of the whole period. `opening` is the usage from
/// the window's start up to the first day, when the days start later.
fn cumulative_daily_costs(
    window: &PlannedWindow,
    pinned: &PinnedPrices,
    opening: Option<(NaiveDateTime, Vec<GroupedUsageData>)>,
    closings: Vec<Closing>,
) -> StoreResult<Vec<DailyCost>> {
    let (mut cost, mut units) = match opening {
        Some((until, usage)) => {
            let units = billed_total(window, &usage);
            (
                price_window_groups(window, until, usage, pinned, OnMissingRate::LeaveOut)?,
                units,
            )
        }
        None => (0, Decimal::ZERO),
    };
    let mut days = Vec::with_capacity(closings.len());
    for closing in closings {
        let closing_units = billed_total(window, &closing.usage);
        let closing_cost = price_window_groups(
            window,
            closing.cut.until,
            closing.usage,
            pinned,
            OnMissingRate::LeaveOut,
        )?;
        days.push(DailyCost {
            date: closing.cut.date,
            quantity: closing_units - units,
            amount_minor: closing_cost
                .checked_sub(cost)
                .ok_or_else(|| invalid("usage cost exceeds the supported range"))?,
        });
        cost = closing_cost;
        units = closing_units;
    }
    Ok(days)
}

fn add_usage(
    running: &mut BTreeMap<String, GroupedUsageData>,
    value: Decimal,
    dimensions: &HashMap<String, String>,
) {
    running
        .entry(rating_key(dimensions))
        .or_insert_with(|| GroupedUsageData {
            value: Decimal::ZERO,
            dimensions: dimensions.clone(),
        })
        .value += value;
}

/// A summable metric's usage at each day's end: the opening plus the daily points so far, per
/// group of the dimensions it is priced by.
fn running_usage(
    timezone_history: &TimezoneHistory,
    opening: &[GroupedUsageData],
    points: &[UsageSeriesPoint],
    cuts: &[DayCut],
) -> Vec<Closing> {
    let mut running = BTreeMap::new();
    for group in opening {
        add_usage(&mut running, group.value, &group.dimensions);
    }
    let mut by_day: BTreeMap<NaiveDate, Vec<&UsageSeriesPoint>> = BTreeMap::new();
    for point in points {
        by_day
            .entry(timezone_history.day_of(point.window_start.and_utc()))
            .or_default()
            .push(point);
    }
    cuts.iter()
        .map(|cut| {
            for point in by_day.remove(&cut.date).unwrap_or_default() {
                add_usage(&mut running, point.value, &point.dimensions);
            }
            Closing {
                cut: *cut,
                usage: running.values().cloned().collect(),
            }
        })
        .collect()
}

/// A window with the instants its usage is read over.
struct ReadWindow {
    window: PlannedWindow,
    from: NaiveDateTime,
    to: NaiveDateTime,
}

impl ServicesEdge {
    /// The wallet's usage per day, subscription, metric and product over `span`: every usage
    /// window charged in the wallet's denomination (its currency, or its credit unit for usage
    /// priced in credits), free fees aside, priced as its invoice prices it, before tax, and
    /// attributed to days by `cumulative_daily_costs`. With `subscription_id`, that subscription's
    /// windows only.
    pub async fn wallet_daily_usage_costs(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        wallet_id: WalletId,
        subscription_id: Option<SubscriptionId>,
        span: WalletUsageSpan,
    ) -> StoreResult<WalletDailyUsage> {
        let (timezone_history, windows, pins) = {
            let mut conn = self.store.get_conn().await?;
            let timezone_history = diesel_models::customers::CustomerRow::timezone_history_of(
                &mut conn,
                tenant_id,
                customer_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
            let wallet = CustomerCreditAccountRow::find_by_id(&mut conn, tenant_id, wallet_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .filter(|account| account.customer_id == customer_id)
                .ok_or_else(|| Report::new(StoreError::ValueNotFound("wallet".to_owned())))?;
            if let Some(subscription_id) = subscription_id {
                let subscription =
                    SubscriptionRow::get_subscription_by_id(&mut conn, &tenant_id, subscription_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?
                        .subscription;
                if subscription.customer_id != customer_id {
                    return Err(invalid("the subscription belongs to another customer"));
                }
            }
            let denomination = normalized_currency(&wallet.currency);
            let windows = self
                .span_windows(
                    &mut conn,
                    tenant_id,
                    customer_id,
                    &timezone_history,
                    subscription_id,
                    span,
                )
                .await?
                .into_iter()
                .filter(|read| read.window.currency == denomination && !read.window.fee.is_free())
                .collect::<Vec<_>>();
            let pins = if windows.is_empty() {
                HashMap::new()
            } else {
                draft_pinned_prices(&mut conn, tenant_id, customer_id).await?
            };
            (timezone_history, windows, pins)
        };
        let today = timezone_history.day_of(common_clock::now());
        let today_ends = timezone_history
            .start_of(today + Duration::days(1))
            .naive_utc();

        let (from, to) = match span {
            WalletUsageSpan::Days { from, to } => (Some(from), Some(to)),
            WalletUsageSpan::CurrentPeriod | WalletUsageSpan::PreviousPeriod => (
                windows
                    .iter()
                    .map(|read| timezone_history.day_of(read.from.and_utc()))
                    .min(),
                windows
                    .iter()
                    .map(|read| day_after(&timezone_history, read.to))
                    .max(),
            ),
        };

        let mut totals: BTreeMap<
            (NaiveDate, uuid::Uuid, uuid::Uuid, Option<uuid::Uuid>),
            WalletDailyUsageCost,
        > = BTreeMap::new();
        for read in &windows {
            let window = &read.window;
            let pinned = pins
                .get(&(window.subscription_id, window.period.start))
                .cloned()
                .unwrap_or_default();
            let days = self
                .window_daily_costs(
                    tenant_id,
                    customer_id,
                    &timezone_history,
                    window,
                    &pinned,
                    read.from,
                    read.to.min(today_ends),
                )
                .await?;
            for day in days {
                if day.amount_minor == 0 && day.quantity.is_zero() {
                    continue;
                }
                let row = totals
                    .entry((
                        day.date,
                        window.subscription_id.as_uuid(),
                        window.metric.id.as_uuid(),
                        window.product_id.map(|id| id.as_uuid()),
                    ))
                    .or_insert_with(|| WalletDailyUsageCost {
                        date: day.date,
                        subscription_id: window.subscription_id,
                        metric_id: window.metric.id,
                        metric_name: window.metric.name.clone(),
                        product_id: window.product_id,
                        quantity: Decimal::ZERO,
                        amount_minor: 0,
                    });
                row.quantity += day.quantity;
                row.amount_minor = row
                    .amount_minor
                    .checked_add(day.amount_minor)
                    .ok_or_else(|| invalid("usage cost exceeds the supported range"))?;
            }
        }
        Ok(WalletDailyUsage {
            from,
            to,
            rows: totals.into_values().collect(),
        })
    }

    /// The windows `span` covers for the customer's subscriptions (or `subscription_id`'s), each
    /// with the instants it is read over.
    async fn span_windows(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        timezone_history: &TimezoneHistory,
        subscription_id: Option<SubscriptionId>,
        span: WalletUsageSpan,
    ) -> StoreResult<Vec<ReadWindow>> {
        let in_scope = |id: SubscriptionId| subscription_id.is_none_or(|scoped| scoped == id);
        let whole = |window: PlannedWindow| ReadWindow {
            from: window.start,
            to: window.end,
            window,
        };
        match span {
            WalletUsageSpan::CurrentPeriod => {
                let active = SubscriptionRow::find_active_by_customer(conn, customer_id, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                let mut windows = Vec::new();
                for subscription in active.iter().filter(|s| in_scope(s.id)) {
                    let details = self
                        .store
                        .get_subscription_details_with_conn(conn, tenant_id, subscription.id)
                        .await?;
                    windows.extend(self.next_invoice_windows(conn, &details).await?);
                }
                Ok(windows.into_iter().map(whole).collect())
            }
            WalletUsageSpan::PreviousPeriod => {
                let active = SubscriptionRow::find_active_by_customer(conn, customer_id, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
                    .into_iter()
                    .filter(|s| in_scope(s.id))
                    .collect::<Vec<_>>();
                let earliest = active.iter().map(|s| s.current_period_start).min();
                let latest = active.iter().map(|s| s.current_period_start).max();
                let (Some(earliest), Some(latest)) = (earliest, latest) else {
                    return Ok(Vec::new());
                };
                let cycles = list_recurring_invoice_cycles(
                    conn,
                    tenant_id,
                    customer_id,
                    earliest,
                    latest + Duration::days(1),
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
                let mut windows = Vec::new();
                for subscription in &active {
                    if opening_cycle(&cycles, subscription.id, subscription.current_period_start)
                        .is_none()
                    {
                        continue;
                    }
                    let details = self
                        .store
                        .get_subscription_details_with_conn(conn, tenant_id, subscription.id)
                        .await?;
                    windows.extend(
                        windows_at(
                            conn,
                            self.services.usage_client.as_ref(),
                            &details,
                            subscription.current_period_start,
                            BilledSpan::Period,
                        )
                        .await?,
                    );
                }
                Ok(windows.into_iter().map(whole).collect())
            }
            WalletUsageSpan::Days { from, to } => {
                let start = timezone_history.start_of(from).naive_utc();
                let end = timezone_history.start_of(to).naive_utc();
                validate_range(start, end)?;
                Ok(self
                    .customer_windows(conn, tenant_id, customer_id, from, to)
                    .await?
                    .into_iter()
                    .filter(|window| {
                        in_scope(window.subscription_id) && window.start < end && window.end > start
                    })
                    .map(|window| ReadWindow {
                        from: window.start.max(start),
                        to: window.end.min(end),
                        window,
                    })
                    .collect())
            }
        }
    }

    /// What each day of `[from, to)` adds to the window's cost (see `cumulative_daily_costs`). A
    /// summable metric is read once per day; another is read from the window's start up to the
    /// end of each day it received events, those reads running side by side.
    async fn window_daily_costs(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        timezone_history: &TimezoneHistory,
        window: &PlannedWindow,
        pinned: &PinnedPrices,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> StoreResult<Vec<DailyCost>> {
        let cuts = day_cuts(timezone_history, from, to);
        let Some(last) = cuts.last() else {
            return Ok(Vec::new());
        };
        let usage_client = &self.services.usage_client;
        let metric = &window.metric;
        let opening = if from > window.start {
            Some(
                usage_client
                    .fetch_usage(
                        &tenant_id,
                        &customer_id,
                        metric,
                        UsagePeriod {
                            start: window.start,
                            end: from,
                        },
                    )
                    .await?
                    .data,
            )
        } else {
            None
        };
        let series = usage_client
            .fetch_usage_series(
                &tenant_id,
                &customer_id,
                metric,
                None,
                TenantUsageGrain::Day,
                UsagePeriod {
                    start: from,
                    end: last.until,
                },
                timezone_history,
            )
            .await?;
        let closings = if foldable(&metric.aggregation_type) {
            running_usage(
                timezone_history,
                opening.as_deref().unwrap_or_default(),
                &series,
                &cuts,
            )
        } else {
            let active = series
                .iter()
                .map(|point| timezone_history.day_of(point.window_start.and_utc()))
                .collect::<HashSet<_>>();
            let reads = cuts
                .iter()
                .filter(|cut| active.contains(&cut.date))
                .map(|cut| {
                    usage_client.fetch_usage(
                        &tenant_id,
                        &customer_id,
                        metric,
                        UsagePeriod {
                            start: window.start,
                            end: cut.until,
                        },
                    )
                })
                .collect::<Vec<_>>();
            let mut read = stream::iter(reads)
                .buffered(USAGE_FETCH_CONCURRENCY)
                .try_collect::<Vec<_>>()
                .await?
                .into_iter();
            let mut usage = opening.clone().unwrap_or_default();
            let mut closings = Vec::with_capacity(cuts.len());
            for cut in &cuts {
                if active.contains(&cut.date)
                    && let Some(closing) = read.next()
                {
                    usage = closing.data;
                }
                closings.push(Closing {
                    cut: *cut,
                    usage: usage.clone(),
                });
            }
            closings
        };
        cumulative_daily_costs(window, pinned, opening.map(|usage| (from, usage)), closings)
    }
}

/// The day after the last one `[.., to)` touches.
fn day_after(timezone_history: &TimezoneHistory, to: NaiveDateTime) -> NaiveDate {
    let day = timezone_history.day_of(to.and_utc());
    if timezone_history.start_of(day).naive_utc() == to {
        day
    } else {
        day + Duration::days(1)
    }
}

/// The cycle of the subscription's recurring invoice dated at its current period's start: the one
/// billing its previous period's usage, closed fees included.
fn opening_cycle(
    cycles: &[RecurringInvoiceCycle],
    subscription_id: SubscriptionId,
    current_period_start: NaiveDate,
) -> Option<u32> {
    cycles
        .iter()
        .filter(|cycle| {
            cycle.subscription_id == subscription_id
                && cycle.anchor == current_period_start
                && matches!(
                    cycle.invoice_type,
                    diesel_models::enums::InvoiceType::Recurring
                )
        })
        .find_map(|cycle| {
            cycle
                .cycle_index
                .and_then(|index| u32::try_from(index).ok())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::invoice_lines::invoice_lines::MeteredFee;
    use common_domain::ids::{BillableMetricId, ProductFamilyId};
    use common_domain::timezone::UtcDay;
    use meteroid_domain::Period;
    use meteroid_domain::UsagePricingModel;
    use meteroid_domain::enums::BillingMetricAggregateEnum;
    use meteroid_domain::price_components::TierRow;
    use rust_decimal_macros::dec;

    fn june(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 6, 1).unwrap() + Duration::days(i64::from(day) - 1)
    }

    fn midnight(day: u32) -> NaiveDateTime {
        common_domain::timezone::Timezone::UTC
            .start_of(june(day))
            .naive_utc()
    }

    fn metric() -> BillableMetric {
        BillableMetric {
            attributed_to_type_id: None,
            attribution_property: None,
            measure: Default::default(),
            id: BillableMetricId::new(),
            name: "API calls".to_owned(),
            description: None,
            code: "api_calls".to_owned(),
            catalog_code: "api_calls".to_owned(),
            aggregation_type: BillingMetricAggregateEnum::Sum,
            aggregation_key: Some("n".to_owned()),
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
            rated_dimensions: Vec::new(),
        }
    }

    fn window_over(
        subscription_id: SubscriptionId,
        model: UsagePricingModel,
        start: NaiveDate,
        end: NaiveDate,
    ) -> PlannedWindow {
        PlannedWindow {
            subscription_id,
            metric: metric(),
            fee: MeteredFee::Usage(model),
            sub_component_id: None,
            sub_add_on_id: None,
            product_id: None,
            tax_inclusive: false,
            taxes: Vec::new(),
            period: Period { start, end },
            start: common_domain::timezone::Timezone::UTC
                .start_of(start)
                .naive_utc(),
            end: common_domain::timezone::Timezone::UTC
                .start_of(end)
                .naive_utc(),
            currency: "USD".to_owned(),
            precision: 2,
            overage: None,
            card: None,
            pool: None,
        }
    }

    fn june_window(model: UsagePricingModel) -> PlannedWindow {
        window_over(SubscriptionId::new(), model, june(1), june(31))
    }

    /// 1.00 per unit up to 100 units, 0.50 past them.
    fn two_tiers() -> Vec<TierRow> {
        [(0, dec!(1)), (100, dec!(0.5))]
            .into_iter()
            .map(|(first_unit, rate)| TierRow {
                first_unit,
                rate,
                flat_fee: None,
                flat_cap: None,
            })
            .collect()
    }

    fn usage(value: Decimal) -> Vec<GroupedUsageData> {
        vec![GroupedUsageData {
            value,
            dimensions: HashMap::new(),
        }]
    }

    fn point(day: u32, value: Decimal, region: Option<&str>) -> UsageSeriesPoint {
        UsageSeriesPoint {
            window_start: midnight(day),
            value,
            dimensions: region
                .map(|region| HashMap::from([("region".to_owned(), region.to_owned())]))
                .unwrap_or_default(),
        }
    }

    /// The days of a window read from its start, `units[i]` metered on June `i + 1`.
    fn days_of(window: &PlannedWindow, units: &[Decimal]) -> Vec<DailyCost> {
        let cuts = day_cuts(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            window.start,
            midnight(units.len() as u32 + 1),
        );
        let points = units
            .iter()
            .enumerate()
            .map(|(index, value)| point(index as u32 + 1, *value, None))
            .collect::<Vec<_>>();
        cumulative_daily_costs(
            window,
            &PinnedPrices::default(),
            None,
            running_usage(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                &[],
                &points,
                &cuts,
            ),
        )
        .unwrap()
    }

    fn period_price(window: &PlannedWindow, units: Decimal) -> i64 {
        price_window_groups(
            window,
            window.end,
            usage(units),
            &PinnedPrices::default(),
            OnMissingRate::LeaveOut,
        )
        .unwrap()
    }

    fn amounts(days: &[DailyCost]) -> Vec<i64> {
        days.iter().map(|day| day.amount_minor).collect()
    }

    #[test]
    fn a_metric_filter_reads_an_absent_property_as_empty_like_clickhouse() {
        use meteroid_domain::billable_metrics::{MetricFilter, MetricFilterOp, MetricFilters};
        let filter = |op, values: &[&str]| {
            MetricFilters(vec![MetricFilter {
                property: "tier".to_owned(),
                op,
                values: values.iter().map(|v| (*v).to_owned()).collect(),
            }])
        };
        let absent = HashMap::new();
        let empty = HashMap::from([("tier".to_owned(), String::new())]);
        let pro = HashMap::from([("tier".to_owned(), "pro".to_owned())]);

        let in_empty = filter(MetricFilterOp::In, &[""]);
        assert!(in_empty.admits(&absent));
        assert!(in_empty.admits(&empty));
        assert!(!in_empty.admits(&pro));

        let not_in_empty = filter(MetricFilterOp::NotIn, &[""]);
        assert!(!not_in_empty.admits(&absent));
        assert!(!not_in_empty.admits(&empty));
        assert!(not_in_empty.admits(&pro));

        assert!(!filter(MetricFilterOp::Equal, &["pro"]).admits(&absent));
        for op in [MetricFilterOp::In, MetricFilterOp::NotIn] {
            assert!(
                filter(op, &[]).admits(&absent),
                "metering skips a filter without values"
            );
        }
    }

    #[test]
    fn graduated_tiers_give_each_day_what_it_adds_to_the_period_price() {
        let window = june_window(UsagePricingModel::Tiered {
            tiers: two_tiers(),
            block_size: None,
        });
        let days = days_of(&window, &[dec!(60), dec!(60), dec!(60)]);

        // 60 at 1.00; 40 at 1.00 and 20 at 0.50; 60 at 0.50.
        assert_eq!(amounts(&days), vec![6_000, 5_000, 3_000]);
        assert_eq!(
            days.iter().map(|day| day.date).collect::<Vec<_>>(),
            vec![june(1), june(2), june(3)]
        );
        assert_eq!(period_price(&window, dec!(180)), 14_000);
        assert_eq!(
            days.iter().map(|day| day.amount_minor).sum::<i64>(),
            period_price(&window, dec!(180))
        );
        assert_eq!(
            days.iter().map(|day| day.quantity).sum::<Decimal>(),
            dec!(180)
        );
    }

    #[test]
    fn a_volume_tier_reached_mid_period_lowers_that_day_and_the_days_still_sum_to_the_period() {
        let window = june_window(UsagePricingModel::Volume {
            tiers: two_tiers(),
            block_size: None,
        });
        let days = days_of(&window, &[dec!(60), dec!(50), dec!(70)]);

        // 60 at 1.00 is 60.00; 110 at 0.50 is 55.00; 180 at 0.50 is 90.00.
        assert_eq!(amounts(&days), vec![6_000, -500, 3_500]);
        assert_eq!(
            days.iter().map(|day| day.amount_minor).sum::<i64>(),
            period_price(&window, dec!(180))
        );
    }

    /// 2% of each day's amount, a refund day crediting its share back.
    #[test]
    fn a_percentage_day_costs_its_share_of_its_amount() {
        let window = june_window(UsagePricingModel::Percentage { percent: dec!(2) });
        let days = days_of(&window, &[dec!(100), dec!(-150), dec!(60)]);
        assert_eq!(amounts(&days), vec![200, -300, 120]);
        assert_eq!(period_price(&window, dec!(10)), 20);
    }

    #[test]
    fn a_price_from_events_costs_each_day_its_amount() {
        let window = june_window(UsagePricingModel::Dynamic);
        assert_eq!(
            amounts(&days_of(&window, &[dec!(12.34), dec!(-2.34)])),
            vec![1_234, -234]
        );
    }

    #[test]
    fn per_unit_days_cost_their_own_usage() {
        let window = june_window(UsagePricingModel::PerUnit { rate: dec!(0.25) });
        let days = days_of(&window, &[dec!(4), dec!(0), dec!(8)]);

        assert_eq!(amounts(&days), vec![100, 0, 200]);
        assert_eq!(period_price(&window, dec!(12)), 300);
    }

    #[test]
    fn days_starting_after_the_window_count_from_the_usage_before_them() {
        let window = june_window(UsagePricingModel::Tiered {
            tiers: two_tiers(),
            block_size: None,
        });
        let cuts = day_cuts(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            midnight(3),
            midnight(4),
        );
        let closings = running_usage(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            &usage(dec!(90)),
            &[point(3, dec!(20), None)],
            &cuts,
        );

        let days = cumulative_daily_costs(
            &window,
            &PinnedPrices::default(),
            Some((midnight(3), usage(dec!(90)))),
            closings,
        )
        .unwrap();

        // 90 units before June 3; its 20 are 10 at 1.00 and 10 at 0.50.
        assert_eq!(
            days,
            vec![DailyCost {
                date: june(3),
                quantity: dec!(20),
                amount_minor: 1_500,
            }]
        );
    }

    #[test]
    fn running_usage_accumulates_each_group_apart() {
        let cuts = day_cuts(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            midnight(1),
            midnight(4),
        );
        let opening = vec![GroupedUsageData {
            value: dec!(5),
            dimensions: HashMap::from([("region".to_owned(), "eu".to_owned())]),
        }];
        let points = [
            point(1, dec!(1), Some("eu")),
            point(1, dec!(2), Some("us")),
            point(3, dec!(4), Some("eu")),
        ];

        let closings = running_usage(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            &opening,
            &points,
            &cuts,
        );

        let by_region = |closing: &Closing| {
            let mut regions = closing
                .usage
                .iter()
                .map(|group| (group.dimensions["region"].clone(), group.value))
                .collect::<Vec<_>>();
            regions.sort();
            regions
        };
        assert_eq!(closings.len(), 3);
        let expected_day_1 = vec![("eu".to_owned(), dec!(6)), ("us".to_owned(), dec!(2))];
        assert_eq!(by_region(&closings[0]), expected_day_1);
        assert_eq!(by_region(&closings[1]), expected_day_1);
        assert_eq!(
            by_region(&closings[2]),
            vec![("eu".to_owned(), dec!(10)), ("us".to_owned(), dec!(2))]
        );
    }

    #[test]
    fn days_are_cut_at_utc_midnight_and_at_the_window_end() {
        let noon = june(1).utc_and_hms_opt(12, 0, 0).unwrap();
        let morning = june(3).utc_and_hms_opt(6, 0, 0).unwrap();

        assert_eq!(
            day_cuts(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                noon,
                morning
            ),
            vec![
                DayCut {
                    date: june(1),
                    until: midnight(2),
                },
                DayCut {
                    date: june(2),
                    until: midnight(3),
                },
                DayCut {
                    date: june(3),
                    until: morning,
                },
            ]
        );
        assert!(
            day_cuts(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                midnight(2),
                midnight(2)
            )
            .is_empty()
        );
        assert_eq!(
            day_after(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                midnight(3)
            ),
            june(3)
        );
        assert_eq!(
            day_after(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                morning
            ),
            june(4)
        );
    }

    #[test]
    fn the_previous_period_is_what_the_invoice_opening_the_current_one_bills() {
        let (subscription, other) = (SubscriptionId::new(), SubscriptionId::new());
        let may_1 = NaiveDate::from_ymd_opt(2026, 5, 1).unwrap();
        let cycle = |subscription_id, anchor, cycle_index| RecurringInvoiceCycle {
            subscription_id,
            anchor,
            cycle_index,
            invoice_type: diesel_models::enums::InvoiceType::Recurring,
        };
        // A final invoice shares its period's anchor; it does not open the period.
        let final_one = RecurringInvoiceCycle {
            invoice_type: diesel_models::enums::InvoiceType::Final,
            ..cycle(subscription, june(1), Some(7))
        };
        let cycles = vec![
            cycle(subscription, may_1, Some(4)),
            cycle(other, june(1), Some(9)),
            final_one,
            cycle(subscription, june(1), None),
            cycle(subscription, june(1), Some(5)),
        ];

        assert_eq!(opening_cycle(&cycles, subscription, june(1)), Some(5));
        assert_eq!(opening_cycle(&cycles, subscription, may_1), Some(4));
        assert_eq!(opening_cycle(&cycles, other, may_1), None);
        assert_eq!(opening_cycle(&cycles, subscription, june(15)), None);
    }
}
