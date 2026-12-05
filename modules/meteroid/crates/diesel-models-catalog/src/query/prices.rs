use crate::errors::IntoDbResult;
use crate::prices::{PriceRow, PriceRowNew, PriceSuccessorRowNew};
use crate::{DbResult, PgConn};
use common_domain::ids::{PriceId, ProductId, TenantId};
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper};
use error_stack::ResultExt;

impl PriceRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<PriceRow> {
        use crate::schema::price::dsl::price;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(price).values(self);
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting price")
            .into_db_result()
    }

    pub async fn insert_batch(conn: &mut PgConn, batch: &[PriceRowNew]) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl::price;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(price).values(batch);
        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while batch inserting prices")
            .into_db_result()
    }
}

impl PriceSuccessorRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<PriceRow> {
        use crate::schema::price::dsl::price;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(price)
            .values(self)
            .returning(PriceRow::as_returning());
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting a price successor")
            .into_db_result()
    }
}

impl PriceRow {
    pub async fn find_by_id_and_tenant_id(
        conn: &mut PgConn,
        id: PriceId,
        tenant_id: TenantId,
    ) -> DbResult<PriceRow> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::price
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding price by id and tenant id")
            .into_db_result()
    }

    /// The product's live prices, locked in id order: a matrix edit reads and rewrites them.
    pub async fn lock_by_product_id(
        conn: &mut PgConn,
        product_id: ProductId,
        tenant_id: TenantId,
    ) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        p_dsl::price
            .filter(p_dsl::product_id.eq(product_id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::archived_at.is_null())
            .order(p_dsl::id.asc())
            .for_update()
            .select(PriceRow::as_select())
            .load(conn)
            .await
            .attach("Error while locking prices by product id")
            .into_db_result()
    }

    pub async fn list_by_product_id(
        conn: &mut PgConn,
        product_id: ProductId,
        tenant_id: TenantId,
    ) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::price
            .filter(p_dsl::product_id.eq(product_id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::archived_at.is_null())
            .filter(p_dsl::supersedes.is_null())
            .select(PriceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing prices by product id")
            .into_db_result()
    }

    /// Whether the product has any price, an archived one included.
    pub async fn any_of_product(
        conn: &mut PgConn,
        product_id: ProductId,
        tenant_id: TenantId,
    ) -> DbResult<bool> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::select(diesel::dsl::exists(
            p_dsl::price
                .filter(p_dsl::product_id.eq(product_id))
                .filter(p_dsl::tenant_id.eq(tenant_id)),
        ))
        .get_result(conn)
        .await
        .attach("Error while checking a product's prices")
        .into_db_result()
    }

    pub async fn list_by_ids(
        conn: &mut PgConn,
        ids: &[PriceId],
        tenant_id: TenantId,
    ) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::price
            .filter(p_dsl::id.eq_any(ids))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(PriceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing prices by ids")
            .into_db_result()
    }

    pub async fn latest_by_product_ids_and_currency(
        conn: &mut PgConn,
        product_ids: &[ProductId],
        currency: &str,
        tenant_id: TenantId,
    ) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if product_ids.is_empty() {
            return Ok(vec![]);
        }

        let query = p_dsl::price
            .filter(p_dsl::product_id.eq_any(product_ids))
            .filter(p_dsl::currency.eq(currency))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::archived_at.is_null())
            .filter(p_dsl::supersedes.is_null())
            .distinct_on(p_dsl::product_id)
            .order((p_dsl::product_id, p_dsl::created_at.desc()))
            .select(PriceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing latest prices by product ids and currency")
            .into_db_result()
    }

    /// The latest catalog price of each product in each of its currencies: one set for a single
    /// subscription or plan is not the product's.
    pub async fn latest_per_currency_by_product_ids(
        conn: &mut PgConn,
        product_ids: &[ProductId],
        tenant_id: TenantId,
    ) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if product_ids.is_empty() {
            return Ok(vec![]);
        }

        let query = p_dsl::price
            .filter(p_dsl::product_id.eq_any(product_ids))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::catalog.eq(true))
            .filter(p_dsl::archived_at.is_null())
            .filter(p_dsl::supersedes.is_null())
            .distinct_on((p_dsl::product_id, p_dsl::currency))
            .order((p_dsl::product_id, p_dsl::currency, p_dsl::created_at.desc()))
            .select(PriceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing latest prices per currency by product ids")
            .into_db_result()
    }

    /// The successors of lineage roots `roots`, by root then first day then insertion (R-097).
    pub async fn successors_of(
        conn: &mut PgConn,
        roots: &[PriceId],
        tenant_id: TenantId,
    ) -> DbResult<Vec<PriceRow>> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if roots.is_empty() {
            return Ok(vec![]);
        }
        let query = p_dsl::price
            .filter(p_dsl::supersedes.eq_any(roots))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .order((
                p_dsl::supersedes,
                p_dsl::effective_from,
                p_dsl::created_at,
                p_dsl::id,
            ))
            .select(PriceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing price successors")
            .into_db_result()
    }

    pub async fn archive(conn: &mut PgConn, id: PriceId, tenant_id: TenantId) -> DbResult<()> {
        use crate::schema::price::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let now = common_clock::now().naive_utc();
        let query = diesel::update(p_dsl::price)
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .set(p_dsl::archived_at.eq(Some(now)));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while archiving price")
            .into_db_result()
            .map(|_| ())
    }
}
