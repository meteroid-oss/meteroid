use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::productfamilies::v1::product_families_service_server::ProductFamiliesServiceServer;
use meteroid_store::Store;
use std::sync::Arc;

mod error;
mod mapping;
mod service;

pub struct ProductFamilyServiceComponents {
    pub store: Store,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub fn service(
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
) -> ProductFamiliesServiceServer<ProductFamilyServiceComponents> {
    let inner = ProductFamilyServiceComponents {
        store,
        feature_resolver,
    };
    ProductFamiliesServiceServer::new(inner)
}
