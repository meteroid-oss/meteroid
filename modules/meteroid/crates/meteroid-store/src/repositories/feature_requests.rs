//! Feature requests as stored: read for their resolution email, the webhooks and the edition's
//! module, which takes them in and resolves them.
use crate::Store;
use common_domain::ids::{FeatureRequestId, TenantId};
use diesel_models::feature_requests::{FeatureRequestItemRow, FeatureRequestRow, TargetIds};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::feature_requests::{FeatureRequest, RequestTarget, TargetNames};
use std::collections::HashSet;

#[async_trait::async_trait]
pub trait FeatureRequestsInterface {
    async fn get_feature_request(
        &self,
        tenant_id: TenantId,
        id: FeatureRequestId,
    ) -> StoreResult<FeatureRequest>;

    /// The codes and names of what items ask for, as they read now (archived ones included).
    async fn feature_request_names(
        &self,
        tenant_id: TenantId,
        targets: &[RequestTarget],
    ) -> StoreResult<TargetNames>;
}

fn db<E>(error: E) -> Report<StoreError>
where
    Report<StoreError>: From<E>,
{
    Report::<StoreError>::from(error)
}

/// The requests of `rows`, each with its items.
pub async fn load_items(
    conn: &mut crate::store::PgConn,
    tenant_id: TenantId,
    rows: Vec<FeatureRequestRow>,
) -> StoreResult<Vec<FeatureRequest>> {
    let ids: Vec<FeatureRequestId> = rows.iter().map(|row| row.id).collect();
    let mut items = FeatureRequestItemRow::list_by_requests(conn, tenant_id, &ids)
        .await
        .map_err(db)?;
    rows.into_iter()
        .map(|row| {
            let (own, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut items)
                .into_iter()
                .partition(|item| item.feature_request_id == row.id);
            items = rest;
            Ok(FeatureRequest::from_rows(row, own)?)
        })
        .collect()
}

#[async_trait::async_trait]
impl FeatureRequestsInterface for Store {
    async fn get_feature_request(
        &self,
        tenant_id: TenantId,
        id: FeatureRequestId,
    ) -> StoreResult<FeatureRequest> {
        let mut conn = self.get_conn().await?;
        let row = FeatureRequestRow::find(&mut conn, tenant_id, id)
            .await
            .map_err(db)?
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!("feature request {id}")))
            })?;
        let mut requests = load_items(&mut conn, tenant_id, vec![row]).await?;
        requests
            .pop()
            .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("feature request {id}"))))
    }

    async fn feature_request_names(
        &self,
        tenant_id: TenantId,
        targets: &[RequestTarget],
    ) -> StoreResult<TargetNames> {
        let ids: Vec<TargetIds> = targets
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .map(RequestTarget::ids)
            .collect();
        if ids.is_empty() {
            return Ok(TargetNames::default());
        }
        let mut conn = self.get_conn().await?;
        let rows = FeatureRequestItemRow::target_names(&mut conn, tenant_id, &ids)
            .await
            .map_err(db)?;
        Ok(TargetNames::from_rows(rows))
    }
}
