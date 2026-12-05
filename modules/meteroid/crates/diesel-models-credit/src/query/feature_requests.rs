use crate::enums::FeatureRequestStatusEnum;
use crate::errors::IntoDbResult;
use crate::feature_requests::{
    FeatureRequestFilter, FeatureRequestItemRow, FeatureRequestItemRowNew,
    FeatureRequestResolution, FeatureRequestRow, FeatureRequestRowNew, RequestDemandRow, TargetIds,
    TargetNameRow,
};
use crate::{DbResult, PgConn};
use common_domain::ids::{
    AddOnId, CustomerId, FeatureId, FeatureRequestId, FeatureRequestItemId, PlanId, ProductId,
    SubscriptionId, TenantId,
};
use diesel::dsl::{count, count_star, sql};
use diesel::sql_types::BigInt;
use diesel::{
    AggregateExpressionMethods, ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper,
};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;
use uuid::Uuid;

impl FeatureRequestRowNew {
    pub async fn insert(
        &self,
        conn: &mut PgConn,
        items: &[FeatureRequestItemRowNew],
    ) -> DbResult<(FeatureRequestRow, Vec<FeatureRequestItemRow>)> {
        use crate::schema::feature_request::dsl as r;
        use crate::schema::feature_request_item::dsl as i;
        let row = diesel::insert_into(r::feature_request)
            .values(self)
            .returning(FeatureRequestRow::as_returning())
            .get_result(conn)
            .await
            .attach("Error while inserting a feature request")
            .into_db_result()?;
        let items = diesel::insert_into(i::feature_request_item)
            .values(items)
            .returning(FeatureRequestItemRow::as_returning())
            .get_results(conn)
            .await
            .attach("Error while inserting feature request items")
            .into_db_result()?;
        Ok((row, items))
    }
}

impl FeatureRequestRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: FeatureRequestId,
    ) -> DbResult<Option<FeatureRequestRow>> {
        use crate::schema::feature_request::dsl as r;
        r::feature_request
            .filter(r::tenant_id.eq(tenant_id))
            .filter(r::id.eq(id))
            .select(FeatureRequestRow::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading a feature request")
            .into_db_result()
    }

    /// Newest first; `limit` rows at most.
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        filter: &FeatureRequestFilter,
        limit: i64,
    ) -> DbResult<Vec<FeatureRequestRow>> {
        use crate::schema::feature_request::dsl as r;
        use crate::schema::feature_request_item::dsl as i;
        let mut query = r::feature_request
            .filter(r::tenant_id.eq(tenant_id))
            .select(FeatureRequestRow::as_select())
            .into_boxed();
        if !filter.statuses.is_empty() {
            query = query.filter(r::status.eq_any(filter.statuses.clone()));
        }
        if let Some(customer_id) = filter.customer_id {
            query = query.filter(r::customer_id.eq(customer_id));
        }
        if let Some(target) = filter.target {
            let mut items = i::feature_request_item
                .filter(i::tenant_id.eq(tenant_id))
                .select(i::feature_request_id)
                .into_boxed();
            if let Some(id) = target.feature_id {
                items = items.filter(i::feature_id.eq(id));
            }
            if let Some(id) = target.plan_id {
                items = items.filter(i::plan_id.eq(id));
            }
            if let Some(id) = target.add_on_id {
                items = items.filter(i::add_on_id.eq(id));
            }
            if let Some(id) = target.product_id {
                items = items.filter(i::product_id.eq(id));
            }
            query = query.filter(r::id.eq_any(items));
        }
        query = match (filter.after, filter.oldest_first) {
            (Some(after), true) => query.filter(r::id.gt(after)),
            (Some(after), false) => query.filter(r::id.lt(after)),
            (None, _) => query,
        };
        query = if filter.oldest_first {
            query.order(r::id.asc())
        } else {
            query.order(r::id.desc())
        };
        query
            .limit(limit)
            .load(conn)
            .await
            .attach("Error while listing feature requests")
            .into_db_result()
    }

    pub async fn subscription_of_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        subscription_id: SubscriptionId,
    ) -> DbResult<bool> {
        use crate::schema::subscription::dsl as s;
        diesel::select(diesel::dsl::exists(
            s::subscription
                .filter(s::tenant_id.eq(tenant_id))
                .filter(s::customer_id.eq(customer_id))
                .filter(s::id.eq(subscription_id)),
        ))
        .get_result(conn)
        .await
        .attach("Error while checking a subscription's customer")
        .into_db_result()
    }

    pub async fn count_open(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<i64> {
        use crate::schema::feature_request::dsl as r;
        r::feature_request
            .filter(r::tenant_id.eq(tenant_id))
            .filter(r::status.eq(FeatureRequestStatusEnum::Open))
            .select(count_star())
            .get_result(conn)
            .await
            .attach("Error while counting open feature requests")
            .into_db_result()
    }

    /// `None` when the request is no longer open.
    pub async fn resolve(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: FeatureRequestId,
        resolution: &FeatureRequestResolution,
    ) -> DbResult<Option<FeatureRequestRow>> {
        use crate::schema::feature_request::dsl as r;
        let now = common_clock::now();
        diesel::update(r::feature_request)
            .filter(r::tenant_id.eq(tenant_id))
            .filter(r::id.eq(id))
            .filter(r::status.eq(FeatureRequestStatusEnum::Open))
            .set((
                r::status.eq(resolution.status),
                r::resolution_note.eq(&resolution.note),
                r::resolved_at.eq(now),
                r::resolved_by.eq(resolution.resolved_by),
                r::resolved_by_kind.eq(resolution.resolved_by_kind),
                r::updated_at.eq(now),
            ))
            .returning(FeatureRequestRow::as_returning())
            .get_result(conn)
            .await
            .optional()
            .attach("Error while resolving a feature request")
            .into_db_result()
    }

    /// The message the operator chose to email the customer, and when it was queued.
    pub async fn set_customer_notice(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: FeatureRequestId,
        message: &str,
    ) -> DbResult<FeatureRequestRow> {
        use crate::schema::feature_request::dsl as r;
        let now = common_clock::now();
        diesel::update(r::feature_request)
            .filter(r::tenant_id.eq(tenant_id))
            .filter(r::id.eq(id))
            .set((
                r::customer_message.eq(message),
                r::customer_notified_at.eq(now),
                r::updated_at.eq(now),
            ))
            .returning(FeatureRequestRow::as_returning())
            .get_result(conn)
            .await
            .attach("Error while marking a feature request notified")
            .into_db_result()
    }
}

impl FeatureRequestItemRow {
    pub async fn list_by_requests(
        conn: &mut PgConn,
        tenant_id: TenantId,
        ids: &[FeatureRequestId],
    ) -> DbResult<Vec<FeatureRequestItemRow>> {
        use crate::schema::feature_request_item::dsl as i;
        i::feature_request_item
            .filter(i::tenant_id.eq(tenant_id))
            .filter(i::feature_request_id.eq_any(ids))
            .order((i::feature_request_id, i::position))
            .select(FeatureRequestItemRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing feature request items")
            .into_db_result()
    }

    pub async fn set_entitlement(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: FeatureRequestItemId,
        entitlement_id: Uuid,
    ) -> DbResult<()> {
        use crate::schema::feature_request_item::dsl as i;
        diesel::update(i::feature_request_item)
            .filter(i::tenant_id.eq(tenant_id))
            .filter(i::id.eq(id))
            .set(i::entitlement_id.eq(entitlement_id))
            .execute(conn)
            .await
            .attach("Error while linking a feature request item to its override")
            .into_db_result()
            .map(|_| ())
    }

    /// What is requested most, by how many open requests ask for it.
    pub async fn demand(
        conn: &mut PgConn,
        tenant_id: TenantId,
        limit: i64,
    ) -> DbResult<Vec<RequestDemandRow>> {
        use crate::schema::feature_request::dsl as r;
        use crate::schema::feature_request_item::dsl as i;
        i::feature_request_item
            .inner_join(r::feature_request)
            .filter(i::tenant_id.eq(tenant_id))
            .group_by((i::feature_id, i::plan_id, i::add_on_id, i::product_id))
            .select((
                (i::feature_id, i::plan_id, i::add_on_id, i::product_id),
                sql::<BigInt>("count(*) FILTER (WHERE feature_request.status = 'OPEN')"),
                count_star(),
                count(r::customer_id).aggregate_distinct(),
            ))
            .order((
                sql::<BigInt>("count(*) FILTER (WHERE feature_request.status = 'OPEN')").desc(),
                count_star().desc(),
            ))
            .limit(limit)
            .load(conn)
            .await
            .attach("Error while reading feature demand")
            .into_db_result()
    }

    /// The codes and names of what items ask for, read from the tenant's catalog.
    pub async fn target_names(
        conn: &mut PgConn,
        tenant_id: TenantId,
        targets: &[TargetIds],
    ) -> DbResult<Vec<TargetNameRow>> {
        use crate::schema::{add_on, feature, plan, product};
        let features: Vec<FeatureId> = targets.iter().filter_map(|t| t.feature_id).collect();
        let plans: Vec<PlanId> = targets.iter().filter_map(|t| t.plan_id).collect();
        let add_ons: Vec<AddOnId> = targets.iter().filter_map(|t| t.add_on_id).collect();
        let products: Vec<ProductId> = targets.iter().filter_map(|t| t.product_id).collect();
        let mut names = Vec::new();
        if !features.is_empty() {
            names.extend(
                feature::table
                    .filter(feature::tenant_id.eq(tenant_id))
                    .filter(feature::id.eq_any(&features))
                    .select((feature::id, feature::code, feature::name))
                    .load::<TargetNameRow>(conn)
                    .await
                    .attach("Error while reading requested features")
                    .into_db_result()?,
            );
        }
        if !plans.is_empty() {
            names.extend(
                plan::table
                    .filter(plan::tenant_id.eq(tenant_id))
                    .filter(plan::id.eq_any(&plans))
                    .select((plan::id, plan::code, plan::name))
                    .load::<TargetNameRow>(conn)
                    .await
                    .attach("Error while reading requested plans")
                    .into_db_result()?,
            );
        }
        if !add_ons.is_empty() {
            names.extend(
                add_on::table
                    .filter(add_on::tenant_id.eq(tenant_id))
                    .filter(add_on::id.eq_any(&add_ons))
                    .select((add_on::id, add_on::code, add_on::name))
                    .load::<TargetNameRow>(conn)
                    .await
                    .attach("Error while reading requested add-ons")
                    .into_db_result()?,
            );
        }
        if !products.is_empty() {
            names.extend(
                product::table
                    .filter(product::tenant_id.eq(tenant_id))
                    .filter(product::id.eq_any(&products))
                    .select((product::id, product::code, product::name))
                    .load::<TargetNameRow>(conn)
                    .await
                    .attach("Error while reading requested products")
                    .into_db_result()?,
            );
        }
        Ok(names)
    }
}
