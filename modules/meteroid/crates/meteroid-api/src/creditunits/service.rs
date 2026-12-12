use common_domain::ids::{CreditUnitId, TenantId};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain::credit_units as domain;
use meteroid_grpc::meteroid::api::creditunits::v1::{
    CreditUnit, GetCreditUnitRequest, GetCreditUnitResponse, ListCreditUnitPricesRequest,
    ListCreditUnitPricesResponse, ListCreditUnitsRequest, ListCreditUnitsResponse,
    credit_units_service_server::CreditUnitsService,
};
use meteroid_grpc_mapping::creditunits as mapping;
use meteroid_store::repositories::CreditUnitsInterface;
use tonic::{Request, Response, Status};

use crate::creditunits::error::CreditUnitsApiError;

use super::CreditUnitsServiceComponents;

impl CreditUnitsServiceComponents {
    /// The unit with its active selling prices.
    async fn view(
        &self,
        tenant: TenantId,
        unit: domain::CreditUnit,
    ) -> Result<CreditUnit, CreditUnitsApiError> {
        let prices = self
            .store
            .list_credit_unit_prices(tenant, vec![unit.id], false)
            .await?;
        Ok(mapping::domain_to_proto(unit, &prices))
    }
}

#[tonic::async_trait]
impl CreditUnitsService for CreditUnitsServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn list_credit_units(
        &self,
        request: Request<ListCreditUnitsRequest>,
    ) -> Result<Response<ListCreditUnitsResponse>, Status> {
        let tenant = request.tenant()?;
        let include_archived = request.get_ref().include_archived;

        let units = self
            .store
            .list_credit_units(tenant, include_archived)
            .await
            .map_err(Into::<CreditUnitsApiError>::into)?;
        let prices = self
            .store
            .list_credit_unit_prices(tenant, units.iter().map(|unit| unit.id).collect(), false)
            .await
            .map_err(Into::<CreditUnitsApiError>::into)?;
        let units = units
            .into_iter()
            .map(|unit| mapping::domain_to_proto(unit, &prices))
            .collect();

        Ok(Response::new(ListCreditUnitsResponse { units }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_credit_unit(
        &self,
        request: Request<GetCreditUnitRequest>,
    ) -> Result<Response<GetCreditUnitResponse>, Status> {
        let tenant = request.tenant()?;
        let id = CreditUnitId::from_proto(request.into_inner().id)?;

        let unit = self
            .store
            .get_credit_unit(tenant, id)
            .await
            .map_err(Into::<CreditUnitsApiError>::into)?;

        Ok(Response::new(GetCreditUnitResponse {
            unit: Some(self.view(tenant, unit).await?),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_credit_unit_prices(
        &self,
        request: Request<ListCreditUnitPricesRequest>,
    ) -> Result<Response<ListCreditUnitPricesResponse>, Status> {
        let tenant = request.tenant()?;
        let req = request.into_inner();
        let id = CreditUnitId::from_proto(req.credit_unit_id)?;
        self.store
            .get_credit_unit(tenant, id)
            .await
            .map_err(Into::<CreditUnitsApiError>::into)?;
        let prices = self
            .store
            .list_credit_unit_prices(tenant, vec![id], req.include_archived)
            .await
            .map_err(Into::<CreditUnitsApiError>::into)?;
        Ok(Response::new(ListCreditUnitPricesResponse {
            prices: prices.iter().map(mapping::price_to_proto).collect(),
        }))
    }
}
