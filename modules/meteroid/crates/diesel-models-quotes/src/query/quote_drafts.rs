use crate::errors::IntoDbResult;
use crate::extend::pagination::{Paginate, PaginatedVec, PaginationRequest};
use crate::quote_drafts::{QuoteDraftRow, QuoteDraftRowNew, QuoteDraftSummaryRow};
use crate::{DbResult, PgConn};
use common_domain::ids::{CustomerId, QuoteDraftId, QuoteId, TenantId, UserId};
use diesel::{
    BoolExpressionMethods, ExpressionMethods, NullableExpressionMethods, OptionalExtension,
    PgTextExpressionMethods, QueryDsl, SelectableHelper,
};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl QuoteDraftRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<QuoteDraftRow> {
        use crate::schema::quote_draft::dsl as d;

        let query = diesel::insert_into(d::quote_draft).values(self);
        let query = crate::debug_sql(query);
        query
            .returning(QuoteDraftRow::as_returning())
            .get_result(conn)
            .await
            .attach("Error while inserting quote draft")
            .into_db_result()
    }
}

impl QuoteDraftRow {
    pub async fn find_by_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: QuoteDraftId,
    ) -> DbResult<Option<QuoteDraftRow>> {
        use crate::schema::quote_draft::dsl as d;

        let query = d::quote_draft
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::id.eq(id))
            .select(QuoteDraftRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding quote draft")
            .into_db_result()
    }

    pub async fn find_by_quote_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> DbResult<Option<QuoteDraftRow>> {
        use crate::schema::quote_draft::dsl as d;

        let query = d::quote_draft
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::quote_id.eq(quote_id))
            .select(QuoteDraftRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding quote draft by quote")
            .into_db_result()
    }

    /// The draft of a quote not created yet for this customer.
    pub async fn find_unsaved_by_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<Option<QuoteDraftRow>> {
        use crate::schema::quote_draft::dsl as d;

        let query = d::quote_draft
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::quote_id.is_null())
            .filter(d::customer_id.eq(customer_id))
            .select(QuoteDraftRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding quote draft by customer")
            .into_db_result()
    }

    /// Drafts of quotes not created yet, most recent first, without their payload; `search`
    /// matches the customer's name or the label.
    pub async fn list_unsaved(
        conn: &mut PgConn,
        tenant_id: TenantId,
        search: Option<String>,
        pagination: PaginationRequest,
    ) -> DbResult<PaginatedVec<QuoteDraftSummaryRow>> {
        use crate::schema::customer::dsl as c;
        use crate::schema::quote_draft::dsl as d;

        let mut query = d::quote_draft
            .left_join(c::customer)
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::quote_id.is_null())
            .into_boxed();
        if let Some(search) = search {
            let pattern = format!("%{search}%");
            query = query.filter(
                c::name
                    .nullable()
                    .ilike(pattern.clone())
                    .or(d::label.ilike(pattern)),
            );
        }
        let query = query
            .order((d::updated_at.desc(), d::id.desc()))
            .select(QuoteDraftSummaryRow::as_select());
        let query = crate::debug_sql(query);
        query
            .paginate(pagination)
            .load_and_count_pages(conn)
            .await
            .attach("Error while listing quote drafts")
            .into_db_result()
    }

    /// Writes the payload only when the stored version is still `expected_version`; `None` when
    /// someone else saved in between.
    pub async fn update_if_version(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: QuoteDraftId,
        expected_version: i32,
        payload: serde_json::Value,
        payload_version: i32,
        label: Option<String>,
        customer_id: Option<CustomerId>,
        updated_by: UserId,
    ) -> DbResult<Option<QuoteDraftRow>> {
        use crate::schema::quote_draft::dsl as d;

        let query = diesel::update(d::quote_draft)
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::id.eq(id))
            .filter(d::version.eq(expected_version))
            .set((
                d::payload.eq(payload),
                d::payload_version.eq(payload_version),
                d::label.eq(label),
                d::customer_id.eq(customer_id),
                d::updated_by.eq(updated_by),
                d::version.eq(d::version + 1),
                d::updated_at.eq(common_clock::now().naive_utc()),
            ));
        let query = crate::debug_sql(query);
        query
            .returning(QuoteDraftRow::as_returning())
            .get_result(conn)
            .await
            .optional()
            .attach("Error while updating quote draft")
            .into_db_result()
    }

    /// Deletes the draft, only at `expected_version` when given.
    pub async fn delete(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: QuoteDraftId,
        expected_version: Option<i32>,
    ) -> DbResult<usize> {
        use crate::schema::quote_draft::dsl as d;

        let mut query = diesel::delete(d::quote_draft)
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::id.eq(id))
            .into_boxed();
        if let Some(version) = expected_version {
            query = query.filter(d::version.eq(version));
        }
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .attach("Error while deleting quote draft")
            .into_db_result()
    }

    pub async fn delete_by_quote_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> DbResult<usize> {
        use crate::schema::quote_draft::dsl as d;

        let query = diesel::delete(d::quote_draft)
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::quote_id.eq(quote_id));
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .attach("Error while deleting quote draft")
            .into_db_result()
    }
}
