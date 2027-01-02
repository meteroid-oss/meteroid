use chrono::{DateTime, NaiveDate, Utc};
use common_domain::ids::{
    CustomerId, InvoiceId, QuoteId, SubscriptionId, TenantId, VolumeAgreementId,
};
use diesel::prelude::*;
use diesel_models_core::calendar::{billing_day, customer_zone_at};
use diesel_models_core::run::RunQueryDsl;

use crate::schema::{
    billable_metric as bm, volume_agreement as va, volume_agreement_basis as vab,
    volume_agreement_member as vam, volume_agreement_metric as vamt, volume_agreement_quote as vaq,
};
use crate::volume_agreements::{
    VolumeAgreementBasisRow, VolumeAgreementInvoiceBasisRow, VolumeAgreementMemberRow,
    VolumeAgreementMetricRow, VolumeAgreementQuoteRow, VolumeAgreementRow,
};
use crate::{DbResult, PgConn};

impl VolumeAgreementRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: VolumeAgreementId,
    ) -> DbResult<VolumeAgreementRow> {
        va::table
            .filter(va::tenant_id.eq(tenant_id))
            .filter(va::id.eq(id))
            .select(VolumeAgreementRow::as_select())
            .first(conn)
            .await
            .map_err(Into::into)
    }
}

impl VolumeAgreementMemberRow {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<()> {
        diesel::insert_into(vam::table)
            .values(self)
            .execute(conn)
            .await
            .map(drop)
            .map_err(Into::into)
    }

    /// The subscription's memberships, with their agreements, oldest first.
    pub async fn memberships_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<(VolumeAgreementMemberRow, VolumeAgreementRow)>> {
        vam::table
            .inner_join(va::table.on(va::id.eq(vam::agreement_id)))
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(vam::subscription_id.eq(subscription_id))
            .order(vam::from_date.asc())
            .select((
                VolumeAgreementMemberRow::as_select(),
                VolumeAgreementRow::as_select(),
            ))
            .load(conn)
            .await
            .map_err(Into::into)
    }

    pub async fn list_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        agreement_id: VolumeAgreementId,
    ) -> DbResult<Vec<VolumeAgreementMemberRow>> {
        vam::table
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(vam::agreement_id.eq(agreement_id))
            .order((vam::from_date.asc(), vam::id.asc()))
            .select(VolumeAgreementMemberRow::as_select())
            .load(conn)
            .await
            .map_err(Into::into)
    }

    /// The agreement's members whose membership covers the window `[from, until)`.
    pub async fn covering(
        conn: &mut PgConn,
        tenant_id: TenantId,
        agreement_id: VolumeAgreementId,
        from: NaiveDate,
        until: NaiveDate,
    ) -> DbResult<Vec<VolumeAgreementMemberRow>> {
        vam::table
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(vam::agreement_id.eq(agreement_id))
            .filter(vam::from_date.le(from))
            .filter(vam::until_date.is_null().or(vam::until_date.ge(until)))
            .order(vam::id.asc())
            .select(VolumeAgreementMemberRow::as_select())
            .load(conn)
            .await
            .map_err(Into::into)
    }
}

impl VolumeAgreementMemberRow {
    /// Serializes a tenant's membership changes, and the window closes and rechecks reading
    /// them, until the transaction ends. Taken before any window lock.
    pub async fn lock_tenant_memberships(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<()> {
        diesel::sql_query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind::<diesel::sql_types::Text, _>(format!("volume-agreement-members:{tenant_id}"))
            .execute(conn)
            .await
            .map(drop)
            .map_err(Into::into)
    }

    /// The customers of the agreement's members, theirs in force on the day holding `now` of
    /// each member's own calendar.
    pub async fn member_customers(
        conn: &mut PgConn,
        tenant_id: TenantId,
        agreement_id: VolumeAgreementId,
        now: DateTime<Utc>,
    ) -> DbResult<Vec<CustomerId>> {
        use crate::schema::{customer as c, subscription as s};
        vam::table
            .inner_join(s::table.on(s::id.eq(vam::subscription_id)))
            .inner_join(c::table.on(c::id.eq(s::customer_id)))
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(s::tenant_id.eq(tenant_id))
            .filter(vam::agreement_id.eq(agreement_id))
            .filter(
                vam::until_date.is_null().or(vam::until_date.gt(billing_day(
                    customer_zone_at(c::timezone, c::timezone_history, now),
                    now,
                )
                .nullable())),
            )
            .select(s::customer_id)
            .distinct()
            .load(conn)
            .await
            .map_err(Into::into)
    }

    /// The other customers in an agreement one of `customer_ids` is a member of, in force on the
    /// day holding `now` of each one's own calendar.
    pub async fn peer_customers(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
        now: DateTime<Utc>,
    ) -> DbResult<Vec<CustomerId>> {
        use crate::schema::{customer as c, subscription as s};
        let agreements: Vec<VolumeAgreementId> = vam::table
            .inner_join(s::table.on(s::id.eq(vam::subscription_id)))
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(s::customer_id.eq_any(customer_ids))
            .select(vam::agreement_id)
            .distinct()
            .load(conn)
            .await?;
        if agreements.is_empty() {
            return Ok(Vec::new());
        }
        vam::table
            .inner_join(s::table.on(s::id.eq(vam::subscription_id)))
            .inner_join(c::table.on(c::id.eq(s::customer_id)))
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(s::tenant_id.eq(tenant_id))
            .filter(vam::agreement_id.eq_any(&agreements))
            .filter(
                vam::until_date.is_null().or(vam::until_date.gt(billing_day(
                    customer_zone_at(c::timezone, c::timezone_history, now),
                    now,
                )
                .nullable())),
            )
            .filter(s::customer_id.ne_all(customer_ids))
            .select(s::customer_id)
            .distinct()
            .load(conn)
            .await
            .map_err(Into::into)
    }

    /// Whether a recurring invoice of the subscription dated on or after `since` was issued and
    /// stands: a draft, an empty closed period or a voided invoice bills nothing, but a draft
    /// merged into a consolidated invoice was issued with it, unless that invoice is void.
    pub async fn has_issued_recurring_since(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        since: NaiveDate,
    ) -> DbResult<bool> {
        use diesel::sql_types;

        #[derive(diesel::QueryableByName)]
        struct Issued {
            #[diesel(sql_type = sql_types::Bool)]
            issued: bool,
        }

        diesel::sql_query(
            r#"
            SELECT EXISTS (
                SELECT 1
                FROM invoice i
                LEFT JOIN invoice parent
                  ON parent.id = i.consolidated_into_invoice_id
                 AND parent.tenant_id = i.tenant_id
                WHERE i.tenant_id = $1
                  AND i.subscription_id = $2
                  AND i.invoice_type = 'RECURRING'
                  AND i.invoice_date >= $3
                  AND (i.status NOT IN ('DRAFT', 'CLOSED', 'VOID')
                       OR (i.status <> 'VOID'
                           AND i.consolidated_into_invoice_id IS NOT NULL
                           AND parent.status <> 'VOID'))
            ) AS issued
            "#,
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(subscription_id)
        .bind::<sql_types::Date, _>(since)
        .get_result::<Issued>(conn)
        .await
        .map(|row| row.issued)
        .map_err(Into::into)
    }

    /// The longest grace of the invoicing entities of the members covering `[from, until)`.
    pub async fn longest_grace_hours(
        conn: &mut PgConn,
        tenant_id: TenantId,
        agreement_id: VolumeAgreementId,
        from: NaiveDate,
        until: NaiveDate,
    ) -> DbResult<Option<i32>> {
        use crate::schema::{customer as c, invoicing_entity as ie, subscription as s};
        vam::table
            .inner_join(s::table.on(s::id.eq(vam::subscription_id)))
            .inner_join(c::table.on(c::id.eq(s::customer_id)))
            .inner_join(ie::table.on(ie::id.eq(c::invoicing_entity_id)))
            .filter(vam::tenant_id.eq(tenant_id))
            .filter(vam::agreement_id.eq(agreement_id))
            .filter(vam::from_date.le(from))
            .filter(vam::until_date.is_null().or(vam::until_date.ge(until)))
            .select(diesel::dsl::max(ie::grace_period_hours))
            .first(conn)
            .await
            .map_err(Into::into)
    }
}

impl VolumeAgreementInvoiceBasisRow {
    /// Writes an invoice's bases; one already written stays as it is.
    pub async fn insert_new(
        conn: &mut PgConn,
        rows: &[VolumeAgreementInvoiceBasisRow],
    ) -> DbResult<usize> {
        diesel::insert_into(crate::schema::volume_agreement_invoice_basis::table)
            .values(rows)
            .on_conflict_do_nothing()
            .execute(conn)
            .await
            .map_err(Into::into)
    }

    pub async fn of_invoice(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> DbResult<Vec<VolumeAgreementInvoiceBasisRow>> {
        use crate::schema::volume_agreement_invoice_basis as vaib;
        vaib::table
            .filter(vaib::tenant_id.eq(tenant_id))
            .filter(vaib::invoice_id.eq(invoice_id))
            .order((vaib::period_start.asc(), vaib::billable_metric_id.asc()))
            .select(VolumeAgreementInvoiceBasisRow::as_select())
            .load(conn)
            .await
            .map_err(Into::into)
    }
}

impl VolumeAgreementQuoteRow {
    /// The agreement the quote's subscription joins, with it.
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> DbResult<Option<VolumeAgreementRow>> {
        vaq::table
            .inner_join(va::table.on(va::id.eq(vaq::agreement_id)))
            .filter(vaq::tenant_id.eq(tenant_id))
            .filter(vaq::quote_id.eq(quote_id))
            .select(VolumeAgreementRow::as_select())
            .first(conn)
            .await
            .optional()
            .map_err(Into::into)
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<()> {
        diesel::insert_into(vaq::table)
            .values(self)
            .on_conflict(vaq::quote_id)
            .do_update()
            .set(vaq::agreement_id.eq(self.agreement_id))
            .execute(conn)
            .await
            .map(drop)
            .map_err(Into::into)
    }

    /// Numbers of the quotes naming the agreement that can still become a subscription joining
    /// it: pending, or accepted and not converted yet.
    pub async fn open_quote_numbers(
        conn: &mut PgConn,
        tenant_id: TenantId,
        agreement_id: VolumeAgreementId,
        limit: i64,
    ) -> DbResult<Vec<String>> {
        use crate::enums::QuoteStatusEnum;
        use crate::schema::quote as q;

        vaq::table
            .inner_join(q::table.on(q::id.eq(vaq::quote_id)))
            .filter(vaq::tenant_id.eq(tenant_id))
            .filter(vaq::agreement_id.eq(agreement_id))
            .filter(q::tenant_id.eq(tenant_id))
            .filter(
                q::status.eq(QuoteStatusEnum::Pending).or(q::status
                    .eq(QuoteStatusEnum::Accepted)
                    .and(q::converted_to_subscription_id.is_null())),
            )
            .order(q::quote_number.asc())
            .select(q::quote_number)
            .limit(limit)
            .load(conn)
            .await
            .map_err(Into::into)
    }

    pub async fn delete(conn: &mut PgConn, tenant_id: TenantId, quote_id: QuoteId) -> DbResult<()> {
        diesel::delete(vaq::table)
            .filter(vaq::tenant_id.eq(tenant_id))
            .filter(vaq::quote_id.eq(quote_id))
            .execute(conn)
            .await
            .map(drop)
            .map_err(Into::into)
    }
}

impl VolumeAgreementMetricRow {
    /// The names of the metrics the agreement pools, alphabetically.
    pub async fn names_of(
        conn: &mut PgConn,
        agreement_id: VolumeAgreementId,
    ) -> DbResult<Vec<String>> {
        vamt::table
            .inner_join(bm::table.on(bm::id.eq(vamt::billable_metric_id)))
            .filter(vamt::agreement_id.eq(agreement_id))
            .order(bm::name.asc())
            .select(bm::name)
            .load(conn)
            .await
            .map_err(Into::into)
    }

    pub async fn list_of(
        conn: &mut PgConn,
        agreement_ids: &[VolumeAgreementId],
    ) -> DbResult<Vec<VolumeAgreementMetricRow>> {
        vamt::table
            .filter(vamt::agreement_id.eq_any(agreement_ids))
            .select(VolumeAgreementMetricRow::as_select())
            .load(conn)
            .await
            .map_err(Into::into)
    }
}

impl VolumeAgreementBasisRow {
    pub async fn of_agreement(
        conn: &mut PgConn,
        agreement_id: VolumeAgreementId,
    ) -> DbResult<Vec<VolumeAgreementBasisRow>> {
        vab::table
            .filter(vab::agreement_id.eq(agreement_id))
            .order((vab::period_start.asc(), vab::billable_metric_id.asc()))
            .select(VolumeAgreementBasisRow::as_select())
            .load(conn)
            .await
            .map_err(Into::into)
    }

    /// The closed bases of the agreement's window starting `period_start`, one per pooled metric.
    pub async fn of_window(
        conn: &mut PgConn,
        agreement_id: VolumeAgreementId,
        period_start: NaiveDate,
    ) -> DbResult<Vec<VolumeAgreementBasisRow>> {
        vab::table
            .filter(vab::agreement_id.eq(agreement_id))
            .filter(vab::period_start.eq(period_start))
            .select(VolumeAgreementBasisRow::as_select())
            .load(conn)
            .await
            .map_err(Into::into)
    }

    /// Writes a window's bases; a basis already written stays as it is.
    pub async fn insert_new(
        conn: &mut PgConn,
        rows: &[VolumeAgreementBasisRow],
    ) -> DbResult<usize> {
        diesel::insert_into(vab::table)
            .values(rows)
            .on_conflict_do_nothing()
            .execute(conn)
            .await
            .map_err(Into::into)
    }

    /// Serializes the close of the agreement's window starting `period_start`, until the
    /// transaction ends.
    pub async fn lock_window(
        conn: &mut PgConn,
        agreement_id: VolumeAgreementId,
        period_start: NaiveDate,
    ) -> DbResult<()> {
        diesel::sql_query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind::<diesel::sql_types::Text, _>(format!(
                "volume-agreement-window:{agreement_id}:{period_start}"
            ))
            .execute(conn)
            .await
            .map(drop)
            .map_err(Into::into)
    }
}
