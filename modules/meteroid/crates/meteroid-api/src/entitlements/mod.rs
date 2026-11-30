use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::entitlements::v1::entitlements_service_server::EntitlementsServiceServer;
use meteroid_store::{Services, Store};
use std::sync::Arc;

mod error;
pub mod mapping;
mod service;

pub struct EntitlementsComponents {
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub fn entitlements_service(
    store: Store,
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
) -> EntitlementsServiceServer<EntitlementsComponents> {
    EntitlementsServiceServer::new(EntitlementsComponents {
        store,
        services,
        feature_resolver,
    })
}
