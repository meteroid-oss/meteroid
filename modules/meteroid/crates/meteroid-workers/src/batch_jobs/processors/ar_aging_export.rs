//! AR aging as of the end of a day: one row per customer and currency, by days past due. One
//! chunk reads, a page at a time, the invoices that may have been open then (with what settled
//! them since), keeps those that were, and writes the totals.

use std::sync::Arc;

use super::csv_export::{self, PAGE_SIZE};
use crate::batch_jobs::engine::{BatchJobProcessor, ChunkDefinition, ChunkResult};
use async_trait::async_trait;
use bytes::Bytes;
use common_domain::ids::InvoiceId;
use meteroid_app::services::storage::ObjectStoreService;
use meteroid_app::workers::batch_jobs::ArAgingExportParams;
use meteroid_domain::batch_jobs::{BatchJob, BatchJobChunk};
use meteroid_domain::finance_exports::{AGING_HEADER, AgingInvoice, aging_rows, open_at};
use meteroid_store::Store;
use meteroid_store::repositories::finance_exports::FinanceExportsInterface;

pub struct ArAgingExportProcessor {
    store: Arc<Store>,
    object_store: Arc<dyn ObjectStoreService>,
}

impl ArAgingExportProcessor {
    pub fn new(store: Arc<Store>, object_store: Arc<dyn ObjectStoreService>) -> Self {
        Self {
            store,
            object_store,
        }
    }
}

#[async_trait]
impl BatchJobProcessor for ArAgingExportProcessor {
    async fn prepare_chunks(
        &self,
        job: &BatchJob,
        _input_data: Option<Bytes>,
    ) -> Result<Vec<ChunkDefinition>, String> {
        let _: ArAgingExportParams = csv_export::params(job)?;
        Ok(vec![ChunkDefinition {
            item_offset: 0,
            item_count: 1,
        }])
    }

    async fn process_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        _input_data: Option<Bytes>,
    ) -> Result<ChunkResult, String> {
        let params: ArAgingExportParams = csv_export::params(job)?;
        let tenant_id = job.tenant_id;

        // Only the invoices open at the as-of date are kept between pages.
        let mut open: Vec<AgingInvoice> = Vec::new();
        let mut after: Option<InvoiceId> = None;
        loop {
            let page = self
                .store
                .list_aging_invoices_page(
                    tenant_id,
                    params.as_of,
                    params.invoicing_entity_id,
                    after,
                    PAGE_SIZE,
                )
                .await
                .map_err(|e| format!("list aging invoices page: {e:?}"))?;
            let full = page.len() as i64 == PAGE_SIZE;
            after = page.last().map(|(id, _)| *id);
            open.extend(
                page.into_iter()
                    .map(|(_, invoice)| invoice)
                    .filter(|invoice| open_at(invoice, params.as_of).is_some()),
            );
            if !full {
                break;
            }
        }

        let mut writer = csv_export::segment_writer();
        for row in aging_rows(&open, params.as_of) {
            csv_export::write_record(&mut writer, row.record())?;
        }
        csv_export::put_segment(
            self.object_store.as_ref(),
            tenant_id,
            job.id,
            chunk.chunk_index,
            "",
            writer,
        )
        .await?;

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
            &AGING_HEADER,
            &[""],
        )
        .await
    }

    fn max_retries(&self) -> i32 {
        3
    }
}
