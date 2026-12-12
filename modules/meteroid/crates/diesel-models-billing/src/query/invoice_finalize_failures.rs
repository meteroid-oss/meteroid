use crate::errors::IntoDbResult;
use crate::invoice_finalize_failures::InvoiceFinalizeFailureRow;
use crate::{DbResult, PgConn};
use chrono::{DateTime, Utc};
use common_domain::ids::{InvoiceId, TenantId};
use diesel::sql_types::{Text, Timestamptz, Uuid as SqlUuid};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl InvoiceFinalizeFailureRow {
    /// A failed attempt at issuing the draft: the first one inserts the row, a later one counts
    /// and keeps its first date. Only a draft not merged into another is recorded, read under
    /// `FOR KEY SHARE` so an attempt racing a successful one waits for it and then records
    /// nothing. The failures in a row, none when nothing was recorded (no such draft, or no
    /// longer a draft).
    pub async fn record(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        reason: &str,
        error: &str,
        at: DateTime<Utc>,
    ) -> DbResult<Option<i32>> {
        #[derive(diesel::QueryableByName)]
        struct Recorded {
            #[diesel(sql_type = diesel::sql_types::Integer)]
            attempts: i32,
        }
        diesel::sql_query(
            "INSERT INTO invoice_finalize_failure \
                 (invoice_id, tenant_id, reason, error, attempts, first_failed_at, last_failed_at) \
             SELECT i.id, i.tenant_id, $3, $4, 1, $5, $5 \
             FROM invoice i \
             WHERE i.id = $1 AND i.tenant_id = $2 AND i.status = 'DRAFT' \
               AND i.consolidated_into_invoice_id IS NULL \
             FOR KEY SHARE OF i \
             ON CONFLICT (invoice_id) DO UPDATE SET \
                 reason = EXCLUDED.reason, \
                 error = EXCLUDED.error, \
                 attempts = invoice_finalize_failure.attempts + 1, \
                 last_failed_at = EXCLUDED.last_failed_at \
             RETURNING attempts",
        )
        .bind::<SqlUuid, _>(invoice_id)
        .bind::<SqlUuid, _>(tenant_id)
        .bind::<Text, _>(reason)
        .bind::<Text, _>(error)
        .bind::<Timestamptz, _>(at)
        .get_result::<Recorded>(conn)
        .await
        .optional()
        .map(|recorded| recorded.map(|row| row.attempts))
        .attach("Error while recording a draft's failed finalization")
        .into_db_result()
    }

    /// Forgets the failures of drafts that left draft (issued, closed or merged).
    pub async fn clear(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_ids: &[InvoiceId],
    ) -> DbResult<()> {
        use crate::schema::invoice_finalize_failure::dsl as f;

        if invoice_ids.is_empty() {
            return Ok(());
        }
        diesel::delete(f::invoice_finalize_failure)
            .filter(f::tenant_id.eq(tenant_id))
            .filter(f::invoice_id.eq_any(invoice_ids))
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while clearing drafts' failed finalizations")
            .into_db_result()
    }

    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> DbResult<Option<InvoiceFinalizeFailureRow>> {
        use crate::schema::invoice_finalize_failure::dsl as f;

        f::invoice_finalize_failure
            .filter(f::tenant_id.eq(tenant_id))
            .filter(f::invoice_id.eq(invoice_id))
            .select(InvoiceFinalizeFailureRow::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a draft's failed finalization")
            .into_db_result()
    }
}
