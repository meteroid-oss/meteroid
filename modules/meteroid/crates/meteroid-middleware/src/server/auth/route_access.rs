use common_domain::rbac::RolePermissions;
use common_grpc::GrpcServiceMethod;

use super::rbac::{RouteAuth, method_auth};

/// Whether `permissions` may call `service`/`method` (full service name) under core's registry,
/// so a handler shows what only that route's callers may see. A service core does not classify
/// resolves to `false`.
pub fn permits(permissions: &RolePermissions, service: &str, method: &str) -> bool {
    let sm = GrpcServiceMethod {
        service: service.to_string(),
        method: method.to_string(),
    };
    match method_auth(&sm) {
        Some(RouteAuth::Requires(permission)) => permissions.contains(permission),
        Some(RouteAuth::RequiresAny(any)) => any.iter().any(|p| permissions.contains(*p)),
        Some(RouteAuth::Public | RouteAuth::Authenticated) => true,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNELS: &str = "meteroid.api.notifications.v1.NotificationChannelsService";

    #[test]
    fn follows_the_route_the_method_names() {
        assert!(permits(
            &RolePermissions::All,
            CHANNELS,
            "UpdateNotificationChannel"
        ));
        assert!(!permits(
            &RolePermissions::read_only(),
            CHANNELS,
            "UpdateNotificationChannel"
        ));
        assert!(!permits(
            &RolePermissions::All,
            "meteroid.api.ghost.v1.GhostService",
            "Get"
        ));
    }
}
