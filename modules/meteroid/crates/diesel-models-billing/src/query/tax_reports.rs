//! What the tax reports read besides the issued invoices (`InvoiceRow::list_issued_page`): the
//! credit notes that move a period, and the voids that reverse an earlier one. Timestamps are
//! read as UTC, the days a period spans as `[from, to)`.

use crate::credit_notes::CreditNoteRow;
use crate::enums::{CreditNoteStatus, InvoiceStatusEnum};
use crate::errors::IntoDbResult;
use crate::invoices::InvoiceRow;
use crate::{DbResult, PgConn};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{CreditNoteId, InvoiceId, InvoicingEntityId, TenantId};
use diesel::{BoolExpressionMethods, ExpressionMethods, JoinOnDsl, QueryDsl, SelectableHelper};
use error_stack::ResultExt;

/// The first statement of a transaction: what it reads next is one snapshot, so a report's
/// sources agree with one another.
pub async fn read_one_snapshot(conn: &mut PgConn) -> DbResult<()> {
    use diesel_models_core::run::RunQueryDsl;

    diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(conn)
        .await
        .map(|_| ())
        .attach("Error while opening the tax report snapshot")
        .into_db_result()
}

impl InvoiceRow {
    /// Invoices issued, then voided over `[from, to)`, consolidated children left to their
    /// parent, in `(voided_at, id)` order after `after`.
    pub async fn list_voided_for_tax_report_page(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        from: NaiveDateTime,
        to: NaiveDateTime,
        param_invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, InvoiceId)>,
        limit: i64,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::consolidated_into_invoice_id.is_null())
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Void))
            .filter(i_dsl::finalized_at.is_not_null())
            .filter(i_dsl::voided_at.ge(from))
            .filter(i_dsl::voided_at.lt(to))
            .select(InvoiceRow::as_select())
            .into_boxed();

        if let Some(entity_id) = param_invoicing_entity_id {
            query = query.filter(i_dsl::invoicing_entity_id.eq(entity_id));
        }
        if let Some((after_at, after_id)) = after {
            query = query.filter(
                i_dsl::voided_at
                    .gt(after_at)
                    .or(i_dsl::voided_at.eq(after_at).and(i_dsl::id.gt(after_id))),
            );
        }

        let query = query
            .order((i_dsl::voided_at.asc(), i_dsl::id.asc()))
            .limit(limit);
        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching a page of voided invoices for the tax report")
            .into_db_result()
    }
}

impl CreditNoteRow {
    /// The credit notes issued (voided since included) with an `issue_date` within `[from, to]`,
    /// each with the date of the invoice it credits, in `(issue_date, id)` order after `after`.
    /// The note a void issues is left out: the void reverses its invoice itself.
    pub async fn list_for_tax_report_page(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        from: NaiveDate,
        to: NaiveDate,
        param_invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDate, CreditNoteId)>,
        limit: i64,
    ) -> DbResult<Vec<(CreditNoteRow, NaiveDate)>> {
        use crate::schema::credit_note::dsl as cn_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = cn_dsl::credit_note
            .inner_join(
                i_dsl::invoice.on(i_dsl::id
                    .eq(cn_dsl::invoice_id)
                    .and(i_dsl::tenant_id.eq(cn_dsl::tenant_id))),
            )
            .filter(cn_dsl::tenant_id.eq(param_tenant_id))
            .filter(cn_dsl::status.eq_any([CreditNoteStatus::Finalized, CreditNoteStatus::Voided]))
            .filter(cn_dsl::voids_invoice.eq(false))
            .filter(cn_dsl::issue_date.ge(from))
            .filter(cn_dsl::issue_date.le(to))
            .select((CreditNoteRow::as_select(), i_dsl::invoice_date))
            .into_boxed();

        if let Some(entity_id) = param_invoicing_entity_id {
            query = query.filter(cn_dsl::invoicing_entity_id.eq(entity_id));
        }
        if let Some((after_date, after_id)) = after {
            query = query.filter(
                cn_dsl::issue_date.gt(after_date).or(cn_dsl::issue_date
                    .eq(after_date)
                    .and(cn_dsl::id.gt(after_id))),
            );
        }

        let query = query
            .order((cn_dsl::issue_date.asc(), cn_dsl::id.asc()))
            .limit(limit);
        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching a page of credit notes for the tax report")
            .into_db_result()
    }

    /// The finalized credit notes voided over `[from, to)`, each with the date of the invoice it
    /// credits, in `(voided_at, id)` order after `after`. A note whose invoice was voided before
    /// it is left out: that void already netted it (see `production_revenue::GIVEN_BACK_NOTE`).
    pub async fn list_voided_for_tax_report_page(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        from: NaiveDateTime,
        to: NaiveDateTime,
        param_invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(NaiveDateTime, CreditNoteId)>,
        limit: i64,
    ) -> DbResult<Vec<(CreditNoteRow, NaiveDate)>> {
        use crate::schema::credit_note::dsl as cn_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = cn_dsl::credit_note
            .inner_join(
                i_dsl::invoice.on(i_dsl::id
                    .eq(cn_dsl::invoice_id)
                    .and(i_dsl::tenant_id.eq(cn_dsl::tenant_id))),
            )
            .filter(cn_dsl::tenant_id.eq(param_tenant_id))
            .filter(cn_dsl::status.eq(CreditNoteStatus::Voided))
            .filter(cn_dsl::voids_invoice.eq(false))
            .filter(cn_dsl::finalized_at.is_not_null())
            .filter(cn_dsl::voided_at.ge(from))
            .filter(cn_dsl::voided_at.lt(to))
            .filter(
                i_dsl::voided_at
                    .is_null()
                    .or(diesel::dsl::sql::<diesel::sql_types::Bool>(
                        "(credit_note.voided_at AT TIME ZONE 'UTC') < invoice.voided_at",
                    )),
            )
            .select((CreditNoteRow::as_select(), i_dsl::invoice_date))
            .into_boxed();

        if let Some(entity_id) = param_invoicing_entity_id {
            query = query.filter(cn_dsl::invoicing_entity_id.eq(entity_id));
        }
        if let Some((after_at, after_id)) = after {
            query = query.filter(
                cn_dsl::voided_at
                    .gt(after_at)
                    .or(cn_dsl::voided_at.eq(after_at).and(cn_dsl::id.gt(after_id))),
            );
        }

        let query = query
            .order((cn_dsl::voided_at.asc(), cn_dsl::id.asc()))
            .limit(limit);
        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching a page of voided credit notes for the tax report")
            .into_db_result()
    }

    /// The finalized credit notes of `invoice_ids` (voided since included), the notes their voids
    /// issued aside, in `(finalized_at, id)` order.
    pub async fn list_counted_of_invoices(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        invoice_ids: &[InvoiceId],
    ) -> DbResult<Vec<CreditNoteRow>> {
        use crate::schema::credit_note::dsl as cn_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if invoice_ids.is_empty() {
            return Ok(Vec::new());
        }
        let query = cn_dsl::credit_note
            .filter(cn_dsl::tenant_id.eq(param_tenant_id))
            .filter(cn_dsl::invoice_id.eq_any(invoice_ids.to_vec()))
            .filter(cn_dsl::status.eq_any([CreditNoteStatus::Finalized, CreditNoteStatus::Voided]))
            .filter(cn_dsl::voids_invoice.eq(false))
            .filter(cn_dsl::finalized_at.is_not_null())
            .order((cn_dsl::finalized_at.asc(), cn_dsl::id.asc()))
            .select(CreditNoteRow::as_select());
        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching the credit notes of voided invoices")
            .into_db_result()
    }
}
