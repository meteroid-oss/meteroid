use tonic::{Request, Response, Status};

use common_domain::ids::ApiTokenId;
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain as domain;
use meteroid_grpc::meteroid::api::apitokens::v1::{
    CreateApiTokenRequest, CreateApiTokenResponse, CreatePublishableKeyRequest,
    CreatePublishableKeyResponse, ListApiTokensRequest, ListApiTokensResponse,
    RevokeApiTokenRequest, RevokeApiTokenResponse, RollApiTokenRequest, RollApiTokenResponse,
    api_tokens_service_server::ApiTokensService,
};
use meteroid_store::repositories::api_tokens::ApiTokensInterface;

use crate::apitokens::error::ApiTokenApiError;

use super::{ApiTokensServiceComponents, mapping};

/// The pinned key is installed again at every boot: a roll or a revocation would come undone.
fn refuse_pinned(
    pinned: Option<ApiTokenId>,
    token_id: ApiTokenId,
    done: &str,
) -> Result<(), Status> {
    if pinned == Some(token_id) {
        return Err(Status::failed_precondition(format!(
            "This key is pinned by INSTANCE_BOOTSTRAP_API_KEY and installed again at every \
             restart, so it cannot be {done} here: set a new INSTANCE_BOOTSTRAP_API_KEY and \
             restart to replace it"
        )));
    }
    Ok(())
}

#[tonic::async_trait]
impl ApiTokensService for ApiTokensServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn list_api_tokens(
        &self,
        request: Request<ListApiTokensRequest>,
    ) -> Result<Response<ListApiTokensResponse>, Status> {
        let tenant_id = request.tenant()?;

        let domain_api_tokens: Vec<domain::api_tokens::ApiToken> = self
            .store
            .find_api_tokens_by_tenant_id(tenant_id)
            .await
            .map_err(|e| {
                ApiTokenApiError::StoreError(
                    "unable to list api tokens".to_string(),
                    Box::new(e.into_error()),
                )
            })?;

        let result = domain_api_tokens
            .into_iter()
            .map(mapping::api_token::domain_to_api)
            .collect();

        Ok(Response::new(ListApiTokensResponse { api_tokens: result }))
    }

    #[tracing::instrument(skip_all)]
    async fn create_api_token(
        &self,
        request: Request<CreateApiTokenRequest>,
    ) -> Result<Response<CreateApiTokenResponse>, Status> {
        let actor_typed = request.actor_typed()?;
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let permissions = req
            .permissions
            .map(mapping::api_token::permissions_from_api)
            .transpose()
            .map_err(ApiTokenApiError::InvalidArgument)?;

        let (api_key, res) = self
            .store
            .insert_api_token_with_policy(
                actor_typed,
                domain::ApiTokenNew {
                    name: req.name,
                    tenant_id,
                },
                domain::SecretKeyPolicy {
                    permissions,
                    lifetime_days: req.lifetime_days,
                },
            )
            .await
            .map_err(ApiTokenApiError::from)?;

        let response = CreateApiTokenResponse {
            api_key,
            details: Some(mapping::api_token::domain_to_api(res)),
        };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all)]
    async fn create_publishable_key(
        &self,
        request: Request<CreatePublishableKeyRequest>,
    ) -> Result<Response<CreatePublishableKeyResponse>, Status> {
        let actor_typed = request.actor_typed()?;
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let res = self
            .store
            .insert_publishable_key(
                actor_typed,
                domain::ApiTokenNew {
                    name: req.name,
                    tenant_id,
                },
                req.allowed_origins,
            )
            .await
            .map_err(ApiTokenApiError::from)?;

        Ok(Response::new(CreatePublishableKeyResponse {
            details: Some(mapping::api_token::domain_to_api(res)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn roll_api_token(
        &self,
        request: Request<RollApiTokenRequest>,
    ) -> Result<Response<RollApiTokenResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let token_id = common_domain::ids::ApiTokenId::from_proto(&req.id)?;
        refuse_pinned(self.pinned, token_id, "rolled")?;
        let grace = chrono::Duration::hours(req.grace_period_hours.into());

        let (api_key, token) = self
            .store
            .roll_api_token(actor, &token_id, tenant_id, grace)
            .await
            .map_err(ApiTokenApiError::from)?;

        Ok(Response::new(RollApiTokenResponse {
            api_key,
            details: Some(mapping::api_token::domain_to_api(token)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn revoke_api_token(
        &self,
        request: Request<RevokeApiTokenRequest>,
    ) -> Result<Response<RevokeApiTokenResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let token_id = common_domain::ids::ApiTokenId::from_proto(&req.id)?;
        refuse_pinned(self.pinned, token_id, "revoked")?;

        self.store
            .delete_api_token(actor, &token_id, tenant_id)
            .await
            .map_err(|e| {
                ApiTokenApiError::StoreError(
                    "Unable to revoke api token".to_string(),
                    Box::new(e.into_error()),
                )
            })?;

        Ok(Response::new(RevokeApiTokenResponse {}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[test]
    fn the_pinned_key_is_neither_rolled_nor_revoked() {
        let pinned = ApiTokenId::new();
        let refused = refuse_pinned(Some(pinned), pinned, "rolled").unwrap_err();
        assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
        assert!(refused.message().contains("INSTANCE_BOOTSTRAP_API_KEY"));
        assert!(refuse_pinned(Some(pinned), ApiTokenId::new(), "rolled").is_ok());
        assert!(refuse_pinned(None, pinned, "revoked").is_ok());
    }
}
