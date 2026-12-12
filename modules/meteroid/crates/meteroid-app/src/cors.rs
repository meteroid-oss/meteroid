use http::header::HeaderName;
use std::time::Duration;
use tower_http::cors::{AllowOrigin, CorsLayer};

const DEFAULT_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const DEFAULT_EXPOSED_HEADERS: [&str; 11] = [
    "grpc-status",
    "grpc-message",
    "grpc-status-details-bin",
    "retry-after",
    "ratelimit-limit",
    "ratelimit-remaining",
    "ratelimit-reset",
    // API v2 and the client API: the version served and the id to quote to support.
    "meteroid-version",
    "request-id",
    "idempotent-replayed",
    // The client API's validators, which a browser SDK revalidates with `If-None-Match`.
    "etag",
];
const DEFAULT_ALLOW_HEADERS: [&str; 13] = [
    "x-grpc-web",
    "content-type",
    "x-user-agent",
    "grpc-timeout",
    "x-api-key",
    "authorization",
    "x-md-context",
    "x-portal-token",
    "meteroid-version",
    // What the generated SDKs send: the client API's from a browser.
    "idempotency-key",
    "if-none-match",
    "meteroid-req-id",
    "meteroid-retry-count",
];

pub fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::mirror_request())
        .allow_credentials(true)
        .max_age(DEFAULT_MAX_AGE)
        .expose_headers(
            DEFAULT_EXPOSED_HEADERS
                .iter()
                .copied()
                .map(HeaderName::from_static)
                .collect::<Vec<HeaderName>>(),
        )
        .allow_headers(
            DEFAULT_ALLOW_HEADERS
                .iter()
                .copied()
                .map(HeaderName::from_static)
                .collect::<Vec<HeaderName>>(),
        )
}
