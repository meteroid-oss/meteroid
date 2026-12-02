use std::sync::Arc;

use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::purchaselinks::v1::purchase_links_service_server::PurchaseLinksServiceServer;
use meteroid_store::Store;

mod error;
pub mod mapping;
mod service;

pub struct PurchaseLinksServiceComponents {
    pub store: Store,
    pub public_url: String,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub fn service(
    store: Store,
    public_url: String,
    feature_resolver: Arc<dyn Entitlements>,
) -> PurchaseLinksServiceServer<PurchaseLinksServiceComponents> {
    let inner = PurchaseLinksServiceComponents {
        store,
        public_url: public_url.trim_end_matches('/').to_string(),
        feature_resolver,
    };
    PurchaseLinksServiceServer::new(inner)
}
