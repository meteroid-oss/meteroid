//! The raw topic copied to object storage (ADR-0027): the log a lost Kafka, or ClickHouse
//! backups that are gone, are rebuilt from. One object holds consecutive records of one partition.

pub mod replay;
pub mod writer;

use crate::config::ArchiveConfig;
use bytes::Bytes;
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::timezone::Timezone;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, ObjectStoreScheme, PutPayload};
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("invalid archive URL: {0}")]
    Url(String),
    #[error("object store: {0}")]
    Store(#[from] object_store::Error),
    #[error("Kafka: {0}")]
    Kafka(#[from] rdkafka::error::KafkaError),
    #[error("Kafka did not report its cluster id")]
    NoClusterId,
    #[error("encoding: {0}")]
    Io(#[from] std::io::Error),
    #[error("record: {0}")]
    Json(#[from] serde_json::Error),
}

/// A Kafka record as it was read. Key and payload are kept verbatim, so a replay produces what
/// the API produced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArchivedRecord {
    pub partition: i32,
    pub offset: i64,
    /// Milliseconds since the epoch.
    pub timestamp: i64,
    pub key: Option<String>,
    pub payload: Option<String>,
}

/// What an object's name says about its records.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ObjectName {
    pub cluster: String,
    pub partition: i32,
    pub first_offset: i64,
    pub last_offset: i64,
}

#[derive(Clone)]
pub struct Archive {
    store: Arc<dyn ObjectStore>,
    root: Path,
}

impl Archive {
    pub fn open(config: &ArchiveConfig) -> Result<Option<Archive>, ArchiveError> {
        let Some(raw) = config.url.as_deref().filter(|url| !url.is_empty()) else {
            return Ok(None);
        };
        let url = url::Url::parse(raw).map_err(|e| ArchiveError::Url(e.to_string()))?;
        let (scheme, root) =
            ObjectStoreScheme::parse(&url).map_err(|e| ArchiveError::Url(e.to_string()))?;
        let store: Arc<dyn ObjectStore> = match scheme {
            ObjectStoreScheme::Local => Arc::new(LocalFileSystem::new()),
            ObjectStoreScheme::Memory => Arc::new(InMemory::new()),
            ObjectStoreScheme::AmazonS3 => {
                let mut builder = AmazonS3Builder::new().with_url(raw);
                if let Some(endpoint) = &config.s3_endpoint {
                    builder = builder
                        .with_endpoint(endpoint)
                        .with_allow_http(endpoint.starts_with("http://"));
                }
                if let Some(region) = &config.s3_region {
                    builder = builder.with_region(region);
                }
                if let Some(key) = &config.s3_access_key_id {
                    builder = builder.with_access_key_id(key);
                }
                if let Some(secret) = &config.s3_secret_access_key {
                    builder = builder.with_secret_access_key(secret.expose_secret());
                }
                Arc::new(builder.build()?)
            }
            other => return Err(ArchiveError::Url(format!("unsupported store {other:?}"))),
        };
        Ok(Some(Archive { store, root }))
    }

    pub fn in_memory() -> Archive {
        Archive {
            store: Arc::new(InMemory::new()),
            root: Path::from("archive"),
        }
    }

    fn day_prefix(&self, topic: &str, day: NaiveDate) -> Path {
        self.root
            .clone()
            .join(topic)
            .join(format!("date={}", day.format("%Y-%m-%d")))
    }

    /// `<root>/<topic>/date=<day of the first record>/cluster=<id>/partition=<p>/<first>-<last>.ndjson.gz`,
    /// for ClickHouse's `s3()` with `use_hive_partitioning`. A rebuilt Kafka restarts offsets at 0
    /// under a new cluster id.
    fn object_path(&self, topic: &str, cluster: &str, records: &[ArchivedRecord]) -> Path {
        let (first, last) = (&records[0], &records[records.len() - 1]);
        let day = Timezone::UTC
            .day_of(DateTime::<Utc>::from_timestamp_millis(first.timestamp).unwrap_or_default());
        self.day_prefix(topic, day)
            .join(format!("cluster={cluster}"))
            .join(format!("partition={}", first.partition))
            .join(format!(
                "{:020}-{:020}.ndjson.gz",
                first.offset, last.offset
            ))
    }

    /// Records must be one partition's, in offset order. A rewrite of the same records lands on
    /// the same name.
    pub async fn put(
        &self,
        topic: &str,
        cluster: &str,
        records: &[ArchivedRecord],
    ) -> Result<Path, ArchiveError> {
        let path = self.object_path(topic, cluster, records);
        let body = encode(records)?;
        self.store.put(&path, PutPayload::from_bytes(body)).await?;
        Ok(path)
    }

    pub async fn get(&self, path: &Path) -> Result<Vec<ArchivedRecord>, ArchiveError> {
        let body = self.store.get(path).await?.bytes().await?;
        decode(&body)
    }

    /// The day's objects, by cluster, partition, then offsets.
    pub async fn list_day(
        &self,
        topic: &str,
        day: NaiveDate,
    ) -> Result<Vec<(ObjectName, Path)>, ArchiveError> {
        use futures::TryStreamExt;
        let prefix = self.day_prefix(topic, day);
        let objects: Vec<_> = self.store.list(Some(&prefix)).try_collect().await?;
        let mut named: Vec<(ObjectName, Path)> = objects
            .into_iter()
            .filter_map(|meta| parse_object_name(&meta.location).map(|name| (name, meta.location)))
            .collect();
        named.sort();
        Ok(named)
    }
}

fn encode(records: &[ArchivedRecord]) -> Result<Bytes, ArchiveError> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    for record in records {
        serde_json::to_writer(&mut gz, record)?;
        gz.write_all(b"\n")?;
    }
    Ok(Bytes::from(gz.finish()?))
}

fn decode(body: &[u8]) -> Result<Vec<ArchivedRecord>, ArchiveError> {
    BufReader::new(GzDecoder::new(body))
        .lines()
        .filter(|line| !matches!(line, Ok(l) if l.is_empty()))
        .map(|line| Ok(serde_json::from_str(&line?)?))
        .collect()
}

fn parse_object_name(path: &Path) -> Option<ObjectName> {
    let mut parts: Vec<_> = path.parts().collect();
    let file = parts.pop()?;
    let partition = parts.pop()?;
    let partition = partition
        .as_ref()
        .strip_prefix("partition=")?
        .parse()
        .ok()?;
    let cluster = parts.pop()?.as_ref().strip_prefix("cluster=")?.to_string();
    let (first, last) = file.as_ref().strip_suffix(".ndjson.gz")?.split_once('-')?;
    Some(ObjectName {
        cluster,
        partition,
        first_offset: first.parse().ok()?,
        last_offset: last.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::timezone::UtcDay;

    pub(super) fn record(partition: i32, offset: i64, timestamp: i64) -> ArchivedRecord {
        ArchivedRecord {
            partition,
            offset,
            timestamp,
            key: Some(format!("tenant:{offset}")),
            payload: Some(format!(r#"{{"id":"{offset}","note":"line\nbreak"}}"#)),
        }
    }

    #[test]
    fn records_round_trip_through_an_object() {
        let records = vec![record(1, 7, 0), record(1, 8, 0)];
        assert_eq!(decode(&encode(&records).unwrap()).unwrap(), records);
    }

    #[tokio::test]
    async fn an_object_is_named_by_the_day_partition_and_offsets_of_its_records() {
        let archive = Archive::in_memory();
        let at = NaiveDate::from_ymd_opt(2026, 11, 25)
            .unwrap()
            .utc_and_hms_milli_opt(23, 59, 59, 999)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        let path = archive
            .put("raw", "c1", &[record(2, 41, at), record(2, 42, at + 1)])
            .await
            .unwrap();
        assert_eq!(
            path.as_ref(),
            "archive/raw/date=2026-11-25/cluster=c1/partition=2/00000000000000000041-00000000000000000042.ndjson.gz"
        );
        let day = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let listed = archive.list_day("raw", day).await.unwrap();
        assert_eq!(
            listed,
            vec![(
                ObjectName {
                    cluster: "c1".to_string(),
                    partition: 2,
                    first_offset: 41,
                    last_offset: 42
                },
                path
            )]
        );
    }
}
