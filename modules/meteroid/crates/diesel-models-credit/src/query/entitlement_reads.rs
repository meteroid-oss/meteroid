//! Keyset reads of entitlement rows: an owner's open rows by lineage id, a lineage's versions
//! newest first. Rows of archived features stay hidden, as everywhere else.
use crate::entitlements::EntitlementRow;
use crate::enums::{EntitlementEntityTypeEnum, FeatureStatusEnum};
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use common_domain::ids::{EntitlementEntityId, EntitlementId, FeatureId, TenantId};
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

#[diesel::dsl::auto_type(no_type_alias)]
fn archived_feature_ids(param_tenant_id: TenantId) -> _ {
    let archived: FeatureStatusEnum = FeatureStatusEnum::Archived;
    crate::schema::feature::table
        .filter(crate::schema::feature::tenant_id.eq(param_tenant_id))
        .filter(crate::schema::feature::status.eq(archived))
        .select(crate::schema::feature::id)
}

impl EntitlementRow {
    /// The owner's open rows (of `feature` only, when given) past the lineage `after`, by
    /// lineage newest first or oldest first.
    pub async fn page_open_of_owner(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        owner: EntitlementEntityId,
        feature: Option<FeatureId>,
        after: Option<EntitlementId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<EntitlementRow>> {
        use crate::schema::entitlement::dsl;

        let owner_type: EntitlementEntityTypeEnum = (&owner).into();
        let mut query = dsl::entitlement
            .filter(dsl::tenant_id.eq(param_tenant_id))
            .filter(dsl::entity_type.eq(owner_type))
            .filter(dsl::entity_id.eq(owner.as_uuid()))
            .filter(dsl::revoked_at.is_null())
            .filter(dsl::feature_id.ne_all(archived_feature_ids(param_tenant_id)))
            .into_boxed();
        if let Some(feature) = feature {
            query = query.filter(dsl::feature_id.eq(feature));
        }
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(dsl::lineage_id.lt(after)),
            (Some(after), false) => query.filter(dsl::lineage_id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(dsl::lineage_id.desc())
        } else {
            query.order(dsl::lineage_id.asc())
        };
        query
            .limit(limit)
            .select(EntitlementRow::as_select())
            .get_results(conn)
            .await
            .attach("Error while paging an owner's entitlements")
            .into_db_result()
    }

    /// The lineage's versions before the version `before`, newest first (version ids are
    /// UUIDv7: their creation order).
    pub async fn page_history(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        lineage: EntitlementId,
        before: Option<EntitlementId>,
        limit: i64,
    ) -> DbResult<Vec<EntitlementRow>> {
        use crate::schema::entitlement::dsl;

        let mut query = dsl::entitlement
            .filter(dsl::tenant_id.eq(param_tenant_id))
            .filter(dsl::lineage_id.eq(lineage))
            .filter(dsl::feature_id.ne_all(archived_feature_ids(param_tenant_id)))
            .into_boxed();
        if let Some(before) = before {
            query = query.filter(dsl::id.lt(before));
        }
        query
            .order(dsl::id.desc())
            .limit(limit)
            .select(EntitlementRow::as_select())
            .get_results(conn)
            .await
            .attach("Error while paging an entitlement's history")
            .into_db_result()
    }
}

/// A customer's stored instants, read and moved when its zones change (ADR-0029).
impl EntitlementRow {
    /// The live entitlements of the customer and its subscriptions with a window bound at or after
    /// `from`.
    pub async fn windowed_of_customer_from(
        conn: &mut PgConn,
        customer_id: common_domain::ids::CustomerId,
        from: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<Vec<Self>> {
        use crate::schema::entitlement::dsl as e;
        use crate::schema::subscription::dsl as s;
        use common_domain::ids::BaseId;
        use diesel::BoolExpressionMethods;

        e::entitlement
            .filter(e::revoked_at.is_null())
            .filter(
                e::entity_type
                    .eq(EntitlementEntityTypeEnum::Customer)
                    .and(e::entity_id.eq(customer_id.as_uuid()))
                    .or(e::entity_type
                        .eq(EntitlementEntityTypeEnum::Subscription)
                        .and(
                            e::entity_id.eq_any(
                                s::subscription
                                    .filter(s::customer_id.eq(customer_id))
                                    .select(s::id),
                            ),
                        )),
            )
            .filter(e::valid_from.ge(from).or(e::valid_until.ge(from)))
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while reading a customer's entitlement windows")
            .into_db_result()
    }

    pub async fn move_window(
        conn: &mut PgConn,
        id: EntitlementId,
        valid_from: Option<chrono::DateTime<chrono::Utc>>,
        valid_until: Option<chrono::DateTime<chrono::Utc>>,
    ) -> DbResult<()> {
        use crate::schema::entitlement::dsl as e;

        diesel::update(e::entitlement.filter(e::id.eq(id)))
            .set((e::valid_from.eq(valid_from), e::valid_until.eq(valid_until)))
            .execute(conn)
            .await
            .attach("Error while moving an entitlement's window")
            .into_db_result()
            .map(drop)
    }
}
