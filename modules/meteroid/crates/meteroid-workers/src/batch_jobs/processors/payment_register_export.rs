//! The payments and refunds register: one row per transaction that moved money over a period,
//! chunked by date sub-range like the tax report's transactions.

use std::sync::Arc;

use super::csv_export::{self, PAGE_SIZE};
use crate::batch_jobs::engine::{BatchJobProcessor, ChunkDefinition, ChunkResult};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::NaiveDateTime;
use common_domain::ids::PaymentTransactionId;
use meteroid_app::services::storage::ObjectStoreService;
use meteroid_app::workers::batch_jobs::PaymentRegisterExportParams;
use meteroid_domain::batch_jobs::{BatchJob, BatchJobChunk};
use meteroid_domain::finance_exports::PAYMENT_HEADER;
use meteroid_store::Store;
use meteroid_store::repositories::finance_exports::FinanceExportsInterface;

pub struct PaymentRegisterExportProcessor {
    store: Arc<Store>,
    object_store: Arc<dyn ObjectStoreService>,
}

impl PaymentRegisterExportProcessor {
    pub fn new(store: Arc<Store>, object_store: Arc<dyn ObjectStoreService>) -> Self {
        Self {
            store,
            object_store,
        }
    }
}

#[async_trait]
impl BatchJobProcessor for PaymentRegisterExportProcessor {
    async fn prepare_chunks(
        &self,
        job: &BatchJob,
        _input_data: Option<Bytes>,
    ) -> Result<Vec<ChunkDefinition>, String> {
        let params: PaymentRegisterExportParams = csv_export::params(job)?;
        csv_export::day_chunks(params.period_start, params.period_end, None)
    }

    async fn process_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        _input_data: Option<Bytes>,
    ) -> Result<ChunkResult, String> {
        let params: PaymentRegisterExportParams = csv_export::params(job)?;
        let tenant_id = job.tenant_id;
        let (from, to) = csv_export::chunk_days(params.period_start, chunk)?;

        let mut writer = csv_export::segment_writer();
        let mut after: Option<(NaiveDateTime, PaymentTransactionId)> = None;
        loop {
            let page = self
                .store
                .list_payment_register_page(
                    tenant_id,
                    from,
                    to,
                    params.invoicing_entity_id,
                    after,
                    PAGE_SIZE,
                )
                .await
                .map_err(|e| format!("list payments page: {e:?}"))?;
            for row in &page {
                csv_export::write_record(&mut writer, row.record())?;
            }
            match page.last() {
                Some(last) if page.len() as i64 == PAGE_SIZE => {
                    after = Some((last.processed_at, last.transaction_id));
                }
                _ => break,
            }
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
            &PAYMENT_HEADER,
            &[""],
        )
        .await
    }

    fn max_retries(&self) -> i32 {
        3
    }
}
