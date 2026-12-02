//! The billing files of Finance › Exports: the invoices and credit notes register (per document or
//! per line), AR aging and the payments register. Amounts are in major units of each row's
//! currency; coded values (statuses, types, providers) are lowercase codes.

use std::collections::{BTreeMap, HashMap};

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    BillableMetricId, CustomerId, InvoicingEntityId, PaymentTransactionId, ProductId,
};
use rust_decimal::Decimal;

use crate::constants::Currencies;
use crate::credit_notes::CreditNote;
use crate::enums::{CreditNoteStatus, CreditType, InvoicePaymentStatus, InvoiceStatusEnum};
use crate::invoice_lines::LineItem;
use crate::invoices::{InlineCustomer, Invoice};

/// `minor` units of `currency` in major units, with the currency's decimals.
pub fn amount(minor: i64, currency: &str) -> String {
    let decimals = Currencies::resolve_currency_precision(currency).unwrap_or(2);
    Decimal::new(minor, u32::from(decimals)).to_string()
}

/// A text cell a spreadsheet never reads as a formula.
pub fn text(value: &str) -> String {
    match value.chars().next() {
        Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{value}"),
        _ => value.to_string(),
    }
}

fn optional_text(value: Option<&str>) -> String {
    value.map(text).unwrap_or_default()
}

/// A tax rate stored as a fraction, as a percentage.
fn percent(rate: Decimal) -> String {
    (rate * Decimal::ONE_HUNDRED).normalize().to_string()
}

fn date(value: Option<NaiveDate>) -> String {
    value.map(|d| d.to_string()).unwrap_or_default()
}

fn datetime(value: Option<NaiveDateTime>) -> String {
    value
        .map(|at| at.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

fn country(customer: &InlineCustomer) -> Option<String> {
    customer
        .billing_address
        .as_ref()
        .and_then(|a| a.country.as_ref())
        .map(|c| c.to_string())
}

pub fn invoice_status_code(status: &InvoiceStatusEnum) -> &'static str {
    match status {
        InvoiceStatusEnum::Draft => "draft",
        InvoiceStatusEnum::Finalized => "finalized",
        InvoiceStatusEnum::Void => "void",
        InvoiceStatusEnum::Uncollectible => "uncollectible",
        InvoiceStatusEnum::Closed => "closed",
    }
}

fn payment_status_code(status: InvoicePaymentStatus) -> &'static str {
    match status {
        InvoicePaymentStatus::Unpaid => "unpaid",
        InvoicePaymentStatus::PartiallyPaid => "partially_paid",
        InvoicePaymentStatus::Paid => "paid",
        InvoicePaymentStatus::Errored => "errored",
        InvoicePaymentStatus::Processing => "processing",
        InvoicePaymentStatus::Carried => "carried",
    }
}

fn credit_note_status_code(status: &CreditNoteStatus) -> &'static str {
    match status {
        CreditNoteStatus::Draft => "draft",
        CreditNoteStatus::Finalized => "finalized",
        CreditNoteStatus::Voided => "voided",
    }
}

fn credit_type_code(credit_type: &CreditType) -> &'static str {
    match credit_type {
        CreditType::CreditToBalance => "credit_to_balance",
        CreditType::Refund => "refund",
        CreditType::DebtCancellation => "debt_cancellation",
    }
}

// ---- Invoices and credit notes register ----

pub const DOCUMENT_HEADER: [&str; 21] = [
    "Document type",
    "Number",
    "Issue date",
    "Due date",
    "Customer ID",
    "Customer",
    "Customer alias",
    "VAT number",
    "Country",
    "Currency",
    "Subtotal",
    "Tax",
    "Total",
    "Credits applied",
    "Amount paid",
    "Amount due",
    "Status",
    "Payment status",
    "Paid at",
    "Credited invoice",
    "Credit type",
];

/// One invoice or credit note. Credit note amounts are negative, as stored, so a column sums.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentRow {
    pub document_type: &'static str,
    pub number: String,
    pub issue_date: Option<NaiveDate>,
    pub due_date: Option<NaiveDate>,
    pub customer_id: CustomerId,
    pub customer: InlineCustomer,
    pub currency: String,
    pub subtotal: i64,
    pub tax: i64,
    pub total: i64,
    pub credits_applied: Option<i64>,
    pub amount_paid: Option<i64>,
    pub amount_due: Option<i64>,
    pub status: &'static str,
    pub payment_status: Option<&'static str>,
    pub paid_at: Option<NaiveDateTime>,
    pub credited_invoice: Option<String>,
    pub credit_type: Option<&'static str>,
}

impl DocumentRow {
    pub fn record(&self) -> Vec<String> {
        let money = |minor: i64| amount(minor, &self.currency);
        vec![
            self.document_type.to_string(),
            text(&self.number),
            date(self.issue_date),
            date(self.due_date),
            self.customer_id.to_string(),
            text(&self.customer.name),
            optional_text(self.customer.alias.as_deref()),
            optional_text(self.customer.vat_number.as_deref()),
            country(&self.customer).unwrap_or_default(),
            self.currency.clone(),
            money(self.subtotal),
            money(self.tax),
            money(self.total),
            self.credits_applied.map(money).unwrap_or_default(),
            self.amount_paid.map(money).unwrap_or_default(),
            self.amount_due.map(money).unwrap_or_default(),
            self.status.to_string(),
            self.payment_status.unwrap_or_default().to_string(),
            datetime(self.paid_at),
            optional_text(self.credited_invoice.as_deref()),
            self.credit_type.unwrap_or_default().to_string(),
        ]
    }
}

/// An invoice's row; `amount_paid` is what its settled payments brought, net of the claw-backs
/// that reopened it.
pub fn invoice_document(invoice: &Invoice, amount_paid: i64) -> DocumentRow {
    DocumentRow {
        document_type: "invoice",
        number: invoice.invoice_number.clone(),
        issue_date: Some(invoice.invoice_date),
        due_date: invoice.due_at.map(|at| at.date()),
        customer_id: invoice.customer_id,
        customer: invoice.customer_details.clone(),
        currency: invoice.currency.clone(),
        subtotal: invoice.subtotal,
        tax: invoice.tax_amount,
        total: invoice.total,
        credits_applied: Some(invoice.applied_credits),
        amount_paid: Some(amount_paid),
        amount_due: Some(invoice.amount_due),
        status: invoice_status_code(&invoice.status),
        payment_status: Some(payment_status_code(invoice.payment_status)),
        paid_at: invoice.paid_at,
        credited_invoice: None,
        credit_type: None,
    }
}

/// A credit note's row, issued when finalized.
pub fn credit_note_document(note: &CreditNote) -> DocumentRow {
    DocumentRow {
        document_type: "credit_note",
        number: note.credit_note_number.clone(),
        issue_date: note.finalized_at.map(|at| at.date()),
        due_date: None,
        customer_id: note.customer_id,
        customer: note.customer_details.clone(),
        currency: note.currency.clone(),
        subtotal: note.subtotal,
        tax: note.tax_amount,
        total: note.total,
        credits_applied: None,
        amount_paid: None,
        amount_due: None,
        status: credit_note_status_code(&note.status),
        payment_status: None,
        paid_at: None,
        credited_invoice: Some(note.invoice_number.clone()),
        credit_type: Some(credit_type_code(&note.credit_type)),
    }
}

// ---- Register lines ----

pub const LINE_HEADER: [&str; 16] = [
    "Document type",
    "Document number",
    "Issue date",
    "Currency",
    "Line",
    "Product",
    "Metric",
    "Period start",
    "Period end",
    "Quantity",
    "Unit price",
    "Amount",
    "Tax rate (%)",
    "Tax",
    "Total",
    "Ledger account",
];

/// The names a line row shows for the ids its line stores.
#[derive(Debug, Clone, Default)]
pub struct LineLabels {
    pub products: HashMap<ProductId, String>,
    pub metrics: HashMap<BillableMetricId, String>,
    pub ledger_accounts: HashMap<(ProductId, InvoicingEntityId), String>,
}

impl LineLabels {
    /// The products and metrics `lines` name, to look up.
    pub fn ids_of<'a>(
        lines: impl IntoIterator<Item = &'a LineItem>,
    ) -> (Vec<ProductId>, Vec<BillableMetricId>) {
        let mut products = Vec::new();
        let mut metrics = Vec::new();
        for line in lines {
            if let Some(id) = line.product_id
                && !products.contains(&id)
            {
                products.push(id);
            }
            if let Some(id) = line.metric_id
                && !metrics.contains(&id)
            {
                metrics.push(id);
            }
        }
        (products, metrics)
    }
}

struct LineDocument<'a> {
    document_type: &'static str,
    number: &'a str,
    issue_date: Option<NaiveDate>,
    currency: &'a str,
    entity: InvoicingEntityId,
}

fn line_records(
    doc: LineDocument<'_>,
    lines: &[LineItem],
    labels: &LineLabels,
) -> Vec<Vec<String>> {
    let money = |minor: i64| amount(minor, doc.currency);
    lines
        .iter()
        .map(|line| {
            let product = line.product_id;
            vec![
                doc.document_type.to_string(),
                text(doc.number),
                date(doc.issue_date),
                doc.currency.to_string(),
                text(&line.name),
                optional_text(
                    product
                        .and_then(|id| labels.products.get(&id))
                        .map(String::as_str),
                ),
                optional_text(
                    line.metric_id
                        .and_then(|id| labels.metrics.get(&id))
                        .map(String::as_str),
                ),
                line.start_date.to_string(),
                line.end_date.to_string(),
                line.quantity
                    .map(|q| q.normalize().to_string())
                    .unwrap_or_default(),
                line.unit_price
                    .map(|p| p.normalize().to_string())
                    .unwrap_or_default(),
                money(line.amount_subtotal),
                percent(line.tax_rate),
                money(line.tax_amount),
                money(line.amount_total),
                optional_text(
                    product
                        .and_then(|id| labels.ledger_accounts.get(&(id, doc.entity)))
                        .map(String::as_str),
                ),
            ]
        })
        .collect()
}

pub fn invoice_lines(invoice: &Invoice, labels: &LineLabels) -> Vec<Vec<String>> {
    line_records(
        LineDocument {
            document_type: "invoice",
            number: &invoice.invoice_number,
            issue_date: Some(invoice.invoice_date),
            currency: &invoice.currency,
            entity: invoice.invoicing_entity_id,
        },
        &invoice.line_items,
        labels,
    )
}

pub fn credit_note_lines(note: &CreditNote, labels: &LineLabels) -> Vec<Vec<String>> {
    line_records(
        LineDocument {
            document_type: "credit_note",
            number: &note.credit_note_number,
            issue_date: note.finalized_at.map(|at| at.date()),
            currency: &note.currency,
            entity: note.invoicing_entity_id,
        },
        &note.line_items,
        labels,
    )
}

// ---- AR aging ----

pub const AGING_HEADER: [&str; 11] = [
    "Customer ID",
    "Customer",
    "Customer alias",
    "Currency",
    "Current",
    "1-30 days",
    "31-60 days",
    "61-90 days",
    "Over 90 days",
    "Total open",
    "Open invoices",
];

/// A finalized invoice that may have been open at the as-of date, with what settled it since.
#[derive(Debug, Clone, PartialEq)]
pub struct AgingInvoice {
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub customer_alias: Option<String>,
    pub currency: String,
    pub finalized_at: NaiveDateTime,
    /// Due on finalization when unset.
    pub due_at: Option<NaiveDateTime>,
    pub voided_at: Option<NaiveDateTime>,
    pub uncollectible_at: Option<NaiveDateTime>,
    /// Today's amount due.
    pub amount_due: i64,
    /// What lowered the amount due at or after the end of the as-of date (payments, cancelled
    /// debt), net of the reversals that raised it again then.
    pub settled_after: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgingBucket {
    Current,
    Days1To30,
    Days31To60,
    Days61To90,
    Over90,
}

/// The bucket of an amount due on `due` as of `as_of`: current until its due date has passed.
pub fn aging_bucket(due: NaiveDate, as_of: NaiveDate) -> AgingBucket {
    match (as_of - due).num_days() {
        ..=0 => AgingBucket::Current,
        1..=30 => AgingBucket::Days1To30,
        31..=60 => AgingBucket::Days31To60,
        61..=90 => AgingBucket::Days61To90,
        _ => AgingBucket::Over90,
    }
}

/// The start of the day after `as_of`: the as-of instant (UTC).
pub fn end_of_day(as_of: NaiveDate) -> NaiveDateTime {
    as_of
        .succ_opt()
        .unwrap_or(as_of)
        .and_hms_opt(0, 0, 0)
        .unwrap_or_default()
}

/// What the invoice still owed at the end of `as_of`, if it was open then: finalized by then,
/// neither voided nor written off by then, with today's amount due plus what settled it since.
pub fn open_at(invoice: &AgingInvoice, as_of: NaiveDate) -> Option<i64> {
    let end = end_of_day(as_of);
    let open = invoice.finalized_at < end
        && invoice.voided_at.is_none_or(|at| at >= end)
        && invoice.uncollectible_at.is_none_or(|at| at >= end);
    let owed = invoice.amount_due + invoice.settled_after;
    (open && owed > 0).then_some(owed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgingRow {
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub customer_alias: Option<String>,
    pub currency: String,
    pub current: i64,
    pub days_1_30: i64,
    pub days_31_60: i64,
    pub days_61_90: i64,
    pub over_90: i64,
    pub invoices: u32,
}

impl AgingRow {
    pub fn total(&self) -> i64 {
        self.current + self.days_1_30 + self.days_31_60 + self.days_61_90 + self.over_90
    }

    pub fn record(&self) -> Vec<String> {
        let money = |minor: i64| amount(minor, &self.currency);
        vec![
            self.customer_id.to_string(),
            text(&self.customer_name),
            optional_text(self.customer_alias.as_deref()),
            self.currency.clone(),
            money(self.current),
            money(self.days_1_30),
            money(self.days_31_60),
            money(self.days_61_90),
            money(self.over_90),
            money(self.total()),
            self.invoices.to_string(),
        ]
    }
}

/// One row per customer and currency with an open amount at the end of `as_of`, by customer name.
pub fn aging_rows(invoices: &[AgingInvoice], as_of: NaiveDate) -> Vec<AgingRow> {
    let mut rows: BTreeMap<(String, CustomerId, String), AgingRow> = BTreeMap::new();
    for invoice in invoices {
        let Some(owed) = open_at(invoice, as_of) else {
            continue;
        };
        let due = invoice.due_at.unwrap_or(invoice.finalized_at).date();
        let key = (
            invoice.customer_name.to_lowercase(),
            invoice.customer_id,
            invoice.currency.clone(),
        );
        let row = rows.entry(key).or_insert_with(|| AgingRow {
            customer_id: invoice.customer_id,
            customer_name: invoice.customer_name.clone(),
            customer_alias: invoice.customer_alias.clone(),
            currency: invoice.currency.clone(),
            current: 0,
            days_1_30: 0,
            days_31_60: 0,
            days_61_90: 0,
            over_90: 0,
            invoices: 0,
        });
        let bucket = match aging_bucket(due, as_of) {
            AgingBucket::Current => &mut row.current,
            AgingBucket::Days1To30 => &mut row.days_1_30,
            AgingBucket::Days31To60 => &mut row.days_31_60,
            AgingBucket::Days61To90 => &mut row.days_61_90,
            AgingBucket::Over90 => &mut row.over_90,
        };
        *bucket += owed;
        row.invoices += 1;
    }
    rows.into_values().collect()
}

// ---- Payments register ----

pub const PAYMENT_HEADER: [&str; 20] = [
    "Processed at",
    "Transaction ID",
    "Type",
    "Status",
    "Customer ID",
    "Customer",
    "Customer alias",
    "Invoice",
    "Credit note",
    "Provider",
    "Provider transaction ID",
    "Payment method",
    "Currency",
    "Amount",
    "Refunded",
    "Reversed",
    "Disputed",
    "Reversal kind",
    "Refunded at",
    "Refund of",
];

/// One payment transaction, its coded values as the database names them (`SETTLED`, `STRIPE`).
#[derive(Debug, Clone, PartialEq)]
pub struct PaymentRegisterRow {
    pub processed_at: NaiveDateTime,
    pub transaction_id: PaymentTransactionId,
    pub payment_type: String,
    pub status: String,
    pub customer_id: Option<CustomerId>,
    pub customer_name: Option<String>,
    pub customer_alias: Option<String>,
    pub invoice_number: Option<String>,
    pub credit_note_number: Option<String>,
    /// Unset for a payment recorded by hand, through no provider connection.
    pub provider: Option<String>,
    pub provider_transaction_id: Option<String>,
    pub payment_method: Option<String>,
    pub currency: String,
    pub amount: i64,
    pub amount_refunded: i64,
    pub amount_reversed: i64,
    pub amount_disputed: i64,
    pub reversal_kind: Option<String>,
    pub refunded_at: Option<NaiveDateTime>,
    pub parent_transaction_id: Option<PaymentTransactionId>,
}

fn code(value: &str) -> String {
    value.to_lowercase()
}

impl PaymentRegisterRow {
    pub fn record(&self) -> Vec<String> {
        let money = |minor: i64| amount(minor, &self.currency);
        vec![
            datetime(Some(self.processed_at)),
            self.transaction_id.to_string(),
            code(&self.payment_type),
            code(&self.status),
            self.customer_id
                .map(|id| id.to_string())
                .unwrap_or_default(),
            optional_text(self.customer_name.as_deref()),
            optional_text(self.customer_alias.as_deref()),
            optional_text(self.invoice_number.as_deref()),
            optional_text(self.credit_note_number.as_deref()),
            self.provider
                .as_deref()
                .map_or_else(|| "manual".to_string(), code),
            optional_text(self.provider_transaction_id.as_deref()),
            self.payment_method.as_deref().map(code).unwrap_or_default(),
            self.currency.clone(),
            money(self.amount),
            money(self.amount_refunded),
            money(self.amount_reversed),
            money(self.amount_disputed),
            self.reversal_kind.as_deref().map(code).unwrap_or_default(),
            datetime(self.refunded_at),
            self.parent_transaction_id
                .map(|id| id.to_string())
                .unwrap_or_default(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use common_domain::ids::BaseId;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn at(y: i32, m: u32, d: u32, h: u32) -> NaiveDateTime {
        day(y, m, d).and_hms_opt(h, 0, 0).unwrap()
    }

    fn customer(name: &str) -> InlineCustomer {
        InlineCustomer {
            id: CustomerId::new(),
            name: name.to_string(),
            email: None,
            alias: Some("acme".to_string()),
            vat_number: Some("FR123".to_string()),
            legal_number: None,
            buyer_reference: None,
            electronic_address: None,
            billing_address: None,
            snapshot_at: at(2026, 1, 1, 0),
            preferred_locales: vec![],
        }
    }

    fn aging(customer_id: CustomerId, due: NaiveDateTime, amount_due: i64) -> AgingInvoice {
        AgingInvoice {
            customer_id,
            customer_name: "Acme".to_string(),
            customer_alias: None,
            currency: "EUR".to_string(),
            finalized_at: due - chrono::Duration::days(30),
            due_at: Some(due),
            voided_at: None,
            uncollectible_at: None,
            amount_due,
            settled_after: 0,
        }
    }

    #[test]
    fn amounts_are_in_major_units_of_their_currency() {
        assert_eq!(amount(12_345, "EUR"), "123.45");
        assert_eq!(amount(-12_345, "EUR"), "-123.45");
        assert_eq!(amount(500, "JPY"), "500");
    }

    #[test]
    fn text_cells_never_read_as_formulas() {
        assert_eq!(text("=SUM(A1)"), "'=SUM(A1)");
        assert_eq!(text("-1"), "'-1");
        assert_eq!(text("Acme"), "Acme");
    }

    #[test]
    fn a_document_row_carries_every_column_of_the_header() {
        let row = DocumentRow {
            document_type: "credit_note",
            number: "CN-1".to_string(),
            issue_date: Some(day(2026, 3, 2)),
            due_date: None,
            customer_id: CustomerId::new(),
            customer: customer("=Acme"),
            currency: "EUR".to_string(),
            subtotal: -1_000,
            tax: -200,
            total: -1_200,
            credits_applied: None,
            amount_paid: None,
            amount_due: None,
            status: "finalized",
            payment_status: None,
            paid_at: None,
            credited_invoice: Some("INV-7".to_string()),
            credit_type: Some("refund"),
        };
        let record = row.record();
        assert_eq!(record.len(), DOCUMENT_HEADER.len());
        assert_eq!(record[5], "'=Acme");
        assert_eq!(record[6], "acme");
        assert_eq!(record[12], "-12.00");
        assert_eq!(record[13], "");
        assert_eq!(record[19], "INV-7");
        assert_eq!(record[20], "refund");
    }

    #[test]
    fn the_buckets_count_days_past_the_due_date() {
        let as_of = day(2026, 6, 30);
        assert_eq!(aging_bucket(day(2026, 7, 15), as_of), AgingBucket::Current);
        assert_eq!(aging_bucket(day(2026, 6, 30), as_of), AgingBucket::Current);
        assert_eq!(
            aging_bucket(day(2026, 6, 29), as_of),
            AgingBucket::Days1To30
        );
        assert_eq!(
            aging_bucket(day(2026, 5, 31), as_of),
            AgingBucket::Days1To30
        );
        assert_eq!(
            aging_bucket(day(2026, 5, 30), as_of),
            AgingBucket::Days31To60
        );
        assert_eq!(
            aging_bucket(day(2026, 5, 1), as_of),
            AgingBucket::Days31To60
        );
        assert_eq!(
            aging_bucket(day(2026, 4, 30), as_of),
            AgingBucket::Days61To90
        );
        assert_eq!(
            aging_bucket(day(2026, 4, 1), as_of),
            AgingBucket::Days61To90
        );
        assert_eq!(aging_bucket(day(2026, 3, 31), as_of), AgingBucket::Over90);
    }

    #[test]
    fn an_invoice_paid_after_the_as_of_date_was_open_then() {
        let as_of = day(2026, 6, 30);
        let mut invoice = aging(CustomerId::new(), at(2026, 6, 10, 0), 0);
        // Paid in full on July 2: nothing due today, all of it then.
        invoice.settled_after = 1_000;
        assert_eq!(open_at(&invoice, as_of), Some(1_000));
        // Paid on June 30 itself: closed by the end of the day.
        invoice.settled_after = 0;
        assert_eq!(open_at(&invoice, as_of), None);
    }

    #[test]
    fn an_invoice_is_open_only_between_finalization_and_its_void_or_write_off() {
        let as_of = day(2026, 6, 30);
        let mut invoice = aging(CustomerId::new(), at(2026, 7, 10, 0), 500);
        invoice.finalized_at = at(2026, 7, 1, 0);
        assert_eq!(open_at(&invoice, as_of), None);
        invoice.finalized_at = at(2026, 6, 30, 23);
        assert_eq!(open_at(&invoice, as_of), Some(500));
        invoice.voided_at = Some(at(2026, 6, 30, 23));
        assert_eq!(open_at(&invoice, as_of), None);
        invoice.voided_at = Some(at(2026, 7, 1, 0));
        assert_eq!(open_at(&invoice, as_of), Some(500));
        invoice.uncollectible_at = Some(at(2026, 6, 15, 0));
        assert_eq!(open_at(&invoice, as_of), None);
    }

    #[test]
    fn rows_add_up_per_customer_and_currency() {
        let as_of = day(2026, 6, 30);
        let acme = CustomerId::new();
        let mut dollars = aging(acme, at(2026, 6, 20, 0), 300);
        dollars.currency = "USD".to_string();
        let invoices = vec![
            aging(acme, at(2026, 7, 5, 0), 100),
            aging(acme, at(2026, 6, 20, 0), 200),
            aging(acme, at(2026, 2, 1, 0), 400),
            dollars,
            aging(acme, at(2026, 6, 1, 0), 0),
        ];
        let rows = aging_rows(&invoices, as_of);
        assert_eq!(rows.len(), 2);
        let eur = rows.iter().find(|r| r.currency == "EUR").unwrap();
        assert_eq!(
            (
                eur.current,
                eur.days_1_30,
                eur.over_90,
                eur.total(),
                eur.invoices
            ),
            (100, 200, 400, 700, 3)
        );
        assert_eq!(eur.record()[9], "7.00");
        let usd = rows.iter().find(|r| r.currency == "USD").unwrap();
        assert_eq!((usd.days_1_30, usd.invoices), (300, 1));
    }

    #[test]
    fn a_line_row_names_its_product_metric_and_ledger_account() {
        let product = ProductId::new();
        let metric = BillableMetricId::new();
        let entity = InvoicingEntityId::new();
        let line: LineItem = serde_json::from_value(serde_json::json!({
            "local_id": "l1",
            "name": "API calls",
            "amount_subtotal": 12_000,
            "tax_rate": "0.2",
            "taxable_amount": 12_000,
            "tax_amount": 2_400,
            "amount_total": 14_400,
            "quantity": "1200",
            "unit_price": "10.00",
            "start_date": "2026-05-01",
            "end_date": "2026-06-01",
            "sub_lines": [],
            "is_prorated": false,
            "price_component_id": null,
            "sub_component_id": null,
            "sub_add_on_id": null,
            "product_id": product,
            "metric_id": metric,
            "description": null,
        }))
        .unwrap();
        let labels = LineLabels {
            products: HashMap::from([(product, "API".to_string())]),
            metrics: HashMap::from([(metric, "Calls".to_string())]),
            ledger_accounts: HashMap::from([((product, entity), "706000".to_string())]),
        };
        let records = line_records(
            LineDocument {
                document_type: "invoice",
                number: "INV-9",
                issue_date: Some(day(2026, 6, 1)),
                currency: "EUR",
                entity,
            },
            std::slice::from_ref(&line),
            &labels,
        );
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.len(), LINE_HEADER.len());
        assert_eq!(
            record[4..].to_vec(),
            [
                "API calls",
                "API",
                "Calls",
                "2026-05-01",
                "2026-06-01",
                "1200",
                "10",
                "120.00",
                "20",
                "24.00",
                "144.00",
                "706000"
            ]
        );
        let elsewhere = line_records(
            LineDocument {
                document_type: "invoice",
                number: "INV-9",
                issue_date: None,
                currency: "EUR",
                entity: InvoicingEntityId::new(),
            },
            &[line],
            &labels,
        );
        assert_eq!(elsewhere[0][15], "");
        assert_eq!(elsewhere[0][2], "");
    }

    #[test]
    fn a_payment_without_a_provider_is_manual() {
        let row = PaymentRegisterRow {
            processed_at: at(2026, 6, 3, 10),
            transaction_id: PaymentTransactionId::new(),
            payment_type: "PAYMENT".to_string(),
            status: "SETTLED".to_string(),
            customer_id: None,
            customer_name: Some("Acme".to_string()),
            customer_alias: None,
            invoice_number: Some("INV-1".to_string()),
            credit_note_number: None,
            provider: None,
            provider_transaction_id: None,
            payment_method: Some("DIRECT_DEBIT_SEPA".to_string()),
            currency: "EUR".to_string(),
            amount: 1_250,
            amount_refunded: 250,
            amount_reversed: 0,
            amount_disputed: 0,
            reversal_kind: None,
            refunded_at: None,
            parent_transaction_id: None,
        };
        let record = row.record();
        assert_eq!(record.len(), PAYMENT_HEADER.len());
        assert_eq!(record[0], "2026-06-03 10:00:00");
        assert_eq!(
            (record[2].as_str(), record[3].as_str()),
            ("payment", "settled")
        );
        assert_eq!(record[9], "manual");
        let stripe = PaymentRegisterRow {
            provider: Some("STRIPE".to_string()),
            ..row.clone()
        };
        assert_eq!(stripe.record()[9], "stripe");
        assert_eq!(record[11], "direct_debit_sepa");
        assert_eq!(
            (record[13].as_str(), record[14].as_str()),
            ("12.50", "2.50")
        );
    }
}
