//! The rows the billing exports of Finance › Exports read. Amounts stay in their own currency.

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    BillableMetricId, CustomerId, InvoiceId, InvoicingEntityId, PaymentTransactionId, ProductId,
};
use diesel::QueryableByName;
use diesel::sql_types::{BigInt, Date, Integer, Nullable, Text, Timestamp, Uuid as SqlUuid};

/// What an invoice's settled payments brought, net of the reversals that reopened it.
#[derive(QueryableByName, Debug)]
pub struct InvoicePaidRow {
    #[diesel(sql_type = SqlUuid)]
    pub invoice_id: InvoiceId,
    #[diesel(sql_type = BigInt)]
    pub paid: i64,
}

#[derive(QueryableByName, Debug)]
pub struct ProductNameRow {
    #[diesel(sql_type = SqlUuid)]
    pub id: ProductId,
    #[diesel(sql_type = Text)]
    pub name: String,
}

#[derive(QueryableByName, Debug)]
pub struct MetricNameRow {
    #[diesel(sql_type = SqlUuid)]
    pub id: BillableMetricId,
    #[diesel(sql_type = Text)]
    pub name: String,
}

#[derive(QueryableByName, Debug)]
pub struct LedgerAccountRow {
    #[diesel(sql_type = SqlUuid)]
    pub product_id: ProductId,
    #[diesel(sql_type = SqlUuid)]
    pub invoicing_entity_id: InvoicingEntityId,
    #[diesel(sql_type = Text)]
    pub ledger_account_code: String,
}

/// A finalized invoice that may have been open at an as-of instant.
#[derive(QueryableByName, Debug)]
pub struct AgingInvoiceRow {
    #[diesel(sql_type = SqlUuid)]
    pub id: InvoiceId,
    #[diesel(sql_type = SqlUuid)]
    pub customer_id: CustomerId,
    #[diesel(sql_type = Text)]
    pub customer_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub customer_alias: Option<String>,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = Timestamp)]
    pub finalized_at: NaiveDateTime,
    #[diesel(sql_type = Date)]
    pub invoice_date: NaiveDate,
    #[diesel(sql_type = Integer)]
    pub net_terms: i32,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub due_at: Option<NaiveDateTime>,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub voided_at: Option<NaiveDateTime>,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub uncollectible_at: Option<NaiveDateTime>,
    #[diesel(sql_type = BigInt)]
    pub amount_due: i64,
}

/// A payment or refund that moved money; coded values as the database spells them.
#[derive(QueryableByName, Debug)]
pub struct PaymentRegisterRow {
    #[diesel(sql_type = SqlUuid)]
    pub id: PaymentTransactionId,
    #[diesel(sql_type = Timestamp)]
    pub processed_at: NaiveDateTime,
    #[diesel(sql_type = Text)]
    pub payment_type: String,
    #[diesel(sql_type = Text)]
    pub status: String,
    #[diesel(sql_type = Nullable<SqlUuid>)]
    pub customer_id: Option<CustomerId>,
    #[diesel(sql_type = Nullable<Text>)]
    pub customer_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub customer_alias: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub invoice_number: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub credit_note_number: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub provider: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub provider_transaction_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub payment_method: Option<String>,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = BigInt)]
    pub amount: i64,
    #[diesel(sql_type = BigInt)]
    pub amount_refunded: i64,
    #[diesel(sql_type = BigInt)]
    pub amount_reversed: i64,
    #[diesel(sql_type = BigInt)]
    pub amount_disputed: i64,
    #[diesel(sql_type = Nullable<Text>)]
    pub reversal_kind: Option<String>,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub refunded_at: Option<NaiveDateTime>,
    #[diesel(sql_type = Nullable<SqlUuid>)]
    pub parent_transaction_id: Option<PaymentTransactionId>,
}
