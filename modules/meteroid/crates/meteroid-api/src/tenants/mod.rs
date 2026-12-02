use meteroid_grpc::meteroid::api::tenants::v1::tenants_service_server::TenantsServiceServer;
use meteroid_store::hooks::AnalyticsHook;
use meteroid_store::{Services, Store};
use std::sync::Arc;

use meteroid_app::features::Entitlements;
use meteroid_kit::{Sandboxes, TenantCurrenciesListener};

pub use meteroid_grpc_mapping::tenants::{error, mapping};
mod service;

pub struct TenantServiceComponents {
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub sandboxes: Arc<dyn Sandboxes>,
    pub currency_listeners: Vec<Arc<dyn TenantCurrenciesListener>>,
    pub analytics: Arc<dyn AnalyticsHook>,
}

pub fn service(
    store: Store,
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
    sandboxes: Arc<dyn Sandboxes>,
    currency_listeners: Vec<Arc<dyn TenantCurrenciesListener>>,
    analytics: Arc<dyn AnalyticsHook>,
) -> TenantsServiceServer<TenantServiceComponents> {
    let inner = TenantServiceComponents {
        store,
        services,
        feature_resolver,
        sandboxes,
        currency_listeners,
        analytics,
    };

    TenantsServiceServer::new(inner)
}
