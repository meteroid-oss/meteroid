use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::features::{PORTAL_SELF_SERVICE_NOT_IN_PLAN, ensure_change_allowed, gates};
use meteroid_domain::portal_policy::{AccountAction, Action, PortalAccess};
use meteroid_grpc::meteroid::api::selfserve::v1::portal_account_service_server::PortalAccountService;
use meteroid_grpc::meteroid::api::selfserve::v1::{
    GetPortalAccountRequest, GetPortalAccountResponse, SavePortalAccountRequest,
    SavePortalAccountResponse,
};
use meteroid_grpc_mapping::portal_policy::{account_from_proto, account_to_proto};
use meteroid_store::repositories::PortalPoliciesInterface;
use tonic::{Request, Response, Status};

use super::PortalAccountServiceComponents;

fn status(report: error_stack::Report<meteroid_domain::errors::StoreError>) -> Status {
    meteroid_app::errors::store_status("Error in the portal account service", &report)
}

#[tonic::async_trait]
impl PortalAccountService for PortalAccountServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn get_portal_account(
        &self,
        request: Request<GetPortalAccountRequest>,
    ) -> Result<Response<GetPortalAccountResponse>, Status> {
        let tenant_id = request.tenant()?;
        let settings = self
            .store
            .portal_account_settings(tenant_id)
            .await
            .map_err(status)?;
        // Every action specified, unset ones at their defaults.
        let mut shown = settings.clone();
        for action in AccountAction::ALL.iter().copied() {
            if shown.actions.get(action).is_none() {
                shown.actions.set(action, Some(action.default_access()));
            }
        }
        Ok(Response::new(GetPortalAccountResponse {
            account: Some(account_to_proto(&shown)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn save_portal_account(
        &self,
        request: Request<SavePortalAccountRequest>,
    ) -> Result<Response<SavePortalAccountResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization = request.organization()?;
        let settings = account_from_proto(request.into_inner().account);
        // Restricting payment methods or billing details is part of portal self-service.
        let restricts = [
            AccountAction::ManagePaymentMethods,
            AccountAction::EditBillingDetails,
        ]
        .iter()
        .any(|action| {
            settings
                .actions
                .get(*action)
                .is_some_and(|access| access != PortalAccess::Allowed)
        });
        ensure_change_allowed(
            self.feature_resolver.as_ref(),
            organization,
            tenant_id,
            gates::PORTAL_SELF_SERVICE,
            restricts,
            PORTAL_SELF_SERVICE_NOT_IN_PLAN,
        )
        .await?;
        let saved = self
            .store
            .save_portal_account_settings(tenant_id, settings)
            .await
            .map_err(status)?;
        Ok(Response::new(SavePortalAccountResponse {
            account: Some(account_to_proto(&saved)),
        }))
    }
}
