//! Home's next 30 days: what is scheduled to bill, renew, end, change and lapse. Amounts are in
//! the tenant's reporting currency, minor units.
use billing_core::timeline::Grid;
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::CustomerId;
use common_domain::rbac::Permission;
use std::collections::HashMap;

use crate::home_rows::HomeRow;

/// Days the outlook covers, today included.
pub const OUTLOOK_DAYS: u64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlookCustomer {
    pub id: CustomerId,
    pub name: String,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlookDay {
    pub date: NaiveDate,
    pub amount: i64,
    pub subscriptions: i64,
    pub top_customer: Option<OutlookCustomer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduledInvoicing {
    pub total: i64,
    pub days: Vec<OutlookDay>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutlookRenewals {
    pub subscriptions: i64,
    pub arr: i64,
    pub with_price_change: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutlookEnding {
    pub subscriptions: i64,
    pub mrr: i64,
    pub customers: Vec<OutlookCustomer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutlookPlanChanges {
    pub subscriptions: i64,
    pub mrr_change: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutlookTrialsConverting {
    pub subscriptions: i64,
    pub mrr: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutlookCommitments {
    pub credit_grants: i64,
    pub granted: i64,
    pub remaining: i64,
    pub minimums_ending: i64,
    pub customers: Vec<OutlookCustomer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutlookDiscountsEnding {
    pub subscriptions: i64,
    pub mrr_increase: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OutlookRow {
    Invoicing,
    Renewals,
    Ending,
    PlanChanges,
    TrialsConverting,
    Commitments,
    DiscountsEnding,
}

impl HomeRow for OutlookRow {
    const ALL: &'static [Self] = &[
        OutlookRow::Invoicing,
        OutlookRow::Renewals,
        OutlookRow::Ending,
        OutlookRow::PlanChanges,
        OutlookRow::TrialsConverting,
        OutlookRow::Commitments,
        OutlookRow::DiscountsEnding,
    ];

    fn permission(self) -> Permission {
        match self {
            // Credit grants belong to customers.
            OutlookRow::Commitments => Permission::CustomersRead,
            OutlookRow::Invoicing
            | OutlookRow::Renewals
            | OutlookRow::Ending
            | OutlookRow::PlanChanges
            | OutlookRow::TrialsConverting
            | OutlookRow::DiscountsEnding => Permission::SubscriptionsRead,
        }
    }
}

/// `None`: a row not computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeOutlook {
    pub currency: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub invoicing: Option<ScheduledInvoicing>,
    pub renewals: Option<OutlookRenewals>,
    pub ending: Option<OutlookEnding>,
    pub plan_changes: Option<OutlookPlanChanges>,
    pub trials_converting: Option<OutlookTrialsConverting>,
    pub commitments: Option<OutlookCommitments>,
    pub discounts_ending: Option<OutlookDiscountsEnding>,
}

/// The largest `n` of per-customer amounts, largest first (ties by name, then id, so the order is
/// stable); zero and negative amounts left out.
pub fn top_customers(
    amounts: HashMap<CustomerId, (String, i64)>,
    n: usize,
) -> Vec<OutlookCustomer> {
    let mut customers: Vec<OutlookCustomer> = amounts
        .into_iter()
        .filter(|(_, (_, amount))| *amount > 0)
        .map(|(id, (name, amount))| OutlookCustomer { id, name, amount })
        .collect();
    customers.sort_by(|a, b| {
        b.amount
            .cmp(&a.amount)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    customers.truncate(n);
    customers
}

/// A plan window: the plan in force from `from`, its cadence's grid starting at `origin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanWindowGrid {
    pub from: NaiveDate,
    pub origin: NaiveDate,
    pub cadence: u32,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    origin: NaiveDate,
    cadence: u32,
}

/// Where a subscription's fees bill, as the billing core lays its grids (R-084): from the billing
/// start, then on each plan window's grid while it is in force.
#[derive(Debug, Clone)]
pub struct BillingTimeline {
    billing_start: NaiveDate,
    from_trial_end: bool,
    anchor: u32,
    spans: Vec<Span>,
}

impl BillingTimeline {
    /// `from_trial_end`: the billing start is a free trial's end, whose first period runs a full
    /// cadence (`Grid::from_trial_end`).
    pub fn new(
        billing_start: NaiveDate,
        from_trial_end: bool,
        anchor: u32,
        mut windows: Vec<PlanWindowGrid>,
    ) -> Self {
        windows.sort_by_key(|window| window.from);
        let mut spans: Vec<Span> = windows
            .iter()
            .enumerate()
            .map(|(i, window)| Span {
                from: (i > 0).then_some(window.from),
                to: windows.get(i + 1).map(|next| next.from),
                origin: window.origin,
                cadence: window.cadence.max(1),
            })
            .collect();
        if spans.is_empty() {
            spans.push(Span {
                from: None,
                to: None,
                origin: billing_start,
                cadence: 1,
            });
        }
        BillingTimeline {
            billing_start,
            from_trial_end,
            anchor,
            spans,
        }
    }

    pub fn billing_start(&self) -> NaiveDate {
        self.billing_start
    }

    fn span_on(&self, at: NaiveDate) -> &Span {
        self.spans
            .iter()
            .rev()
            .find(|span| span.from.is_none_or(|from| from <= at))
            .unwrap_or(&self.spans[0])
    }

    fn grid(&self, span: &Span, months: u32) -> Option<Grid> {
        if span.origin <= self.billing_start {
            if self.from_trial_end {
                Grid::from_trial_end(self.billing_start, self.anchor, months)
            } else {
                Grid::from_start(self.billing_start, self.anchor, months)
            }
        } else {
            Grid::from_origin(span.origin, self.anchor, months)
        }
    }

    /// The grid of a fee of `months` whose run of rows billing alike started on `run_start`: the
    /// grid of the plan window it started in.
    pub fn fee_grid(&self, run_start: NaiveDate, months: u32) -> Option<Grid> {
        let started_in = *self.span_on(run_start.max(self.billing_start));
        self.grid(&started_in, months)
    }

    /// The days its period invoices are issued on within `[from, to]`, none after `end`.
    pub fn invoice_dates(
        &self,
        from: NaiveDate,
        to: NaiveDate,
        end: Option<NaiveDate>,
    ) -> Vec<NaiveDate> {
        let start = self.billing_start;
        let last = end.map_or(to, |end| end.min(to));
        if last < start {
            return Vec::new();
        }
        let mut boundaries = vec![start];
        for span in &self.spans {
            let span_from = span.from.map_or(start, |f| f.max(start));
            let span_to = span.to.map_or(last, |t| t.min(last));
            let Some(grid) = self.grid(span, span.cadence) else {
                continue;
            };
            if span_from > span_to {
                continue;
            }
            if grid.is_boundary(span_from) {
                boundaries.push(span_from);
            }
            let mut cursor = span_from;
            while let Some((_, period_end)) = grid.period_containing(cursor) {
                if period_end > span_to || (period_end == span_to && span.to == Some(span_to)) {
                    break;
                }
                boundaries.push(period_end);
                cursor = period_end;
            }
        }
        boundaries.retain(|day| *day >= from && *day <= to);
        boundaries.sort();
        boundaries.dedup();
        boundaries
    }
}

/// An active seat transaction of one quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeatChange {
    pub effective_at: NaiveDateTime,
    pub recorded_at: NaiveDateTime,
    pub delta: i32,
    pub prev_active_slots: i32,
}

/// The seats in force at `at`, as the ledger counts them (`SLOT_COUNT`): the latest row of no
/// seats sets the count and the changes at or after it add theirs; with none, the first row's
/// count and every change. No row, no count.
pub fn seats_at(changes: &[SeatChange], at: NaiveDateTime) -> Option<i64> {
    let active: Vec<&SeatChange> = changes.iter().filter(|c| c.effective_at <= at).collect();
    let seed = active
        .iter()
        .filter(|c| c.delta == 0)
        .max_by_key(|c| (c.effective_at, c.recorded_at));
    let (base, since) = match seed {
        Some(seed) => (seed.prev_active_slots, Some(seed.effective_at)),
        None => (
            active
                .iter()
                .min_by_key(|c| (c.effective_at, c.recorded_at))?
                .prev_active_slots,
            None,
        ),
    };
    let added: i64 = active
        .iter()
        .filter(|c| c.delta != 0 && since.is_none_or(|since| c.effective_at >= since))
        .map(|c| i64::from(c.delta))
        .sum();
    Some(i64::from(base) + added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;
    use common_domain::timezone::UtcDay;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn at(y: i32, m: u32, day: u32) -> NaiveDateTime {
        d(y, m, day).utc_and_hms_opt(0, 0, 0).unwrap()
    }

    #[test]
    fn a_monthly_subscription_invoices_on_its_anchor_day() {
        let timeline = BillingTimeline::new(
            d(2026, 1, 10),
            false,
            15,
            vec![PlanWindowGrid {
                from: d(2026, 1, 10),
                origin: d(2026, 1, 10),
                cadence: 1,
            }],
        );
        assert_eq!(
            timeline.invoice_dates(d(2026, 12, 1), d(2026, 12, 30), None),
            vec![d(2026, 12, 15)]
        );
    }

    #[test]
    fn an_ending_stops_the_invoices() {
        let timeline = BillingTimeline::new(d(2026, 1, 1), false, 1, vec![]);
        assert_eq!(
            timeline.invoice_dates(d(2026, 12, 1), d(2027, 2, 15), Some(d(2027, 1, 20))),
            vec![d(2026, 12, 1), d(2027, 1, 1)]
        );
    }

    #[test]
    fn an_annual_fee_on_a_monthly_plan_bills_on_its_own_grid() {
        let timeline = BillingTimeline::new(
            d(2025, 3, 1),
            false,
            1,
            vec![PlanWindowGrid {
                from: d(2025, 3, 1),
                origin: d(2025, 3, 1),
                cadence: 1,
            }],
        );
        let grid = timeline.fee_grid(d(2025, 3, 1), 12).unwrap();
        assert!(grid.is_boundary(d(2026, 3, 1)));
        assert!(!grid.is_boundary(d(2026, 4, 1)));
    }

    #[test]
    fn a_seed_resets_the_seat_count_and_later_changes_add() {
        let changes = [
            SeatChange {
                effective_at: at(2026, 1, 1),
                recorded_at: at(2026, 1, 1),
                delta: 3,
                prev_active_slots: 2,
            },
            SeatChange {
                effective_at: at(2026, 6, 1),
                recorded_at: at(2026, 6, 1),
                delta: 0,
                prev_active_slots: 10,
            },
            SeatChange {
                effective_at: at(2026, 7, 1),
                recorded_at: at(2026, 7, 1),
                delta: -2,
                prev_active_slots: 10,
            },
        ];
        assert_eq!(seats_at(&changes, at(2025, 12, 1)), None);
        assert_eq!(seats_at(&changes, at(2026, 2, 1)), Some(5));
        assert_eq!(seats_at(&changes, at(2026, 6, 15)), Some(10));
        assert_eq!(seats_at(&changes, at(2026, 7, 1)), Some(8));
    }

    #[test]
    fn the_top_customers_are_the_largest_amounts() {
        let a = CustomerId::new();
        let b = CustomerId::new();
        let c = CustomerId::new();
        let amounts = HashMap::from([
            (a, ("A".to_string(), 10)),
            (b, ("B".to_string(), 30)),
            (c, ("C".to_string(), 0)),
        ]);
        let top = top_customers(amounts, 3);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].id, b);
        assert_eq!(top[1].id, a);
    }
}
