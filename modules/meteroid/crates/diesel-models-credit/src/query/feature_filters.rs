use crate::entitlements::{FeatureProductMeta, FeatureRow, FeatureWithProductRow};
use crate::enums::{FeatureLimitCountedByEnum, FeatureStatusEnum};
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use common_domain::ids::{FeatureId, ProductId, ResourceTypeId, TenantId};
use diesel::{
    BoolExpressionMethods, ExpressionMethods, JoinOnDsl, NullableExpressionMethods, QueryDsl,
    SelectableHelper,
};
use error_stack::ResultExt;

impl FeatureRow {
    /// A keyset page by id of the tenant's limits counted by `counted_by`, narrowed as
    /// `list_after` narrows its pages.
    #[allow(clippy::too_many_arguments)]
    pub async fn list_counted_by_after(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        counted_by: FeatureLimitCountedByEnum,
        param_statuses: Option<Vec<FeatureStatusEnum>>,
        param_product_id: Option<ProductId>,
        level: Option<Option<ResourceTypeId>>,
        after: Option<FeatureId>,
        limit: i64,
    ) -> DbResult<Vec<FeatureWithProductRow>> {
        use crate::schema::feature::dsl as f_dsl;
        use crate::schema::product;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = f_dsl::feature
            .left_join(
                product::table.on(f_dsl::product_id
                    .eq(product::id.nullable())
                    .and(product::tenant_id.eq(f_dsl::tenant_id))),
            )
            .filter(f_dsl::tenant_id.eq(param_tenant_id))
            .filter(f_dsl::limit_counted_by.eq(counted_by))
            .select((
                FeatureRow::as_select(),
                (product::id, product::name).nullable(),
            ))
            .into_boxed();
        if let Some(statuses) = param_statuses
            && !statuses.is_empty()
        {
            query = query.filter(f_dsl::status.eq_any(statuses));
        }
        if let Some(pid) = param_product_id {
            query = query.filter(f_dsl::product_id.eq(pid));
        }
        match level {
            Some(Some(type_id)) => query = query.filter(f_dsl::level_resource_type_id.eq(type_id)),
            Some(None) => query = query.filter(f_dsl::level_resource_type_id.is_null()),
            None => {}
        }
        if let Some(after) = after {
            query = query.filter(f_dsl::id.gt(after));
        }
        let query = query.order(f_dsl::id.asc()).limit(limit);
        let query = crate::debug_sql(query);

        let rows: Vec<(FeatureRow, Option<(ProductId, String)>)> = query
            .get_results(conn)
            .await
            .attach("Error while fetching a page of features by what counts them")
            .into_db_result()?;

        Ok(rows
            .into_iter()
            .map(|(feature, product_opt)| FeatureWithProductRow {
                feature,
                product: product_opt.map(|(id, name)| FeatureProductMeta { id, name }),
            })
            .collect())
    }
}
