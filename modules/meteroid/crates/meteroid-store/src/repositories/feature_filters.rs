use crate::Store;
use crate::repositories::entitlements::FeaturePageFilter;
use common_domain::ids::{FeatureId, TenantId};
use diesel_models::entitlements::{EntitlementRow, FeatureRow};
use diesel_models::enums::{FeatureLimitCountedByEnum, FeatureStatusEnum as DbFeatureStatusEnum};
use diesel_models::errors::DatabaseError;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::entitlement_policy::LimitCounting;
use meteroid_domain::errors::StoreError;
use meteroid_domain::{Entitlement, Feature};
use std::collections::HashMap;

impl Store {
    /// The tenant's limits counted by `counted_by` after `after` in id order, at most `limit`,
    /// narrowed by `filter` (its order aside), with their default rows.
    pub async fn list_features_counted_by_after(
        &self,
        tenant_id: TenantId,
        filter: FeaturePageFilter,
        counted_by: LimitCounting,
        after: Option<FeatureId>,
        limit: usize,
    ) -> StoreResult<Vec<Feature>> {
        let mut conn = self.get_conn().await?;
        if let Some(after) = after {
            FeatureRow::find_by_id(&mut conn, after, tenant_id)
                .await
                .map_err(|e| match e.error.current_context() {
                    DatabaseError::NotFound => Report::new(StoreError::InvalidArgument(format!(
                        "no feature {after} to page after"
                    ))),
                    _ => e.into(),
                })?;
        }
        let counted_by = match counted_by {
            LimitCounting::Events => FeatureLimitCountedByEnum::Events,
            LimitCounting::App => FeatureLimitCountedByEnum::App,
            LimitCounting::Credits => FeatureLimitCountedByEnum::Credits,
        };
        let statuses = filter.statuses.map(|statuses| {
            statuses
                .into_iter()
                .map(Into::<DbFeatureStatusEnum>::into)
                .collect::<Vec<_>>()
        });
        let mut features = FeatureRow::list_counted_by_after(
            &mut conn,
            tenant_id,
            counted_by,
            statuses,
            filter.product_id,
            filter.level,
            after,
            i64::try_from(limit).unwrap_or(i64::MAX),
        )
        .await?
        .into_iter()
        .map(Feature::try_from)
        .collect::<StoreResult<Vec<_>>>()?;
        let ids: Vec<FeatureId> = features.iter().map(|f| f.id).collect();
        let mut defaults: HashMap<FeatureId, Vec<Entitlement>> = HashMap::new();
        for row in EntitlementRow::list_feature_level_entitlements(&mut conn, tenant_id, Some(&ids))
            .await?
        {
            let entitlement = Entitlement::try_from(row)?;
            defaults
                .entry(entitlement.feature_id)
                .or_default()
                .push(entitlement);
        }
        for feature in &mut features {
            feature.defaults = defaults.remove(&feature.id).unwrap_or_default();
        }
        Ok(features)
    }
}
