use crate::errors::IntoDbResult;
use crate::invoice_usage_snapshots::{InvoiceUsageNotCapturedRow, InvoiceUsageSnapshotRow};
use crate::{DbResult, PgConn};
use common_domain::ids::{InvoiceId, TenantId};
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

/// Rows per INSERT: 13 parameters each stays under Postgres' 65,535 bind parameters.
pub const SNAPSHOT_ROWS_PER_INSERT: usize = 4_000;

impl InvoiceUsageSnapshotRow {
    /// Inserts `rows` in INSERTs of at most [`SNAPSHOT_ROWS_PER_INSERT`]; a row already kept
    /// (same line, read and group) is left as it is.
    pub async fn insert_batch(conn: &mut PgConn, rows: &[InvoiceUsageSnapshotRow]) -> DbResult<()> {
        use crate::schema::invoice_usage_snapshot::dsl as s;

        for chunk in rows.chunks(SNAPSHOT_ROWS_PER_INSERT) {
            diesel::insert_into(s::invoice_usage_snapshot)
                .values(chunk)
                .on_conflict_do_nothing()
                .execute(conn)
                .await
                .attach("Error while recording an invoice's usage snapshot")
                .into_db_result()?;
        }
        Ok(())
    }

    pub async fn list_by_invoice(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> DbResult<Vec<InvoiceUsageSnapshotRow>> {
        use crate::schema::invoice_usage_snapshot::dsl as s;

        s::invoice_usage_snapshot
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::invoice_id.eq(invoice_id))
            .order((s::line_id.asc(), s::id.asc()))
            .select(InvoiceUsageSnapshotRow::as_select())
            .load(conn)
            .await
            .attach("Error while reading an invoice's usage snapshot")
            .into_db_result()
    }
}

impl InvoiceUsageNotCapturedRow {
    pub async fn insert_batch(
        conn: &mut PgConn,
        rows: &[InvoiceUsageNotCapturedRow],
    ) -> DbResult<()> {
        use crate::schema::invoice_usage_not_captured::dsl as s;

        for chunk in rows.chunks(SNAPSHOT_ROWS_PER_INSERT) {
            diesel::insert_into(s::invoice_usage_not_captured)
                .values(chunk)
                .on_conflict_do_nothing()
                .execute(conn)
                .await
                .attach("Error while recording an invoice's uncaptured usage")
                .into_db_result()?;
        }
        Ok(())
    }

    pub async fn list_by_invoice(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> DbResult<Vec<InvoiceUsageNotCapturedRow>> {
        use crate::schema::invoice_usage_not_captured::dsl as s;

        s::invoice_usage_not_captured
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::invoice_id.eq(invoice_id))
            .order(s::line_id.asc())
            .select(InvoiceUsageNotCapturedRow::as_select())
            .load(conn)
            .await
            .attach("Error while reading an invoice's uncaptured usage")
            .into_db_result()
    }
}
