//! Tax-report transactions CSV export processor — the scalable replacement for building
//! the (potentially huge) per-invoice transaction trail in one synchronous response.
//!
//! Only the transaction trail can grow without bound (100k+ rows); the three summary
//! reports are small aggregates served inline by the synchronous endpoint. So this job
//! exports just the transactions, chunked by date sub-range (see `csv_export`).
//! Contiguous date sub-ranges are already `(invoice_date, id)`-ordered, so the segments
//! concatenate into globally sorted transactions with no global sort.

use std::sync::Arc;

use super::csv_export::{self, PAGE_SIZE};
use crate::batch_jobs::engine::{BatchJobProcessor, ChunkDefinition, ChunkResult};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::NaiveDate;
use common_domain::ids::InvoiceId;
use meteroid_app::services::storage::ObjectStoreService;
use meteroid_domain::batch_jobs::{BatchJob, BatchJobChunk};
use meteroid_domain::tax_report::{TaxTransactionRow, transaction_row};
use meteroid_store::Store;
use meteroid_store::repositories::invoices::InvoiceInterface;

pub use meteroid_app::workers::batch_jobs::TaxReportExportParams;

pub struct TaxReportExportProcessor {
    store: Arc<Store>,
    object_store: Arc<dyn ObjectStoreService>,
}

impl TaxReportExportProcessor {
    pub fn new(store: Arc<Store>, object_store: Arc<dyn ObjectStoreService>) -> Self {
        Self {
            store,
            object_store,
        }
    }
}

const TRANSACTION_HEADER: [&str; 11] = [
    "invoice_number",
    "invoice_date",
    "customer_name",
    "vat_number",
    "country",
    "currency",
    "net_amount",
    "tax_amount",
    "gross_amount",
    "status",
    "exemption",
];

fn transaction_fields(r: &TaxTransactionRow) -> Vec<String> {
    vec![
        r.invoice_number.clone(),
        r.invoice_date.to_string(),
        r.customer_name.clone(),
        r.vat_number.clone().unwrap_or_default(),
        r.country.clone().unwrap_or_default(),
        r.currency.clone(),
        r.net_amount.to_string(),
        r.tax_amount.to_string(),
        r.gross_amount.to_string(),
        r.status.clone(),
        r.exemption.clone().unwrap_or_default(),
    ]
}

#[async_trait]
impl BatchJobProcessor for TaxReportExportProcessor {
    async fn prepare_chunks(
        &self,
        job: &BatchJob,
        _input_data: Option<Bytes>,
    ) -> Result<Vec<ChunkDefinition>, String> {
        let params: TaxReportExportParams = csv_export::params(job)?;
        csv_export::day_chunks(params.period_start, params.period_end, params.bucket_days)
    }

    async fn process_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        _input_data: Option<Bytes>,
    ) -> Result<ChunkResult, String> {
        let params: TaxReportExportParams = csv_export::params(job)?;
        let tenant_id = job.tenant_id;
        let (sub_from, sub_to) = csv_export::chunk_days(params.period_start, chunk)?;

        let mut wtr = csv_export::segment_writer();
        let mut invoice_count: i64 = 0;
        let mut after: Option<(NaiveDate, InvoiceId)> = None;

        loop {
            let page = self
                .store
                .list_invoices_for_tax_report_page(
                    tenant_id,
                    sub_from,
                    sub_to,
                    params.invoicing_entity_id,
                    after,
                    PAGE_SIZE,
                )
                .await
                .map_err(|e| format!("list invoices page: {e:?}"))?;

            if page.is_empty() {
                break;
            }

            for inv in &page {
                csv_export::write_record(&mut wtr, transaction_fields(&transaction_row(inv)))?;
            }
            invoice_count += page.len() as i64;

            if (page.len() as i64) < PAGE_SIZE {
                break;
            }
            // Advance the keyset cursor past the last row of this page.
            if let Some(last) = page.last() {
                after = Some((last.invoice_date, last.id));
            }
        }

        csv_export::put_segment(
            self.object_store.as_ref(),
            tenant_id,
            job.id,
            chunk.chunk_index,
            "",
            wtr,
        )
        .await?;

        log::debug!(
            "Tax report job {} chunk {} ({}..={}): {} invoices",
            job.id,
            chunk.chunk_index,
            sub_from,
            sub_to,
            invoice_count
        );

        // Progress is measured in the same unit the chunks were sized in (days), so the
        // job's processed_items reconciles with total_items; the invoice count is logged.
        Ok(ChunkResult {
            processed: chunk.item_count,
            failures: vec![],
            created_entities: vec![],
        })
    }

    async fn finalize_job(&self, job: &BatchJob) -> Result<(), String> {
        csv_export::assemble(
            self.store.as_ref(),
            self.object_store.as_ref(),
            job,
            &TRANSACTION_HEADER,
            &[""],
        )
        .await
    }

    fn max_retries(&self) -> i32 {
        3
    }
}
