use crate::billable_metrics::{
    BillableMetricMetaRow, BillableMetricRow, BillableMetricRowNew, MetricPriceRow,
};
use crate::errors::IntoDbResult;
use crate::extend::order::{OrderByParam, OrderDirection};

use crate::{DbResult, PgConn};

use crate::extend::pagination::{Paginate, PaginatedVec, PaginationRequest};
use common_domain::ids::{BillableMetricId, ProductFamilyId, TenantId};
use diesel::{BoolExpressionMethods, ExpressionMethods, PgTextExpressionMethods, QueryDsl};
use diesel::{JoinOnDsl, SelectableHelper};
use error_stack::ResultExt;

impl BillableMetricRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<BillableMetricRow> {
        use crate::schema::billable_metric::dsl::billable_metric;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(billable_metric).values(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting billable metric")
            .into_db_result()
    }
}

impl BillableMetricRow {
    pub async fn find_by_id(
        conn: &mut PgConn,
        param_billable_metric_id: BillableMetricId,
        param_tenant_id: TenantId,
    ) -> DbResult<BillableMetricRow> {
        use crate::schema::billable_metric::dsl::{billable_metric, id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        let query = billable_metric
            .filter(id.eq(param_billable_metric_id))
            .filter(tenant_id.eq(param_tenant_id));
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding billable metric by id")
            .into_db_result()
    }

    pub async fn get_by_ids(
        conn: &mut PgConn,
        metric_ids: &[BillableMetricId],
        tenant_id_param: &TenantId,
    ) -> DbResult<Vec<BillableMetricRow>> {
        use crate::schema::billable_metric::dsl::{billable_metric, id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        billable_metric
            .filter(id.eq_any(metric_ids))
            .filter(tenant_id.eq(tenant_id_param))
            .get_results(conn)
            .await
            .attach("Error while fetching billable metrics")
            .into_db_result()
    }

    /// The tenant's metrics after `after` in id order, at most `limit` (API v2 keyset pages).
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        include_archived: bool,
        after: Option<BillableMetricId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<BillableMetricRow>> {
        use crate::schema::billable_metric::dsl as bm_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = bm_dsl::billable_metric
            .filter(bm_dsl::tenant_id.eq(tenant_id))
            .into_boxed();
        if !include_archived {
            query = query.filter(bm_dsl::archived_at.is_null());
        }
        if let Some(product_family_id) = product_family_id {
            query = query.filter(bm_dsl::product_family_id.eq(product_family_id));
        }
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(bm_dsl::id.lt(after)),
            (Some(after), false) => query.filter(bm_dsl::id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(bm_dsl::id.desc())
        } else {
            query.order(bm_dsl::id.asc())
        }
        .limit(limit)
        .select(BillableMetricRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching a page of billable metrics")
            .into_db_result()
    }

    pub async fn list(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        pagination: PaginationRequest,
        param_product_family_id: Option<ProductFamilyId>,
        param_archived: Option<bool>,
        order_by: Option<&str>,
        search: Option<String>,
    ) -> DbResult<PaginatedVec<BillableMetricMetaRow>> {
        use crate::schema::billable_metric::dsl as bm_dsl;
        use crate::schema::product_family::dsl as pf_dsl;

        let mut query = bm_dsl::billable_metric
            .inner_join(pf_dsl::product_family.on(bm_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(bm_dsl::tenant_id.eq(param_tenant_id))
            .into_boxed();

        if let Some(id) = param_product_family_id {
            query = query.filter(pf_dsl::id.eq(id));
        }

        query = match param_archived {
            Some(true) => query.filter(bm_dsl::archived_at.is_not_null()),
            _ => query.filter(bm_dsl::archived_at.is_null()),
        };

        if let Some(search) = search
            && !search.trim().is_empty()
        {
            let pattern = format!("%{search}%");
            query = query.filter(
                bm_dsl::name
                    .ilike(pattern.clone())
                    .or(bm_dsl::code.ilike(pattern)),
            );
        }

        let mut query = query.select(BillableMetricMetaRow::as_select());

        let order = OrderByParam::parse(order_by, "name.asc");

        match (order.column.as_str(), order.direction) {
            ("name", OrderDirection::Asc) => {
                query = query.order((bm_dsl::name.asc(), bm_dsl::id.asc()))
            }
            ("name", OrderDirection::Desc) => {
                query = query.order((bm_dsl::name.desc(), bm_dsl::id.desc()))
            }
            ("code", OrderDirection::Asc) => {
                query = query.order((bm_dsl::code.asc(), bm_dsl::id.asc()))
            }
            ("code", OrderDirection::Desc) => {
                query = query.order((bm_dsl::code.desc(), bm_dsl::id.desc()))
            }
            ("created_at", OrderDirection::Asc) => {
                query = query.order((bm_dsl::created_at.asc(), bm_dsl::id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((bm_dsl::created_at.desc(), bm_dsl::id.desc()))
            }
            _ => query = query.order((bm_dsl::name.asc(), bm_dsl::id.asc())),
        }

        let paginated_query = query.paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        paginated_query
            .load_and_count_pages(conn)
            .await
            .attach("Error while fetching billable metrics")
            .into_db_result()
    }

    pub async fn list_active(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
    ) -> DbResult<Vec<BillableMetricRow>> {
        use crate::schema::billable_metric::dsl::{
            archived_at, billable_metric, created_at, tenant_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        billable_metric
            .filter(tenant_id.eq(tenant_id_param))
            .filter(archived_at.is_null())
            .order(created_at.asc())
            .get_results(conn)
            .await
            .attach("Error while listing active billable metrics")
            .into_db_result()
    }

    /// The tenant's metric of catalog code `code`, archived ones included: the code API v2
    /// names it by, unlike `code`, the one its usage events carry.
    pub async fn find_by_catalog_code(
        conn: &mut PgConn,
        tenant_id_param: TenantId,
        code: &str,
    ) -> DbResult<Option<BillableMetricRow>> {
        use crate::schema::billable_metric::dsl as m;
        use diesel::OptionalExtension;
        use diesel_models_core::run::RunQueryDsl;

        let query = m::billable_metric
            .filter(m::tenant_id.eq(tenant_id_param))
            .filter(m::catalog_code.eq(code));
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a billable metric by code")
            .into_db_result()
    }

    /// The tenant's metrics reading the usage events of `code`, archived ones included.
    pub async fn list_by_code(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        code_param: &str,
    ) -> DbResult<Vec<BillableMetricRow>> {
        use crate::schema::billable_metric::dsl::{billable_metric, code, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        billable_metric
            .filter(tenant_id.eq(tenant_id_param))
            .filter(code.eq(code_param))
            .get_results(conn)
            .await
            .attach("Error while listing billable metrics by code")
            .into_db_result()
    }

    pub async fn archive(
        conn: &mut PgConn,
        param_billable_metric_id: BillableMetricId,
        param_tenant_id: TenantId,
    ) -> DbResult<()> {
        use crate::schema::billable_metric::dsl::{archived_at, billable_metric, id, tenant_id};

        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(billable_metric)
            .filter(id.eq(param_billable_metric_id))
            .filter(tenant_id.eq(param_tenant_id))
            .set(archived_at.eq(Some(common_clock::now().naive_utc())));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while archiving billable metric")
            .into_db_result()?;

        Ok(())
    }

    pub async fn unarchive(
        conn: &mut PgConn,
        param_billable_metric_id: BillableMetricId,
        param_tenant_id: TenantId,
    ) -> DbResult<()> {
        use crate::schema::billable_metric::dsl::{archived_at, billable_metric, id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(billable_metric)
            .filter(id.eq(param_billable_metric_id))
            .filter(tenant_id.eq(param_tenant_id))
            .set(archived_at.eq::<Option<chrono::NaiveDateTime>>(None));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while unarchiving billable metric")
            .into_db_result()?;

        Ok(())
    }

    pub async fn update(
        conn: &mut PgConn,
        param_billable_metric_id: BillableMetricId,
        param_tenant_id: TenantId,
        patch: crate::billable_metrics::BillableMetricRowPatch,
    ) -> DbResult<BillableMetricRow> {
        use crate::schema::billable_metric::dsl::{billable_metric, id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(billable_metric)
            .filter(id.eq(param_billable_metric_id))
            .filter(tenant_id.eq(param_tenant_id))
            .set(&patch);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating billable metric")
            .into_db_result()
    }
}

impl MetricPriceRow {
    pub async fn list_for_metric(
        conn: &mut PgConn,
        tenant_id: TenantId,
        metric_id: BillableMetricId,
    ) -> DbResult<Vec<MetricPriceRow>> {
        use diesel::sql_types;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT p.currency, p.pricing FROM price p
             WHERE p.tenant_id = $1 AND p.archived_at IS NULL
               AND (EXISTS (SELECT 1 FROM product pr
                            WHERE pr.id = p.product_id
                              AND pr.fee_structure ->> 'metric_id' = $2::text)
                    OR EXISTS (SELECT 1 FROM plan_component_price pcp
                               JOIN price_component pc ON pc.id = pcp.plan_component_id
                               WHERE pcp.price_id = p.id
                                 AND pc.fee_structure ->> 'metric_id' = $2::text)
                    OR EXISTS (SELECT 1 FROM add_on_price ap
                               JOIN add_on a ON a.id = ap.add_on_id
                               WHERE ap.price_id = p.id
                                 AND a.fee_structure ->> 'metric_id' = $2::text))",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(metric_id)
        .load::<MetricPriceRow>(conn)
        .await
        .attach("Error while listing the prices of a metric")
        .into_db_result()
    }
}
