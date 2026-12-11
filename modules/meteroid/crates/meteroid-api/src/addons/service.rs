use crate::addons::AddOnsServiceComponents;
use crate::addons::error::AddOnApiError;
use crate::addons::mapping::addons::{AddOnWrapper, PlanVersionAddOnWrapper};
use crate::entitlements::mapping::entitlement_spec_from_proto;
use crate::pricecomponents::mapping::components::{
    price_entries_from_proto, price_inputs_from_proto, product_ref_from_proto,
};
use common_domain::ids::{AddOnId, PlanVersionId, PriceId, ProductFamilyId};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain::add_ons::{AddOnPatch, AddOnPriceChange};
use meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew;
use meteroid_domain::price_components::PriceEntry;
use meteroid_grpc::meteroid::api::addons::v1::add_ons_service_server::AddOnsService;
use meteroid_grpc::meteroid::api::addons::v1::{
    AttachAddOnToPlanVersionRequest, AttachAddOnToPlanVersionResponse, CreateAddOnRequest,
    CreateAddOnResponse, DetachAddOnFromPlanVersionRequest, DetachAddOnFromPlanVersionResponse,
    EditAddOnRequest, EditAddOnResponse, GetAddOnRequest, GetAddOnResponse, ListAddOnRequest,
    ListAddOnResponse, ListPlanVersionAddOnsRequest, ListPlanVersionAddOnsResponse,
    RemoveAddOnRequest, RemoveAddOnResponse,
};
use meteroid_grpc_mapping::utils::PaginationExt;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;
use meteroid_store::repositories::product_families::ProductFamilyInterface;
use tonic::{Request, Response, Status};

#[tonic::async_trait]
impl AddOnsService for AddOnsServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn list_add_ons(
        &self,
        request: Request<ListAddOnRequest>,
    ) -> Result<Response<ListAddOnResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let plan_version_id = req
            .plan_version_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(PlanVersionId::from_proto)
            .transpose()?;
        let pagination_req = req.pagination.into_domain();

        let currency = req.currency.filter(|s| !s.is_empty());

        let add_ons = self
            .store
            .list_add_ons(
                tenant_id,
                plan_version_id,
                pagination_req,
                req.search,
                currency,
                false,
                req.order_by,
            )
            .await
            .map_err(Into::<AddOnApiError>::into)?;

        let response = ListAddOnResponse {
            pagination_meta: req.pagination.into_response(
                add_ons.total_pages,
                add_ons.total_results,
                add_ons.total_is_lower_bound,
            ),
            add_ons: add_ons
                .items
                .into_iter()
                .map(|x| AddOnWrapper::from(x).0)
                .collect(),
        };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all)]
    async fn create_add_on(
        &self,
        request: Request<CreateAddOnRequest>,
    ) -> Result<Response<CreateAddOnResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let req = request.into_inner();

        // The add-on's own shape; a new product's for clients that send it there.
        let fee_structure =
            crate::pricecomponents::mapping::components::charge_structure_from_proto(
                req.fee_structure,
            )?;
        let product_ref = product_ref_from_proto(req.product, fee_structure.as_ref())?;
        self.credit_policy
            .ensure_credit_pricing(
                organization_id,
                tenant_id,
                fee_structure
                    .as_ref()
                    .or_else(|| product_ref.new_product_structure())
                    .is_some_and(|fs| fs.is_credit()),
            )
            .await?;
        let price_entries: Vec<PriceEntry> = if req.prices.is_empty() {
            price_entries_from_proto(req.price.into_iter().collect())?
        } else {
            price_inputs_from_proto(req.prices)?
                .into_iter()
                .map(PriceEntry::New)
                .collect()
        };
        if price_entries.is_empty() {
            return Err(Status::invalid_argument("price is required"));
        }

        let pf_id = match req.product_family_local_id.filter(|s| !s.is_empty()) {
            Some(id) => ProductFamilyId::from_proto(id)?,
            None => {
                self.store
                    .find_default_product_family(tenant_id)
                    .await
                    .map_err(Into::<AddOnApiError>::into)?
                    .id
            }
        };

        let entitlements = req
            .entitlements
            .into_iter()
            .map(entitlement_spec_from_proto)
            .collect::<Result<Vec<_>, _>>()?;

        let added = self
            .store
            .create_add_on_with_prices(
                req.name,
                product_ref,
                fee_structure,
                price_entries,
                req.description,
                req.self_serviceable,
                req.max_instances_per_subscription,
                tenant_id,
                pf_id,
                entitlements,
            )
            .await
            .map(|x| AddOnWrapper::from(x).0)
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(CreateAddOnResponse {
            add_on: Some(added),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_add_on(
        &self,
        request: Request<GetAddOnRequest>,
    ) -> Result<Response<GetAddOnResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let add_on_id = AddOnId::from_proto(&req.add_on_id)?;

        let add_on = self
            .store
            .get_add_on_by_id(tenant_id, add_on_id)
            .await
            .map(|x| AddOnWrapper::from(x).0)
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(GetAddOnResponse {
            add_on: Some(add_on),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn remove_add_on(
        &self,
        request: Request<RemoveAddOnRequest>,
    ) -> Result<Response<RemoveAddOnResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let add_on_id = AddOnId::from_proto(&req.add_on_id)?;

        self.store
            .archive_add_on(actor, add_on_id, tenant_id)
            .await
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(RemoveAddOnResponse {}))
    }

    #[tracing::instrument(skip_all)]
    async fn edit_add_on(
        &self,
        request: Request<EditAddOnRequest>,
    ) -> Result<Response<EditAddOnResponse>, Status> {
        let actor_typed = request.actor_typed()?;
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let add_on_id = AddOnId::from_proto(&req.add_on_id)?;

        let price_change = if !req.prices.is_empty() {
            Some(AddOnPriceChange::All(price_inputs_from_proto(req.prices)?))
        } else if let Some(entry) = req.price {
            price_entries_from_proto(vec![entry])?
                .into_iter()
                .next()
                .map(AddOnPriceChange::One)
        } else {
            None
        };

        let name = if req.name.is_empty() {
            None
        } else {
            Some(req.name)
        };

        let patch = AddOnPatch {
            id: add_on_id,
            tenant_id,
            name,
            description: req.description.map(Some),
            self_serviceable: req.self_serviceable,
            // -1 is the sentinel for "unlimited" (removes the cap).
            // None (absent field) means "don't change".
            max_instances_per_subscription: req
                .max_instances_per_subscription
                .map(|v| if v == -1 { None } else { Some(v) }),
        };

        let edited = self
            .store
            .update_add_on_with_prices(actor_typed, patch, price_change)
            .await
            .map(|x| AddOnWrapper::from(x).0)
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(EditAddOnResponse {
            add_on: Some(edited),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn attach_add_on_to_plan_version(
        &self,
        request: Request<AttachAddOnToPlanVersionRequest>,
    ) -> Result<Response<AttachAddOnToPlanVersionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let plan_version_id = PlanVersionId::from_proto(&req.plan_version_id)?;
        let add_on_id = AddOnId::from_proto(&req.add_on_id)?;
        let price_id = req
            .price_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(PriceId::from_proto)
            .transpose()?;

        let new = PlanVersionAddOnNew {
            plan_version_id,
            add_on_id,
            price_id,
            self_serviceable: req.self_serviceable,
            max_instances_per_subscription: req.max_instances_per_subscription,
            tenant_id,
        };

        let result = self
            .store
            .attach_add_on_to_plan_version(new)
            .await
            .map(|x| PlanVersionAddOnWrapper::from(x).0)
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(AttachAddOnToPlanVersionResponse {
            plan_version_add_on: Some(result),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn detach_add_on_from_plan_version(
        &self,
        request: Request<DetachAddOnFromPlanVersionRequest>,
    ) -> Result<Response<DetachAddOnFromPlanVersionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let plan_version_id = PlanVersionId::from_proto(&req.plan_version_id)?;
        let add_on_id = AddOnId::from_proto(&req.add_on_id)?;

        self.store
            .detach_add_on_from_plan_version(plan_version_id, add_on_id, tenant_id)
            .await
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(DetachAddOnFromPlanVersionResponse {}))
    }

    #[tracing::instrument(skip_all)]
    async fn list_plan_version_add_ons(
        &self,
        request: Request<ListPlanVersionAddOnsRequest>,
    ) -> Result<Response<ListPlanVersionAddOnsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let plan_version_id = PlanVersionId::from_proto(&req.plan_version_id)?;

        let result = self
            .store
            .list_plan_version_add_ons(plan_version_id, tenant_id)
            .await
            .map_err(Into::<AddOnApiError>::into)?;

        Ok(Response::new(ListPlanVersionAddOnsResponse {
            plan_version_add_ons: result
                .into_iter()
                .map(|x| PlanVersionAddOnWrapper::from(x).0)
                .collect(),
        }))
    }
}
