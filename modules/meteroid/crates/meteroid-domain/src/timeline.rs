//! What a subscription is projected to bill: the invoices due over a horizon, before tax and credits.

use chrono::NaiveDate;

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
