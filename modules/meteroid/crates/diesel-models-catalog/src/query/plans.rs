use crate::errors::IntoDbResult;
use crate::plan_versions::{PlanVersionFilter, PlanVersionRow};
use crate::plans::{
    _FullPlanRowEmbed, FullPlanRow, PlanFilters, PlanMrrRow, PlanRow, PlanRowForSubscription,
    PlanRowNew, PlanRowOverview, PlanRowPatch, PlanWithVersionRow, SelfServicePlanRow,
};

use crate::{DbResult, PgConn};

use crate::enums::{PlanStatusEnum, PlanTypeEnum};
use crate::extend::order::{OrderByParam, OrderDirection};
use crate::extend::pagination::{Paginate, PaginatedVec, PaginationRequest};

use crate::price_components::PriceComponentRow;
use common_domain::ids::{
    OfferId, PlanId, PlanVersionId, PriceId, ProductFamilyId, ProductId, ResourceTypeId, TenantId,
};
use diesel::NullableExpressionMethods;
use diesel::{
    BelongingToDsl, BoolExpressionMethods, ExpressionMethods, JoinOnDsl, PgSortExpressionMethods,
    PgTextExpressionMethods, QueryDsl, SelectableHelper, alias,
};
use error_stack::ResultExt;

impl PlanRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl::plan;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(plan).values(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting plan")
            .into_db_result()
    }
}

impl PlanRow {
    /// Batch-load plan rows by id, scoped to a tenant. Used to resolve origin names.
    pub async fn list_by_ids(
        conn: &mut PgConn,
        ids: &[PlanId],
        tenant_id: TenantId,
    ) -> DbResult<Vec<PlanRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if ids.is_empty() {
            return Ok(Vec::new());
        }

        let query = p_dsl::plan
            .filter(p_dsl::id.eq_any(ids))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(PlanRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing plans by ids")
            .into_db_result()
    }

    /// Locked, so two ladder rewrites of the same product family run one after the other.
    pub async fn lock_by_product_family(
        conn: &mut PgConn,
        product_family_id: ProductFamilyId,
        tenant_id: TenantId,
    ) -> DbResult<Vec<PlanRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::plan
            .filter(p_dsl::product_family_id.eq(product_family_id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .order(p_dsl::id.asc())
            .select(PlanRow::as_select())
            .for_update();

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while locking the plans of a product family")
            .into_db_result()
    }

    /// Ranks `ranked` 1..n and clears the rank of every other plan of the product family.
    pub async fn set_self_service_ranks(
        conn: &mut PgConn,
        product_family_id: ProductFamilyId,
        tenant_id: TenantId,
        ranked: &[PlanId],
    ) -> DbResult<()> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let now = common_clock::now().naive_utc();

        let clear = diesel::update(p_dsl::plan)
            .filter(p_dsl::product_family_id.eq(product_family_id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::self_service_rank.is_not_null())
            .filter(diesel::dsl::not(p_dsl::id.eq_any(ranked)))
            .set((
                p_dsl::self_service_rank.eq(None::<i32>),
                p_dsl::updated_at.eq(now),
            ));

        let clear = crate::debug_sql(clear);

        clear
            .execute(conn)
            .await
            .attach("Error while clearing self-service ranks")
            .into_db_result()?;

        for (index, plan_id) in ranked.iter().enumerate() {
            let rank = index as i32 + 1;
            let query = diesel::update(p_dsl::plan)
                .filter(p_dsl::id.eq(*plan_id))
                .filter(p_dsl::product_family_id.eq(product_family_id))
                .filter(p_dsl::tenant_id.eq(tenant_id))
                .set((
                    p_dsl::self_service_rank.eq(Some(rank)),
                    p_dsl::updated_at.eq(now),
                ));

            let query = crate::debug_sql(query);

            query
                .execute(conn)
                .await
                .attach("Error while setting a self-service rank")
                .into_db_result()?;
        }

        Ok(())
    }

    /// The product family's ladder, its pricing page, in rank order: ranked, live, published.
    /// Sales-led plans included.
    pub async fn list_ladder(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> DbResult<Vec<PlanRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::plan
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::product_family_id.eq(product_family_id))
            .filter(p_dsl::self_service_rank.is_not_null())
            .filter(p_dsl::active_version_id.is_not_null())
            .filter(p_dsl::archived_at.is_null())
            .filter(p_dsl::status.ne(PlanStatusEnum::Archived))
            // Tied ranks (older data, or set through the API) read in a stable order.
            .order((
                p_dsl::self_service_rank.asc(),
                p_dsl::created_at.asc(),
                p_dsl::id.asc(),
            ))
            .select(PlanRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing the self-serve ladder")
            .into_db_result()
    }

    /// Locked, so two writes of the plan's draft run one after the other.
    pub async fn lock_by_id(
        conn: &mut PgConn,
        id: PlanId,
        tenant_id: TenantId,
    ) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::plan
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(PlanRow::as_select())
            .for_update();

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while locking plan")
            .into_db_result()
    }

    pub async fn find_by_id(
        conn: &mut PgConn,
        id: PlanId,
        tenant_id: TenantId,
    ) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::plan
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(PlanRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding plan")
            .into_db_result()
    }

    /// Unmarks every plan of the product family but `except` as popular.
    pub async fn clear_pricing_popular(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        except: PlanId,
    ) -> DbResult<()> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(p_dsl::plan)
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::product_family_id.eq(product_family_id))
            .filter(p_dsl::id.ne(except))
            .filter(p_dsl::pricing_popular.eq(true))
            .set(p_dsl::pricing_popular.eq(false));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while clearing the popular plan")
            .into_db_result()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_pricing_page(
        conn: &mut PgConn,
        id: PlanId,
        tenant_id: TenantId,
        tagline: Option<String>,
        popular: bool,
        cta_label: Option<String>,
        highlights: serde_json::Value,
        sales_led: bool,
        hide_price: bool,
        unlisted: bool,
        contact_url: Option<String>,
        product_order: Vec<ProductId>,
        hidden_product_ids: Vec<ProductId>,
        custom_prices: serde_json::Value,
    ) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(p_dsl::plan)
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .set((
                p_dsl::pricing_tagline.eq(tagline),
                p_dsl::pricing_popular.eq(popular),
                p_dsl::pricing_cta_label.eq(cta_label),
                p_dsl::pricing_highlights.eq(highlights),
                p_dsl::pricing_sales_led.eq(sales_led),
                p_dsl::pricing_hide_price.eq(hide_price),
                p_dsl::pricing_unlisted.eq(unlisted),
                p_dsl::pricing_contact_url.eq(contact_url),
                p_dsl::pricing_product_order
                    .eq(product_order.into_iter().map(Some).collect::<Vec<_>>()),
                p_dsl::pricing_hidden_product_ids
                    .eq(hidden_product_ids.into_iter().map(Some).collect::<Vec<_>>()),
                p_dsl::pricing_custom_prices.eq(custom_prices),
                p_dsl::updated_at.eq(common_clock::now().naive_utc()),
            ))
            .returning(PlanRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating a plan's pricing page")
            .into_db_result()
    }

    pub async fn activate(conn: &mut PgConn, id: PlanId, tenant_id: TenantId) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(p_dsl::plan)
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .set((
                p_dsl::status.eq(PlanStatusEnum::Active),
                p_dsl::updated_at.eq(common_clock::now().naive_utc()),
            ))
            .returning(PlanRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while activating plan")
            .into_db_result()
    }

    pub async fn delete(conn: &mut PgConn, id: PlanId, tenant_id: TenantId) -> DbResult<usize> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::delete(p_dsl::plan)
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(diesel::dsl::not(diesel::dsl::exists(
                pv_dsl::plan_version
                    .filter(pv_dsl::plan_id.eq(id))
                    .filter(pv_dsl::tenant_id.eq(tenant_id))
                    .select(diesel::dsl::sql::<diesel::sql_types::Integer>("1")),
            )));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while deleting plan")
            .into_db_result()
    }

    pub async fn get_with_version(
        conn: &mut PgConn,
        version_id: PlanVersionId,
        tenant_id: TenantId,
    ) -> DbResult<PlanWithVersionRow> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::plan
            .inner_join(pv_dsl::plan_version.on(p_dsl::id.eq(pv_dsl::plan_id)))
            .filter(pv_dsl::id.eq(version_id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(PlanWithVersionRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while getting plan with version")
            .into_db_result()
    }

    pub async fn get_overview_by_id(
        conn: &mut PgConn,
        id: PlanId,
        tenant_id: TenantId,
    ) -> DbResult<PlanRowOverview> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let (active_version_alias, draft_version_alias) = alias!(
            plan_version as active_version_alias,
            plan_version as draft_version_alias
        );

        let query = p_dsl::plan
            .inner_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::id.eq(id))
            .left_join(
                active_version_alias.on(active_version_alias
                    .field(plan_version::id)
                    .nullable()
                    .eq(p_dsl::active_version_id)),
            )
            .left_join(
                draft_version_alias.on(draft_version_alias
                    .field(plan_version::id)
                    .nullable()
                    .eq(p_dsl::draft_version_id)),
            )
            .select((
                p_dsl::id,
                p_dsl::name,
                p_dsl::description,
                p_dsl::created_at,
                p_dsl::plan_type,
                p_dsl::status,
                pf_dsl::name,
                pf_dsl::id,
                active_version_alias
                    .fields((pv_dsl::id, pv_dsl::version))
                    .nullable(),
                draft_version_alias.field(pv_dsl::id).nullable(),
                p_dsl::self_service_rank,
                p_dsl::issues_license,
                p_dsl::eligibility,
                p_dsl::pricing_sales_led,
                p_dsl::pricing_hide_price,
                p_dsl::sold_for_resource_type_id,
                p_dsl::pricing_unlisted,
            ));

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while getting plan with version")
            .into_db_result()
    }

    pub async fn get_with_version_by_id(
        conn: &mut PgConn,
        id: PlanId,
        tenant_id: TenantId,
        version_filter: PlanVersionFilter,
    ) -> DbResult<PlanWithVersionRow> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = p_dsl::plan
            .left_join(pv_dsl::plan_version.on(p_dsl::id.eq(pv_dsl::plan_id)))
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .into_boxed();

        match version_filter {
            PlanVersionFilter::Draft => {
                query = query
                    .filter(p_dsl::draft_version_id.is_not_null())
                    .filter(pv_dsl::id.nullable().eq(p_dsl::draft_version_id));
            }
            PlanVersionFilter::Active => {
                query = query
                    .filter(p_dsl::active_version_id.is_not_null())
                    .filter(pv_dsl::id.nullable().eq(p_dsl::active_version_id));
            }
            PlanVersionFilter::Version(v) => {
                query = query.filter(pv_dsl::version.eq(v));
            }
        }

        // Finalize the query
        let query = query
            .order(pv_dsl::version.desc())
            .select(PlanWithVersionRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while getting plan with version by local_id")
            .into_db_result()
    }

    pub async fn get_with_version_by_version_id(
        conn: &mut PgConn,
        id: PlanVersionId,
        tenant_id: TenantId,
    ) -> DbResult<PlanWithVersionRow> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = p_dsl::plan
            .left_join(pv_dsl::plan_version.on(p_dsl::id.eq(pv_dsl::plan_id)))
            .filter(pv_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(PlanWithVersionRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while getting plan with version by local_id")
            .into_db_result()
    }

    pub async fn archive(
        conn: &mut PgConn,
        param_plan_id: PlanId,
        param_tenant_id: TenantId,
    ) -> DbResult<()> {
        use crate::schema::plan::dsl::{
            archived_at, id, plan, self_service_rank, status, tenant_id, updated_at,
        };

        use diesel_models_core::run::RunQueryDsl;

        // An archived plan leaves the self-serve ladder; unarchiving does not put it back.
        let query = diesel::update(plan)
            .filter(id.eq(param_plan_id))
            .filter(tenant_id.eq(param_tenant_id))
            .set((
                status.eq(PlanStatusEnum::Archived),
                self_service_rank.eq(None::<i32>),
                archived_at.eq(Some(common_clock::now().naive_utc())),
                updated_at.eq(common_clock::now().naive_utc()),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while archiving plan")
            .into_db_result()?;

        Ok(())
    }

    pub async fn unarchive(
        conn: &mut PgConn,
        param_plan_id: PlanId,
        param_tenant_id: TenantId,
    ) -> DbResult<()> {
        use crate::schema::plan::dsl::{archived_at, id, plan, status, tenant_id, updated_at};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(plan)
            .filter(id.eq(param_plan_id))
            .filter(tenant_id.eq(param_tenant_id))
            .set((
                status.eq(PlanStatusEnum::Active),
                archived_at.eq::<Option<chrono::NaiveDateTime>>(None),
                updated_at.eq(common_clock::now().naive_utc()),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while unarchiving plan")
            .into_db_result()?;

        Ok(())
    }

    /// Returns (plan_name, version) pairs for all plans linked to the given price_ids
    /// through plan_component_price -> price_component -> plan_version -> plan.
    pub async fn list_plan_info_by_price_ids(
        conn: &mut PgConn,
        price_ids: &[PriceId],
    ) -> DbResult<Vec<(String, i32)>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_component_price::dsl as pcp_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::price_component::dsl as pc_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if price_ids.is_empty() {
            return Ok(vec![]);
        }

        let query = pcp_dsl::plan_component_price
            .inner_join(pc_dsl::price_component.on(pcp_dsl::plan_component_id.eq(pc_dsl::id)))
            .inner_join(pv_dsl::plan_version.on(pc_dsl::plan_version_id.eq(pv_dsl::id)))
            .inner_join(p_dsl::plan.on(pv_dsl::plan_id.eq(p_dsl::id)))
            .filter(pcp_dsl::price_id.eq_any(price_ids))
            .select((p_dsl::name, pv_dsl::version))
            .distinct()
            .order((p_dsl::name.asc(), pv_dsl::version.asc()));

        let query = crate::debug_sql(query);

        query
            .load::<(String, i32)>(conn)
            .await
            .attach("Error while listing plan info by price ids")
            .into_db_result()
    }
}

impl FullPlanRow {
    /// `free_versions`: the active versions billing nothing (ADR-0028), which a currency filter
    /// keeps whatever the currency.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        filters: PlanFilters,
        pagination: PaginationRequest,
        order_by: Option<&str>,
        free_versions: &[PlanVersionId],
    ) -> DbResult<PaginatedVec<FullPlanRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = p_dsl::plan
            .inner_join(pv_dsl::plan_version.on(p_dsl::active_version_id.eq(pv_dsl::id.nullable())))
            .inner_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select(_FullPlanRowEmbed::as_select())
            .into_boxed();

        if let Some(product_family_id) = product_family_id {
            query = query.filter(pf_dsl::id.eq(product_family_id))
        }

        if !filters.filter_status.is_empty() {
            query = query.filter(p_dsl::status.eq_any(filters.filter_status));
        }

        if !filters.filter_type.is_empty() {
            query = query.filter(p_dsl::plan_type.eq_any(filters.filter_type));
        }

        if let Some(search) = filters.search.filter(|s| !s.is_empty()) {
            query = query.filter(p_dsl::name.ilike(format!("%{}%", search)));
        }

        if let Some(currency) = filters.filter_currency {
            let offering = versions_priced_in(conn, tenant_id, &currency).await?;
            query = query.filter(
                pv_dsl::currency
                    .eq(currency)
                    .or(pv_dsl::id.eq_any(offering))
                    .or(pv_dsl::id.eq_any(free_versions.to_vec())),
            );
        }

        let order = OrderByParam::parse(order_by, "created_at.desc");

        match (order.column.as_str(), order.direction) {
            ("name", OrderDirection::Asc) => {
                query = query.order((p_dsl::name.asc(), p_dsl::id.asc()))
            }
            ("name", OrderDirection::Desc) => {
                query = query.order((p_dsl::name.desc(), p_dsl::id.desc()))
            }
            ("status", OrderDirection::Asc) => {
                query = query.order((p_dsl::status.asc(), p_dsl::id.asc()))
            }
            ("status", OrderDirection::Desc) => {
                query = query.order((p_dsl::status.desc(), p_dsl::id.desc()))
            }
            ("plan_type", OrderDirection::Asc) => {
                query = query.order((p_dsl::plan_type.asc(), p_dsl::id.asc()))
            }
            ("plan_type", OrderDirection::Desc) => {
                query = query.order((p_dsl::plan_type.desc(), p_dsl::id.desc()))
            }
            ("created_at", OrderDirection::Asc) => {
                query = query.order((p_dsl::created_at.asc(), p_dsl::id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((p_dsl::created_at.desc(), p_dsl::id.desc()))
            }
            _ => query = query.order((p_dsl::created_at.desc(), p_dsl::id.desc())),
        }

        let paginated_query = query.paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        let paginated_rows: PaginatedVec<_FullPlanRowEmbed> = paginated_query
            .load_and_count_pages(conn)
            .await
            .attach("Error while listing full plans")
            .into_db_result()?;

        let versions: Vec<&PlanVersionRow> = paginated_rows
            .items
            .iter()
            .map(|row| &row.version)
            .collect();

        let price_components: Vec<PriceComponentRow> = PriceComponentRow::belonging_to(&versions)
            .select(PriceComponentRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing price components for plans")
            .into_db_result()?;

        let full_rows: Vec<FullPlanRow> = paginated_rows
            .items
            .into_iter()
            .map(|base| {
                let pcs: Vec<PriceComponentRow> = price_components
                    .iter()
                    .filter(|pc| pc.plan_version_id == base.version.id)
                    .cloned()
                    .collect();
                FullPlanRow {
                    plan: base.plan,
                    version: base.version,
                    product_family: base.product_family,
                    price_components: pcs,
                }
            })
            .collect();

        Ok(PaginatedVec {
            total_results: paginated_rows.total_results,
            total_is_lower_bound: paginated_rows.total_is_lower_bound,
            total_pages: paginated_rows.total_pages,
            items: full_rows,
        })
    }

    pub async fn get_by_id(
        conn: &mut PgConn,
        id: PlanId,
        tenant_id: TenantId,
        version_filter: PlanVersionFilter,
    ) -> DbResult<FullPlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = p_dsl::plan
            .inner_join(pv_dsl::plan_version.on(p_dsl::id.eq(pv_dsl::plan_id)))
            .inner_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .into_boxed();

        match version_filter {
            PlanVersionFilter::Draft => {
                query = query
                    .filter(p_dsl::draft_version_id.is_not_null())
                    .filter(pv_dsl::id.nullable().eq(p_dsl::draft_version_id));
            }
            PlanVersionFilter::Active => {
                query = query
                    .filter(p_dsl::active_version_id.is_not_null())
                    .filter(pv_dsl::id.nullable().eq(p_dsl::active_version_id));
            }
            PlanVersionFilter::Version(v) => {
                query = query.filter(pv_dsl::version.eq(v));
            }
        }

        let query = crate::debug_sql(query);

        let base: _FullPlanRowEmbed = query
            .select(_FullPlanRowEmbed::as_select())
            .first(conn)
            .await
            .attach("Error while getting full plan by id")
            .into_db_result()?;

        let price_components: Vec<PriceComponentRow> =
            PriceComponentRow::belonging_to(&base.version)
                .select(PriceComponentRow::as_select())
                .load(conn)
                .await
                .attach("Error while listing price components for plan")
                .into_db_result()?;

        Ok(FullPlanRow {
            plan: base.plan,
            version: base.version,
            product_family: base.product_family,
            price_components,
        })
    }
}

impl PlanRowOverview {
    /// Pending, trialing and active subscriptions per version of these plans: the
    /// subscriptions list's "active" default, as the dashboard counts them.
    pub async fn count_active_subscriptions(
        conn: &mut PgConn,
        tenant_id: TenantId,
        plan_ids: &[PlanId],
    ) -> DbResult<Vec<(PlanId, PlanVersionId, i64)>> {
        use crate::enums::SubscriptionStatusEnum;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::subscription::dsl as s_dsl;
        use diesel::dsl::count_star;
        use diesel_models_core::run::RunQueryDsl;

        if plan_ids.is_empty() {
            return Ok(vec![]);
        }

        let query = s_dsl::subscription
            .inner_join(pv_dsl::plan_version.on(s_dsl::plan_version_id.eq(pv_dsl::id)))
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(pv_dsl::tenant_id.eq(tenant_id))
            .filter(pv_dsl::plan_id.eq_any(plan_ids))
            .filter(s_dsl::status.eq_any([
                SubscriptionStatusEnum::PendingActivation,
                SubscriptionStatusEnum::TrialActive,
                SubscriptionStatusEnum::Active,
            ]))
            .group_by((pv_dsl::plan_id, pv_dsl::id))
            .select((pv_dsl::plan_id, pv_dsl::id, count_star()));

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while counting plans' active subscriptions")
            .into_db_result()
    }

    /// The tenant's plans after `after` in id order, at most `limit` (API v2 keyset pages), read
    /// as `list` reads them; of `status` when given, else every plan but the archived ones.
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        status: Option<Vec<PlanStatusEnum>>,
        after: Option<PlanId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<PlanRowOverview>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let (active_version_alias, draft_version_alias) = alias!(
            plan_version as active_version_alias,
            plan_version as draft_version_alias
        );

        let mut query = p_dsl::plan
            .inner_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .left_join(
                active_version_alias.on(active_version_alias
                    .field(plan_version::id)
                    .nullable()
                    .eq(p_dsl::active_version_id)),
            )
            .left_join(
                draft_version_alias.on(draft_version_alias
                    .field(plan_version::id)
                    .nullable()
                    .eq(p_dsl::draft_version_id)),
            )
            .select((
                p_dsl::id,
                p_dsl::name,
                p_dsl::description,
                p_dsl::created_at,
                p_dsl::plan_type,
                p_dsl::status,
                pf_dsl::name,
                pf_dsl::id,
                active_version_alias
                    .fields((pv_dsl::id, pv_dsl::version))
                    .nullable(),
                draft_version_alias.field(pv_dsl::id).nullable(),
                p_dsl::self_service_rank,
                p_dsl::issues_license,
                p_dsl::eligibility,
                p_dsl::pricing_sales_led,
                p_dsl::pricing_hide_price,
                p_dsl::sold_for_resource_type_id,
                p_dsl::pricing_unlisted,
            ))
            .into_boxed();

        if let Some(product_family_id) = product_family_id {
            query = query.filter(p_dsl::product_family_id.eq(product_family_id));
        }
        // Archived plans are left out unless asked for, as every v2 list leaves archived out.
        query = match status {
            Some(statuses) => query.filter(p_dsl::status.eq_any(statuses)),
            None => query.filter(p_dsl::status.ne(PlanStatusEnum::Archived)),
        };
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(p_dsl::id.lt(after)),
            (Some(after), false) => query.filter(p_dsl::id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(p_dsl::id.desc())
        } else {
            query.order(p_dsl::id.asc())
        }
        .limit(limit);

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching a page of plans")
            .into_db_result()
    }

    /// `free_versions`: as `FullPlanRow::list` reads them.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        filters: PlanFilters,
        pagination: PaginationRequest,
        order_by: Option<&str>,
        free_versions: &[PlanVersionId],
    ) -> DbResult<PaginatedVec<PlanRowOverview>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;

        let (active_version_alias, draft_version_alias) = alias!(
            plan_version as active_version_alias,
            plan_version as draft_version_alias
        );

        let mut query = p_dsl::plan
            .inner_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .left_join(
                active_version_alias.on(active_version_alias
                    .field(plan_version::id)
                    .nullable()
                    .eq(p_dsl::active_version_id)),
            )
            .left_join(
                draft_version_alias.on(draft_version_alias
                    .field(plan_version::id)
                    .nullable()
                    .eq(p_dsl::draft_version_id)),
            )
            .select((
                p_dsl::id,
                p_dsl::name,
                p_dsl::description,
                p_dsl::created_at,
                p_dsl::plan_type,
                p_dsl::status,
                pf_dsl::name,
                pf_dsl::id,
                active_version_alias
                    .fields((pv_dsl::id, pv_dsl::version))
                    .nullable(),
                draft_version_alias.field(pv_dsl::id).nullable(),
                p_dsl::self_service_rank,
                p_dsl::issues_license,
                p_dsl::eligibility,
                p_dsl::pricing_sales_led,
                p_dsl::pricing_hide_price,
                p_dsl::sold_for_resource_type_id,
                p_dsl::pricing_unlisted,
            ))
            .into_boxed();

        if let Some(product_family_id) = product_family_id {
            query = query.filter(pf_dsl::id.eq(product_family_id));
        }

        if !filters.filter_status.is_empty() {
            query = query.filter(p_dsl::status.eq_any(filters.filter_status));
        }

        if !filters.filter_type.is_empty() {
            query = query.filter(p_dsl::plan_type.eq_any(filters.filter_type));
        }

        if let Some(search) = filters.search.filter(|s| !s.is_empty()) {
            query = query.filter(p_dsl::name.ilike(format!("%{search}%")));
        }

        if let Some(currency) = filters.filter_currency {
            let offering = versions_priced_in(conn, tenant_id, &currency).await?;
            query = query.filter(
                active_version_alias
                    .field(plan_version::currency)
                    .eq(currency)
                    .or(active_version_alias
                        .field(plan_version::id)
                        .eq_any(offering))
                    .or(active_version_alias
                        .field(plan_version::id)
                        .eq_any(free_versions.to_vec())),
            );
        }

        // The self-serve ladder first, by rank; the other plans after it, newest first.
        let order = OrderByParam::parse(order_by, "self_service_rank.asc");

        match (order.column.as_str(), order.direction) {
            ("self_service_rank", OrderDirection::Asc) => {
                query = query.order((
                    p_dsl::self_service_rank.asc().nulls_last(),
                    p_dsl::created_at.desc(),
                    p_dsl::id.asc(),
                ))
            }
            ("self_service_rank", OrderDirection::Desc) => {
                query = query.order((
                    p_dsl::self_service_rank.desc().nulls_last(),
                    p_dsl::created_at.desc(),
                    p_dsl::id.asc(),
                ))
            }
            ("name", OrderDirection::Asc) => {
                query = query.order((p_dsl::name.asc(), p_dsl::id.asc()))
            }
            ("name", OrderDirection::Desc) => {
                query = query.order((p_dsl::name.desc(), p_dsl::id.desc()))
            }
            ("status", OrderDirection::Asc) => {
                query = query.order((p_dsl::status.asc(), p_dsl::id.asc()))
            }
            ("status", OrderDirection::Desc) => {
                query = query.order((p_dsl::status.desc(), p_dsl::id.desc()))
            }
            ("plan_type", OrderDirection::Asc) => {
                query = query.order((p_dsl::plan_type.asc(), p_dsl::id.asc()))
            }
            ("plan_type", OrderDirection::Desc) => {
                query = query.order((p_dsl::plan_type.desc(), p_dsl::id.desc()))
            }
            ("created_at", OrderDirection::Asc) => {
                query = query.order((p_dsl::created_at.asc(), p_dsl::id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((p_dsl::created_at.desc(), p_dsl::id.desc()))
            }
            _ => query = query.order((p_dsl::created_at.desc(), p_dsl::id.desc())),
        }

        let paginated_query = query.paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        paginated_query
            .load_and_count_pages(conn)
            .await
            .attach("Error while listing plans")
            .into_db_result()
    }
}

impl PlanRow {
    /// The resource type the plan is sold for; `None` for the customer.
    pub async fn set_sold_for_resource_type(
        conn: &mut PgConn,
        tenant_id: TenantId,
        plan_id: PlanId,
        resource_type_id: Option<ResourceTypeId>,
    ) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(p_dsl::plan)
            .filter(p_dsl::id.eq(plan_id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .set(p_dsl::sold_for_resource_type_id.eq(resource_type_id))
            .returning(PlanRow::as_returning())
            .get_result(conn)
            .await
            .attach("Error while setting what a plan is sold for")
            .into_db_result()
    }

    /// The open rows across all of a customer's resources (level `customer`) on the plan or on
    /// any of its versions.
    pub async fn count_open_customer_level_rows(
        conn: &mut PgConn,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> DbResult<i64> {
        use crate::enums::{EntitlementEntityTypeEnum, EntitlementLevelEnum};
        use crate::schema::{entitlement::dsl as e, plan_version::dsl as pv};
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        let versions = pv::plan_version
            .filter(pv::tenant_id.eq(tenant_id))
            .filter(pv::plan_id.eq(plan_id))
            .select(pv::id);
        let query = e::entitlement
            .filter(e::tenant_id.eq(tenant_id))
            .filter(e::revoked_at.is_null())
            .filter(e::level.eq(EntitlementLevelEnum::Customer))
            .filter(
                (e::entity_type
                    .eq(EntitlementEntityTypeEnum::Plan)
                    .and(e::entity_id.eq(plan_id.as_uuid())))
                .or(e::entity_type
                    .eq(EntitlementEntityTypeEnum::PlanVersion)
                    .and(e::entity_id.eq_any(versions))),
            )
            .count();
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while counting a plan's rows across all resources")
            .into_db_result()
    }
}

impl PlanRowPatch {
    pub async fn update(&self, conn: &mut PgConn) -> DbResult<PlanRow> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(p_dsl::plan)
            .filter(p_dsl::id.eq(self.id))
            .filter(p_dsl::tenant_id.eq(self.tenant_id))
            .set(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating plan")
            .into_db_result()
    }
}
impl PlanRowForSubscription {
    #[allow(clippy::type_complexity)]
    pub async fn get_plans_for_subscription_by_version_ids(
        conn: &mut PgConn,
        tenant_id: TenantId,
        version_ids: Vec<PlanVersionId>,
    ) -> DbResult<Vec<PlanRowForSubscription>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = pv_dsl::plan_version
            .inner_join(p_dsl::plan.on(pv_dsl::plan_id.eq(p_dsl::id)))
            .filter(pv_dsl::id.eq_any(version_ids))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .select((
                pv_dsl::id,
                pv_dsl::net_terms,
                p_dsl::name,
                pv_dsl::currency,
                p_dsl::plan_type,
                p_dsl::id,
                p_dsl::trial_offer_id,
                p_dsl::product_family_id,
                pv_dsl::tax_inclusive,
            ));

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while getting plan names by version ids")
            .into_db_result()
            .map(
                |rows: Vec<(
                    PlanVersionId,
                    i32,
                    String,
                    String,
                    PlanTypeEnum,
                    PlanId,
                    Option<OfferId>,
                    ProductFamilyId,
                    bool,
                )>| {
                    rows.into_iter()
                        .map(
                            |(
                                version_id,
                                net_terms,
                                name,
                                currency,
                                plan_type,
                                plan_id,
                                trial_offer_id,
                                product_family_id,
                                tax_inclusive,
                            )| {
                                PlanRowForSubscription {
                                    version_id,
                                    net_terms,
                                    name,
                                    currency,
                                    plan_type,
                                    plan_id,
                                    trial_offer_id,
                                    product_family_id,
                                    tax_inclusive,
                                }
                            },
                        )
                        .collect()
                },
            )
    }
}

/// Versions with a non-archived price in the currency, whatever the version's own currency.
async fn versions_priced_in(
    conn: &mut PgConn,
    tenant_id: TenantId,
    currency: &str,
) -> DbResult<Vec<PlanVersionId>> {
    use crate::schema::plan_component_price::dsl as pcp_dsl;
    use crate::schema::price::dsl as pr_dsl;
    use crate::schema::price_component::dsl as pc_dsl;
    use diesel_models_core::run::RunQueryDsl;

    pcp_dsl::plan_component_price
        .inner_join(pc_dsl::price_component.on(pc_dsl::id.eq(pcp_dsl::plan_component_id)))
        .inner_join(pr_dsl::price.on(pr_dsl::id.eq(pcp_dsl::price_id)))
        .filter(pr_dsl::tenant_id.eq(tenant_id))
        .filter(pr_dsl::currency.eq(currency))
        .filter(pr_dsl::archived_at.is_null())
        .select(pc_dsl::plan_version_id)
        .distinct()
        .load(conn)
        .await
        .attach("Error while listing the versions offered in a currency")
        .into_db_result()
}

/// An active version that may bill nothing (ADR-0028, R-211): one row with neither `pricing` nor
/// `legacy_fee` when SQL proves it, else one row per price or legacy fee SQL cannot read.
#[derive(diesel::QueryableByName, Debug, Clone)]
pub struct VersionBillingNothingRow {
    #[diesel(sql_type = diesel::sql_types::Uuid)]
    pub version_id: PlanVersionId,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub currency: String,
    /// A linked price's `pricing` whose amounts SQL does not read (seats, usage, a model).
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Jsonb>)]
    pub pricing: Option<serde_json::Value>,
    /// The legacy fee of a charge without a linked price.
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Jsonb>)]
    pub legacy_fee: Option<serde_json::Value>,
}

/// A decimal stored as a JSON number or string SQL casts safely.
const NUMERIC_OK: &str = "(jsonb_typeof({v}) = 'number' OR (jsonb_typeof({v}) = 'string' \
                          AND ({v} #>> '{}') ~ '^-?[0-9]+(\\.[0-9]+)?$'))";

fn numeric_ok(value: &str) -> String {
    NUMERIC_OK.replace("{v}", value)
}

impl PlanRow {
    /// The tenant's active versions of plans not archived that may bill nothing by their content,
    /// whatever the plan's type: no minimum, and no linked price SQL reads as money (a positive
    /// rate, capacity or unit price, any credit pack). What SQL cannot read is returned for the
    /// caller to judge (`VersionBillingNothingRow`). Prices are read as `price_components_of`
    /// attaches them (the tenant's, archived included); a legacy fee only on a charge without one.
    pub async fn list_active_versions_billing_nothing(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<VersionBillingNothingRow>> {
        use diesel_models_core::run::RunQueryDsl;

        let positive = |field: &str| format!("(pr.pricing ->> '{field}')::numeric > 0");
        let ok = |field: &str| numeric_ok(&format!("pr.pricing -> '{field}'"));
        let no_model =
            "(pr.pricing -> 'model' IS NULL OR jsonb_typeof(pr.pricing -> 'model') = 'null')";
        let class = format!(
            "CASE
               WHEN pr.pricing ->> 'type' = 'Credit' THEN 'money'
               WHEN pr.pricing ->> 'type' = 'Rate' AND {rate_ok} THEN
                 CASE WHEN {rate} THEN 'money' ELSE 'zero' END
               WHEN pr.pricing ->> 'type' = 'Capacity' AND {cap_ok} AND {over_ok} THEN
                 CASE WHEN {rate} OR {over} THEN 'money' ELSE 'zero' END
               WHEN pr.pricing ->> 'type' IN ('OneTime', 'ExtraRecurring') AND {no_model}
                    AND {unit_ok} THEN
                 CASE WHEN {unit} THEN 'money' ELSE 'zero' END
               ELSE 'unknown'
             END",
            rate_ok = ok("rate"),
            cap_ok = ok("rate"),
            over_ok = ok("overage_rate"),
            unit_ok = ok("unit_price"),
            rate = positive("rate"),
            over = positive("overage_rate"),
            unit = positive("unit_price"),
        );
        let query = format!(
            "WITH version AS (
                 SELECT pv.id AS version_id, pv.currency
                 FROM plan p
                 JOIN plan_version pv ON pv.id = p.active_version_id
                 WHERE p.tenant_id = $1 AND p.status <> 'ARCHIVED'
             ),
             minimum AS (
                 SELECT DISTINCT a.plan_version_id
                 FROM plan_version_adjustment a
                 JOIN version v ON v.version_id = a.plan_version_id
                 WHERE a.kind = 'MINIMUM'
             ),
             priced AS (
                 SELECT DISTINCT pc.plan_version_id, pc.id AS component_id, pr.id AS price_id,
                        pr.pricing, {class} AS class
                 FROM price_component pc
                 JOIN version v ON v.version_id = pc.plan_version_id
                 JOIN plan_component_price l ON l.plan_component_id = pc.id
                 JOIN price pr ON pr.id = l.price_id AND pr.tenant_id = $1
             ),
             priced_component AS (
                 SELECT DISTINCT component_id FROM priced
             ),
             legacy AS (
                 SELECT pc.plan_version_id, pc.legacy_fee
                 FROM price_component pc
                 JOIN version v ON v.version_id = pc.plan_version_id
                 LEFT JOIN priced_component k ON k.component_id = pc.id
                 WHERE k.component_id IS NULL AND pc.legacy_fee IS NOT NULL
             ),
             money AS (
                 SELECT plan_version_id FROM priced GROUP BY plan_version_id
                 HAVING bool_or(class = 'money')
             ),
             candidate AS (
                 SELECT v.version_id, v.currency
                 FROM version v
                 LEFT JOIN minimum m ON m.plan_version_id = v.version_id
                 LEFT JOIN money x ON x.plan_version_id = v.version_id
                 WHERE m.plan_version_id IS NULL AND x.plan_version_id IS NULL
             ),
             unread AS (
                 SELECT DISTINCT p.plan_version_id, p.pricing
                 FROM priced p
                 WHERE p.class = 'unknown'
             ),
             unread_version AS (
                 SELECT plan_version_id FROM unread
                 UNION
                 SELECT plan_version_id FROM legacy
             )
             SELECT c.version_id, c.currency, NULL::jsonb AS pricing, NULL::jsonb AS legacy_fee
             FROM candidate c
             LEFT JOIN unread_version u ON u.plan_version_id = c.version_id
             WHERE u.plan_version_id IS NULL
             UNION ALL
             SELECT c.version_id, c.currency, u.pricing, NULL::jsonb
             FROM candidate c
             JOIN unread u ON u.plan_version_id = c.version_id
             UNION ALL
             SELECT c.version_id, c.currency, NULL::jsonb, l.legacy_fee
             FROM candidate c
             JOIN legacy l ON l.plan_version_id = c.version_id"
        );
        diesel::sql_query(query)
            .bind::<diesel::sql_types::Uuid, _>(tenant_id)
            .load(conn)
            .await
            .attach("Error while listing the active versions billing nothing")
            .into_db_result()
    }
}

impl SelfServicePlanRow {
    /// Sold in `currency` (none: in any, for a subscription whose currency is not fixed), or
    /// billing nothing (`free_versions`, ADR-0028).
    pub async fn list_self_service_plans(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        currency: Option<&str>,
        exclude_plan_id: PlanId,
        with_sales_led: bool,
        free_versions: &[PlanVersionId],
    ) -> DbResult<Vec<SelfServicePlanRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = p_dsl::plan
            .inner_join(pv_dsl::plan_version.on(pv_dsl::id.nullable().eq(p_dsl::active_version_id)))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::product_family_id.eq(product_family_id))
            .filter(p_dsl::status.eq(PlanStatusEnum::Active))
            .filter(p_dsl::plan_type.ne(PlanTypeEnum::Custom))
            .filter(p_dsl::self_service_rank.is_not_null())
            // A sales-led plan is on the pricing page only: a customer never moves to it alone.
            .filter(
                p_dsl::pricing_sales_led
                    .eq(false)
                    .or(diesel::IntoSql::into_sql::<diesel::sql_types::Bool>(
                        with_sales_led,
                    )),
            )
            .filter(p_dsl::id.ne(exclude_plan_id))
            .into_boxed();
        if let Some(currency) = currency {
            let offering = versions_priced_in(conn, tenant_id, currency).await?;
            query = query.filter(
                pv_dsl::currency
                    .eq(currency.to_owned())
                    .or(pv_dsl::id.eq_any(offering))
                    .or(pv_dsl::id.eq_any(free_versions.to_vec())),
            );
        }
        let query = query
            .order((
                p_dsl::self_service_rank.asc(),
                p_dsl::created_at.asc(),
                p_dsl::id.asc(),
            ))
            .select((
                p_dsl::id,
                p_dsl::name,
                p_dsl::description,
                pv_dsl::id,
                p_dsl::self_service_rank.assume_not_null(),
            ));

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing self-service plans")
            .into_db_result()
    }
}

impl PlanMrrRow {
    /// The MRR of each plan's active subscriptions, whatever their version, per currency.
    pub async fn list_by_plan_ids(
        conn: &mut PgConn,
        tenant_id: TenantId,
        plan_ids: &[PlanId],
    ) -> DbResult<Vec<PlanMrrRow>> {
        use diesel::sql_types;
        use diesel_models_core::run::RunQueryDsl;

        if plan_ids.is_empty() {
            return Ok(vec![]);
        }

        diesel::sql_query(
            r#"
            SELECT pv.plan_id, s.currency, SUM(s.mrr_cents)::bigint AS mrr_cents
            FROM subscription s
            JOIN plan_version pv ON pv.id = s.plan_version_id
            WHERE s.tenant_id = $1
              AND pv.plan_id = ANY($2)
              AND s.status = 'ACTIVE'
            GROUP BY pv.plan_id, s.currency
            "#,
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Array<sql_types::Uuid>, _>(plan_ids)
        .get_results(conn)
        .await
        .attach("Error while reading plans MRR")
        .into_db_result()
    }
}

impl PlanRow {
    /// Turns a typed Free plan into a Standard one (ADR-0028), the only change of a plan's type;
    /// 0 when it is not Free.
    pub async fn make_paid(conn: &mut PgConn, id: PlanId, tenant_id: TenantId) -> DbResult<usize> {
        use crate::schema::plan::dsl as p_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(p_dsl::plan)
            .filter(p_dsl::id.eq(id))
            .filter(p_dsl::tenant_id.eq(tenant_id))
            .filter(p_dsl::plan_type.eq(PlanTypeEnum::Free))
            .set((
                p_dsl::plan_type.eq(PlanTypeEnum::Standard),
                p_dsl::updated_at.eq(common_clock::now().naive_utc()),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while making a plan paid")
            .into_db_result()
    }
}
