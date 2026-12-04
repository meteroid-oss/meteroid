use crate::errors::IntoDbResult;
use crate::quote_lifecycle::QuoteConversionFailureRow;
use crate::{DbResult, PgConn};
use common_domain::ids::{QuoteId, TenantId};
use diesel::upsert::excluded;
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl QuoteConversionFailureRow {
    pub async fn record(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::quote_conversion_failure::dsl as d;

        let query = diesel::insert_into(d::quote_conversion_failure)
            .values(self)
            .on_conflict(d::quote_id)
            .do_update()
            .set((
                d::error.eq(excluded(d::error)),
                d::failed_at.eq(excluded(d::failed_at)),
            ));
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while recording a quote's failed conversion")
            .into_db_result()
    }

    /// Whether this is the quote's first failure since its last clear: inserted, not replacing one.
    pub async fn insert_first(&self, conn: &mut PgConn) -> DbResult<bool> {
        use crate::schema::quote_conversion_failure::dsl as d;

        let query = diesel::insert_into(d::quote_conversion_failure)
            .values(self)
            .on_conflict(d::quote_id)
            .do_nothing();
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .map(|inserted| inserted == 1)
            .attach("Error while recording a quote's first failed conversion")
            .into_db_result()
    }

    pub async fn clear(conn: &mut PgConn, tenant_id: TenantId, quote_id: QuoteId) -> DbResult<()> {
        use crate::schema::quote_conversion_failure::dsl as d;

        diesel::delete(d::quote_conversion_failure)
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::quote_id.eq(quote_id))
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while clearing a quote's failed conversion")
            .into_db_result()
    }

    pub async fn list_for(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_ids: &[QuoteId],
    ) -> DbResult<Vec<QuoteConversionFailureRow>> {
        use crate::schema::quote_conversion_failure::dsl as d;

        d::quote_conversion_failure
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::quote_id.eq_any(quote_ids))
            .select(QuoteConversionFailureRow::as_select())
            .load(conn)
            .await
            .attach("Error while reading quotes' failed conversions")
            .into_db_result()
    }
}

/// The tenant's next quote number: 1, then one more than the last taken.
pub async fn next_quote_number(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<i64> {
    use crate::schema::quote_number_sequence::dsl as d;

    let query = diesel::insert_into(d::quote_number_sequence)
        .values((d::tenant_id.eq(tenant_id), d::last_number.eq(1_i64)))
        .on_conflict(d::tenant_id)
        .do_update()
        .set(d::last_number.eq(d::last_number + 1))
        .returning(d::last_number);
    let query = crate::debug_sql(query);
    query
        .get_result(conn)
        .await
        .attach("Error while taking the next quote number")
        .into_db_result()
}

/// Whether one of the tenant's quotes has the number `quote_number`.
pub async fn quote_number_taken(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_number: &str,
) -> DbResult<bool> {
    use crate::schema::quote::dsl as q;

    diesel::select(diesel::dsl::exists(
        q::quote
            .filter(q::tenant_id.eq(tenant_id))
            .filter(q::quote_number.eq(quote_number)),
    ))
    .get_result(conn)
    .await
    .attach("Error while checking a quote number")
    .into_db_result()
}

/// Pending quotes past their expiry, oldest first: (tenant, quote).
pub async fn list_overdue_pending_quotes(
    conn: &mut PgConn,
    now: chrono::NaiveDateTime,
    limit: i64,
) -> DbResult<Vec<(TenantId, QuoteId)>> {
    use crate::enums::QuoteStatusEnum;
    use crate::schema::quote::dsl as q;

    q::quote
        .filter(q::status.eq(QuoteStatusEnum::Pending))
        .filter(q::expires_at.lt(now))
        .order(q::expires_at.asc())
        .select((q::tenant_id, q::id))
        .limit(limit)
        .load(conn)
        .await
        .attach("Error while listing overdue quotes")
        .into_db_result()
}

/// The names of the tenant's features among `ids`.
pub async fn feature_names(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[common_domain::ids::FeatureId],
) -> DbResult<Vec<(common_domain::ids::FeatureId, String)>> {
    use crate::schema::feature::dsl as f;

    f::feature
        .filter(f::tenant_id.eq(tenant_id))
        .filter(f::id.eq_any(ids))
        .select((f::id, f::name))
        .load(conn)
        .await
        .attach("Error while reading feature names")
        .into_db_result()
}
