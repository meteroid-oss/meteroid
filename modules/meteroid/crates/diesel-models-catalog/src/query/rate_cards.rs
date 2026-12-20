use crate::errors::IntoDbResult;
use crate::rate_cards::{RateCardEntryRow, RateCardRow, RateCardRowNew};
use crate::{DbResult, PgConn};
use common_domain::ids::{BillableMetricId, RateCardEntryId, RateCardId, TenantId};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

/// Rows per INSERT: 9 parameters each stays under Postgres' 65,535 bind parameters.
pub const ENTRY_ROWS_PER_INSERT: usize = 5_000;

impl RateCardRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<RateCardRow> {
        use crate::schema::rate_card::dsl as c;

        let query = diesel::insert_into(c::rate_card)
            .values(self)
            .returning(RateCardRow::as_returning());
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while inserting rate card")
            .into_db_result()
    }
}

impl RateCardRow {
    /// Renames the card and sets what unmatched usage does; a field left `None` stays. None when
    /// the tenant has no such card.
    pub async fn update_terms(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: RateCardId,
        name: Option<String>,
        on_unmatched: Option<crate::enums::RateCardUnmatchedEnum>,
    ) -> DbResult<Option<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let current = c::rate_card
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::id.eq(id))
            .select(RateCardRow::as_select())
            .for_update()
            .first(conn)
            .await
            .optional()
            .attach("Error while locking rate card")
            .into_db_result()?;
        let Some(current) = current else {
            return Ok(None);
        };
        let query = diesel::update(c::rate_card)
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::id.eq(id))
            .set((
                c::name.eq(name.unwrap_or(current.name)),
                c::on_unmatched.eq(on_unmatched.unwrap_or(current.on_unmatched)),
                c::updated_at.eq(common_clock::now()),
            ))
            .returning(RateCardRow::as_returning());
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while updating rate card")
            .into_db_result()
    }

    /// Archives the card (`Some`) or restores it (`None`); None when the tenant has no such card.
    pub async fn set_archived(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: RateCardId,
        archived_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> DbResult<Option<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let query = diesel::update(c::rate_card)
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::id.eq(id))
            .set((
                c::archived_at.eq(archived_at),
                c::updated_at.eq(common_clock::now()),
            ))
            .returning(RateCardRow::as_returning());
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while archiving rate card")
            .into_db_result()
    }

    /// The tenant's cards past `after` by id, newest first or oldest first, at most `limit` (API
    /// v2 keyset pages).
    #[allow(clippy::too_many_arguments)]
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        metric_id: Option<BillableMetricId>,
        purpose: Option<crate::enums::RateCardPurposeEnum>,
        include_archived: bool,
        after: Option<RateCardId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let mut query = c::rate_card.filter(c::tenant_id.eq(tenant_id)).into_boxed();
        if let Some(purpose) = purpose {
            query = query.filter(c::purpose.eq(purpose));
        }
        if !include_archived {
            query = query.filter(c::archived_at.is_null());
        }
        if let Some(metric_id) = metric_id {
            query = query.filter(c::metric_id.eq(metric_id));
        }
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(c::id.lt(after)),
            (Some(after), false) => query.filter(c::id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(c::id.desc())
        } else {
            query.order(c::id.asc())
        }
        .limit(limit)
        .select(RateCardRow::as_select());
        let query = crate::debug_sql(query);
        query
            .load(conn)
            .await
            .attach("Error while fetching a page of rate cards")
            .into_db_result()
    }

    /// Every purpose when `purpose` is None.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        metric_id: Option<BillableMetricId>,
        purpose: Option<crate::enums::RateCardPurposeEnum>,
    ) -> DbResult<Vec<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let mut query = c::rate_card
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::archived_at.is_null())
            .order(c::code.asc())
            .select(RateCardRow::as_select())
            .into_boxed();
        if let Some(metric_id) = metric_id {
            query = query.filter(c::metric_id.eq(metric_id));
        }
        if let Some(purpose) = purpose {
            query = query.filter(c::purpose.eq(purpose));
        }
        let query = crate::debug_sql(query);
        query
            .load(conn)
            .await
            .attach("Error while listing rate cards")
            .into_db_result()
    }

    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> DbResult<Option<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let query = c::rate_card
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::id.eq(id))
            .select(RateCardRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding rate card")
            .into_db_result()
    }

    pub async fn find_by_code(
        conn: &mut PgConn,
        tenant_id: TenantId,
        code: &str,
    ) -> DbResult<Option<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let query = c::rate_card
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::code.eq(code))
            .select(RateCardRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding rate card by code")
            .into_db_result()
    }

    /// The card, locked so entry writes against it are serial.
    pub async fn find_for_update(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> DbResult<Option<RateCardRow>> {
        use crate::schema::rate_card::dsl as c;

        let query = c::rate_card
            .filter(c::tenant_id.eq(tenant_id))
            .filter(c::id.eq(id))
            .for_update()
            .select(RateCardRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while locking rate card")
            .into_db_result()
    }
}

impl RateCardEntryRow {
    pub async fn list_by_card(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
    ) -> DbResult<Vec<RateCardEntryRow>> {
        use crate::schema::rate_card_entry::dsl as e;

        let query = e::rate_card_entry
            .filter(e::tenant_id.eq(tenant_id))
            .filter(e::rate_card_id.eq(rate_card_id))
            .order((e::key.asc(), e::effective_from.asc()))
            .select(RateCardEntryRow::as_select());
        let query = crate::debug_sql(query);
        query
            .load(conn)
            .await
            .attach("Error while listing rate card entries")
            .into_db_result()
    }

    /// The card's entries whose key starts with one of `first_values` (the rows of a line).
    pub async fn list_by_card_first_values(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
        first_values: &[String],
    ) -> DbResult<Vec<RateCardEntryRow>> {
        use crate::schema::rate_card_entry::dsl as e;
        use diesel::sql_types::{Array, Bool, Text};

        let query = e::rate_card_entry
            .filter(e::tenant_id.eq(tenant_id))
            .filter(e::rate_card_id.eq(rate_card_id))
            .filter(
                diesel::dsl::sql::<Bool>("rate_card_entry.key[1] = ANY(")
                    .bind::<Array<Text>, _>(first_values.to_vec())
                    .sql(")"),
            )
            .order((e::key.asc(), e::effective_from.asc()))
            .select(RateCardEntryRow::as_select());
        let query = crate::debug_sql(query);
        query
            .load(conn)
            .await
            .attach("Error while listing rate card entries of a line")
            .into_db_result()
    }

    /// Inserts `rows` in INSERTs of at most [`ENTRY_ROWS_PER_INSERT`]: a card synced with the
    /// model catalog holds tens of thousands of entries.
    pub async fn insert_batch(conn: &mut PgConn, rows: &[RateCardEntryRow]) -> DbResult<()> {
        use crate::schema::rate_card_entry::dsl as e;

        for chunk in rows.chunks(ENTRY_ROWS_PER_INSERT) {
            let query = diesel::insert_into(e::rate_card_entry).values(chunk);
            let query = crate::debug_sql(query);
            query
                .execute(conn)
                .await
                .attach("Error while inserting rate card entries")
                .into_db_result()?;
        }
        Ok(())
    }

    /// Removes replaced entries: after `after` only when given (a scheduled change replaced
    /// before its day), whatever their day otherwise (a cost card's correction).
    pub async fn delete_scheduled(
        conn: &mut PgConn,
        tenant_id: TenantId,
        ids: &[RateCardEntryId],
        after: Option<chrono::NaiveDate>,
    ) -> DbResult<usize> {
        use crate::schema::rate_card_entry::dsl as e;

        if ids.is_empty() {
            return Ok(0);
        }
        let mut query = diesel::delete(e::rate_card_entry)
            .filter(e::tenant_id.eq(tenant_id))
            .filter(e::id.eq_any(ids))
            .into_boxed();
        if let Some(after) = after {
            query = query.filter(e::effective_from.gt(after));
        }
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .attach("Error while deleting scheduled rate card entries")
            .into_db_result()
    }
}

impl crate::rate_cards::RateCardSyncRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
    ) -> DbResult<Option<Self>> {
        use crate::schema::rate_card_sync::dsl as s;

        s::rate_card_sync
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::rate_card_id.eq(rate_card_id))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading rate card sync")
            .into_db_result()
    }

    pub async fn find_for_update(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
    ) -> DbResult<Option<Self>> {
        use crate::schema::rate_card_sync::dsl as s;

        s::rate_card_sync
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::rate_card_id.eq(rate_card_id))
            .select(Self::as_select())
            .for_update()
            .first(conn)
            .await
            .optional()
            .attach("Error while locking rate card sync")
            .into_db_result()
    }

    pub async fn list_by_tenant(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<Vec<Self>> {
        use crate::schema::rate_card_sync::dsl as s;

        s::rate_card_sync
            .filter(s::tenant_id.eq(tenant_id))
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while listing rate card syncs")
            .into_db_result()
    }

    /// Every tenant's unpaused syncs of `source`, on live cards.
    pub async fn list_live_of_source(conn: &mut PgConn, source: &str) -> DbResult<Vec<Self>> {
        use crate::schema::rate_card::dsl as c;
        use crate::schema::rate_card_sync::dsl as s;

        s::rate_card_sync
            .filter(s::source.eq(source))
            .filter(s::paused.eq(false))
            .filter(
                s::rate_card_id.eq_any(c::rate_card.filter(c::archived_at.is_null()).select(c::id)),
            )
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while listing rate card syncs of a source")
            .into_db_result()
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<Self> {
        use crate::schema::rate_card_sync::dsl as s;

        let query = diesel::insert_into(s::rate_card_sync)
            .values(self)
            .on_conflict(s::rate_card_id)
            .do_update()
            .set((
                s::source.eq(&self.source),
                s::markup.eq(self.markup),
                s::currencies.eq(&self.currencies),
                s::scope.eq(&self.scope),
                s::overrides.eq(&self.overrides),
                s::paused.eq(self.paused),
                s::follows_rate_card_id.eq(self.follows_rate_card_id),
                s::updated_at.eq(self.updated_at),
            ))
            .returning(Self::as_returning());
        crate::debug_sql(&query);
        query
            .get_result(conn)
            .await
            .attach("Error while writing rate card sync")
            .into_db_result()
    }

    pub async fn set_overrides(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
        overrides: &serde_json::Value,
    ) -> DbResult<()> {
        use crate::schema::rate_card_sync::dsl as s;

        diesel::update(s::rate_card_sync)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::rate_card_id.eq(rate_card_id))
            .set((
                s::overrides.eq(overrides),
                s::updated_at.eq(common_clock::now()),
            ))
            .execute(conn)
            .await
            .attach("Error while pinning rate card sync keys")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn set_currencies(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
        currencies: &serde_json::Value,
    ) -> DbResult<()> {
        use crate::schema::rate_card_sync::dsl as s;

        diesel::update(s::rate_card_sync)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::rate_card_id.eq(rate_card_id))
            .set(s::currencies.eq(currencies))
            .execute(conn)
            .await
            .attach("Error while anchoring rate card sync currencies")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn mark_synced(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
        source_version: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<()> {
        use crate::schema::rate_card_sync::dsl as s;

        diesel::update(s::rate_card_sync)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::rate_card_id.eq(rate_card_id))
            .set((
                s::synced_at.eq(Some(at)),
                s::source_version.eq(Some(source_version)),
            ))
            .execute(conn)
            .await
            .attach("Error while marking rate card synced")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn delete(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
    ) -> DbResult<bool> {
        use crate::schema::rate_card_sync::dsl as s;

        diesel::delete(s::rate_card_sync)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::rate_card_id.eq(rate_card_id))
            .execute(conn)
            .await
            .attach("Error while deleting rate card sync")
            .into_db_result()
            .map(|n| n > 0)
    }
}

impl crate::rate_cards::RateCardSyncApprovalRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
    ) -> DbResult<Option<Self>> {
        use crate::schema::rate_card_sync_approval::dsl as a;

        a::rate_card_sync_approval
            .filter(a::tenant_id.eq(tenant_id))
            .filter(a::rate_card_id.eq(rate_card_id))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading rate card sync approval")
            .into_db_result()
    }

    pub async fn list_by_tenant(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<Vec<Self>> {
        use crate::schema::rate_card_sync_approval::dsl as a;

        a::rate_card_sync_approval
            .filter(a::tenant_id.eq(tenant_id))
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while listing rate card sync approvals")
            .into_db_result()
    }

    /// Inserts the row unless the card has one already, which is then left as it is.
    pub async fn insert_if_absent(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::rate_card_sync_approval::dsl as a;

        let query = diesel::insert_into(a::rate_card_sync_approval)
            .values(self)
            .on_conflict(a::rate_card_id)
            .do_nothing();
        crate::debug_sql(&query);
        query
            .execute(conn)
            .await
            .attach("Error while adopting rate card sync approval")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<Self> {
        use crate::schema::rate_card_sync_approval::dsl as a;

        let query = diesel::insert_into(a::rate_card_sync_approval)
            .values(self)
            .on_conflict(a::rate_card_id)
            .do_update()
            .set((
                a::source_rates.eq(&self.source_rates),
                a::source_version.eq(&self.source_version),
                a::approved_at.eq(self.approved_at),
                a::approved_by.eq(self.approved_by),
                a::pending_since.eq(self.pending_since),
                a::pending_version.eq(&self.pending_version),
            ))
            .returning(Self::as_returning());
        crate::debug_sql(&query);
        query
            .get_result(conn)
            .await
            .attach("Error while writing rate card sync approval")
            .into_db_result()
    }

    /// Sets what is pending, unless the card was approved again since `approved_at`.
    pub async fn set_pending(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rate_card_id: RateCardId,
        approved_at: chrono::DateTime<chrono::Utc>,
        pending_since: Option<chrono::DateTime<chrono::Utc>>,
        pending_version: Option<&str>,
    ) -> DbResult<()> {
        use crate::schema::rate_card_sync_approval::dsl as a;

        diesel::update(a::rate_card_sync_approval)
            .filter(a::tenant_id.eq(tenant_id))
            .filter(a::rate_card_id.eq(rate_card_id))
            .filter(a::approved_at.eq(approved_at))
            .set((
                a::pending_since.eq(pending_since),
                a::pending_version.eq(pending_version),
            ))
            .execute(conn)
            .await
            .attach("Error while marking rate card sync changes pending")
            .into_db_result()
            .map(|_| ())
    }
}
