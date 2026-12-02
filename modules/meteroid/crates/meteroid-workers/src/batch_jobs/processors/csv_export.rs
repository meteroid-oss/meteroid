//! The map/reduce every CSV export job shares (tax report transactions, the finance exports):
//! - **map**: each chunk owns a contiguous date sub-range (or the whole job), streams its rows a
//!   page at a time and writes them to CSV *segments* in object storage keyed by
//!   `(job_id, chunk_index, part)`, so memory stays `O(page_size)`.
//! - **reduce** (`assemble`): once every chunk has completed, the segments are concatenated under
//!   one header, part by part, each part in chunk (= date) order, into the job's output file.

use bytes::Bytes;
use chrono::{Duration, NaiveDate};
use common_domain::ids::{BatchJobId, TenantId};
use meteroid_app::services::storage::{self, ObjectKind, ObjectStoreService};
use meteroid_domain::batch_jobs::{BatchJob, BatchJobChunk};
use meteroid_domain::enums::{BatchJobChunkStatusEnum, BatchJobStatusEnum};
use meteroid_store::Store;
use meteroid_store::repositories::batch_jobs::BatchJobsInterface;

use crate::batch_jobs::engine::ChunkDefinition;

/// Default width of a date sub-range chunk.
pub const DEFAULT_BUCKET_DAYS: i64 = 7;
/// Upper bound on the number of chunks: the bucket widens to respect it.
const MAX_CHUNKS: i64 = 90;
/// Rows fetched per page while streaming a chunk.
pub const PAGE_SIZE: i64 = 1000;
/// Where the segments and the output file are stored: the finance exports' CSVs.
pub const KIND: ObjectKind = ObjectKind::TaxReport;

/// One chunk per contiguous sub-range of `[start, end]`; `item_offset`/`item_count` are the
/// day offset and span, so a chunk recovers its days with no other state.
pub fn day_chunks(
    start: NaiveDate,
    end: NaiveDate,
    bucket_days: Option<i64>,
) -> Result<Vec<ChunkDefinition>, String> {
    if end < start {
        return Err("period_end precedes period_start".to_string());
    }
    let total_days = (end - start).num_days() + 1;
    let requested = bucket_days.unwrap_or(DEFAULT_BUCKET_DAYS).max(1);
    // Both positive: ceil division by hand (signed `div_ceil` is unstable).
    let min_bucket = (total_days + MAX_CHUNKS - 1) / MAX_CHUNKS;
    let bucket = requested.max(min_bucket).max(1);

    let mut chunks = Vec::new();
    let mut offset: i64 = 0;
    while offset < total_days {
        let count = bucket.min(total_days - offset);
        chunks.push(ChunkDefinition {
            item_offset: i32::try_from(offset).map_err(|_| "period too long")?,
            item_count: i32::try_from(count).map_err(|_| "period too long")?,
        });
        offset += bucket;
    }
    Ok(chunks)
}

/// The first and last day of a chunk made by [`day_chunks`] from `start`.
pub fn chunk_days(
    start: NaiveDate,
    chunk: &BatchJobChunk,
) -> Result<(NaiveDate, NaiveDate), String> {
    let from = start
        .checked_add_signed(Duration::days(i64::from(chunk.item_offset)))
        .ok_or("chunk start date overflow")?;
    let to = start
        .checked_add_signed(Duration::days(i64::from(
            chunk.item_offset + chunk.item_count - 1,
        )))
        .ok_or("chunk end date overflow")?;
    Ok((from, to))
}

pub fn segment_key(job_id: BatchJobId, chunk_index: i32, part: &str) -> String {
    if part.is_empty() {
        format!("{job_id}-chunk-{chunk_index:06}-segment.csv")
    } else {
        format!("{job_id}-chunk-{chunk_index:06}-{part}-segment.csv")
    }
}

/// A CSV writer with no header: segments are concatenated under the one `assemble` writes.
pub fn segment_writer() -> csv::Writer<Vec<u8>> {
    csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(Vec::new())
}

pub fn write_record<I, T>(writer: &mut csv::Writer<Vec<u8>>, record: I) -> Result<(), String>
where
    I: IntoIterator<Item = T>,
    T: AsRef<[u8]>,
{
    writer
        .write_record(record)
        .map_err(|e| format!("write row: {e}"))
}

pub async fn put_segment(
    object_store: &dyn ObjectStoreService,
    tenant_id: TenantId,
    job_id: BatchJobId,
    chunk_index: i32,
    part: &str,
    writer: csv::Writer<Vec<u8>>,
) -> Result<(), String> {
    let segment = writer
        .into_inner()
        .map_err(|e| format!("flush segment: {e}"))?;
    object_store
        .put_scratch(
            KIND,
            tenant_id,
            &segment_key(job_id, chunk_index, part),
            Bytes::from(segment),
        )
        .await
        .map_err(|e| format!("store segment: {e:?}"))
}

/// The reduce step: on a clean completion only, as a partial export would drop rows; otherwise
/// the job keeps no output. `parts` are written in order, each in chunk order.
pub async fn assemble(
    store: &Store,
    object_store: &dyn ObjectStoreService,
    job: &BatchJob,
    header: &[&str],
    parts: &[&str],
) -> Result<(), String> {
    if job.status != BatchJobStatusEnum::Completed {
        log::info!(
            "Export job {} finished as {:?}; skipping output assembly",
            job.id,
            job.status
        );
        return Ok(());
    }
    let tenant_id = job.tenant_id;

    let detail = store
        .get_batch_job(job.id, tenant_id)
        .await
        .map_err(|e| format!("get_batch_job: {e:?}"))?;
    let mut completed: Vec<&BatchJobChunk> = detail
        .chunks
        .iter()
        .filter(|c| c.status == BatchJobChunkStatusEnum::Completed)
        .collect();
    completed.sort_by_key(|c| c.chunk_index);

    let mut header_writer = csv::WriterBuilder::new().from_writer(Vec::new());
    header_writer
        .write_record(header)
        .map_err(|e| format!("write header: {e}"))?;
    let mut output = header_writer
        .into_inner()
        .map_err(|e| format!("flush header: {e}"))?;
    for part in parts {
        for chunk in &completed {
            let segment = object_store
                .read_scratch(
                    KIND,
                    tenant_id,
                    &segment_key(job.id, chunk.chunk_index, part),
                )
                .await
                .map_err(|e| format!("retrieve segment (chunk {}): {e:?}", chunk.chunk_index))?;
            output.extend_from_slice(&segment);
        }
    }
    let output_len = output.len();

    let stored = storage::put(object_store, store, KIND, tenant_id, Bytes::from(output))
        .await
        .map_err(|e| format!("store export CSV: {e:?}"))?;
    store
        .set_output_key(job.id, stored.id.to_string())
        .await
        .map_err(|e| format!("set_output_key: {e:?}"))?;

    // Best effort: the segments are scratch, swept with the tenant anyway.
    for part in parts {
        for chunk in &completed {
            let _ = object_store
                .delete_scratch(
                    KIND,
                    tenant_id,
                    &segment_key(job.id, chunk.chunk_index, part),
                )
                .await;
        }
    }

    log::info!(
        "Assembled the {:?} CSV of job {} from {} chunks ({} bytes)",
        job.job_type,
        job.id,
        completed.len(),
        output_len
    );
    Ok(())
}

/// The job's parameters, read back from its `input_params`.
pub fn params<T: serde::de::DeserializeOwned>(job: &BatchJob) -> Result<T, String> {
    let value = job
        .input_params
        .clone()
        .ok_or("export job is missing input_params")?;
    serde_json::from_value(value).map_err(|e| format!("invalid export params: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn the_chunks_cover_every_day_once() {
        let chunks = day_chunks(day(2026, 1, 1), day(2026, 1, 31), None).unwrap();
        assert_eq!(chunks.len(), 5);
        assert_eq!(chunks.iter().map(|c| c.item_count).sum::<i32>(), 31);
        assert_eq!((chunks[4].item_offset, chunks[4].item_count), (28, 3));
        let years = day_chunks(day(2016, 1, 1), day(2026, 12, 31), None).unwrap();
        assert!(years.len() <= 90);
        assert!(day_chunks(day(2026, 2, 1), day(2026, 1, 31), None).is_err());
    }

    #[test]
    fn a_segment_key_names_its_part() {
        let id = BatchJobId::from(uuid::Uuid::nil());
        assert!(segment_key(id, 3, "").ends_with("-chunk-000003-segment.csv"));
        assert!(
            segment_key(id, 3, "credit_notes").ends_with("-chunk-000003-credit_notes-segment.csv")
        );
    }
}
