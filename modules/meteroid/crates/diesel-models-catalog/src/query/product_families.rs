use crate::errors::IntoDbResult;
use crate::product_families::{ProductFamilyRow, ProductFamilyRowNew};

use crate::{DbResult, PgConn};

use crate::extend::order::{OrderByParam, OrderDirection};
use crate::extend::pagination::{Paginate, PaginatedVec, PaginationRequest};
use common_domain::ids::{ProductFamilyId, TenantId};
use diesel::{ExpressionMethods, PgTextExpressionMethods, QueryDsl};
use error_stack::ResultExt;

impl ProductFamilyRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<ProductFamilyRow> {
        use crate::schema::product_family::dsl::product_family;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(product_family).values(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting product family")
            .into_db_result()
    }
}

impl ProductFamilyRow {
    /// The tenant's families after `after` in id order, at most `limit` (API v2 keyset pages),
    /// the archived ones only when asked.
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        include_archived: bool,
        after: Option<ProductFamilyId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<ProductFamilyRow>> {
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = pf_dsl::product_family
            .filter(pf_dsl::tenant_id.eq(tenant_id))
            .into_boxed();
        if !include_archived {
            query = query.filter(pf_dsl::archived_at.is_null());
        }
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(pf_dsl::id.lt(after)),
            (Some(after), false) => query.filter(pf_dsl::id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(pf_dsl::id.desc())
        } else {
            query.order(pf_dsl::id.asc())
        }
        .limit(limit);

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching a page of product families")
            .into_db_result()
    }

    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        pagination: PaginationRequest,
        order_by: Option<&str>,
        param_query: Option<String>,
    ) -> DbResult<PaginatedVec<ProductFamilyRow>> {
        use crate::schema::product_family::dsl as pf_dsl;

        let mut query = pf_dsl::product_family
            .filter(pf_dsl::tenant_id.eq(tenant_id))
            .into_boxed();

        if let Some(param_query) = param_query {
            query = query.filter(pf_dsl::name.ilike(format!("%{param_query}%")));
        }

        let order = OrderByParam::parse(order_by, "name.asc");

        match (order.column.as_str(), order.direction) {
            ("name", OrderDirection::Asc) => {
                query = query.order((pf_dsl::name.asc(), pf_dsl::id.asc()))
            }
            ("name", OrderDirection::Desc) => {
                query = query.order((pf_dsl::name.desc(), pf_dsl::id.desc()))
            }
            ("created_at", OrderDirection::Asc) => {
                query = query.order((pf_dsl::created_at.asc(), pf_dsl::id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((pf_dsl::created_at.desc(), pf_dsl::id.desc()))
            }
            _ => query = query.order((pf_dsl::name.asc(), pf_dsl::id.asc())),
        }

        let paginated_query = query.paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        paginated_query
            .load_and_count_pages(conn)
            .await
            .attach("Error while fetching product families")
            .into_db_result()
    }

    pub async fn rename(
        conn: &mut PgConn,
        id: ProductFamilyId,
        tenant_id: TenantId,
        name: &str,
    ) -> DbResult<ProductFamilyRow> {
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(pf_dsl::product_family)
            .filter(pf_dsl::id.eq(id))
            .filter(pf_dsl::tenant_id.eq(tenant_id))
            .set((
                pf_dsl::name.eq(name),
                pf_dsl::updated_at.eq(common_clock::now().naive_utc()),
            ));
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while renaming product family")
            .into_db_result()
    }

    /// Archives the family (`Some`) or restores it (`None`).
    pub async fn set_archived(
        conn: &mut PgConn,
        id: ProductFamilyId,
        tenant_id: TenantId,
        archived_at: Option<chrono::NaiveDateTime>,
    ) -> DbResult<ProductFamilyRow> {
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(pf_dsl::product_family)
            .filter(pf_dsl::id.eq(id))
            .filter(pf_dsl::tenant_id.eq(tenant_id))
            .set((
                pf_dsl::archived_at.eq(archived_at),
                pf_dsl::updated_at.eq(common_clock::now().naive_utc()),
            ));
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while archiving product family")
            .into_db_result()
    }

    pub async fn count_live(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<i64> {
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = pf_dsl::product_family
            .filter(pf_dsl::tenant_id.eq(tenant_id))
            .filter(pf_dsl::archived_at.is_null())
            .count();
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while counting product families")
            .into_db_result()
    }

    /// The tenant's first live family, by id: where what names no family goes.
    pub async fn find_default(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Option<ProductFamilyRow>> {
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel::OptionalExtension;
        use diesel_models_core::run::RunQueryDsl;

        let query = pf_dsl::product_family
            .filter(pf_dsl::tenant_id.eq(tenant_id))
            .filter(pf_dsl::archived_at.is_null())
            .order(pf_dsl::id.asc());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding the default product family")
            .into_db_result()
    }

    pub async fn find_by_id(
        conn: &mut PgConn,
        id: ProductFamilyId,
        tenant_id: TenantId,
    ) -> DbResult<ProductFamilyRow> {
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = pf_dsl::product_family
            .filter(pf_dsl::id.eq(id))
            .filter(pf_dsl::tenant_id.eq(tenant_id));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding product family by id and tenant_id")
            .into_db_result()
    }
}
