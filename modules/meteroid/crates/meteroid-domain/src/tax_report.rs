//! The documents the tax reports are built from, and the transaction trail they derive from: an
//! issued invoice counts on its invoice date, a credit note on the day it was finalized, and a
//! void reverses on the day it happened, so a period once filed never changes. Days of
//! timestamps are UTC days; money is minor units of each document's own currency.

use std::cmp::Ordering;

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CreditNoteId, InvoiceId};
use common_domain::timezone::Timezone;
use rust_decimal::Decimal;

use crate::credit_notes::CreditNote;
use crate::invoices::{InlineCustomer, Invoice, TaxBreakdownItem, TaxExemptionType};

/// What moves a period: an issued document, or the void of one issued earlier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaxDocumentKind {
    Invoice,
    CreditNote,
    InvoiceVoid,
    CreditNoteVoid,
}

impl TaxDocumentKind {
    /// Stable wire vocabulary: the trail's CSV and the transactions API carry it.
    pub fn as_str(self) -> &'static str {
        match self {
            TaxDocumentKind::Invoice => "invoice",
            TaxDocumentKind::CreditNote => "credit_note",
            TaxDocumentKind::InvoiceVoid => "invoice_void",
            TaxDocumentKind::CreditNoteVoid => "credit_note_void",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "invoice" => Some(TaxDocumentKind::Invoice),
            "credit_note" => Some(TaxDocumentKind::CreditNote),
            "invoice_void" => Some(TaxDocumentKind::InvoiceVoid),
            "credit_note_void" => Some(TaxDocumentKind::CreditNoteVoid),
            _ => None,
        }
    }
}

/// A document's place in the trail, ordered by the day it counts in, then kind, then moment and
/// id: the keyset the trail pages on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxDocumentKey {
    Invoice { date: NaiveDate, id: InvoiceId },
    CreditNote { date: NaiveDate, id: CreditNoteId },
    InvoiceVoid { at: NaiveDateTime, id: InvoiceId },
    CreditNoteVoid { at: NaiveDateTime, id: CreditNoteId },
}

impl TaxDocumentKey {
    pub fn kind(&self) -> TaxDocumentKind {
        match self {
            TaxDocumentKey::Invoice { .. } => TaxDocumentKind::Invoice,
            TaxDocumentKey::CreditNote { .. } => TaxDocumentKind::CreditNote,
            TaxDocumentKey::InvoiceVoid { .. } => TaxDocumentKind::InvoiceVoid,
            TaxDocumentKey::CreditNoteVoid { .. } => TaxDocumentKind::CreditNoteVoid,
        }
    }

    /// The day the document counts in.
    pub fn day(&self) -> NaiveDate {
        match self {
            TaxDocumentKey::Invoice { date, .. } | TaxDocumentKey::CreditNote { date, .. } => *date,
            TaxDocumentKey::InvoiceVoid { at, .. } | TaxDocumentKey::CreditNoteVoid { at, .. } => {
                Timezone::UTC.day_of(at.and_utc())
            }
        }
    }

    /// The moment it counts from: an invoice's or a credit note's is the start of its date.
    pub fn at(&self) -> NaiveDateTime {
        match self {
            TaxDocumentKey::Invoice { date, .. } | TaxDocumentKey::CreditNote { date, .. } => {
                Timezone::UTC.start_of(*date).naive_utc()
            }
            TaxDocumentKey::InvoiceVoid { at, .. } | TaxDocumentKey::CreditNoteVoid { at, .. } => {
                *at
            }
        }
    }
}

impl Ord for TaxDocumentKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.day(), self.kind(), self.at())
            .cmp(&(other.day(), other.kind(), other.at()))
            .then_with(|| match (self, other) {
                (TaxDocumentKey::Invoice { id: a, .. }, TaxDocumentKey::Invoice { id: b, .. })
                | (
                    TaxDocumentKey::InvoiceVoid { id: a, .. },
                    TaxDocumentKey::InvoiceVoid { id: b, .. },
                ) => a.cmp(b),
                (
                    TaxDocumentKey::CreditNote { id: a, .. },
                    TaxDocumentKey::CreditNote { id: b, .. },
                )
                | (
                    TaxDocumentKey::CreditNoteVoid { id: a, .. },
                    TaxDocumentKey::CreditNoteVoid { id: b, .. },
                ) => a.cmp(b),
                // Different kinds were ordered above.
                _ => Ordering::Equal,
            })
    }
}

impl PartialOrd for TaxDocumentKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// One rate of a document's supplies, signed as it moves the period (a credit note's negative).
#[derive(Debug, Clone, PartialEq)]
pub struct TaxDocumentItem {
    pub name: String,
    pub tax_rate: Decimal,
    pub exemption_type: Option<TaxExemptionType>,
    pub net: i64,
    pub tax: i64,
}

/// A document as the tax reports read it, amounts signed as it moves the period.
#[derive(Debug, Clone, PartialEq)]
pub struct TaxDocument {
    pub key: TaxDocumentKey,
    /// The invoice's number, or the credit note's.
    pub number: String,
    /// The invoice itself, or the one the credit note credits.
    pub invoice_number: String,
    pub invoice_date: NaiveDate,
    pub status: String,
    pub customer_name: String,
    pub vat_number: Option<String>,
    pub country: Option<String>,
    pub currency: String,
    pub net_amount: i64,
    pub tax_amount: i64,
    pub gross_amount: i64,
    /// Its supplies by rate, credit sold left out: a prepayment, reported when it is used.
    pub items: Vec<TaxDocumentItem>,
    pub exemption: Option<TaxExemptionType>,
}

impl TaxDocument {
    /// An issued invoice (voided since or not), on its invoice date.
    pub fn invoice(invoice: &Invoice) -> Self {
        TaxDocument {
            key: TaxDocumentKey::Invoice {
                date: invoice.invoice_date,
                id: invoice.id,
            },
            number: invoice.invoice_number.clone(),
            invoice_number: invoice.invoice_number.clone(),
            invoice_date: invoice.invoice_date,
            status: format!("{:?}", invoice.status).to_lowercase(),
            customer_name: invoice.customer_details.name.clone(),
            vat_number: invoice.customer_details.vat_number.clone(),
            country: customer_country(&invoice.customer_details),
            currency: invoice.currency.clone(),
            net_amount: invoice.subtotal,
            tax_amount: invoice.tax_amount,
            gross_amount: invoice.total,
            items: invoice_supplies(&invoice.tax_breakdown),
            exemption: exemption_of(&invoice.tax_breakdown),
        }
    }

    /// The void of an issued invoice, on its void day: it takes back the invoice net of its
    /// credit notes still standing when it was voided, the one void rule of
    /// `production_revenue::void_reversal`. `notes` are the invoice's finalized notes, the note
    /// the void issued aside. None for an invoice never issued or not voided.
    pub fn invoice_void(invoice: &Invoice, notes: &[CreditNote]) -> Option<Self> {
        invoice.finalized_at?;
        let voided_at = invoice.voided_at?;
        let standing: Vec<&CreditNote> = notes
            .iter()
            .filter(|note| note.invoice_id == invoice.id && note.finalized_at.is_some())
            .filter(|note| note.voided_at.is_none_or(|at| at >= voided_at))
            .collect();

        let mut items: Vec<TaxDocumentItem> = invoice_supplies(&invoice.tax_breakdown)
            .into_iter()
            .map(|item| item.scaled(-1))
            .collect();
        let (mut net, mut tax, mut gross) = (invoice.subtotal, invoice.tax_amount, invoice.total);
        for note in &standing {
            items.extend(note_supplies(note));
            net -= note.subtotal.abs();
            tax -= note.tax_amount.abs();
            gross -= note.total.abs();
        }

        Some(TaxDocument {
            key: TaxDocumentKey::InvoiceVoid {
                at: voided_at,
                id: invoice.id,
            },
            net_amount: -net,
            tax_amount: -tax,
            gross_amount: -gross,
            items,
            ..TaxDocument::invoice(invoice)
        })
    }

    /// A finalized credit note, negative, on its issue date. `invoice_date` is the credited
    /// invoice's.
    pub fn credit_note(note: &CreditNote, invoice_date: NaiveDate) -> Option<Self> {
        let date = note.issue_date?;
        Some(Self::of_note(
            note,
            invoice_date,
            TaxDocumentKey::CreditNote { date, id: note.id },
            -1,
        ))
    }

    /// The void of a finalized credit note, giving back what it took, on its void day.
    pub fn credit_note_void(note: &CreditNote, invoice_date: NaiveDate) -> Option<Self> {
        note.finalized_at?;
        let at = note.voided_at?;
        Some(Self::of_note(
            note,
            invoice_date,
            TaxDocumentKey::CreditNoteVoid { at, id: note.id },
            1,
        ))
    }

    fn of_note(note: &CreditNote, invoice_date: NaiveDate, key: TaxDocumentKey, sign: i64) -> Self {
        TaxDocument {
            key,
            number: note.credit_note_number.clone(),
            invoice_number: note.invoice_number.clone(),
            invoice_date,
            status: format!("{:?}", note.status).to_lowercase(),
            customer_name: note.customer_details.name.clone(),
            vat_number: note.customer_details.vat_number.clone(),
            country: customer_country(&note.customer_details),
            currency: note.currency.clone(),
            net_amount: sign * note.subtotal.abs(),
            tax_amount: sign * note.tax_amount.abs(),
            gross_amount: sign * note.total.abs(),
            items: note_supplies(note)
                .into_iter()
                .map(|item| item.scaled(sign))
                .collect(),
            exemption: exemption_of(&note.tax_breakdown),
        }
    }
}

impl TaxDocumentItem {
    fn scaled(self, sign: i64) -> Self {
        TaxDocumentItem {
            net: sign * self.net,
            tax: sign * self.tax,
            ..self
        }
    }
}

fn invoice_supplies(breakdown: &[TaxBreakdownItem]) -> Vec<TaxDocumentItem> {
    breakdown
        .iter()
        .filter(|item| !item.prepaid_credit)
        .map(|item| TaxDocumentItem {
            name: item.name.clone(),
            tax_rate: item.tax_rate,
            exemption_type: item.exemption_type.clone(),
            net: item.taxable_amount,
            tax: item.tax_amount,
        })
        .collect()
}

/// A credit note's supplies by rate, as magnitudes (positive). Its breakdown, stated in
/// magnitudes, flags no credit sold: each rate's row holds the taxable amount of every line at
/// that rate, so the credit-sold lines at a rate are taken out of each of its rows.
fn note_supplies(note: &CreditNote) -> Vec<TaxDocumentItem> {
    let flagged = note.tax_breakdown.iter().any(|item| item.prepaid_credit);
    let mut sold: Vec<(Decimal, i64)> = Vec::new();
    if !flagged {
        for line in note.line_items.iter().filter(|l| l.states_prepaid_credit()) {
            match sold.iter_mut().find(|(rate, _)| *rate == line.tax_rate) {
                Some((_, amount)) => *amount += line.taxable_amount.abs(),
                None => sold.push((line.tax_rate, line.taxable_amount.abs())),
            }
        }
    }
    note.tax_breakdown
        .iter()
        .filter(|item| !item.prepaid_credit)
        .map(|item| {
            let credit_sold = sold
                .iter()
                .find(|(rate, _)| *rate == item.tax_rate)
                .map_or(0, |(_, amount)| *amount);
            TaxDocumentItem {
                name: item.name.clone(),
                tax_rate: item.tax_rate,
                exemption_type: item.exemption_type.clone(),
                net: (item.taxable_amount.abs() - credit_sold).max(0),
                tax: item.tax_amount.abs(),
            }
        })
        .collect()
}

/// The dominant exemption: the first breakdown line that carries one.
fn exemption_of(breakdown: &[TaxBreakdownItem]) -> Option<TaxExemptionType> {
    breakdown
        .iter()
        .find_map(|item| item.exemption_type.clone())
}

/// The per-document audit trail the tax reports derive from.
#[derive(Debug, Clone, PartialEq)]
pub struct TaxTransactionRow {
    /// The invoice, or the one the credit note credits.
    pub invoice_number: String,
    pub invoice_date: NaiveDate,
    pub customer_name: String,
    pub vat_number: Option<String>,
    pub country: Option<String>,
    pub currency: String,
    pub net_amount: i64,
    pub tax_amount: i64,
    pub gross_amount: i64,
    pub status: String,
    /// The reverse-charge / exemption reason when the document carried one.
    pub exemption: Option<String>,
    pub document_type: TaxDocumentKind,
    /// The invoice's number, or the credit note's.
    pub document_number: String,
    /// The day the row counts in.
    pub date: NaiveDate,
}

/// Audit-trail vocabulary. These strings reach closed accounting periods through the
/// CSV export and the transactions API, so they are a stable wire format: `NotRegistered`
/// keeps emitting `not_registered` because saved filters and past exports match on it.
fn exemption_str(e: &TaxExemptionType) -> &'static str {
    match e {
        TaxExemptionType::ReverseCharge => "reverse_charge",
        TaxExemptionType::TaxExempt => "tax_exempt",
        TaxExemptionType::NotRegistered => "not_registered",
        TaxExemptionType::Export => "export",
        TaxExemptionType::NoVatTerritory => "no_vat_territory",
    }
}

/// The customer's billing country, as the document snapshotted it.
pub fn customer_country(customer: &InlineCustomer) -> Option<String> {
    customer
        .billing_address
        .as_ref()
        .and_then(|a| a.country.as_ref())
        .map(|c| c.to_string())
}

/// The audit-trail line the reports, the streaming CSV export and the paginated transactions
/// API all emit, built from one document so a streamed page needs no full report.
pub fn transaction_row(doc: &TaxDocument) -> TaxTransactionRow {
    TaxTransactionRow {
        invoice_number: doc.invoice_number.clone(),
        invoice_date: doc.invoice_date,
        customer_name: doc.customer_name.clone(),
        vat_number: doc.vat_number.clone(),
        country: doc.country.clone(),
        currency: doc.currency.clone(),
        net_amount: doc.net_amount,
        tax_amount: doc.tax_amount,
        gross_amount: doc.gross_amount,
        status: doc.status.clone(),
        exemption: doc.exemption.as_ref().map(|e| exemption_str(e).to_string()),
        document_type: doc.key.kind(),
        document_number: doc.number.clone(),
        date: doc.key.day(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;
    use common_domain::timezone::{UtcDay, UtcDayOf};

    fn at(month: u32, day: u32, hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, month, day)
            .unwrap()
            .utc_and_hms_opt(hour, 0, 0)
            .unwrap()
    }

    /// Within a day invoices come first, then credit notes, then voids; a later day after all.
    #[test]
    fn the_trail_orders_by_day_then_kind() {
        let invoice = TaxDocumentKey::Invoice {
            date: at(3, 2, 0).utc_day(),
            id: InvoiceId::new(),
        };
        let note = TaxDocumentKey::CreditNote {
            date: at(3, 1, 23).utc_day(),
            id: CreditNoteId::new(),
        };
        let void = TaxDocumentKey::InvoiceVoid {
            at: at(3, 2, 1),
            id: InvoiceId::new(),
        };
        let later_note = TaxDocumentKey::CreditNote {
            date: at(3, 2, 8).utc_day(),
            id: CreditNoteId::new(),
        };
        let mut keys = vec![void, later_note, invoice, note];
        keys.sort();
        assert_eq!(keys, vec![note, invoice, later_note, void]);
    }

    #[test]
    fn kinds_round_trip_their_wire_names() {
        for kind in [
            TaxDocumentKind::Invoice,
            TaxDocumentKind::CreditNote,
            TaxDocumentKind::InvoiceVoid,
            TaxDocumentKind::CreditNoteVoid,
        ] {
            assert_eq!(TaxDocumentKind::parse(kind.as_str()), Some(kind));
        }
    }
}
