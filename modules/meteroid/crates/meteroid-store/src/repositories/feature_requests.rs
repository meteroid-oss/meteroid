//! Feature requests: a customer asking for features, a plan, an add-on or a product, landing on
//! the customer; accepting one may grant customer overrides in the same transaction.
use crate::Store;
use crate::repositories::entitlements::{
    EntitlementsInterface, insert_entitlement_rows_tx, prepare_entitlement_rows,
};
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, EntitlementEntityId, FeatureId, FeatureRequestId, FeatureRequestItemId, TenantId,
};
use diesel_models::customers::CustomerRow;
use diesel_models::enums::{ActorTypeEnum, FeatureRequestStatusEnum};
use diesel_models::feature_requests::{
    FeatureRequestFilter, FeatureRequestItemRow, FeatureRequestItemRowNew,
    FeatureRequestResolution, FeatureRequestRow, FeatureRequestRowNew, TargetIds,
};
use diesel_models::resources::ResourceRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::customer_emails::{EmailContext, EmailKind};
use meteroid_domain::entity_activity::AuditInput;
use meteroid_domain::errors::StoreError;
use meteroid_domain::feature_requests::{
    FeatureRequest, FeatureRequestDecision, FeatureRequestEvent, FeatureRequestListFilter,
    FeatureRequestNew, FeatureRequestStatus, MAX_MESSAGE_LENGTH, RequestDemand, RequestTarget,
    ResolveFeatureRequest, TargetNames, requested_grant_value,
};
use meteroid_domain::outbox_event::OutboxEvent;
use scoped_futures::ScopedFutureExt;
use std::collections::HashSet;

#[async_trait::async_trait]
pub trait FeatureRequestsInterface {
    /// Checks the customer owns the subscription and resource named, that what each item asks for
    /// is the tenant's, and each requested value against its feature; announces
    /// `feature_request.created`.
    async fn create_feature_request(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        request: FeatureRequestNew,
    ) -> StoreResult<FeatureRequest>;

    async fn get_feature_request(
        &self,
        tenant_id: TenantId,
        id: FeatureRequestId,
    ) -> StoreResult<FeatureRequest>;

    /// Newest first unless `oldest_first`, `limit` at most.
    async fn list_feature_requests(
        &self,
        tenant_id: TenantId,
        filter: FeatureRequestListFilter,
        limit: u32,
    ) -> StoreResult<Vec<FeatureRequest>>;

    async fn count_open_feature_requests(&self, tenant_id: TenantId) -> StoreResult<i64>;

    /// What is requested most, by open requests.
    async fn feature_request_demand(
        &self,
        tenant_id: TenantId,
        limit: u32,
    ) -> StoreResult<Vec<RequestDemand>>;

    /// Accepts (granting the overrides asked) or declines an open request, and queues the
    /// customer's email only when the operator wrote one; announces `feature_request.resolved`.
    /// `FailedPrecondition`-like `Conflict` once it is resolved.
    async fn resolve_feature_request(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        id: FeatureRequestId,
        resolve: ResolveFeatureRequest,
    ) -> StoreResult<FeatureRequest>;

    /// The codes and names of what items ask for, as they read now (archived ones included).
    async fn feature_request_names(
        &self,
        tenant_id: TenantId,
        targets: &[RequestTarget],
    ) -> StoreResult<TargetNames>;
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

fn db<E>(error: E) -> Report<StoreError>
where
    Report<StoreError>: From<E>,
{
    Report::<StoreError>::from(error)
}

async fn load_items(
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
    async fn create_feature_request(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        mut request: FeatureRequestNew,
    ) -> StoreResult<FeatureRequest> {
        request.validate()?;
        let targets: Vec<RequestTarget> = request.items.iter().map(|i| i.target).collect();
        let names = self.feature_request_names(tenant_id, &targets).await?;
        if let Some(missing) = targets.iter().find(|t| !names.contains(**t)) {
            return Err(Report::new(StoreError::ValueNotFound(missing.id_string())));
        }
        let feature_ids: Vec<FeatureId> = targets.iter().filter_map(|t| t.feature_id()).collect();
        let features = self.list_features_by_ids(&feature_ids, tenant_id).await?;
        for item in &request.items {
            if let Some(feature_id) = item.target.feature_id() {
                let feature = features
                    .iter()
                    .find(|f| f.id == feature_id)
                    .ok_or_else(|| {
                        Report::new(StoreError::ValueNotFound(format!("feature {feature_id}")))
                    })?;
                requested_grant_value(feature, item.requested_value.as_deref())?;
            }
        }

        let mut conn = self.get_conn().await?;
        let customer = CustomerRow::find_by_id(&mut conn, &request.customer_id, &tenant_id)
            .await
            .map_err(db)?;
        if customer.archived_at.is_some() {
            return Err(invalid("the customer is archived"));
        }
        if let Some(subscription_id) = request.subscription_id
            && !FeatureRequestRow::subscription_of_customer(
                &mut conn,
                tenant_id,
                customer.id,
                subscription_id,
            )
            .await
            .map_err(db)?
        {
            return Err(invalid("the subscription is not the customer's"));
        }
        if let Some(resource_id) = request.resource_id {
            let resource = ResourceRow::find_by_id(&mut conn, tenant_id, resource_id)
                .await
                .map_err(db)?;
            if resource.is_none_or(|r| r.customer_id != customer.id) {
                return Err(invalid("the resource is not the customer's"));
            }
        }

        let id = FeatureRequestId::new();
        let row = FeatureRequestRowNew {
            id,
            tenant_id,
            customer_id: customer.id,
            subscription_id: request.subscription_id,
            resource_id: request.resource_id,
            license_id: request.license_id,
            source: request.source.into(),
            message: request.message,
            requested_by: request.requested_by,
            created_by: actor.as_uuid(),
            created_by_kind: Some(ActorTypeEnum::from(actor.actor_type())),
        };
        let items: Vec<FeatureRequestItemRowNew> = request
            .items
            .into_iter()
            .enumerate()
            .map(|(position, item)| {
                let target = item.target.ids();
                FeatureRequestItemRowNew {
                    id: FeatureRequestItemId::new(),
                    feature_request_id: id,
                    tenant_id,
                    feature_id: target.feature_id,
                    plan_id: target.plan_id,
                    add_on_id: target.add_on_id,
                    product_id: target.product_id,
                    position: position as i16,
                    requested_value: item.requested_value,
                    trial_days: item.trial_days,
                }
            })
            .collect();

        let actor = actor.clone();
        self.transaction_with(&mut conn, |conn| {
            async move {
                let (row, items) = row.insert(conn, &items).await.map_err(db)?;
                let created = FeatureRequest::from_rows(row, items)?;
                let event = FeatureRequestEvent::of(&created, &names, false);
                self.internal
                    .record_audit_tx(
                        conn,
                        tenant_id,
                        &actor,
                        AuditInput::Outbox(OutboxEvent::feature_request_created(event)),
                    )
                    .await?;
                Ok(created)
            }
            .scope_boxed()
        })
        .await
    }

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

    async fn list_feature_requests(
        &self,
        tenant_id: TenantId,
        filter: FeatureRequestListFilter,
        limit: u32,
    ) -> StoreResult<Vec<FeatureRequest>> {
        let mut conn = self.get_conn().await?;
        let filter = FeatureRequestFilter {
            statuses: filter.statuses.into_iter().map(Into::into).collect(),
            customer_id: filter.customer_id,
            target: filter.target.map(RequestTarget::ids),
            after: filter.after,
            oldest_first: filter.oldest_first,
        };
        let rows = FeatureRequestRow::list(&mut conn, tenant_id, &filter, i64::from(limit))
            .await
            .map_err(db)?;
        load_items(&mut conn, tenant_id, rows).await
    }

    async fn count_open_feature_requests(&self, tenant_id: TenantId) -> StoreResult<i64> {
        let mut conn = self.get_conn().await?;
        FeatureRequestRow::count_open(&mut conn, tenant_id)
            .await
            .map_err(db)
    }

    async fn feature_request_demand(
        &self,
        tenant_id: TenantId,
        limit: u32,
    ) -> StoreResult<Vec<RequestDemand>> {
        let mut conn = self.get_conn().await?;
        let rows = FeatureRequestItemRow::demand(&mut conn, tenant_id, i64::from(limit))
            .await
            .map_err(db)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                Some(RequestDemand {
                    target: RequestTarget::from_ids(row.target)?,
                    open: row.open,
                    total: row.total,
                    customers: row.customers,
                })
            })
            .collect())
    }

    async fn resolve_feature_request(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        id: FeatureRequestId,
        resolve: ResolveFeatureRequest,
    ) -> StoreResult<FeatureRequest> {
        let request = self.get_feature_request(tenant_id, id).await?;
        if request.status != FeatureRequestStatus::Open {
            return Err(Report::new(StoreError::Conflict(format!(
                "feature request {id} is already resolved"
            ))));
        }
        let note = resolve
            .note
            .map(|note| note.trim().to_owned())
            .filter(|note| !note.is_empty());
        let notice = resolve
            .notify_customer
            .map(|notice| notice.message.trim().to_owned());
        for text in note.iter().chain(notice.iter()) {
            if text.chars().count() > MAX_MESSAGE_LENGTH {
                return Err(invalid(format!(
                    "a note or a message is at most {MAX_MESSAGE_LENGTH} characters"
                )));
            }
        }
        if notice.as_ref().is_some_and(String::is_empty) {
            return Err(invalid("write the message the customer receives"));
        }

        let (status, grants) = match resolve.decision {
            FeatureRequestDecision::Accept { grants } => {
                (FeatureRequestStatusEnum::Accepted, grants)
            }
            FeatureRequestDecision::Decline => (FeatureRequestStatusEnum::Declined, vec![]),
        };
        let targets: Vec<RequestTarget> = request.items.iter().map(|i| i.target).collect();
        let names = self.feature_request_names(tenant_id, &targets).await?;
        let feature_ids: Vec<FeatureId> = targets.iter().filter_map(|t| t.feature_id()).collect();
        let features = self.list_features_by_ids(&feature_ids, tenant_id).await?;
        let now = common_clock::now();
        let mut granted_items = Vec::with_capacity(grants.len());
        let mut specs = Vec::with_capacity(grants.len());
        let mut seen = HashSet::new();
        for grant in &grants {
            if !seen.insert(grant.item_id) {
                return Err(invalid("an item is granted twice"));
            }
            let item = request
                .items
                .iter()
                .find(|item| item.id == grant.item_id)
                .ok_or_else(|| invalid(format!("item {} is not the request's", grant.item_id)))?;
            let feature_id = item.feature_id().ok_or_else(|| {
                invalid(format!(
                    "item {} asks for no feature: only a feature's item grants an override",
                    item.id
                ))
            })?;
            let feature = features
                .iter()
                .find(|f| f.id == feature_id)
                .ok_or_else(|| invalid(format!("feature {feature_id} is gone")))?;
            specs.push(grant.spec(feature, item, id, now)?);
            granted_items.push(item.id);
        }

        let entity = EntitlementEntityId::Customer(request.customer_id);
        let rows = if specs.is_empty() {
            vec![]
        } else {
            let mut conn = self.get_conn().await?;
            prepare_entitlement_rows(
                &mut conn,
                actor,
                tenant_id,
                entity,
                request.resource_id,
                specs,
            )
            .await?
        };
        let resolution = FeatureRequestResolution {
            status,
            note,
            resolved_by: actor.as_uuid(),
            resolved_by_kind: ActorTypeEnum::from(actor.actor_type()),
        };
        let actor = actor.clone();
        let customer_id = request.customer_id;
        self.transaction_bumping_tenants(|conn| {
            async move {
                let row = FeatureRequestRow::resolve(conn, tenant_id, id, &resolution)
                    .await
                    .map_err(db)?
                    .ok_or_else(|| {
                        Report::new(StoreError::Conflict(format!(
                            "feature request {id} is already resolved"
                        )))
                    })?;
                let mut bumped = vec![];
                if !rows.is_empty() {
                    let (inserted, tenants) =
                        insert_entitlement_rows_tx(conn, tenant_id, entity, &rows).await?;
                    bumped = tenants;
                    for (item_id, entitlement) in granted_items.iter().zip(inserted.iter()) {
                        FeatureRequestItemRow::set_entitlement(
                            conn,
                            tenant_id,
                            *item_id,
                            entitlement.lineage_id.as_uuid(),
                        )
                        .await
                        .map_err(db)?;
                    }
                }
                let row = match &notice {
                    Some(message) => {
                        let row =
                            FeatureRequestRow::set_customer_notice(conn, tenant_id, id, message)
                                .await
                                .map_err(db)?;
                        crate::repositories::customer_emails::enqueue_customer_email_on_tx(
                            conn,
                            tenant_id,
                            EmailKind::FeatureRequestResolved,
                            EmailContext::FeatureRequestResolved {
                                customer_id,
                                feature_request_id: id,
                            },
                            format!("{}:{}", EmailKind::FeatureRequestResolved, id),
                        )
                        .await?;
                        row
                    }
                    None => row,
                };
                let mut resolved = load_items(conn, tenant_id, vec![row]).await?;
                let resolved = resolved.pop().ok_or_else(|| {
                    Report::new(StoreError::ValueNotFound(format!("feature request {id}")))
                })?;
                let event = FeatureRequestEvent::of(&resolved, &names, true);
                self.internal
                    .record_audit_tx(
                        conn,
                        tenant_id,
                        &actor,
                        AuditInput::Outbox(OutboxEvent::feature_request_resolved(event)),
                    )
                    .await?;
                Ok((resolved, bumped))
            }
            .scope_boxed()
        })
        .await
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
