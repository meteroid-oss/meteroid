//! What the billing exports of Finance › Exports read: issued documents, what paid them, the
//! names of their lines, open receivables as of a day and the payments register.

use std::collections::HashMap;

use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    BillableMetricId, CreditNoteId, InvoiceId, InvoicingEntityId, PaymentTransactionId, ProductId,
    TenantId,
};
use diesel_models::credit_notes::CreditNoteRow;
use diesel_models::finance_exports::{
    AgingInvoiceRow, InvoicePaidRow, LedgerAccountRow, MetricNameRow, PaymentRegisterRow,
    ProductNameRow,
};
use diesel_models::home_figures::OverdueSettlementRow;
use diesel_models::invoices::InvoiceRow;
use error_stack::Report;

use crate::Store;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_notes::CreditNote;
use meteroid_domain::errors::StoreError;
use meteroid_domain::finance_exports::{AgingInvoice, LineLabels, end_of_day};
use meteroid_domain::invoices::Invoice;

#[async_trait::async_trait]
pub trait FinanceExportsInterface {
    /// Invoices issued with an `invoice_date` within `[from, to]`, in `(invoice_date, id)` order.
    async fn list_issued_invoices_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDate, InvoiceId)>,
        limit: i64,
    ) -> StoreResult<Vec<Invoice>>;

    /// The tenant's invoices among `ids`; others are left out.
    async fn list_invoices_of_tenant(
        &self,
        tenant_id: TenantId,
        ids: &[InvoiceId],
    ) -> StoreResult<Vec<Invoice>>;

    /// Credit notes finalized over the days `[from, to]` (UTC), in `(finalized_at, id)` order.
    async fn list_issued_credit_notes_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, CreditNoteId)>,
        limit: i64,
    ) -> StoreResult<Vec<CreditNote>>;

    /// What paid each of `ids`, net of the reversals that reopened it; unpaid ones are absent.
    async fn invoices_amount_paid(
        &self,
        tenant_id: TenantId,
        ids: &[InvoiceId],
    ) -> StoreResult<HashMap<InvoiceId, i64>>;

    async fn line_labels(
        &self,
        tenant_id: TenantId,
        products: &[ProductId],
        metrics: &[BillableMetricId],
    ) -> StoreResult<LineLabels>;

    /// A page, in id order, of the invoices that may have been open at the end of `as_of`, each
    /// with what settled it since.
    async fn list_aging_invoices_page(
        &self,
        tenant_id: TenantId,
        as_of: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<InvoiceId>,
        limit: i64,
    ) -> StoreResult<Vec<(InvoiceId, AgingInvoice)>>;

    /// Payments and refunds that moved money over the days `[from, to]` (UTC), in
    /// `(processed_at, id)` order.
    async fn list_payment_register_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, PaymentTransactionId)>,
        limit: i64,
    ) -> StoreResult<Vec<meteroid_domain::finance_exports::PaymentRegisterRow>>;
}

fn db_error(e: impl Into<Report<StoreError>>) -> Report<StoreError> {
    e.into()
}

#[async_trait::async_trait]
impl FinanceExportsInterface for Store {
    async fn list_issued_invoices_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDate, InvoiceId)>,
        limit: i64,
    ) -> StoreResult<Vec<Invoice>> {
        let mut conn = self.get_conn().await?;
        InvoiceRow::list_issued_page(
            &mut conn,
            tenant_id,
            from,
            to,
            invoicing_entity_id,
            after,
            limit,
        )
        .await
        .map_err(db_error)?
        .into_iter()
        .map(TryInto::try_into)
        .collect()
    }

    async fn list_invoices_of_tenant(
        &self,
        tenant_id: TenantId,
        ids: &[InvoiceId],
    ) -> StoreResult<Vec<Invoice>> {
        let mut conn = self.get_conn().await?;
        InvoiceRow::list_of_tenant_by_ids(&mut conn, tenant_id, ids)
            .await
            .map_err(db_error)?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    async fn list_issued_credit_notes_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, CreditNoteId)>,
        limit: i64,
    ) -> StoreResult<Vec<CreditNote>> {
        let mut conn = self.get_conn().await?;
        CreditNoteRow::list_issued_page(
            &mut conn,
            tenant_id,
            day_start(from),
            end_of_day(to),
            invoicing_entity_id,
            after,
            limit,
        )
        .await
        .map_err(db_error)?
        .into_iter()
        .map(TryInto::try_into)
        .collect()
    }

    async fn invoices_amount_paid(
        &self,
        tenant_id: TenantId,
        ids: &[InvoiceId],
    ) -> StoreResult<HashMap<InvoiceId, i64>> {
        let mut conn = self.get_conn().await?;
        let rows = InvoicePaidRow::list(&mut conn, tenant_id, ids)
            .await
            .map_err(db_error)?;
        Ok(rows.into_iter().map(|r| (r.invoice_id, r.paid)).collect())
    }

    async fn line_labels(
        &self,
        tenant_id: TenantId,
        products: &[ProductId],
        metrics: &[BillableMetricId],
    ) -> StoreResult<LineLabels> {
        let mut conn = self.get_conn().await?;
        let product_names = ProductNameRow::list(&mut conn, tenant_id, products)
            .await
            .map_err(db_error)?;
        let metric_names = MetricNameRow::list(&mut conn, tenant_id, metrics)
            .await
            .map_err(db_error)?;
        let ledger_accounts = LedgerAccountRow::list(&mut conn, tenant_id, products)
            .await
            .map_err(db_error)?;
        Ok(LineLabels {
            products: product_names.into_iter().map(|r| (r.id, r.name)).collect(),
            metrics: metric_names.into_iter().map(|r| (r.id, r.name)).collect(),
            ledger_accounts: ledger_accounts
                .into_iter()
                .map(|r| ((r.product_id, r.invoicing_entity_id), r.ledger_account_code))
                .collect(),
        })
    }

    async fn list_aging_invoices_page(
        &self,
        tenant_id: TenantId,
        as_of: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<InvoiceId>,
        limit: i64,
    ) -> StoreResult<Vec<(InvoiceId, AgingInvoice)>> {
        let end = end_of_day(as_of);
        let mut conn = self.get_conn().await?;
        let rows = AgingInvoiceRow::list_page(
            &mut conn,
            tenant_id,
            end,
            invoicing_entity_id,
            after,
            limit,
        )
        .await
        .map_err(db_error)?;
        let ids: Vec<InvoiceId> = rows.iter().map(|r| r.id).collect();
        let settlements = if ids.is_empty() {
            Vec::new()
        } else {
            OverdueSettlementRow::list(&mut conn, tenant_id, &ids, end)
                .await
                .map_err(db_error)?
        };
        let mut settled_after: HashMap<InvoiceId, i64> = HashMap::new();
        for row in settlements {
            *settled_after.entry(row.invoice_id).or_default() += row.amount;
        }
        Ok(rows
            .into_iter()
            .map(|r| {
                let invoice = AgingInvoice {
                    customer_id: r.customer_id,
                    customer_name: r.customer_name,
                    customer_alias: r.customer_alias,
                    currency: r.currency,
                    finalized_at: r.finalized_at,
                    due_at: meteroid_domain::payment_terms::PaymentTerms::from_columns(
                        r.invoice_date,
                        r.net_terms,
                        r.due_at,
                        None,
                    )
                    .due_at(),
                    voided_at: r.voided_at,
                    uncollectible_at: r.uncollectible_at,
                    amount_due: r.amount_due,
                    settled_after: settled_after.get(&r.id).copied().unwrap_or_default(),
                };
                (r.id, invoice)
            })
            .collect())
    }

    async fn list_payment_register_page(
        &self,
        tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, PaymentTransactionId)>,
        limit: i64,
    ) -> StoreResult<Vec<meteroid_domain::finance_exports::PaymentRegisterRow>> {
        let mut conn = self.get_conn().await?;
        let rows = PaymentRegisterRow::list_page(
            &mut conn,
            tenant_id,
            day_start(from),
            end_of_day(to),
            invoicing_entity_id,
            after,
            limit,
        )
        .await
        .map_err(db_error)?;
        Ok(rows
            .into_iter()
            .map(|r| meteroid_domain::finance_exports::PaymentRegisterRow {
                processed_at: r.processed_at,
                transaction_id: r.id,
                payment_type: r.payment_type,
                status: r.status,
                customer_id: r.customer_id,
                customer_name: r.customer_name,
                customer_alias: r.customer_alias,
                invoice_number: r.invoice_number,
                credit_note_number: r.credit_note_number,
                provider: r.provider,
                provider_transaction_id: r.provider_transaction_id,
                payment_method: r.payment_method,
                currency: r.currency,
                amount: r.amount,
                amount_refunded: r.amount_refunded,
                amount_reversed: r.amount_reversed,
                amount_disputed: r.amount_disputed,
                reversal_kind: r.reversal_kind,
                refunded_at: r.refunded_at,
                parent_transaction_id: r.parent_transaction_id,
            })
            .collect())
    }
}

fn day_start(day: NaiveDate) -> NaiveDateTime {
    day.and_time(chrono::NaiveTime::MIN)
}
