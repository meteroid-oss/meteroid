use std::sync::Arc;

use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::selfserve::v1::portal_account_service_server::PortalAccountServiceServer;
use meteroid_store::Store;

mod service;

#[derive(Clone)]
pub struct PortalAccountServiceComponents {
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
}

pub fn service(
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
) -> PortalAccountServiceServer<PortalAccountServiceComponents> {
    PortalAccountServiceServer::new(PortalAccountServiceComponents {
        store,
        feature_resolver,
    })
}
