//! The invoices and credit notes register: one row per issued document, or per line of each.
//! A period is chunked by date sub-range: each chunk writes its invoices and its credit notes as
//! two parts, so the file lists every invoice by date, then every credit note by date. A
//! selection of the invoice list is one chunk of invoices.

use std::sync::Arc;

use super::csv_export::{self, PAGE_SIZE};
use crate::batch_jobs::engine::{BatchJobProcessor, ChunkDefinition, ChunkResult};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CreditNoteId, InvoiceId, TenantId};
use meteroid_app::services::storage::ObjectStoreService;
use meteroid_app::workers::batch_jobs::{
    InvoiceRegisterExportParams, InvoiceRegisterScope, MAX_SELECTED_INVOICES,
};
use meteroid_domain::batch_jobs::{BatchJob, BatchJobChunk};
use meteroid_domain::credit_notes::CreditNote;
use meteroid_domain::finance_exports::{
    DOCUMENT_HEADER, LINE_HEADER, LineLabels, credit_note_document, credit_note_lines,
    invoice_document, invoice_lines,
};
use meteroid_domain::invoices::Invoice;
use meteroid_store::Store;
use meteroid_store::repositories::finance_exports::FinanceExportsInterface;

const INVOICES: &str = "invoices";
const CREDIT_NOTES: &str = "credit_notes";

pub struct InvoiceRegisterExportProcessor {
    store: Arc<Store>,
    object_store: Arc<dyn ObjectStoreService>,
}

impl InvoiceRegisterExportProcessor {
    pub fn new(store: Arc<Store>, object_store: Arc<dyn ObjectStoreService>) -> Self {
        Self {
            store,
            object_store,
        }
    }

    async fn write_invoices(
        &self,
        tenant_id: TenantId,
        invoices: &[Invoice],
        lines: bool,
        writer: &mut csv::Writer<Vec<u8>>,
    ) -> Result<(), String> {
        if lines {
            let labels = self
                .labels(tenant_id, invoices.iter().flat_map(|i| &i.line_items))
                .await?;
            for invoice in invoices {
                for record in invoice_lines(invoice, &labels) {
                    csv_export::write_record(writer, record)?;
                }
            }
            return Ok(());
        }
        let ids: Vec<InvoiceId> = invoices.iter().map(|i| i.id).collect();
        let paid = self
            .store
            .invoices_amount_paid(tenant_id, &ids)
            .await
            .map_err(|e| format!("sum invoice payments: {e:?}"))?;
        for invoice in invoices {
            let amount_paid = paid.get(&invoice.id).copied().unwrap_or_default();
            csv_export::write_record(writer, invoice_document(invoice, amount_paid).record())?;
        }
        Ok(())
    }

    async fn write_credit_notes(
        &self,
        tenant_id: TenantId,
        notes: &[CreditNote],
        lines: bool,
        writer: &mut csv::Writer<Vec<u8>>,
    ) -> Result<(), String> {
        if lines {
            let labels = self
                .labels(tenant_id, notes.iter().flat_map(|n| &n.line_items))
                .await?;
            for note in notes {
                for record in credit_note_lines(note, &labels) {
                    csv_export::write_record(writer, record)?;
                }
            }
            return Ok(());
        }
        for note in notes {
            csv_export::write_record(writer, credit_note_document(note).record())?;
        }
        Ok(())
    }

    async fn labels<'a>(
        &self,
        tenant_id: TenantId,
        lines: impl IntoIterator<Item = &'a meteroid_domain::invoice_lines::LineItem>,
    ) -> Result<LineLabels, String> {
        let (products, metrics) = LineLabels::ids_of(lines);
        self.store
            .line_labels(tenant_id, &products, &metrics)
            .await
            .map_err(|e| format!("name the lines: {e:?}"))
    }

    async fn period_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        period_start: NaiveDate,
        invoicing_entity_id: Option<common_domain::ids::InvoicingEntityId>,
        lines: bool,
    ) -> Result<(), String> {
        let tenant_id = job.tenant_id;
        let (from, to) = csv_export::chunk_days(period_start, chunk)?;

        let mut writer = csv_export::segment_writer();
        let mut after: Option<(NaiveDate, InvoiceId)> = None;
        loop {
            let page = self
                .store
                .list_issued_invoices_page(
                    tenant_id,
                    from,
                    to,
                    invoicing_entity_id,
                    after,
                    PAGE_SIZE,
                )
                .await
                .map_err(|e| format!("list invoices page: {e:?}"))?;
            self.write_invoices(tenant_id, &page, lines, &mut writer)
                .await?;
            match page.last() {
                Some(last) if page.len() as i64 == PAGE_SIZE => {
                    after = Some((last.invoice_date, last.id));
                }
                _ => break,
            }
        }
        csv_export::put_segment(
            self.object_store.as_ref(),
            tenant_id,
            job.id,
            chunk.chunk_index,
            INVOICES,
            writer,
        )
        .await?;

        let mut writer = csv_export::segment_writer();
        let mut after: Option<(NaiveDateTime, CreditNoteId)> = None;
        loop {
            let page = self
                .store
                .list_issued_credit_notes_page(
                    tenant_id,
                    from,
                    to,
                    invoicing_entity_id,
                    after,
                    PAGE_SIZE,
                )
                .await
                .map_err(|e| format!("list credit notes page: {e:?}"))?;
            self.write_credit_notes(tenant_id, &page, lines, &mut writer)
                .await?;
            match page.last() {
                Some(last) if page.len() as i64 == PAGE_SIZE => {
                    let finalized_at = last
                        .finalized_at
                        .ok_or("an issued credit note has no finalization date")?;
                    after = Some((finalized_at, last.id));
                }
                _ => break,
            }
        }
        csv_export::put_segment(
            self.object_store.as_ref(),
            tenant_id,
            job.id,
            chunk.chunk_index,
            CREDIT_NOTES,
            writer,
        )
        .await
    }

    async fn selection_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        invoice_ids: &[InvoiceId],
        lines: bool,
    ) -> Result<(), String> {
        let tenant_id = job.tenant_id;
        let invoices = self
            .store
            .list_invoices_of_tenant(tenant_id, invoice_ids)
            .await
            .map_err(|e| format!("list invoices: {e:?}"))?;
        let mut writer = csv_export::segment_writer();
        self.write_invoices(tenant_id, &invoices, lines, &mut writer)
            .await?;
        csv_export::put_segment(
            self.object_store.as_ref(),
            tenant_id,
            job.id,
            chunk.chunk_index,
            INVOICES,
            writer,
        )
        .await?;
        // An empty part, so the file assembles as a period's does.
        csv_export::put_segment(
            self.object_store.as_ref(),
            tenant_id,
            job.id,
            chunk.chunk_index,
            CREDIT_NOTES,
            csv_export::segment_writer(),
        )
        .await
    }
}

#[async_trait]
impl BatchJobProcessor for InvoiceRegisterExportProcessor {
    async fn prepare_chunks(
        &self,
        job: &BatchJob,
        _input_data: Option<Bytes>,
    ) -> Result<Vec<ChunkDefinition>, String> {
        let params: InvoiceRegisterExportParams = csv_export::params(job)?;
        match params.scope {
            InvoiceRegisterScope::Period {
                period_start,
                period_end,
                ..
            } => csv_export::day_chunks(period_start, period_end, None),
            InvoiceRegisterScope::Invoices { invoice_ids } => {
                if invoice_ids.is_empty() || invoice_ids.len() > MAX_SELECTED_INVOICES {
                    return Err(format!(
                        "select between 1 and {MAX_SELECTED_INVOICES} invoices"
                    ));
                }
                Ok(vec![ChunkDefinition {
                    item_offset: 0,
                    item_count: invoice_ids.len() as i32,
                }])
            }
        }
    }

    async fn process_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        _input_data: Option<Bytes>,
    ) -> Result<ChunkResult, String> {
        let params: InvoiceRegisterExportParams = csv_export::params(job)?;
        match &params.scope {
            InvoiceRegisterScope::Period {
                period_start,
                invoicing_entity_id,
                ..
            } => {
                self.period_chunk(
                    job,
                    chunk,
                    *period_start,
                    *invoicing_entity_id,
                    params.lines,
                )
                .await?
            }
            InvoiceRegisterScope::Invoices { invoice_ids } => {
                self.selection_chunk(job, chunk, invoice_ids, params.lines)
                    .await?
            }
        }
        // Progress in the unit the chunks were sized in: days, or selected invoices.
        Ok(ChunkResult {
            processed: chunk.item_count,
            failures: vec![],
            created_entities: vec![],
        })
    }

    async fn finalize_job(&self, job: &BatchJob) -> Result<(), String> {
        let params: InvoiceRegisterExportParams = csv_export::params(job)?;
        let header: &[&str] = if params.lines {
            &LINE_HEADER
        } else {
            &DOCUMENT_HEADER
        };
        csv_export::assemble(
            self.store.as_ref(),
            self.object_store.as_ref(),
            job,
            header,
            &[INVOICES, CREDIT_NOTES],
        )
        .await
    }

    fn max_retries(&self) -> i32 {
        3
    }
}
