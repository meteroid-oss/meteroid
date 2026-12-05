//! What a subscription is projected to bill: the invoices due over a horizon, before tax and credits.

use chrono::{Months, NaiveDate};
use rust_decimal::Decimal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedLine {
    pub name: String,
    pub from: NaiveDate,
    pub until: NaiveDate,
    /// Minor units, before coupons; a commitment's is its shortfall with no usage.
    pub amount: i64,
    /// A minimum commitment's shortfall: in `committed_total`, never in `total`.
    pub commitment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedInvoice {
    pub on: NaiveDate,
    pub lines: Vec<ProjectedLine>,
    /// What the coupons in force take off its fees (R-020, R-089).
    pub discount: i64,
    /// Its fees less `discount`, commitments aside.
    pub total: i64,
    /// `total` plus its commitment lines.
    pub committed_total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    pub until: NaiveDate,
    pub invoices: Vec<ProjectedInvoice>,
    /// The invoices' total over the projection: a contract value up to `until`.
    pub total: i64,
    /// `total` plus the commitments' shortfalls with no usage: the committed contract value.
    pub committed_total: i64,
}

impl Projection {
    /// The recurring amount billed for the period starting `from`, coupons taken off: each line of
    /// a period starting in `[from, from + months)` net of its invoice's discount share.
    pub fn period_amount(&self, from: NaiveDate, months: u32) -> Option<i64> {
        let until = from.checked_add_months(Months::new(months.max(1)))?;
        if self.until < from.checked_add_months(Months::new(months))? {
            return None;
        }
        let mut total = Decimal::ZERO;
        for invoice in &self.invoices {
            let gross: i64 = invoice
                .lines
                .iter()
                .filter(|line| !line.commitment)
                .map(|line| line.amount)
                .sum();
            let in_period: i64 = invoice
                .lines
                .iter()
                .filter(|line| !line.commitment && line.from >= from && line.from < until)
                .map(|line| line.amount)
                .sum();
            if in_period == 0 {
                continue;
            }
            let net = if gross > 0 {
                Decimal::from(in_period) * Decimal::from(invoice.total) / Decimal::from(gross)
            } else {
                Decimal::from(in_period)
            };
            total += net;
        }
        i64::try_from(
            total.round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero),
        )
        .ok()
    }
}

/// A period's recurring amount, usage aside, before and from a move to another version of the
/// subscription's plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionMoveAmounts {
    pub current: i64,
    pub new: i64,
    pub period_months: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn line(from: NaiveDate, amount: i64) -> ProjectedLine {
        ProjectedLine {
            name: "Platform".into(),
            from,
            until: from.checked_add_months(Months::new(1)).unwrap(),
            amount,
            commitment: false,
        }
    }

    #[test]
    fn a_period_s_amount_is_net_of_its_invoice_s_discount() {
        let projection = Projection {
            until: d(2027, 4, 1),
            invoices: vec![
                ProjectedInvoice {
                    on: d(2027, 1, 1),
                    lines: vec![line(d(2026, 12, 1), 3000), line(d(2027, 1, 1), 10000)],
                    discount: 6500,
                    total: 6500,
                    committed_total: 6500,
                },
                ProjectedInvoice {
                    on: d(2027, 2, 1),
                    lines: vec![line(d(2027, 2, 1), 10000)],
                    discount: 0,
                    total: 10000,
                    committed_total: 10000,
                },
            ],
            total: 16500,
            committed_total: 16500,
        };
        assert_eq!(projection.period_amount(d(2027, 1, 1), 1), Some(5000));
        assert_eq!(projection.period_amount(d(2027, 2, 1), 1), Some(10000));
        assert_eq!(
            projection.period_amount(d(2027, 4, 1), 1),
            None,
            "past the projection"
        );
    }
}
