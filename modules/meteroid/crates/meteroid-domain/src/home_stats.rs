//! The Home page figures: the range and its buckets, and how a level or a flow reduces to a value,
//! its comparison and one point per bucket.

use std::collections::{BTreeMap, HashMap};

use chrono::{Days, Months, NaiveDate, NaiveDateTime};
use common_domain::ids::CustomerId;

use crate::stats::{
    MRRBreakdown, MrrMovementType, MrrTimeseriesPointRow, MrrTimeseriesRows, sum_mrr_breakdown,
};
use crate::utils::datetime::{start_of_month, start_of_week};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeRange {
    Days7,
    Days30,
    Days90,
    Months12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeGrain {
    Day,
    Week,
    Month,
}

impl HomeRange {
    pub fn grain(self) -> HomeGrain {
        match self {
            HomeRange::Days7 | HomeRange::Days30 => HomeGrain::Day,
            HomeRange::Days90 => HomeGrain::Week,
            HomeRange::Months12 => HomeGrain::Month,
        }
    }

    /// The first day of the range that ends on `end`, `end` included.
    fn start(self, end: NaiveDate) -> NaiveDate {
        let days = |n: u64| {
            end.checked_sub_days(Days::new(n - 1))
                .expect("date within calendar bounds")
        };
        match self {
            HomeRange::Days7 => days(7),
            HomeRange::Days30 => days(30),
            HomeRange::Days90 => days(90),
            HomeRange::Months12 => end
                .checked_sub_months(Months::new(12))
                .and_then(|d| d.succ_opt())
                .expect("date within calendar bounds"),
        }
    }
}

impl HomeGrain {
    /// The first day of the bucket after the one holding `day`.
    fn next_bucket(self, day: NaiveDate) -> NaiveDate {
        match self {
            HomeGrain::Day => day.succ_opt(),
            HomeGrain::Week => start_of_week(day).checked_add_days(Days::new(7)),
            HomeGrain::Month => start_of_month(day).checked_add_months(Months::new(1)),
        }
        .expect("date within calendar bounds")
    }
}

/// `[from, to]` ends today; the previous range has the same length and ends the day before `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeWindow {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub previous_from: NaiveDate,
    pub previous_to: NaiveDate,
    pub grain: HomeGrain,
    /// The first day of each bucket, in order; the first bucket is clipped to `from`.
    pub buckets: Vec<NaiveDate>,
}

impl HomeWindow {
    pub fn resolve(range: HomeRange, today: NaiveDate) -> Self {
        let from = range.start(today);
        let previous_to = from.pred_opt().expect("date within calendar bounds");
        let previous_from = range.start(previous_to);
        let grain = range.grain();
        let mut buckets = vec![from];
        let mut next = grain.next_bucket(from);
        while next <= today {
            buckets.push(next);
            next = grain.next_bucket(next);
        }
        HomeWindow {
            from,
            to: today,
            previous_from,
            previous_to,
            grain,
            buckets,
        }
    }

    pub fn bucket_of(&self, date: NaiveDate) -> Option<usize> {
        if date < self.from || date > self.to {
            return None;
        }
        Some(self.buckets.partition_point(|start| *start <= date) - 1)
    }

    pub fn bucket_ends(&self) -> Vec<NaiveDate> {
        self.buckets
            .iter()
            .skip(1)
            .map(|next| next.pred_opt().expect("date within calendar bounds"))
            .chain(std::iter::once(self.to))
            .collect()
    }

    /// The days a level is read at: the comparison day (`previous_to`), then each bucket's end.
    pub fn level_days(&self) -> Vec<NaiveDate> {
        std::iter::once(self.previous_to)
            .chain(self.bucket_ends())
            .collect()
    }

    /// A flow from dated amounts: summed over the range, the previous range and each bucket.
    pub fn flow(&self, amounts: impl IntoIterator<Item = (NaiveDate, i64)>) -> HomeFigureValues {
        let mut figure = HomeFigureValues {
            value: 0,
            comparison: 0,
            series: vec![0; self.buckets.len()],
        };
        for (date, amount) in amounts {
            if let Some(i) = self.bucket_of(date) {
                figure.value += amount;
                figure.series[i] += amount;
            } else if (self.previous_from..=self.previous_to).contains(&date) {
                figure.comparison += amount;
            }
        }
        figure
    }

    /// The level at each bucket's end, from the level before `from` and the dated changes within
    /// the range.
    pub fn levels(
        &self,
        opening: i64,
        changes: impl IntoIterator<Item = (NaiveDate, i64)>,
    ) -> Vec<i64> {
        let mut per_bucket = vec![0i64; self.buckets.len()];
        for (date, amount) in changes {
            if let Some(i) = self.bucket_of(date) {
                per_bucket[i] += amount;
            }
        }
        let mut running = opening;
        per_bucket
            .into_iter()
            .map(|change| {
                running += change;
                running
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeFigureValues {
    pub value: i64,
    pub comparison: i64,
    pub series: Vec<i64>,
}

impl HomeFigureValues {
    /// A level read at each of [`HomeWindow::level_days`], in order.
    pub fn from_levels(levels: Vec<i64>) -> Self {
        let mut levels = levels.into_iter();
        let comparison = levels.next().unwrap_or_default();
        let series: Vec<i64> = levels.collect();
        HomeFigureValues {
            value: series.last().copied().unwrap_or(comparison),
            comparison,
            series,
        }
    }
}

pub struct HomeMrrFigures {
    pub mrr: HomeFigureValues,
    pub net_new: HomeFigureValues,
    /// The movements over the range; `total_net_mrr` is the MRR today.
    pub breakdown: MRRBreakdown,
    /// The movements within each bucket; `total_net_mrr` is the MRR at the bucket's end.
    pub buckets: Vec<MRRBreakdown>,
}

/// `rows` hold the MRR before `previous_from` and the movements from it to `to`.
pub fn mrr_figures(window: &HomeWindow, rows: &MrrTimeseriesRows) -> HomeMrrFigures {
    let opening: i64 = rows.opening.iter().map(|o| o.mrr_cents).sum();
    let mut previous_net = 0i64;
    let mut in_range: Vec<MrrTimeseriesPointRow> = Vec::new();
    let mut per_bucket: Vec<Vec<MrrTimeseriesPointRow>> = vec![Vec::new(); window.buckets.len()];
    for point in &rows.points {
        if let Some(i) = window.bucket_of(point.date) {
            per_bucket[i].push(point.clone());
            in_range.push(point.clone());
        } else if (window.previous_from..=window.previous_to).contains(&point.date) {
            previous_net += point.net_mrr_cents;
        }
    }

    let at_start = opening + previous_net;
    let mut running = at_start;
    let buckets: Vec<MRRBreakdown> = per_bucket
        .iter()
        .map(|points| {
            let mut breakdown = sum_mrr_breakdown(points);
            running += breakdown.net_new_mrr;
            breakdown.total_net_mrr = running;
            breakdown
        })
        .collect();
    let mut breakdown = sum_mrr_breakdown(&in_range);
    breakdown.total_net_mrr = running;

    HomeMrrFigures {
        mrr: HomeFigureValues {
            value: running,
            comparison: at_start,
            series: buckets.iter().map(|b| b.total_net_mrr).collect(),
        },
        net_new: HomeFigureValues {
            value: breakdown.net_new_mrr,
            comparison: previous_net,
            series: buckets.iter().map(|b| b.net_new_mrr).collect(),
        },
        breakdown,
        buckets,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HomeMoveReason {
    New,
    Reactivation,
    Upgrade,
    Downgrade,
    Expansion,
    Contraction,
    Churn,
}

impl HomeMoveReason {
    /// An expansion or contraction that moved the subscription to another plan is an upgrade or a
    /// downgrade.
    pub fn of(movement: &MrrMovementType, to_another_plan: bool) -> Self {
        match movement {
            MrrMovementType::NewBusiness => HomeMoveReason::New,
            MrrMovementType::Reactivation => HomeMoveReason::Reactivation,
            MrrMovementType::Churn => HomeMoveReason::Churn,
            MrrMovementType::Expansion if to_another_plan => HomeMoveReason::Upgrade,
            MrrMovementType::Expansion => HomeMoveReason::Expansion,
            MrrMovementType::Contraction if to_another_plan => HomeMoveReason::Downgrade,
            MrrMovementType::Contraction => HomeMoveReason::Contraction,
        }
    }
}

/// MRR movements of one customer on one day, for one reason and plan, in the reporting currency.
#[derive(Debug, Clone)]
pub struct HomeMovement {
    pub customer_id: CustomerId,
    pub date: NaiveDate,
    pub reason: HomeMoveReason,
    pub plan_name: String,
    pub amount: i64,
    /// When the latest of them was booked, to tell the latest plan of a day.
    pub booked_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedMover {
    pub customer_id: CustomerId,
    pub change: i64,
    pub reason: HomeMoveReason,
    pub plan_name: Option<String>,
}

/// The `limit` largest net gains and losses per customer. The reason weighs most in absolute amount
/// (the first declared on a tie); its plan is that of its latest movement.
pub fn rank_movers(
    movements: &[HomeMovement],
    limit: usize,
) -> (Vec<RankedMover>, Vec<RankedMover>) {
    struct Weight<'a> {
        amount: i64,
        latest: (NaiveDate, NaiveDateTime),
        plan_name: &'a str,
    }
    let mut customers: HashMap<CustomerId, (i64, BTreeMap<HomeMoveReason, Weight<'_>>)> =
        HashMap::new();
    for movement in movements {
        let (change, reasons) = customers.entry(movement.customer_id).or_default();
        *change += movement.amount;
        let at = (movement.date, movement.booked_at);
        let weight = reasons.entry(movement.reason).or_insert(Weight {
            amount: 0,
            latest: at,
            plan_name: movement.plan_name.as_str(),
        });
        weight.amount += movement.amount;
        if at > weight.latest {
            weight.latest = at;
            weight.plan_name = movement.plan_name.as_str();
        }
    }

    let ranked: Vec<RankedMover> = customers
        .into_iter()
        .filter(|(_, (change, _))| *change != 0)
        .filter_map(|(customer_id, (change, reasons))| {
            let (reason, weight) = reasons.iter().max_by(|a, b| {
                a.1.amount
                    .unsigned_abs()
                    .cmp(&b.1.amount.unsigned_abs())
                    .then(b.0.cmp(a.0))
            })?;
            Some(RankedMover {
                customer_id,
                change,
                reason: *reason,
                plan_name: (!weight.plan_name.is_empty()).then(|| weight.plan_name.to_string()),
            })
        })
        .collect();

    let (mut gains, mut losses): (Vec<RankedMover>, Vec<RankedMover>) =
        ranked.into_iter().partition(|m| m.change > 0);
    gains.sort_by(|a, b| {
        b.change
            .cmp(&a.change)
            .then(a.customer_id.cmp(&b.customer_id))
    });
    losses.sort_by(|a, b| {
        a.change
            .cmp(&b.change)
            .then(a.customer_id.cmp(&b.customer_id))
    });
    gains.truncate(limit);
    losses.truncate(limit);
    (gains, losses)
}

/// The Home figures read from the ledger (invoices, payments, the MRR movement log).
#[derive(Debug, Clone, Default)]
pub struct HomeLedgerFigures {
    pub usage_revenue: HomeFigureValues,
    pub paying_customers: HomeFigureValues,
    pub cash_collected: HomeFigureValues,
    pub invoiced: HomeFigureValues,
    pub overdue: HomeFigureValues,
    pub overdue_invoices: i64,
}

#[derive(Debug, Clone)]
pub struct HomeMover {
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub change: i64,
    pub reason: HomeMoveReason,
    pub plan_name: Option<String>,
    /// The customer's MRR at each bucket's end.
    pub trend: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct HomeMovers {
    pub gains: Vec<HomeMover>,
    pub losses: Vec<HomeMover>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Weekday};
    use common_domain::ids::BaseId;
    use common_domain::timezone::UtcDay;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn thirty_days_end_today_with_daily_buckets() {
        let w = HomeWindow::resolve(HomeRange::Days30, day(2026, 11, 30));
        assert_eq!(w.from, day(2026, 11, 1));
        assert_eq!(w.previous_to, day(2026, 10, 31));
        assert_eq!(w.previous_from, day(2026, 10, 2));
        assert_eq!(w.grain, HomeGrain::Day);
        assert_eq!(w.buckets.len(), 30);
        assert_eq!(w.bucket_ends().last(), Some(&day(2026, 11, 30)));
    }

    #[test]
    fn ninety_days_bucket_by_iso_week_clipped_to_from() {
        let w = HomeWindow::resolve(HomeRange::Days90, day(2026, 12, 1));
        assert_eq!(w.from, day(2026, 9, 3));
        assert_eq!(w.buckets[0], w.from);
        assert!(w.buckets[1..].iter().all(|b| b.weekday() == Weekday::Mon));
        assert_eq!(w.buckets.len(), 14);
        assert_eq!(w.bucket_ends()[0], day(2026, 9, 6));
        assert_eq!(w.bucket_of(day(2026, 9, 6)), Some(0));
        assert_eq!(w.bucket_of(day(2026, 9, 7)), Some(1));
        assert_eq!(w.bucket_of(day(2026, 9, 2)), None);
    }

    #[test]
    fn twelve_months_bucket_by_calendar_month_clipped_to_from() {
        let w = HomeWindow::resolve(HomeRange::Months12, day(2026, 12, 1));
        assert_eq!(w.from, day(2025, 12, 2));
        assert_eq!(w.previous_to, day(2025, 12, 1));
        assert_eq!(w.previous_from, day(2024, 12, 2));
        assert_eq!(w.buckets.len(), 13);
        assert_eq!(w.buckets[1], day(2026, 1, 1));
        assert_eq!(w.buckets[12], day(2026, 12, 1));
        assert_eq!(w.bucket_ends()[0], day(2025, 12, 31));
    }

    #[test]
    fn flow_and_levels_reduce_per_bucket() {
        let w = HomeWindow::resolve(HomeRange::Days7, day(2026, 11, 30));
        let flow = w.flow([
            (day(2026, 11, 24), 5),
            (day(2026, 11, 30), 7),
            (day(2026, 11, 30), 1),
            (day(2026, 11, 20), 3),
            (day(2026, 11, 1), 100),
        ]);
        assert_eq!(flow.value, 13);
        assert_eq!(flow.comparison, 3);
        assert_eq!(flow.series.len(), 7);
        assert_eq!(flow.series[0], 5);
        assert_eq!(flow.series[6], 8);

        let levels = w.levels(10, [(day(2026, 11, 25), 5), (day(2026, 11, 30), -2)]);
        assert_eq!(levels, vec![10, 15, 15, 15, 15, 15, 13]);
        let level = HomeFigureValues::from_levels([vec![10], levels].concat());
        assert_eq!((level.value, level.comparison), (13, 10));
    }

    #[test]
    fn movers_rank_by_change_with_the_heaviest_reason() {
        let a = CustomerId::new();
        let b = CustomerId::new();
        let at = |d| day(2026, 11, d).utc_and_hms_opt(0, 0, 0).unwrap();
        let movement = |customer_id, d, reason, plan: &str, amount| HomeMovement {
            customer_id,
            date: day(2026, 11, d),
            reason,
            plan_name: plan.to_string(),
            amount,
            booked_at: at(d),
        };
        let (gains, losses) = rank_movers(
            &[
                movement(a, 2, HomeMoveReason::Expansion, "Pro", 30),
                movement(a, 5, HomeMoveReason::Upgrade, "Scale", 200),
                movement(a, 6, HomeMoveReason::Contraction, "Scale", -20),
                movement(b, 3, HomeMoveReason::Churn, "Starter", -50),
            ],
            6,
        );
        assert_eq!(gains.len(), 1);
        assert_eq!(gains[0].change, 210);
        assert_eq!(gains[0].reason, HomeMoveReason::Upgrade);
        assert_eq!(gains[0].plan_name.as_deref(), Some("Scale"));
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].reason, HomeMoveReason::Churn);
        assert_eq!(losses[0].plan_name.as_deref(), Some("Starter"));
    }
}
