//! The Home figures read from Postgres. Amounts stay in their own currency.

use crate::errors::IntoDbResult;
use crate::home_figures::{
    CashDayRow, IssuedDayRow, MoverMovementRow, MoverOpeningRow, OverdueInvoiceRow,
    OverdueSettlementRow, PayingBalanceRow,
};
use crate::{DbResult, PgConn};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CustomerId, InvoiceId, TenantId};
use diesel::sql_types;
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl IssuedDayRow {
    /// Finalized, not voided invoices by invoice date over `[from, to]`. A usage line is one whose
    /// `charge_type` is usage, or, on lines from before it was recorded, one priced on a metric.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
    ) -> DbResult<Vec<IssuedDayRow>> {
        let raw_sql = r"
            WITH issued AS (
                SELECT i.invoice_date, i.currency, i.total, i.line_items
                FROM invoice i
                WHERE i.tenant_id = $1
                  AND i.status IN ('FINALIZED', 'UNCOLLECTIBLE')
                  AND i.finalized_at IS NOT NULL
                  AND i.consolidated_into_invoice_id IS NULL
                  AND i.invoice_date BETWEEN $2 AND $3
            ),
            usage_lines AS (
                SELECT s.invoice_date, s.currency,
                       SUM(COALESCE(l->>'amount_total', l->>'total')::bigint
                           - COALESCE((l->>'tax_amount')::bigint, 0)) AS net
                FROM issued s, jsonb_array_elements(s.line_items) AS l
                WHERE COALESCE(l->>'kind', 'Regular') <> 'Credit'
                  AND COALESCE(l->>'charge_type' = 'usage', l->>'metric_id' IS NOT NULL)
                GROUP BY 1, 2
            ),
            totals AS (
                SELECT invoice_date, currency, SUM(total) AS invoiced
                FROM issued
                GROUP BY 1, 2
            )
            SELECT t.invoice_date AS date, t.currency,
                   t.invoiced::bigint AS invoiced,
                   COALESCE(u.net, 0)::bigint AS usage_net
            FROM totals t
            LEFT JOIN usage_lines u ON u.invoice_date = t.invoice_date AND u.currency = t.currency
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(from)
            .bind::<sql_types::Date, _>(to)
            .get_results::<IssuedDayRow>(conn)
            .await
            .attach("Error while listing issued invoices")
            .into_db_result()
    }
}

impl CashDayRow {
    /// Over `[from, until)`: settled payments and credit purchases (fully clawed back ones too, the
    /// claw-back counting when it happens), less settled refunds and applied reversals
    /// (chargebacks, returned debits, lost disputes; a reinstatement adds back).
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        from: NaiveDateTime,
        until: NaiveDateTime,
    ) -> DbResult<Vec<CashDayRow>> {
        let raw_sql = r"
            SELECT x.d AS date, x.currency, SUM(x.amount)::bigint AS amount
            FROM (
                SELECT pt.processed_at::date AS d, pt.currency, pt.amount
                FROM payment_transaction pt
                WHERE pt.tenant_id = $1
                  AND pt.payment_type IN ('PAYMENT', 'TOP_UP', 'AUTO_TOPUP')
                  AND pt.status IN ('SETTLED', 'REFUNDED')
                  AND pt.processed_at >= $2 AND pt.processed_at < $3
                UNION ALL
                SELECT pt.processed_at::date, pt.currency, -pt.amount
                FROM payment_transaction pt
                WHERE pt.tenant_id = $1
                  AND pt.payment_type = 'REFUND'
                  AND pt.status = 'SETTLED'
                  AND pt.processed_at >= $2 AND pt.processed_at < $3
                UNION ALL
                SELECT r.occurred_at::date, pt.currency, -r.amount
                FROM payment_reversal_movement r
                JOIN payment_transaction pt ON pt.id = r.payment_transaction_id
                WHERE r.tenant_id = $1
                  AND r.occurred_at >= $2 AND r.occurred_at < $3
            ) x
            GROUP BY 1, 2
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Timestamp, _>(from)
            .bind::<sql_types::Timestamp, _>(until)
            .get_results::<CashDayRow>(conn)
            .await
            .attach("Error while listing cash collected")
            .into_db_result()
    }
}

impl PayingBalanceRow {
    /// MRR movements up to `to` per customer, currency and bucket of `bucket_starts` (sorted);
    /// before the first bucket only non-zero balances.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        bucket_starts: &[NaiveDate],
        to: NaiveDate,
    ) -> DbResult<Vec<PayingBalanceRow>> {
        let raw_sql = r"
            SELECT b.customer_id, b.currency, b.bucket, b.net
            FROM (
                SELECT m.customer_id, m.currency,
                       width_bucket(m.applies_to, $2::date[]) AS bucket,
                       SUM(m.net_mrr_change)::bigint AS net
                FROM bi_mrr_movement_log m
                WHERE m.tenant_id = $1
                  AND m.applies_to <= $3
                GROUP BY 1, 2, 3
            ) b
            WHERE b.bucket > 0 OR b.net <> 0
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Array<sql_types::Date>, _>(bucket_starts)
            .bind::<sql_types::Date, _>(to)
            .get_results::<PayingBalanceRow>(conn)
            .await
            .attach("Error while listing paying customers")
            .into_db_result()
    }
}

impl OverdueInvoiceRow {
    /// Invoices due before `today_start` that are overdue today, or were still open at `since`
    /// (neither paid, voided nor written off before it).
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        since: NaiveDateTime,
        today_start: NaiveDateTime,
    ) -> DbResult<Vec<OverdueInvoiceRow>> {
        // `overdue_today` is the invoice list's overdue filter.
        let raw_sql = r"
            SELECT q.id, q.currency, q.finalized_at, q.due_at, q.voided_at, q.uncollectible_at,
                   q.amount_due, q.overdue_today
            FROM (
                SELECT i.id, i.currency, i.finalized_at, i.due_at, i.voided_at,
                       i.marked_as_uncollectible_at AS uncollectible_at, i.amount_due, i.paid_at,
                       (i.status = 'FINALIZED'
                        AND i.payment_status IN ('UNPAID', 'PARTIALLY_PAID', 'ERRORED')
                        AND i.amount_due > 0
                        AND i.voided_at IS NULL
                        AND i.marked_as_uncollectible_at IS NULL) AS overdue_today
                FROM invoice i
                WHERE i.tenant_id = $1
                  AND i.status IN ('FINALIZED', 'VOID', 'UNCOLLECTIBLE')
                  AND i.finalized_at IS NOT NULL
                  AND i.due_at < $3
                  AND i.consolidated_into_invoice_id IS NULL
                  AND i.payment_status <> 'CARRIED'
            ) q
            WHERE q.overdue_today
               OR ((q.paid_at IS NULL OR q.paid_at >= ($2 AT TIME ZONE 'UTC'))
                   AND (q.voided_at IS NULL OR q.voided_at >= $2)
                   AND (q.uncollectible_at IS NULL OR q.uncollectible_at >= $2))
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Timestamp, _>(since)
            .bind::<sql_types::Timestamp, _>(today_start)
            .get_results::<OverdueInvoiceRow>(conn)
            .await
            .attach("Error while listing overdue invoices")
            .into_db_result()
    }
}

impl OverdueSettlementRow {
    /// Since `since`, on `invoice_ids`: settled payments and the debt finalized credit notes
    /// cancelled lower the amount due; payment reversals that reopen it (not lost disputes, which
    /// leave it paid) raise it.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_ids: &[InvoiceId],
        since: NaiveDateTime,
    ) -> DbResult<Vec<OverdueSettlementRow>> {
        let raw_sql = r"
            SELECT pt.invoice_id, pt.processed_at AS at, pt.amount
            FROM payment_transaction pt
            WHERE pt.tenant_id = $1
              AND pt.invoice_id = ANY($2)
              AND pt.payment_type = 'PAYMENT'
              AND pt.status IN ('SETTLED', 'REFUNDED')
              AND pt.processed_at >= $3
            UNION ALL
            SELECT r.invoice_id, r.occurred_at, -r.amount
            FROM payment_reversal_movement r
            WHERE r.tenant_id = $1
              AND r.invoice_id = ANY($2)
              AND NOT r.disputed
              AND r.occurred_at >= $3
            UNION ALL
            SELECT cn.invoice_id, cn.finalized_at AT TIME ZONE 'UTC', cn.debt_cancelled_amount_cents
            FROM credit_note cn
            WHERE cn.tenant_id = $1
              AND cn.invoice_id = ANY($2)
              AND cn.status = 'FINALIZED'
              AND cn.debt_cancelled_amount_cents > 0
              AND cn.finalized_at >= ($3 AT TIME ZONE 'UTC')
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Array<sql_types::Uuid>, _>(invoice_ids)
            .bind::<sql_types::Timestamp, _>(since)
            .get_results::<OverdueSettlementRow>(conn)
            .await
            .attach("Error while listing invoice settlements")
            .into_db_result()
    }
}

impl MoverMovementRow {
    /// Movements over `[from, to]`. `plan_changed` compares the movement's plan with the plan of
    /// its subscription's previous movement, before the range included.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
    ) -> DbResult<Vec<MoverMovementRow>> {
        let raw_sql = r"
            WITH moved AS (
                SELECT DISTINCT m.subscription_id
                FROM bi_mrr_movement_log m
                WHERE m.tenant_id = $1
                  AND m.applies_to BETWEEN $2 AND $3
            ),
            sequenced AS (
                SELECT m.customer_id, m.applies_to, m.currency, m.movement_type,
                       m.net_mrr_change, m.created_at, pv.plan_id,
                       LAG(pv.plan_id) OVER (
                           PARTITION BY m.subscription_id
                           ORDER BY m.applies_to, m.created_at, m.id
                       ) AS previous_plan_id
                FROM bi_mrr_movement_log m
                JOIN moved s ON s.subscription_id = m.subscription_id
                JOIN plan_version pv ON pv.id = m.plan_version_id
                WHERE m.tenant_id = $1
                  AND m.applies_to <= $3
            ),
            classified AS (
                SELECT q.*,
                       (q.previous_plan_id IS NOT NULL AND q.previous_plan_id <> q.plan_id)
                           AS plan_changed
                FROM sequenced q
                WHERE q.applies_to >= $2
            )
            SELECT c.customer_id, c.applies_to AS date, c.currency, c.movement_type,
                   c.plan_changed, p.name AS plan_name,
                   SUM(c.net_mrr_change)::bigint AS net,
                   MAX(c.created_at) AS last_created_at
            FROM classified c
            JOIN plan p ON p.id = c.plan_id
            GROUP BY c.customer_id, c.applies_to, c.currency, c.movement_type, c.plan_changed,
                     c.plan_id, p.name
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Date, _>(from)
            .bind::<sql_types::Date, _>(to)
            .get_results::<MoverMovementRow>(conn)
            .await
            .attach("Error while listing MRR movers")
            .into_db_result()
    }
}

impl MoverOpeningRow {
    /// Movements of `customer_ids` before `before`.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
        before: NaiveDate,
    ) -> DbResult<Vec<MoverOpeningRow>> {
        let raw_sql = r"
            SELECT m.customer_id, m.applies_to AS date, m.currency,
                   SUM(m.net_mrr_change)::bigint AS net
            FROM bi_mrr_movement_log m
            WHERE m.tenant_id = $1
              AND m.customer_id = ANY($2)
              AND m.applies_to < $3
            GROUP BY 1, 2, 3
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Array<sql_types::Uuid>, _>(customer_ids)
            .bind::<sql_types::Date, _>(before)
            .get_results::<MoverOpeningRow>(conn)
            .await
            .attach("Error while listing opening MRR of movers")
            .into_db_result()
    }
}
