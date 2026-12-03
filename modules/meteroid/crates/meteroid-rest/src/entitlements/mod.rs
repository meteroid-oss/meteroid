use crate::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub mod mapping;
pub mod model;
#[cfg(test)]
mod parity;
pub mod router;

pub fn feature_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(router::list_features))
        .routes(routes!(router::create_feature))
        .routes(routes!(router::get_feature))
        .routes(routes!(router::update_feature))
        .routes(routes!(router::archive_feature))
        .routes(routes!(router::unarchive_feature))
}

pub fn entitlement_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(router::get_entitlement))
        .routes(routes!(router::update_entitlement))
        .routes(routes!(router::delete_entitlement))
}

pub fn entity_entitlement_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(router::list_plan_version_entitlements))
        .routes(routes!(router::create_plan_version_entitlements))
        .routes(routes!(router::list_add_on_entitlements))
        .routes(routes!(router::create_add_on_entitlements))
        .routes(routes!(router::list_subscription_entitlements))
        .routes(routes!(router::list_product_entitlements))
        .routes(routes!(router::create_product_entitlements))
}

/// v1's customer read, as v2.3.3 published it. The check, the overrides, the usage report and
/// the history are API v2's (`crate::v2::customers`, `crate::v2::entitlements`).
pub fn effective_entitlement_routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(router::get_entitlement_snapshot))
}
