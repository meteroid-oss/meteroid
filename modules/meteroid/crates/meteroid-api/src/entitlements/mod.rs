use meteroid_app::credit_policy::CreditPolicy;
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
    pub credit_policy: Arc<dyn CreditPolicy>,
}

pub fn entitlements_service(
    store: Store,
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
    credit_policy: Arc<dyn CreditPolicy>,
) -> EntitlementsServiceServer<EntitlementsComponents> {
    EntitlementsServiceServer::new(EntitlementsComponents {
        store,
        services,
        feature_resolver,
        credit_policy,
    })
}
