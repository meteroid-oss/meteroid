use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CustomerId, InvoiceId};
use diesel::QueryableByName;
use diesel::sql_types::{BigInt, Bool, Date, Integer, Nullable, Text, Timestamp, Uuid as SqlUuid};

/// Issued on one day in one currency: invoice totals tax included, and usage lines net of tax.
#[derive(QueryableByName, Debug)]
pub struct IssuedDayRow {
    #[diesel(sql_type = Date)]
    pub date: NaiveDate,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = BigInt)]
    pub invoiced: i64,
    #[diesel(sql_type = BigInt)]
    pub usage_net: i64,
}

/// Money received on one day in one currency, net of refunds and claw-backs.
#[derive(QueryableByName, Debug)]
pub struct CashDayRow {
    #[diesel(sql_type = Date)]
    pub date: NaiveDate,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = BigInt)]
    pub amount: i64,
}

/// A customer's MRR change in one currency within one bucket (1-based), or before the range (0).
#[derive(QueryableByName, Debug)]
pub struct PayingBalanceRow {
    #[diesel(sql_type = SqlUuid)]
    pub customer_id: CustomerId,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = Integer)]
    pub bucket: i32,
    #[diesel(sql_type = BigInt)]
    pub net: i64,
}

/// An invoice that is overdue today or may have been at some point of the range.
#[derive(QueryableByName, Debug)]
pub struct OverdueInvoiceRow {
    #[diesel(sql_type = SqlUuid)]
    pub id: InvoiceId,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = Timestamp)]
    pub finalized_at: NaiveDateTime,
    #[diesel(sql_type = Timestamp)]
    pub due_at: NaiveDateTime,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub voided_at: Option<NaiveDateTime>,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub uncollectible_at: Option<NaiveDateTime>,
    #[diesel(sql_type = BigInt)]
    pub amount_due: i64,
    /// Matches the invoice list's overdue filter today.
    #[diesel(sql_type = Bool)]
    pub overdue_today: bool,
}

/// What lowered an invoice's amount due at `at` (a payment, a cancelled debt), or raised it again
/// (a returned payment), signed as the decrease.
#[derive(QueryableByName, Debug)]
pub struct OverdueSettlementRow {
    #[diesel(sql_type = SqlUuid)]
    pub invoice_id: InvoiceId,
    #[diesel(sql_type = Timestamp)]
    pub at: NaiveDateTime,
    #[diesel(sql_type = BigInt)]
    pub amount: i64,
}

/// A customer's MRR movements of one day, currency, type and plan.
#[derive(QueryableByName, Debug)]
pub struct MoverMovementRow {
    #[diesel(sql_type = SqlUuid)]
    pub customer_id: CustomerId,
    #[diesel(sql_type = Date)]
    pub date: NaiveDate,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = crate::schema::sql_types::MrrMovementType)]
    pub movement_type: crate::enums::MrrMovementType,
    /// The subscription's previous movement was on another plan.
    #[diesel(sql_type = Bool)]
    pub plan_changed: bool,
    #[diesel(sql_type = Text)]
    pub plan_name: String,
    #[diesel(sql_type = BigInt)]
    pub net: i64,
    #[diesel(sql_type = Timestamp)]
    pub last_created_at: NaiveDateTime,
}

/// A customer's MRR movements of one day and currency.
#[derive(QueryableByName, Debug)]
pub struct MoverOpeningRow {
    #[diesel(sql_type = SqlUuid)]
    pub customer_id: CustomerId,
    #[diesel(sql_type = Date)]
    pub date: NaiveDate,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = BigInt)]
    pub net: i64,
}
