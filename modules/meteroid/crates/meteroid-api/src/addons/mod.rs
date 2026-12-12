use meteroid_app::credit_policy::CreditPolicy;
use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::addons::v1::add_ons_service_server::AddOnsServiceServer;
use meteroid_store::Store;
use std::sync::Arc;

mod error;
mod mapping;
mod service;

pub struct AddOnsServiceComponents {
    pub store: Store,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub credit_policy: Arc<dyn CreditPolicy>,
}

pub fn service(
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
    credit_policy: Arc<dyn CreditPolicy>,
) -> AddOnsServiceServer<AddOnsServiceComponents> {
    let inner = AddOnsServiceComponents {
        store,
        feature_resolver,
        credit_policy,
    };
    AddOnsServiceServer::new(inner)
}
