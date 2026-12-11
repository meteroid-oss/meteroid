use meteroid_app::credit_policy::CreditPolicy;
use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::products::v1::products_service_server::ProductsServiceServer;
use meteroid_store::Store;
use std::sync::Arc;

mod error;
pub(crate) mod mapping;
mod service;

pub struct ProductServiceComponents {
    pub store: Store,
    #[allow(dead_code)] // credit packs are gated where a charge is created, not a product
    pub feature_resolver: Arc<dyn Entitlements>,
    pub credit_policy: Arc<dyn CreditPolicy>,
}

pub fn service(
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
    credit_policy: Arc<dyn CreditPolicy>,
) -> ProductsServiceServer<ProductServiceComponents> {
    let inner = ProductServiceComponents {
        store,
        feature_resolver,
        credit_policy,
    };
    ProductsServiceServer::new(inner)
}
