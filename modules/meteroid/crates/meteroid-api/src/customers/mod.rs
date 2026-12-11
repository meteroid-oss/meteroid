use std::sync::Arc;

use meteroid_grpc::meteroid::api::customers::v1::customers_service_server::CustomersServiceServer;
use meteroid_store::{Services, Store};
use secrecy::SecretString;

use meteroid_app::features::Entitlements;
use meteroid_app::portal::self_service::PortalSelfService;

pub use meteroid_grpc_mapping::customers::{error, mapping};
mod service;

pub struct CustomerServiceComponents {
    pub store: Store,
    pub service: Services,
    pub jwt_secret: SecretString,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub self_service: Arc<dyn PortalSelfService>,
}

pub fn service(
    store: Store,
    service: Services,
    jwt_secret: SecretString,
    feature_resolver: Arc<dyn Entitlements>,
    self_service: Arc<dyn PortalSelfService>,
) -> CustomersServiceServer<CustomerServiceComponents> {
    let inner = CustomerServiceComponents {
        store,
        service,
        jwt_secret,
        feature_resolver,
        self_service,
    };
    CustomersServiceServer::new(inner)
}
