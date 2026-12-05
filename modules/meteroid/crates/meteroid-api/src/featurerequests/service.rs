use super::FeatureRequestsServiceComponents;
use super::mapping::{
    Names, demand_to_proto, from_timestamp, request_to_proto, status_from_proto, target_from_proto,
};
use common_domain::ids::{
    CustomerId, FeatureRequestId, FeatureRequestItemId, ResourceId, SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::RequestExt;
use error_stack::Report;
use meteroid_app::errors;
use meteroid_domain::errors::StoreError;
use meteroid_domain::feature_requests::{
    CustomerNotice, FeatureRequest, FeatureRequestDecision, FeatureRequestGrant,
    FeatureRequestItemNew, FeatureRequestListFilter, FeatureRequestNew, FeatureRequestSource,
    GrantEnd, ResolveFeatureRequest,
};
use meteroid_grpc::meteroid::api::featurerequests::v1::{
    CountOpenFeatureRequestsRequest, CountOpenFeatureRequestsResponse, CreateFeatureRequestRequest,
    CreateFeatureRequestResponse, GetFeatureRequestRequest, GetFeatureRequestResponse,
    GetRequestDemandRequest, GetRequestDemandResponse, ListFeatureRequestsRequest,
    ListFeatureRequestsResponse, ResolveFeatureRequestRequest, ResolveFeatureRequestResponse,
    feature_requests_service_server::FeatureRequestsService,
    resolve_feature_request_request::Decision,
};
use meteroid_store::Store;
use meteroid_store::repositories::{
    CatalogCodesInterface, FeatureRequestsInterface, catalog_codes::ReferenceIds,
};
use tonic::{Request, Response, Status};

fn store_status(report: Report<StoreError>) -> Status {
    errors::store_status("Error in feature requests service", &report)
}

async fn names(
    store: &Store,
    tenant_id: TenantId,
    requests: &[FeatureRequest],
) -> Result<Names, Status> {
    let ids = ReferenceIds {
        customers: requests.iter().map(|r| r.customer_id).collect(),
        ..ReferenceIds::default()
    };
    let keys = store
        .reference_keys(tenant_id, &ids)
        .await
        .map_err(store_status)?;
    let targets: Vec<_> = requests
        .iter()
        .flat_map(|r| r.items.iter().map(|i| i.target))
        .collect();
    let targets = store
        .feature_request_names(tenant_id, &targets)
        .await
        .map_err(store_status)?;
    Ok(Names {
        customers: keys
            .customers
            .into_iter()
            .map(|(id, keys)| (id, keys.name))
            .collect(),
        targets,
    })
}

async fn one(
    store: &Store,
    tenant_id: TenantId,
    request: FeatureRequest,
) -> Result<meteroid_grpc::meteroid::api::featurerequests::v1::FeatureRequest, Status> {
    let names = names(store, tenant_id, std::slice::from_ref(&request)).await?;
    Ok(request_to_proto(request, &names))
}

fn limit(raw: Option<u32>, default: u32) -> u32 {
    raw.unwrap_or(default).clamp(1, 100)
}

#[tonic::async_trait]
impl FeatureRequestsService for FeatureRequestsServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn list_feature_requests(
        &self,
        request: Request<ListFeatureRequestsRequest>,
    ) -> Result<Response<ListFeatureRequestsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();
        let limit = limit(req.limit, 50);
        let filter = FeatureRequestListFilter {
            statuses: req
                .statuses
                .into_iter()
                .map(status_from_proto)
                .collect::<Result<_, _>>()?,
            customer_id: CustomerId::from_proto_opt(req.customer_id)?,
            target: req
                .target
                .map(|target| target_from_proto(Some(target)))
                .transpose()?,
            after: FeatureRequestId::from_proto_opt(req.before)?,
            oldest_first: false,
        };
        let mut requests = self
            .store
            .list_feature_requests(tenant_id, filter, limit + 1)
            .await
            .map_err(store_status)?;
        let has_more = requests.len() > limit as usize;
        requests.truncate(limit as usize);
        let names = names(&self.store, tenant_id, &requests).await?;
        Ok(Response::new(ListFeatureRequestsResponse {
            requests: requests
                .into_iter()
                .map(|r| request_to_proto(r, &names))
                .collect(),
            has_more,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_feature_request(
        &self,
        request: Request<GetFeatureRequestRequest>,
    ) -> Result<Response<GetFeatureRequestResponse>, Status> {
        let tenant_id = request.tenant()?;
        let id = FeatureRequestId::from_proto(request.into_inner().id)?;
        let found = self
            .store
            .get_feature_request(tenant_id, id)
            .await
            .map_err(store_status)?;
        Ok(Response::new(GetFeatureRequestResponse {
            request: Some(one(&self.store, tenant_id, found).await?),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn count_open_feature_requests(
        &self,
        request: Request<CountOpenFeatureRequestsRequest>,
    ) -> Result<Response<CountOpenFeatureRequestsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let count = self
            .store
            .count_open_feature_requests(tenant_id)
            .await
            .map_err(store_status)?;
        Ok(Response::new(CountOpenFeatureRequestsResponse { count }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_request_demand(
        &self,
        request: Request<GetRequestDemandRequest>,
    ) -> Result<Response<GetRequestDemandResponse>, Status> {
        let tenant_id = request.tenant()?;
        let limit = limit(request.into_inner().limit, 20);
        let demand = self
            .store
            .feature_request_demand(tenant_id, limit)
            .await
            .map_err(store_status)?;
        let targets: Vec<_> = demand.iter().map(|d| d.target).collect();
        let names = self
            .store
            .feature_request_names(tenant_id, &targets)
            .await
            .map_err(store_status)?;
        Ok(Response::new(GetRequestDemandResponse {
            demand: demand
                .into_iter()
                .map(|d| demand_to_proto(d, &names))
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn create_feature_request(
        &self,
        request: Request<CreateFeatureRequestRequest>,
    ) -> Result<Response<CreateFeatureRequestResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();
        let items = req
            .items
            .into_iter()
            .map(|item| {
                Ok(FeatureRequestItemNew {
                    target: target_from_proto(item.target)?,
                    requested_value: item.requested_value,
                    trial_days: item.trial_days,
                })
            })
            .collect::<Result<Vec<_>, Status>>()?;
        let created = self
            .store
            .create_feature_request(
                &actor,
                tenant_id,
                FeatureRequestNew {
                    customer_id: CustomerId::from_proto(req.customer_id)?,
                    subscription_id: SubscriptionId::from_proto_opt(req.subscription_id)?,
                    resource_id: ResourceId::from_proto_opt(req.resource_id)?,
                    license_id: None,
                    source: FeatureRequestSource::Dashboard,
                    message: req.message,
                    requested_by: req.requested_by,
                    items,
                },
            )
            .await
            .map_err(store_status)?;
        Ok(Response::new(CreateFeatureRequestResponse {
            request: Some(one(&self.store, tenant_id, created).await?),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn resolve_feature_request(
        &self,
        request: Request<ResolveFeatureRequestRequest>,
    ) -> Result<Response<ResolveFeatureRequestResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();
        let id = FeatureRequestId::from_proto(&req.id)?;
        let decision = match req.decision {
            Some(Decision::Accept(accept)) => FeatureRequestDecision::Accept {
                grants: accept
                    .grants
                    .into_iter()
                    .map(|grant| {
                        Ok(FeatureRequestGrant {
                            item_id: FeatureRequestItemId::from_proto(grant.item_id)?,
                            value: grant.value,
                            ends: match (grant.valid_until, grant.never_ends) {
                                (Some(until), _) => GrantEnd::At(from_timestamp(until)?),
                                (None, true) => GrantEnd::Never,
                                (None, false) => GrantEnd::AfterTrial,
                            },
                        })
                    })
                    .collect::<Result<_, Status>>()?,
            },
            Some(Decision::Decline(_)) => FeatureRequestDecision::Decline,
            None => return Err(Status::invalid_argument("a decision is required")),
        };
        let resolved = self
            .store
            .resolve_feature_request(
                &actor,
                tenant_id,
                id,
                ResolveFeatureRequest {
                    decision,
                    note: req.note,
                    notify_customer: req.notify_message.map(|message| CustomerNotice { message }),
                },
            )
            .await
            .map_err(store_status)?;
        Ok(Response::new(ResolveFeatureRequestResponse {
            request: Some(one(&self.store, tenant_id, resolved).await?),
        }))
    }
}
