//! The documents that move a tax period: invoices issued on their invoice date, credit notes on
//! the UTC day they were finalized, and the voids of both on the UTC day they happened. The tax
//! reports, their file exports and the transaction trail all read them here.

use std::cmp::Ordering;

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CreditNoteId, InvoiceId, InvoicingEntityId, TenantId};
use common_domain::timezone::Timezone;
use diesel_models::credit_notes::CreditNoteRow;
use diesel_models::invoices::InvoiceRow;
use error_stack::Report;
use scoped_futures::ScopedFutureExt;

use crate::Store;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_notes::CreditNote;
use meteroid_domain::errors::StoreError;
use meteroid_domain::invoices::Invoice;
use meteroid_domain::tax_report::{TaxDocument, TaxDocumentKey, TaxDocumentKind};

#[async_trait::async_trait]
pub trait TaxReportInterface {
    /// The documents that move the days `[from, to]`, in `TaxDocumentKey` order after `after`, at
    /// most `limit`, read in one snapshot. Consolidated children are left to their parent.
    async fn list_tax_documents_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<TaxDocumentKey>,
        limit: i64,
    ) -> StoreResult<Vec<TaxDocument>>;
}

fn db_error(e: impl Into<Report<StoreError>>) -> Report<StoreError> {
    e.into()
}

fn day_start(day: NaiveDate) -> NaiveDateTime {
    Timezone::UTC.start_of(day).naive_utc()
}

/// The first day a source of `kind` still has documents on after `after`: within a day kinds
/// sort in order, so a kind sorting before the cursor's resumes on the next day. None when no
/// day is left.
fn resume_day(
    after: Option<&TaxDocumentKey>,
    kind: TaxDocumentKind,
    from: NaiveDate,
) -> Option<NaiveDate> {
    let Some(after) = after else {
        return Some(from);
    };
    let day = match kind.cmp(&after.kind()) {
        Ordering::Less => after.day().succ_opt()?,
        Ordering::Equal | Ordering::Greater => after.day(),
    };
    Some(day.max(from))
}

#[async_trait::async_trait]
impl TaxReportInterface for Store {
    async fn list_tax_documents_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<TaxDocumentKey>,
        limit: i64,
    ) -> StoreResult<Vec<TaxDocument>> {
        let end = to.succ_opt().map_or(NaiveDateTime::MAX, day_start);
        let cursor = after.as_ref();

        let invoice_after: Option<(NaiveDate, InvoiceId)> = match after {
            Some(TaxDocumentKey::Invoice { date, id }) => Some((date, id)),
            _ => None,
        };
        let note_after: Option<(NaiveDate, CreditNoteId)> = match after {
            Some(TaxDocumentKey::CreditNote { date, id }) => Some((date, id)),
            _ => None,
        };
        let void_after: Option<(NaiveDateTime, InvoiceId)> = match after {
            Some(TaxDocumentKey::InvoiceVoid { at, id }) => Some((at, id)),
            _ => None,
        };
        let note_void_after: Option<(NaiveDateTime, CreditNoteId)> = match after {
            Some(TaxDocumentKey::CreditNoteVoid { at, id }) => Some((at, id)),
            _ => None,
        };
        let invoices_from = resume_day(cursor, TaxDocumentKind::Invoice, from);
        let notes_from = resume_day(cursor, TaxDocumentKind::CreditNote, from);
        let voids_from = resume_day(cursor, TaxDocumentKind::InvoiceVoid, from);
        let note_voids_from = resume_day(cursor, TaxDocumentKind::CreditNoteVoid, from);

        let mut documents = self
            .transaction(|conn| {
                async move {
                    diesel_models::query::tax_reports::read_one_snapshot(conn)
                        .await
                        .map_err(db_error)?;

                    let mut documents: Vec<TaxDocument> = Vec::new();

                    if let Some(day) = invoices_from {
                        let rows = InvoiceRow::list_issued_page(
                            conn,
                            tenant_id,
                            day,
                            to,
                            invoicing_entity_id,
                            invoice_after,
                            limit,
                        )
                        .await
                        .map_err(db_error)?;
                        for row in rows {
                            let invoice: Invoice = row.try_into()?;
                            documents.push(TaxDocument::invoice(&invoice));
                        }
                    }

                    if let Some(day) = notes_from {
                        let rows = CreditNoteRow::list_for_tax_report_page(
                            conn,
                            tenant_id,
                            day,
                            to,
                            invoicing_entity_id,
                            note_after,
                            limit,
                        )
                        .await
                        .map_err(db_error)?;
                        for (row, invoice_date) in rows {
                            let note: CreditNote = row.try_into()?;
                            documents.extend(TaxDocument::credit_note(&note, invoice_date));
                        }
                    }

                    if let Some(day) = voids_from {
                        let rows = InvoiceRow::list_voided_for_tax_report_page(
                            conn,
                            tenant_id,
                            day_start(day),
                            end,
                            invoicing_entity_id,
                            void_after,
                            limit,
                        )
                        .await
                        .map_err(db_error)?;
                        let voided: Vec<Invoice> = rows
                            .into_iter()
                            .map(TryInto::try_into)
                            .collect::<Result<_, _>>()?;
                        let ids: Vec<InvoiceId> = voided.iter().map(|i| i.id).collect();
                        let notes: Vec<CreditNote> =
                            CreditNoteRow::list_counted_of_invoices(conn, tenant_id, &ids)
                                .await
                                .map_err(db_error)?
                                .into_iter()
                                .map(TryInto::try_into)
                                .collect::<Result<_, _>>()?;
                        for invoice in &voided {
                            documents.extend(TaxDocument::invoice_void(invoice, &notes));
                        }
                    }

                    if let Some(day) = note_voids_from {
                        let rows = CreditNoteRow::list_voided_for_tax_report_page(
                            conn,
                            tenant_id,
                            day_start(day),
                            end,
                            invoicing_entity_id,
                            note_void_after,
                            limit,
                        )
                        .await
                        .map_err(db_error)?;
                        for (row, invoice_date) in rows {
                            let note: CreditNote = row.try_into()?;
                            documents.extend(TaxDocument::credit_note_void(&note, invoice_date));
                        }
                    }

                    Ok(documents)
                }
                .scope_boxed()
            })
            .await?;

        // Each source gave its first `limit` past the cursor: the first `limit` of all of them
        // are the page.
        documents.sort_by_key(|document| document.key);
        documents.truncate(usize::try_from(limit.max(0)).unwrap_or(usize::MAX));
        Ok(documents)
    }
}
