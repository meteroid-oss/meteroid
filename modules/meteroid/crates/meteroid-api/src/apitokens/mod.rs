use common_domain::ids::ApiTokenId;
use meteroid_grpc::meteroid::api::apitokens::v1::api_tokens_service_server::ApiTokensServiceServer;
use meteroid_store::Store;

mod error;
mod mapping;
mod service;

pub struct ApiTokensServiceComponents {
    pub store: Store,
    /// The key `INSTANCE_BOOTSTRAP_API_KEY` pins, which every boot installs again.
    pub pinned: Option<ApiTokenId>,
}

pub fn service(
    store: Store,
    pinned: Option<ApiTokenId>,
) -> ApiTokensServiceServer<ApiTokensServiceComponents> {
    let inner = ApiTokensServiceComponents { store, pinned };
    ApiTokensServiceServer::new(inner)
}
