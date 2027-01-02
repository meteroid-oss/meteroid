use crate::run::RunQueryDsl;
use error_stack::ResultExt;

use crate::errors::IntoDbResult;
use crate::production_revenue::DailyRevenueRow;
use crate::{DbResult, PgConn};

/// Whether invoice `i` of tenant `t` is production revenue: finalized while its tenant was in
/// production (the stamp), else the tenant's legacy setting. The one predicate every reader of
/// production revenue uses.
pub const PRODUCTION_INVOICE: &str = "COALESCE(i.production_revenue, t.legacy_invoices_production)";

/// A credit note that reverses revenue on the day it is finalized, whatever happens to it later
/// (a closed day is reported once), the void's own note aside.
pub const COUNTED_NOTE: &str = "c.finalized_at IS NOT NULL AND NOT c.voids_invoice";

/// A counted note's void gives back what it took, on its void day, unless its invoice was voided
/// first: that void already netted the note.
pub const GIVEN_BACK_NOTE: &str = "c.status = 'VOIDED' AND c.voided_at IS NOT NULL \
     AND (i.voided_at IS NULL OR (c.voided_at AT TIME ZONE 'UTC') < i.voided_at)";

/// What a void of invoice `i` takes back, as `reversed.total` / `reversed.tax_amount`: the invoice
/// net of the counted notes still standing when it was voided (notes are stored negative). The one
/// void rule every reader uses.
pub fn void_reversal() -> String {
    format!(
        "LEFT JOIN LATERAL (SELECT (i.total + COALESCE(SUM(c.total), 0))::bigint AS total, \
                (i.tax_amount + COALESCE(SUM(c.tax_amount), 0))::bigint AS tax_amount \
         FROM credit_note c WHERE c.invoice_id = i.id AND {COUNTED_NOTE} \
           AND (c.voided_at IS NULL OR (c.voided_at AT TIME ZONE 'UTC') >= i.voided_at)) reversed ON TRUE"
    )
}

/// Production revenue documents in `[$1, $2)` (UTC timestamps), `kind` as dogfooding names them:
/// an invoice and its counted notes when finalized, a void reversing what was left of the invoice
/// on its void day, and a voided note giving back on its own. Every amount is positive, its sign
/// read off `credit_note`.
pub fn production_revenue_documents() -> String {
    format!(
        "SELECT i.id, FALSE AS credit_note, 'invoice' AS kind, i.tenant_id, i.currency, i.total, \
                i.tax_amount, i.finalized_at \
         FROM invoice i JOIN tenant t ON t.id = i.tenant_id \
         WHERE {PRODUCTION_INVOICE} AND i.finalized_at >= $1 AND i.finalized_at < $2 \
         UNION ALL \
         SELECT md5(i.id::text || ':void')::uuid, TRUE, 'void', i.tenant_id, i.currency, \
                reversed.total, reversed.tax_amount, i.voided_at \
         FROM invoice i JOIN tenant t ON t.id = i.tenant_id {reversal} \
         WHERE {PRODUCTION_INVOICE} AND i.status = 'VOID' AND i.finalized_at IS NOT NULL \
           AND i.voided_at >= $1 AND i.voided_at < $2 \
         UNION ALL \
         SELECT c.id, TRUE, 'credit_note', c.tenant_id, c.currency, -c.total, -c.tax_amount, \
                (c.finalized_at AT TIME ZONE 'UTC') \
         FROM credit_note c JOIN invoice i ON i.id = c.invoice_id \
         JOIN tenant t ON t.id = c.tenant_id \
         WHERE {PRODUCTION_INVOICE} AND {COUNTED_NOTE} \
           AND c.finalized_at >= ($1 AT TIME ZONE 'UTC') \
           AND c.finalized_at < ($2 AT TIME ZONE 'UTC') \
         UNION ALL \
         SELECT md5(c.id::text || ':void')::uuid, FALSE, 'credit_note_void', c.tenant_id, \
                c.currency, -c.total, -c.tax_amount, (c.voided_at AT TIME ZONE 'UTC') \
         FROM credit_note c JOIN invoice i ON i.id = c.invoice_id \
         JOIN tenant t ON t.id = c.tenant_id \
         WHERE {PRODUCTION_INVOICE} AND {COUNTED_NOTE} AND {GIVEN_BACK_NOTE} \
           AND c.voided_at >= ($1 AT TIME ZONE 'UTC') \
           AND c.voided_at < ($2 AT TIME ZONE 'UTC')",
        reversal = void_reversal()
    )
}

/// Days in `[from, to)` with revenue, by currency: invoices minus credit notes and voids, pre-tax.
pub async fn daily_production_revenue(
    conn: &mut PgConn,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> DbResult<Vec<DailyRevenueRow>> {
    let utc = common_domain::timezone::Timezone::UTC;
    diesel::sql_query(format!(
        "SELECT finalized_at::date AS day, currency, \
                SUM(CASE WHEN credit_note THEN tax_amount - total ELSE total - tax_amount END)::bigint \
                  AS amount_cents, \
                COUNT(*) FILTER (WHERE kind = 'invoice') AS invoice_count, \
                COUNT(*) FILTER (WHERE credit_note) AS credit_note_count \
         FROM ({}) revenue \
         GROUP BY day, currency \
         ORDER BY day, currency",
        production_revenue_documents()
    ))
    .bind::<diesel::sql_types::Timestamp, _>(utc.start_of(from).naive_utc())
    .bind::<diesel::sql_types::Timestamp, _>(utc.start_of(to).naive_utc())
    .load(conn)
    .await
    .attach("Error while summing production revenue by day")
    .into_db_result()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_void_reverses_its_invoice_and_a_voided_note_gives_back() {
        let sql = production_revenue_documents();
        assert_eq!(sql.matches(PRODUCTION_INVOICE).count(), 4, "{sql}");
        assert!(
            sql.contains("i.status = 'VOID' AND i.finalized_at IS NOT NULL"),
            "{sql}"
        );
        assert_eq!(sql.matches(COUNTED_NOTE).count(), 3, "{sql}");
        assert_eq!(sql.matches(GIVEN_BACK_NOTE).count(), 1, "{sql}");
        assert!(sql.contains("reversed.total, reversed.tax_amount"), "{sql}");
        assert_eq!(sql.matches("-c.total, -c.tax_amount").count(), 2, "{sql}");
    }
}
