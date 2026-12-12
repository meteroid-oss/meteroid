//! The usage a finalized invoice billed, kept per usage line, read pricing made and group with the
//! read's parameters, and the difference metering makes of it now (late events, corrections).
//! Metering is never read while a Postgres transaction is open.

use crate::services::Services;
use crate::store::PgConn;
use chrono::NaiveDateTime;
use common_domain::ids::{BaseId, BillableMetricId, InvoiceId, TenantId};
use diesel_models::billable_metrics::BillableMetricRow;
use diesel_models::credit_notes::CreditNoteRow;
use diesel_models::enums::CreditNoteStatus;
use diesel_models::invoice_usage_snapshots::{InvoiceUsageNotCapturedRow, InvoiceUsageSnapshotRow};
use diesel_models::invoices::InvoiceRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::usage_snapshots::{
    InvoiceUsageDrift, LineUsageDrift, LineUsageRead, UsageGroup, UsageNotCaptured,
    UsageSnapshotDiff, line_bills_group, pair_groups,
};
use meteroid_domain::{BillableMetric, Invoice, LineItem, UsagePeriod, UsageScope};
use rust_decimal::Decimal;
use std::collections::{BTreeMap, HashMap};

fn group_json(group: &UsageGroup) -> serde_json::Value {
    serde_json::Value::Object(
        group
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect(),
    )
}

fn group_from_json(value: &serde_json::Value) -> UsageGroup {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
        .collect()
}

fn json_error(error: serde_json::Error) -> Report<StoreError> {
    Report::new(StoreError::SerdeError(
        "invoice usage snapshot".to_owned(),
        error,
    ))
}

/// What a finalization keeps of the reads its usage lines were priced from: one snapshot row per
/// line, read and group, or the reason a line keeps none.
#[derive(Default)]
pub(in crate::services) struct UsageCapture {
    snapshot: Vec<InvoiceUsageSnapshotRow>,
    not_captured: Vec<InvoiceUsageNotCapturedRow>,
}

impl UsageCapture {
    /// The capture of `lines`, issued on `invoice`, from `reads` (each attributed to a line by its
    /// id), or with none when the lines were not priced from reads held here.
    pub(in crate::services) fn of(
        invoice: &Invoice,
        lines: &[LineItem],
        reads: Result<&[LineUsageRead], UsageNotCaptured>,
    ) -> StoreResult<Self> {
        let recorded_at = common_clock::now();
        let mut capture = Self::default();
        let not_captured = |line: &LineItem, metric_id, reason: UsageNotCaptured| {
            log::warn!(
                "invoice {}: usage line {} keeps no usage snapshot ({})",
                invoice.id,
                line.local_id,
                reason.as_str()
            );
            InvoiceUsageNotCapturedRow {
                tenant_id: invoice.tenant_id,
                invoice_id: invoice.id,
                line_id: line.local_id.clone(),
                metric_id,
                reason: reason.as_str().to_owned(),
                recorded_at,
            }
        };
        for line in lines {
            let Some(metric_id) = line.metric_id else {
                continue;
            };
            let reads = match reads {
                Ok(reads) => reads,
                Err(reason) => {
                    capture
                        .not_captured
                        .push(not_captured(line, metric_id, reason));
                    continue;
                }
            };
            let shared_id = lines
                .iter()
                .filter(|other| other.metric_id.is_some() && other.local_id == line.local_id)
                .count()
                > 1;
            let line_reads: Vec<&LineUsageRead> = reads
                .iter()
                .filter(|read| read.line_id == line.local_id && read.metric_id == metric_id)
                .collect();
            if shared_id || line_reads.is_empty() {
                capture.not_captured.push(not_captured(
                    line,
                    metric_id,
                    UsageNotCaptured::NotAttributable,
                ));
                continue;
            }
            for read in line_reads {
                let rated_dimensions =
                    serde_json::to_value(&read.rated_dimensions).map_err(json_error)?;
                let usage_scope = serde_json::to_value(&read.usage_scope).map_err(json_error)?;
                for (group, aggregate) in &read.groups {
                    capture.snapshot.push(InvoiceUsageSnapshotRow {
                        id: uuid::Uuid::now_v7(),
                        tenant_id: invoice.tenant_id,
                        invoice_id: invoice.id,
                        line_id: read.line_id.clone(),
                        metric_id,
                        definition_hash: read.definition_hash.clone(),
                        rated_dimensions: rated_dimensions.clone(),
                        usage_scope: usage_scope.clone(),
                        window_start: read.window_start,
                        window_end: read.window_end,
                        group_key: group_json(group),
                        aggregate: *aggregate,
                        read_at: read.read_at,
                    });
                }
            }
        }
        Ok(capture)
    }

    /// Writes it in the finalization's transaction: batched INSERTs, none when there is nothing.
    pub(in crate::services) async fn insert_tx(&self, conn: &mut PgConn) -> StoreResult<()> {
        InvoiceUsageSnapshotRow::insert_batch(conn, &self.snapshot)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        InvoiceUsageNotCapturedRow::insert_batch(conn, &self.not_captured)
            .await
            .map_err(Into::<Report<StoreError>>::into)
    }
}

/// One read a usage line was priced from, rebuilt from its stored parameters, with its rows.
struct StoredRead<'a> {
    line_id: &'a str,
    metric: BillableMetric,
    period: UsagePeriod,
    dimensions: Option<&'a HashMap<String, String>>,
    rows: Vec<&'a InvoiceUsageSnapshotRow>,
}

/// What the diff reads of Postgres, before it reads metering.
struct Stored {
    invoice: Invoice,
    credited_total: i64,
    snapshot: Vec<InvoiceUsageSnapshotRow>,
    not_captured: Vec<InvoiceUsageNotCapturedRow>,
    metrics: Vec<BillableMetric>,
}

impl StoredRead<'_> {
    /// The metering query it makes: reads of one key are made once.
    fn key(&self) -> String {
        format!(
            "{}|{:?}|{:?}|{}",
            self.metric.id,
            self.period,
            self.metric.rated_dimensions,
            self.metric.usage_scope.fingerprint()
        )
    }
}

impl Services {
    async fn stored_usage(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> StoreResult<Stored> {
        let mut conn = self.store.get_conn().await?;
        let invoice: Invoice = InvoiceRow::find_by_id(&mut conn, tenant_id, invoice_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .try_into()?;
        let snapshot = InvoiceUsageSnapshotRow::list_by_invoice(&mut conn, tenant_id, invoice_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let not_captured =
            InvoiceUsageNotCapturedRow::list_by_invoice(&mut conn, tenant_id, invoice_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        let credited_total = CreditNoteRow::list_by_invoice_id(&mut conn, tenant_id, invoice_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .iter()
            .filter(|note| note.status == CreditNoteStatus::Finalized)
            .map(|note| note.total)
            .sum();
        let mut ids: Vec<BillableMetricId> = snapshot.iter().map(|row| row.metric_id).collect();
        ids.sort_by_key(|id| id.as_uuid());
        ids.dedup();
        let metrics = if ids.is_empty() {
            Vec::new()
        } else {
            BillableMetricRow::get_by_ids(&mut conn, &ids, &tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into_iter()
                .map(TryInto::try_into)
                .collect::<StoreResult<_>>()?
        };
        Ok(Stored {
            invoice,
            credited_total,
            snapshot,
            not_captured,
            metrics,
        })
    }

    /// What metering returns now for the usage a finalized invoice billed, against what it billed:
    /// each read its lines were priced from, made again with the read's stored window, rated
    /// dimensions and attribution by the metric as it is defined today. Postgres is read first,
    /// by the invoice's id, and released before metering.
    pub async fn usage_snapshot_diff(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> StoreResult<InvoiceUsageDrift> {
        let stored = self.stored_usage(tenant_id, invoice_id).await?;
        let invoice = &stored.invoice;

        type ReadKey<'a> = (&'a str, uuid::Uuid, NaiveDateTime, NaiveDateTime);
        let mut by_read: BTreeMap<ReadKey<'_>, Vec<&InvoiceUsageSnapshotRow>> = BTreeMap::new();
        for row in &stored.snapshot {
            by_read
                .entry((
                    row.line_id.as_str(),
                    row.metric_id.as_uuid(),
                    row.window_start,
                    row.window_end,
                ))
                .or_default()
                .push(row);
        }
        let mut reads: Vec<StoredRead<'_>> = Vec::new();
        for ((line_id, _, start, end), rows) in by_read {
            let period = UsagePeriod { start, end };
            let first = rows[0];
            let mut metric = stored
                .metrics
                .iter()
                .find(|metric| metric.id == first.metric_id)
                .cloned()
                .ok_or_else(|| {
                    Report::new(StoreError::ValueNotFound(format!(
                        "metric {} of invoice {invoice_id}",
                        first.metric_id
                    )))
                })?;
            metric.rated_dimensions =
                serde_json::from_value(first.rated_dimensions.clone()).map_err(json_error)?;
            metric.usage_scope = serde_json::from_value::<UsageScope>(first.usage_scope.clone())
                .map_err(json_error)?;
            let dimensions = invoice
                .line_items
                .iter()
                .find(|line| line.local_id == line_id)
                .and_then(|line| line.group_by_dimensions.as_ref());
            reads.push(StoredRead {
                line_id,
                metric,
                period,
                dimensions,
                rows,
            });
        }

        let mut current: HashMap<String, Vec<(UsageGroup, Decimal)>> = HashMap::new();
        for read in &reads {
            let key = read.key();
            if current.contains_key(&key) {
                continue;
            }
            let usage = self
                .usage_client
                .fetch_usage(
                    &tenant_id,
                    &invoice.customer_id,
                    &read.metric,
                    read.period.clone(),
                )
                .await?;
            current.insert(
                key,
                usage
                    .data
                    .into_iter()
                    .map(|group| (group.dimensions.into_iter().collect(), group.value))
                    .collect(),
            );
        }

        let mut compared: HashMap<&str, Vec<UsageSnapshotDiff>> = HashMap::new();
        for read in &reads {
            let key = read.key();
            let now: Vec<(UsageGroup, Decimal)> = current[&key]
                .iter()
                .filter(|(group, _)| line_bills_group(read.dimensions, group))
                .cloned()
                .collect();
            let was: Vec<(UsageGroup, Decimal)> = read
                .rows
                .iter()
                .map(|row| (group_from_json(&row.group_key), row.aggregate))
                .collect();
            let hash = read.metric.definition_hash();
            let definition_changed = read.rows.iter().any(|row| row.definition_hash != hash);
            let diffs = compared.entry(read.line_id).or_default();
            for (group, stored, current) in pair_groups(&was, &now) {
                diffs.push(UsageSnapshotDiff {
                    line_id: read.line_id.to_owned(),
                    metric_id: read.metric.id,
                    window_start: read.period.start,
                    window_end: read.period.end,
                    group,
                    stored,
                    current,
                    delta: current - stored,
                    definition_changed,
                });
            }
        }

        let lines = invoice
            .line_items
            .iter()
            .filter_map(|line| Some((line, line.metric_id?)))
            .map(|(line, metric_id)| {
                if let Some(groups) = compared.remove(line.local_id.as_str()) {
                    return LineUsageDrift::Compared {
                        line_id: line.local_id.clone(),
                        metric_id,
                        groups,
                    };
                }
                let reason = stored
                    .not_captured
                    .iter()
                    .find(|row| row.line_id == line.local_id)
                    .and_then(|row| UsageNotCaptured::parse(&row.reason))
                    .unwrap_or(UsageNotCaptured::NotRecorded);
                LineUsageDrift::NotCaptured {
                    line_id: line.local_id.clone(),
                    metric_id,
                    reason,
                }
            })
            .collect();
        Ok(InvoiceUsageDrift {
            invoice_status: invoice.status,
            credited_total: stored.credited_total,
            lines,
        })
    }
}

impl crate::services::ServicesEdge {
    /// See [`Services::usage_snapshot_diff`].
    pub async fn usage_snapshot_diff(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> StoreResult<InvoiceUsageDrift> {
        self.services
            .usage_snapshot_diff(tenant_id, invoice_id)
            .await
    }
}
