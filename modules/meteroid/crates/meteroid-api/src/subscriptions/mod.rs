use meteroid_app::credit_policy::CreditPolicy;
use std::sync::Arc;

use meteroid_app::features::Entitlements;
use meteroid_app::portal::self_service::PortalSelfService;
use meteroid_app::schedule_writes::ScheduleWrites;
use meteroid_grpc::meteroid::api::subscriptions::v1::subscriptions_service_server::SubscriptionsServiceServer;

use meteroid_store::{Services, Store};

pub mod error;
pub(crate) mod mapping;

pub use mapping::ext;

mod service;
pub(crate) mod trial;

pub use trial::service as trials_service;

pub struct SubscriptionServiceComponents {
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub credit_policy: Arc<dyn CreditPolicy>,
    pub self_service: Arc<dyn PortalSelfService>,
    pub schedule_writes: Arc<dyn ScheduleWrites>,
}

pub fn service(
    store: Store,
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
    credit_policy: Arc<dyn CreditPolicy>,
    self_service: Arc<dyn PortalSelfService>,
    schedule_writes: Arc<dyn ScheduleWrites>,
) -> SubscriptionsServiceServer<SubscriptionServiceComponents> {
    let inner = SubscriptionServiceComponents {
        store,
        services,
        feature_resolver,
        credit_policy,
        self_service,
        schedule_writes,
    };
    SubscriptionsServiceServer::new(inner)
}
