use std::sync::Arc;

use meteroid_app::portal::self_service::PortalSelfService;
use meteroid_grpc::meteroid::api::selfserve::v1::portal_account_service_server::PortalAccountServiceServer;
use meteroid_store::Store;

mod service;

#[derive(Clone)]
pub struct PortalAccountServiceComponents {
    store: Store,
    self_service: Arc<dyn PortalSelfService>,
}

pub fn service(
    store: Store,
    self_service: Arc<dyn PortalSelfService>,
) -> PortalAccountServiceServer<PortalAccountServiceComponents> {
    PortalAccountServiceServer::new(PortalAccountServiceComponents {
        store,
        self_service,
    })
}
