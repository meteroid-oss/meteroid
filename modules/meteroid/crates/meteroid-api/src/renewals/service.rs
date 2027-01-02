use common_domain::ids::SubscriptionId;
use common_grpc::middleware::server::auth::RequestExt;
use error_stack::Report;
use meteroid_app::errors;
use meteroid_domain::errors::StoreError;
use meteroid_grpc::meteroid::api::renewals::v1::{
    GetRenewalSettingsRequest, GetRenewalSettingsResponse, GetSubscriptionRenewalRequest,
    GetSubscriptionRenewalResponse, ListContractRenewalsRequest, ListContractRenewalsResponse,
    UpdateRenewalSettingsRequest, UpdateRenewalSettingsResponse,
    renewals_service_server::RenewalsService,
};
use meteroid_grpc_mapping::renewals::{
    lock_to_proto, notice_to_proto, renewal_to_proto, settings_to_proto,
};
use meteroid_store::repositories::SubscriptionInterface;
use meteroid_store::services::renewals;
use tonic::{Request, Response, Status};

use super::RenewalsServiceComponents;

fn store_status(report: Report<StoreError>) -> Status {
    errors::store_status("Error in renewals service", &report)
}

#[tonic::async_trait]
impl RenewalsService for RenewalsServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn get_renewal_settings(
        &self,
        request: Request<GetRenewalSettingsRequest>,
    ) -> Result<Response<GetRenewalSettingsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let settings = renewals::get_settings(&self.store, tenant_id)
            .await
            .map_err(store_status)?;
        Ok(Response::new(GetRenewalSettingsResponse {
            settings: Some(settings_to_proto(settings)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn update_renewal_settings(
        &self,
        request: Request<UpdateRenewalSettingsRequest>,
    ) -> Result<Response<UpdateRenewalSettingsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();
        let settings = renewals::update_settings(
            &self.store,
            tenant_id,
            req.checkpoints.map(|c| c.days),
            req.customer_reminder.map(|r| r.days),
        )
        .await
        .map_err(store_status)?;
        Ok(Response::new(UpdateRenewalSettingsResponse {
            settings: Some(settings_to_proto(settings)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_subscription_renewal(
        &self,
        request: Request<GetSubscriptionRenewalRequest>,
    ) -> Result<Response<GetSubscriptionRenewalResponse>, Status> {
        let tenant_id = request.tenant()?;
        let subscription_id = SubscriptionId::from_proto(request.into_inner().subscription_id)?;
        let today = self
            .store
            .get_subscription(tenant_id, subscription_id)
            .await
            .map_err(store_status)?
            .timezone_history
            .day_of(common_clock::now());
        let (renewal, notices) =
            renewals::subscription_renewal(&self.store, tenant_id, subscription_id, today)
                .await
                .map_err(store_status)?;
        Ok(Response::new(GetSubscriptionRenewalResponse {
            renewal: renewal.map(renewal_to_proto),
            notices: notices.into_iter().map(notice_to_proto).collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_contract_renewals(
        &self,
        request: Request<ListContractRenewalsRequest>,
    ) -> Result<Response<ListContractRenewalsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let within = match request.into_inner().within_days {
            0 => 90,
            days => days.min(365),
        };
        let upcoming =
            renewals::list_upcoming(&self.store, tenant_id, within, common_clock::now(), false)
                .await
                .map_err(store_status)?;
        let days = upcoming
            .iter()
            .map(|renewal| (renewal.subscription_id, renewal.as_of))
            .collect();
        let terms = renewals::list_contract_terms_on(&self.store, tenant_id, &days)
            .await
            .map_err(store_status)?;
        let renewals = upcoming
            .into_iter()
            .filter_map(|renewal| {
                let lock = lock_to_proto(&terms.get(&renewal.subscription_id)?.cancellation);
                let mut proto = renewal_to_proto(renewal);
                if let Some(term) = proto.term.as_mut() {
                    term.lock = lock.into();
                }
                Some(proto)
            })
            .collect();
        Ok(Response::new(ListContractRenewalsResponse { renewals }))
    }
}
