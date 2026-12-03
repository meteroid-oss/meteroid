use crate::billablemetrics::mapping::metric::ServerBillableMetricWrapper;
use crate::internal::InternalServiceComponents;
use crate::internal::error::InternalApiError;
use common_domain::ids::{ApiTokenId, TenantId};
use error_stack::Report;
use meteroid_domain::api_key_permissions::{ApiResource, key_allows};
use meteroid_domain::errors::StoreError;
use meteroid_grpc::meteroid::api::billablemetrics::v1::BillableMetric;
use meteroid_grpc::meteroid::internal::v1::internal_service_server::InternalService;
use meteroid_grpc::meteroid::internal::v1::{
    GetBillingClockRequest, GetBillingClockResponse, ListBillableMetricsRequest,
    ListBillableMetricsResponse, ReportApiKeyUsageRequest, ReportApiKeyUsageResponse,
    ResolveApiKeyRequest, ResolveApiKeyResponse, ResolveCustomerAliasesRequest,
    ResolveCustomerAliasesResponse, ResolvedId,
};
use meteroid_store::repositories::api_tokens::ApiTokensInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::customers::CustomersInterface;
use tonic::{Request, Response, Status};

#[tonic::async_trait]
impl InternalService for InternalServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn resolve_customer_aliases(
        &self,
        request: Request<ResolveCustomerAliasesRequest>,
    ) -> Result<Response<ResolveCustomerAliasesResponse>, Status> {
        let inner = request.into_inner();

        let tenant_id = TenantId::from_proto(inner.tenant_id)?;

        let resolved = self
            .store
            .resolve_customer_refs(tenant_id, inner.aliases.clone())
            .await
            .map_err(Into::<InternalApiError>::into)?;

        let customers: Vec<ResolvedId> = resolved
            .iter()
            .map(|(raw, brief)| ResolvedId {
                alias: raw.clone(),
                local_id: brief.id.to_string(),
            })
            .collect();

        let unresolved_aliases: Vec<String> = inner
            .aliases
            .into_iter()
            .filter(|raw| !resolved.contains_key(raw))
            .collect();

        Ok(Response::new(ResolveCustomerAliasesResponse {
            customers,
            unresolved_aliases,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn resolve_api_key(
        &self,
        request: Request<ResolveApiKeyRequest>,
    ) -> Result<Response<ResolveApiKeyResponse>, Status> {
        let inner = request.into_inner();

        let api_token_id = ApiTokenId::from_proto(inner.api_key_id)?;

        let res = self
            .store
            .get_api_token_by_id_for_validation(&api_token_id)
            .await
            .map_err(Into::<InternalApiError>::into)?;

        Ok(Response::new(ResolveApiKeyResponse {
            tenant_id: res.tenant_id.to_string(),
            organization_id: res.organization_id.to_string(),
            hash: res.hash,
            environment: crate::tenants::mapping::tenants::environment_to_grpc(res.environment)
                as i32,
            keep_last_events: res.keep_last_events,
            ingest_denied: !key_allows(res.permissions.as_ref(), ApiResource::Usage, true),
            expires_at_unix: res.expires_at.map(|at| at.and_utc().timestamp()),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn report_api_key_usage(
        &self,
        request: Request<ReportApiKeyUsageRequest>,
    ) -> Result<Response<ReportApiKeyUsageResponse>, Status> {
        let inner = request.into_inner();

        let api_token_id = ApiTokenId::from_proto(inner.api_key_id)?;

        self.store
            .report_api_token_usage(&api_token_id)
            .await
            .map_err(Into::<InternalApiError>::into)?;

        Ok(Response::new(ReportApiKeyUsageResponse {}))
    }

    #[tracing::instrument(skip_all)]
    async fn list_billable_metrics(
        &self,
        request: Request<ListBillableMetricsRequest>,
    ) -> Result<Response<ListBillableMetricsResponse>, Status> {
        let inner = request.into_inner();
        let tenant_id = TenantId::from_proto(inner.tenant_id)?;

        let items = self
            .store
            .list_billable_metrics_by_code(tenant_id, inner.code)
            .await
            .map_err(Into::<InternalApiError>::into)?
            .into_iter()
            .map(|bm| ServerBillableMetricWrapper::try_from(bm).map(|v| v.0))
            .collect::<Vec<Result<BillableMetric, Report<StoreError>>>>()
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .map_err(Into::<InternalApiError>::into)?;

        Ok(Response::new(ListBillableMetricsResponse { items }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_billing_clock(
        &self,
        _request: Request<GetBillingClockRequest>,
    ) -> Result<Response<GetBillingClockResponse>, Status> {
        let offset_micros = common_clock::travel::offset()
            .num_microseconds()
            .unwrap_or_default();
        Ok(Response::new(GetBillingClockResponse { offset_micros }))
    }
}
