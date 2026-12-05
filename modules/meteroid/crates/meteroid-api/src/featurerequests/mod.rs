//! Feature requests: customers asking for features, a trial or more of a limit, and the answer.
use meteroid_grpc::meteroid::api::featurerequests::v1::feature_requests_service_server::FeatureRequestsServiceServer;
use meteroid_store::Store;

mod mapping;
mod service;

#[derive(Clone)]
pub struct FeatureRequestsServiceComponents {
    store: Store,
}

pub fn service(store: Store) -> FeatureRequestsServiceServer<FeatureRequestsServiceComponents> {
    FeatureRequestsServiceServer::new(FeatureRequestsServiceComponents { store })
}
