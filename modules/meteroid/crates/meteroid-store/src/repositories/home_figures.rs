//! The Home figures read from the ledger: issued invoices, payments, receivables and the MRR
//! movement log. MRR and billed revenue come from the edition's `RevenueStats`.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CustomerId, InvoiceId, TenantId};
use common_domain::timezone::Timezone;
use diesel_models::enums::MrrMovementType as DbMovementType;
use diesel_models::home_figures::{
    CashDayRow, IssuedDayRow, MoverMovementRow, MoverOpeningRow, OverdueInvoiceRow,
    OverdueSettlementRow, PayingBalanceRow,
};
use diesel_models::revenue_stats::CustomerNameRow;
use error_stack::Report;

use crate::Store;
use crate::repositories::historical_rates::HistoricalRatesInterface;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::fx::FxTable;
use meteroid_domain::home_stats::{
    HomeFigureValues, HomeLedgerFigures, HomeMoveReason, HomeMovement, HomeMover, HomeMovers,
    HomeWindow, RankedMover, rank_movers,
};
use meteroid_domain::stats::MrrMovementType;

#[async_trait::async_trait]
pub trait HomeFiguresInterface {
    /// Usage revenue, paying customers, cash collected, invoiced and overdue over `window`, in
    /// `reporting_currency`: history at each date's rate, today at today's.
    async fn home_ledger_figures(
        &self,
        tenant_id: TenantId,
        window: &HomeWindow,
        reporting_currency: &str,
    ) -> StoreResult<HomeLedgerFigures>;

    /// The customers whose MRR moved most over `window`, `limit` per side.
    async fn home_movers(
        &self,
        tenant_id: TenantId,
        window: &HomeWindow,
        limit: usize,
        reporting_currency: &str,
    ) -> StoreResult<HomeMovers>;
}

#[async_trait::async_trait]
impl HomeFiguresInterface for Store {
    async fn home_ledger_figures(
        &self,
        tenant_id: TenantId,
        window: &HomeWindow,
        reporting_currency: &str,
    ) -> StoreResult<HomeLedgerFigures> {
        let (
            (usage_revenue, invoiced),
            cash_collected,
            paying_customers,
            (overdue, overdue_invoices),
        ) = tokio::try_join!(
            issued_figures(self, tenant_id, window, reporting_currency),
            cash_figure(self, tenant_id, window, reporting_currency),
            paying_figure(self, tenant_id, window),
            overdue_figure(self, tenant_id, window, reporting_currency),
        )?;
        Ok(HomeLedgerFigures {
            usage_revenue,
            paying_customers,
            cash_collected,
            invoiced,
            overdue,
            overdue_invoices,
        })
    }

    async fn home_movers(
        &self,
        tenant_id: TenantId,
        window: &HomeWindow,
        limit: usize,
        reporting_currency: &str,
    ) -> StoreResult<HomeMovers> {
        let mut conn = self.get_conn().await?;
        let rows = MoverMovementRow::list(&mut conn, tenant_id, window.from, window.to)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        drop(conn);
        let tables = fx_tables(self, rows.iter().map(|r| r.date), reporting_currency).await?;
        let movements: Vec<HomeMovement> = rows
            .iter()
            .filter(|r| convertible(&tables, r.date, &r.currency))
            .map(|r| HomeMovement {
                customer_id: r.customer_id,
                date: r.date,
                reason: HomeMoveReason::of(&movement_type(&r.movement_type), r.plan_changed),
                plan_name: r.plan_name.clone(),
                amount: convert(&tables, r.date, r.net, &r.currency),
                booked_at: r.last_created_at,
            })
            .collect();

        let (gains, losses) = rank_movers(&movements, limit);
        let ids: Vec<CustomerId> = gains.iter().chain(&losses).map(|m| m.customer_id).collect();
        if ids.is_empty() {
            return Ok(HomeMovers::default());
        }

        let mut conn = self.get_conn().await?;
        let opening_rows = MoverOpeningRow::list(&mut conn, tenant_id, &ids, window.from)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let names: HashMap<CustomerId, String> = CustomerNameRow::list(&mut conn, tenant_id, &ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|row| (row.id, row.name))
            .collect();
        drop(conn);
        let opening_tables = fx_tables(
            self,
            opening_rows.iter().map(|r| r.date),
            reporting_currency,
        )
        .await?;

        let mut opening: HashMap<CustomerId, i64> = HashMap::new();
        for row in opening_rows
            .iter()
            .filter(|r| convertible(&opening_tables, r.date, &r.currency))
        {
            *opening.entry(row.customer_id).or_default() +=
                convert(&opening_tables, row.date, row.net, &row.currency);
        }
        let ranked: HashSet<CustomerId> = ids.iter().copied().collect();
        let mut changes: HashMap<CustomerId, Vec<(NaiveDate, i64)>> = HashMap::new();
        for movement in movements.iter().filter(|m| ranked.contains(&m.customer_id)) {
            changes
                .entry(movement.customer_id)
                .or_default()
                .push((movement.date, movement.amount));
        }

        let mover = |ranked: RankedMover| HomeMover {
            customer_name: names.get(&ranked.customer_id).cloned().unwrap_or_default(),
            trend: window.levels(
                opening
                    .get(&ranked.customer_id)
                    .copied()
                    .unwrap_or_default(),
                changes
                    .get(&ranked.customer_id)
                    .into_iter()
                    .flatten()
                    .copied(),
            ),
            customer_id: ranked.customer_id,
            change: ranked.change,
            reason: ranked.reason,
            plan_name: ranked.plan_name,
        };
        Ok(HomeMovers {
            gains: gains.into_iter().map(&mover).collect(),
            losses: losses.into_iter().map(&mover).collect(),
        })
    }
}

/// Usage revenue (net of tax) and invoiced (tax included) by invoice date.
async fn issued_figures(
    store: &Store,
    tenant_id: TenantId,
    window: &HomeWindow,
    reporting_currency: &str,
) -> StoreResult<(HomeFigureValues, HomeFigureValues)> {
    let mut conn = store.get_conn().await?;
    let rows = IssuedDayRow::list(&mut conn, tenant_id, window.previous_from, window.to)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    drop(conn);
    let tables = fx_tables(store, rows.iter().map(|r| r.date), reporting_currency).await?;
    let rows: Vec<&IssuedDayRow> = rows
        .iter()
        .filter(|r| convertible(&tables, r.date, &r.currency))
        .collect();
    let usage = window.flow(
        rows.iter()
            .map(|r| (r.date, convert(&tables, r.date, r.usage_net, &r.currency))),
    );
    let invoiced = window.flow(
        rows.iter()
            .map(|r| (r.date, convert(&tables, r.date, r.invoiced, &r.currency))),
    );
    Ok((usage, invoiced))
}

async fn cash_figure(
    store: &Store,
    tenant_id: TenantId,
    window: &HomeWindow,
    reporting_currency: &str,
) -> StoreResult<HomeFigureValues> {
    let mut conn = store.get_conn().await?;
    let rows = CashDayRow::list(
        &mut conn,
        tenant_id,
        day_start(window.previous_from),
        next_day_start(window.to)?,
    )
    .await
    .map_err(Into::<Report<StoreError>>::into)?;
    drop(conn);
    let tables = fx_tables(store, rows.iter().map(|r| r.date), reporting_currency).await?;
    Ok(window.flow(
        rows.iter()
            .filter(|r| convertible(&tables, r.date, &r.currency))
            .map(|r| (r.date, convert(&tables, r.date, r.amount, &r.currency))),
    ))
}

/// Customers with an MRR above zero, from the same movement log as MRR: a customer pays while
/// its balance in any currency is positive.
async fn paying_figure(
    store: &Store,
    tenant_id: TenantId,
    window: &HomeWindow,
) -> StoreResult<HomeFigureValues> {
    let mut conn = store.get_conn().await?;
    let rows = PayingBalanceRow::list(&mut conn, tenant_id, &window.buckets, window.to)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    drop(conn);

    // Group 0 is the balance before `from`; group i the changes within bucket i - 1.
    let mut groups: Vec<Vec<&PayingBalanceRow>> = vec![Vec::new(); window.buckets.len() + 1];
    for row in &rows {
        if let Some(group) = usize::try_from(row.bucket)
            .ok()
            .and_then(|i| groups.get_mut(i))
        {
            group.push(row);
        }
    }

    fn is_paying(balances: &BTreeMap<&str, i64>) -> bool {
        balances.values().any(|mrr| *mrr > 0)
    }
    let mut balances: HashMap<CustomerId, BTreeMap<&str, i64>> = HashMap::new();
    let mut paying = 0i64;
    let mut levels = Vec::with_capacity(groups.len());
    for group in &groups {
        for row in group {
            let customer = balances.entry(row.customer_id).or_default();
            let was_paying = is_paying(customer);
            *customer.entry(row.currency.as_str()).or_default() += row.net;
            paying += i64::from(is_paying(customer)) - i64::from(was_paying);
        }
        levels.push(paying);
    }
    Ok(HomeFigureValues::from_levels(levels))
}

/// Unpaid on overdue invoices: today as the invoice list's overdue filter; on a past day, the
/// invoices finalized by its end, due before it, neither voided nor written off by its end, with
/// what was still due then (today's amount due plus what settled it after that day).
async fn overdue_figure(
    store: &Store,
    tenant_id: TenantId,
    window: &HomeWindow,
    reporting_currency: &str,
) -> StoreResult<(HomeFigureValues, i64)> {
    let since = day_start(window.from);
    let mut conn = store.get_conn().await?;
    let invoices = OverdueInvoiceRow::list(&mut conn, tenant_id, since, day_start(window.to))
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let ids: Vec<InvoiceId> = invoices.iter().map(|i| i.id).collect();
    let settlements = if ids.is_empty() {
        Vec::new()
    } else {
        OverdueSettlementRow::list(&mut conn, tenant_id, &ids, since)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    };
    drop(conn);

    let mut settled: HashMap<InvoiceId, Vec<(NaiveDateTime, i64)>> = HashMap::new();
    for row in settlements {
        settled
            .entry(row.invoice_id)
            .or_default()
            .push((row.at, row.amount));
    }

    let days = window.level_days();
    let tables = fx_tables(store, days.iter().copied(), reporting_currency).await?;
    let mut levels = Vec::with_capacity(days.len());
    for day in days {
        // Summed per currency, then converted once: the Needs attention card rounds the same way.
        let mut unpaid_by_currency: BTreeMap<&str, i64> = BTreeMap::new();
        if day == window.to {
            for invoice in invoices.iter().filter(|i| i.overdue_today) {
                *unpaid_by_currency.entry(&invoice.currency).or_default() += invoice.amount_due;
            }
        } else {
            let start = day_start(day);
            let end = next_day_start(day)?;
            for invoice in &invoices {
                let open = invoice.finalized_at < end
                    && invoice.due_at < start
                    && invoice.voided_at.is_none_or(|at| at >= end)
                    && invoice.uncollectible_at.is_none_or(|at| at >= end);
                if !open {
                    continue;
                }
                let settled_after: i64 = settled
                    .get(&invoice.id)
                    .into_iter()
                    .flatten()
                    .filter(|(at, _)| *at >= end)
                    .map(|(_, amount)| amount)
                    .sum();
                let unpaid = invoice.amount_due + settled_after;
                if unpaid > 0 {
                    *unpaid_by_currency.entry(&invoice.currency).or_default() += unpaid;
                }
            }
        }
        let total: i64 = unpaid_by_currency
            .into_iter()
            .filter(|(currency, _)| convertible(&tables, day, currency))
            .map(|(currency, unpaid)| convert(&tables, day, unpaid, currency))
            .sum();
        levels.push(total);
    }
    let overdue_invoices = invoices.iter().filter(|i| i.overdue_today).count() as i64;
    Ok((HomeFigureValues::from_levels(levels), overdue_invoices))
}

fn movement_type(movement: &DbMovementType) -> MrrMovementType {
    match movement {
        DbMovementType::NewBusiness => MrrMovementType::NewBusiness,
        DbMovementType::Expansion => MrrMovementType::Expansion,
        DbMovementType::Contraction => MrrMovementType::Contraction,
        DbMovementType::Churn => MrrMovementType::Churn,
        DbMovementType::Reactivation => MrrMovementType::Reactivation,
    }
}

fn day_start(day: NaiveDate) -> NaiveDateTime {
    Timezone::UTC.start_of(day).naive_utc()
}

fn next_day_start(day: NaiveDate) -> StoreResult<NaiveDateTime> {
    day.succ_opt()
        .map(day_start)
        .ok_or_else(|| Report::new(StoreError::InvalidArgument(format!("no day after {day}"))))
}

/// One conversion table per date, from the latest rates on or before it. A date without any rate
/// converts only the reporting currency itself.
async fn fx_tables(
    store: &Store,
    dates: impl IntoIterator<Item = NaiveDate>,
    reporting_currency: &str,
) -> StoreResult<HashMap<NaiveDate, FxTable>> {
    let dates: Vec<NaiveDate> = dates
        .into_iter()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let rates = store.find_historical_rates_by_dates(&dates).await?;
    Ok(dates
        .into_iter()
        .map(|date| {
            let table = match rates.get(&date) {
                Some(r) => FxTable::from_usd_rates(reporting_currency, &r.rates),
                None => FxTable::identity(reporting_currency),
            };
            (date, table)
        })
        .collect())
}

fn convertible(tables: &HashMap<NaiveDate, FxTable>, date: NaiveDate, currency: &str) -> bool {
    let known = tables
        .get(&date)
        .is_some_and(|t| t.factor(currency).is_some());
    if !known {
        log::warn!("home figures: no {currency} rate on {date}; amounts left out");
    }
    known
}

fn convert(
    tables: &HashMap<NaiveDate, FxTable>,
    date: NaiveDate,
    amount: i64,
    currency: &str,
) -> i64 {
    tables
        .get(&date)
        .and_then(|t| t.convert(amount, currency))
        .unwrap_or_default()
}
