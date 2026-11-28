use std::sync::Arc;

use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::coupons::v1::coupons_service_server::CouponsServiceServer;
use meteroid_store::{Services, Store};

mod error;
pub mod mapping;
mod service;

pub struct CouponsServiceComponents {
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub fn service(
    store: Store,
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
) -> CouponsServiceServer<CouponsServiceComponents> {
    CouponsServiceServer::new(CouponsServiceComponents {
        store,
        services,
        feature_resolver,
    })
}
