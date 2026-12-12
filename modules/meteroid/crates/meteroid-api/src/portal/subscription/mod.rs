use crate::portal::policy::Policies;
use meteroid_app::portal::self_service::PortalSelfService;
use meteroid_grpc::meteroid::portal::subscription::v1::portal_subscription_service_server::PortalSubscriptionServiceServer;
use meteroid_store::{Services, Store};
use std::sync::Arc;

mod error;
mod service;

pub struct PortalSubscriptionServiceComponents {
    pub store: Store,
    pub services: Services,
    pub policies: Policies,
    pub self_service: Arc<dyn PortalSelfService>,
}

pub fn service(
    store: Store,
    services: Services,
    policies: Policies,
    self_service: Arc<dyn PortalSelfService>,
) -> PortalSubscriptionServiceServer<PortalSubscriptionServiceComponents> {
    let inner = PortalSubscriptionServiceComponents {
        store,
        services,
        policies,
        self_service,
    };
    PortalSubscriptionServiceServer::new(inner)
}
