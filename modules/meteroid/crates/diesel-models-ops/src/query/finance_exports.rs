//! The billing exports of Finance › Exports read from Postgres.

use crate::errors::IntoDbResult;
use crate::finance_exports::{
    AgingInvoiceRow, InvoicePaidRow, LedgerAccountRow, MetricNameRow, PaymentRegisterRow,
    ProductNameRow,
};
use crate::{DbResult, PgConn};
use chrono::NaiveDateTime;
use common_domain::ids::{
    BaseId, BillableMetricId, InvoiceId, InvoicingEntityId, PaymentTransactionId, ProductId,
    TenantId,
};
use diesel::sql_types;
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl InvoicePaidRow {
    /// Settled payments of `invoice_ids`, less the reversals that reopened them (a lost dispute
    /// leaves the invoice paid), as Home's overdue figure counts them.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_ids: &[InvoiceId],
    ) -> DbResult<Vec<InvoicePaidRow>> {
        if invoice_ids.is_empty() {
            return Ok(Vec::new());
        }
        let raw_sql = r"
            SELECT q.invoice_id, SUM(q.amount)::bigint AS paid
            FROM (
                SELECT pt.invoice_id, pt.amount
                FROM payment_transaction pt
                WHERE pt.tenant_id = $1
                  AND pt.invoice_id = ANY($2)
                  AND pt.payment_type = 'PAYMENT'
                  AND pt.status IN ('SETTLED', 'REFUNDED')
                UNION ALL
                SELECT r.invoice_id, -r.amount
                FROM payment_reversal_movement r
                WHERE r.tenant_id = $1
                  AND r.invoice_id = ANY($2)
                  AND NOT r.disputed
            ) q
            GROUP BY q.invoice_id
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Array<sql_types::Uuid>, _>(invoice_ids)
            .get_results::<InvoicePaidRow>(conn)
            .await
            .attach("Error while summing the payments of invoices")
            .into_db_result()
    }
}

impl ProductNameRow {
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        ids: &[ProductId],
    ) -> DbResult<Vec<ProductNameRow>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        diesel::sql_query("SELECT id, name FROM product WHERE tenant_id = $1 AND id = ANY($2)")
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Array<sql_types::Uuid>, _>(ids)
            .get_results::<ProductNameRow>(conn)
            .await
            .attach("Error while naming products")
            .into_db_result()
    }
}

impl MetricNameRow {
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        ids: &[BillableMetricId],
    ) -> DbResult<Vec<MetricNameRow>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        diesel::sql_query(
            "SELECT id, name FROM billable_metric WHERE tenant_id = $1 AND id = ANY($2)",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Array<sql_types::Uuid>, _>(ids)
        .get_results::<MetricNameRow>(conn)
        .await
        .attach("Error while naming billable metrics")
        .into_db_result()
    }
}

impl LedgerAccountRow {
    /// The ledger account of each of the tenant's `product_ids`, per invoicing entity, where set.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_ids: &[ProductId],
    ) -> DbResult<Vec<LedgerAccountRow>> {
        if product_ids.is_empty() {
            return Ok(Vec::new());
        }
        let raw_sql = r"
            SELECT pa.product_id, pa.invoicing_entity_id, pa.ledger_account_code
            FROM product_accounting pa
            JOIN product p ON p.id = pa.product_id
            WHERE p.tenant_id = $1
              AND pa.product_id = ANY($2)
              AND pa.ledger_account_code IS NOT NULL
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Array<sql_types::Uuid>, _>(product_ids)
            .get_results::<LedgerAccountRow>(conn)
            .await
            .attach("Error while listing ledger accounts")
            .into_db_result()
    }
}

impl AgingInvoiceRow {
    /// A page, in id order after `after`, of the invoices finalized before `end` and neither
    /// voided nor written off before it, that may still have been owed then: owed today, or
    /// paid at or after `end`. Carried balances and consolidated children are left out.
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        end: NaiveDateTime,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<InvoiceId>,
        limit: i64,
    ) -> DbResult<Vec<AgingInvoiceRow>> {
        let raw_sql = r"
            SELECT i.id, i.customer_id, c.name AS customer_name, c.alias AS customer_alias,
                   i.currency, i.finalized_at, i.invoice_date, i.net_terms, i.due_at, i.voided_at,
                   i.marked_as_uncollectible_at AS uncollectible_at, i.amount_due
            FROM invoice i
            JOIN customer c ON c.id = i.customer_id
            WHERE i.tenant_id = $1
              AND i.status IN ('FINALIZED', 'VOID', 'UNCOLLECTIBLE')
              AND i.finalized_at IS NOT NULL
              AND i.finalized_at < $2
              AND i.consolidated_into_invoice_id IS NULL
              AND i.payment_status <> 'CARRIED'
              AND (i.voided_at IS NULL OR i.voided_at >= $2)
              AND (i.marked_as_uncollectible_at IS NULL OR i.marked_as_uncollectible_at >= $2)
              AND (i.amount_due > 0 OR i.paid_at IS NULL OR i.paid_at >= ($2 AT TIME ZONE 'UTC'))
              AND ($3::uuid IS NULL OR i.invoicing_entity_id = $3)
              AND ($4::uuid IS NULL OR i.id > $4)
            ORDER BY i.id
            LIMIT $5
        ";
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Timestamp, _>(end)
            .bind::<sql_types::Nullable<sql_types::Uuid>, _>(
                invoicing_entity_id.map(|id| id.as_uuid()),
            )
            .bind::<sql_types::Nullable<sql_types::Uuid>, _>(after.map(|id| id.as_uuid()))
            .bind::<sql_types::BigInt, _>(limit)
            .get_results::<AgingInvoiceRow>(conn)
            .await
            .attach("Error while listing the invoices of an aging")
            .into_db_result()
    }
}

impl PaymentRegisterRow {
    /// A page, in `(processed_at, id)` order after `after`, of the payments and refunds that
    /// moved money over `[from, to)`. The provider is the connection's, through the payment
    /// method or the hosted payment; a refund reads the payment it returns when it records none.
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        from: NaiveDateTime,
        to: NaiveDateTime,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, PaymentTransactionId)>,
        limit: i64,
    ) -> DbResult<Vec<PaymentRegisterRow>> {
        let raw_sql = r"
            SELECT pt.id, pt.processed_at, pt.payment_type::text AS payment_type,
                   pt.status::text AS status, c.id AS customer_id, c.name AS customer_name,
                   c.alias AS customer_alias, i.invoice_number, cn.credit_note_number,
                   k.provider::text AS provider, pt.provider_transaction_id,
                   cpm.payment_method_type::text AS payment_method, pt.currency, pt.amount,
                   pt.amount_refunded, pt.amount_reversed, pt.amount_disputed,
                   pt.reversal_kind::text AS reversal_kind, pt.refunded_at,
                   pt.parent_transaction_id
            FROM payment_transaction pt
            LEFT JOIN payment_transaction parent
                   ON parent.id = pt.parent_transaction_id AND parent.tenant_id = pt.tenant_id
            LEFT JOIN invoice i ON i.id = COALESCE(pt.invoice_id, parent.invoice_id)
            LEFT JOIN credit_note cn ON cn.id = pt.credit_note_id
            LEFT JOIN customer_payment_method cpm
                   ON cpm.id = COALESCE(pt.payment_method_id, parent.payment_method_id)
            LEFT JOIN customer_connection cc ON cc.id = COALESCE(
                cpm.connection_id, pt.pending_connection_id, parent.pending_connection_id
            )
            LEFT JOIN connector k ON k.id = cc.connector_id
            LEFT JOIN customer c ON c.id = COALESCE(
                i.customer_id, cn.customer_id, cpm.customer_id, cc.customer_id,
                pt.initiated_by_customer_id
            )
            WHERE pt.tenant_id = $1
              AND pt.status IN ('SETTLED', 'REFUNDED')
              AND pt.processed_at >= $2
              AND pt.processed_at < $3
              AND ($4::uuid IS NULL
                   OR COALESCE(i.invoicing_entity_id, cn.invoicing_entity_id,
                               c.invoicing_entity_id) = $4)
              AND ($5::timestamp IS NULL OR (pt.processed_at, pt.id) > ($5, $6::uuid))
            ORDER BY pt.processed_at, pt.id
            LIMIT $7
        ";
        let (after_at, after_id) =
            after.map_or((None, None), |(at, id)| (Some(at), Some(id.as_uuid())));
        diesel::sql_query(raw_sql)
            .bind::<sql_types::Uuid, _>(tenant_id)
            .bind::<sql_types::Timestamp, _>(from)
            .bind::<sql_types::Timestamp, _>(to)
            .bind::<sql_types::Nullable<sql_types::Uuid>, _>(
                invoicing_entity_id.map(|id| id.as_uuid()),
            )
            .bind::<sql_types::Nullable<sql_types::Timestamp>, _>(after_at)
            .bind::<sql_types::Nullable<sql_types::Uuid>, _>(after_id)
            .bind::<sql_types::BigInt, _>(limit)
            .get_results::<PaymentRegisterRow>(conn)
            .await
            .attach("Error while listing a page of the payments register")
            .into_db_result()
    }
}
