use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::stats::v1::stats_service_server::StatsServiceServer;
use meteroid_store::repositories::revenue_stats::RevenueStats;
use meteroid_store::{Services, Store};
use std::sync::Arc;

mod home_attention;
mod home_figures;
mod home_movers;
mod home_outlook;
mod mapping;
mod service;

pub struct StatsServiceComponents {
    pub store: Store,
    pub services: Services,
    pub revenue_stats: Arc<dyn RevenueStats>,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub fn service(
    store: Store,
    services: Services,
    revenue_stats: Arc<dyn RevenueStats>,
    feature_resolver: Arc<dyn Entitlements>,
) -> StatsServiceServer<StatsServiceComponents> {
    let inner = StatsServiceComponents {
        store,
        services,
        revenue_stats,
        feature_resolver,
    };
    StatsServiceServer::new(inner)
}
