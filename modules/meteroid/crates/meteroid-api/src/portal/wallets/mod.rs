use meteroid_app::credit_policy::CreditPolicy;
use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::portal::wallets::v1::portal_wallets_service_server::PortalWalletsServiceServer;
use meteroid_store::{Services, Store};
use std::sync::Arc;

pub(crate) mod mapping;
mod service;

pub struct PortalWalletsServiceComponents {
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub credit_policy: Arc<dyn CreditPolicy>,
}

pub fn service(
    store: Store,
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
    credit_policy: Arc<dyn CreditPolicy>,
) -> PortalWalletsServiceServer<PortalWalletsServiceComponents> {
    PortalWalletsServiceServer::new(PortalWalletsServiceComponents {
        store,
        services,
        feature_resolver,
        credit_policy,
    })
}
