use common_domain::ids::{OrganizationId, TenantId};
use common_grpc::middleware::server::auth::{AuthorizedAsTenant, TenantEnv};
use rate_limiter::middleware::axum::RateLimitState;
use rate_limiter::{BatchTooLarge, RateLimitConfig, RateLimitResult, RateLimiter};

use crate::AppState;
use crate::client::{AuthorizedAsCustomer, AuthorizedAsPublishable, CLIENT_API_PREFIX};
use meteroid_app::config::RestRateLimitConfig;
use meteroid_app::errors::RestApiError;
use meteroid_app::features::Entitlements;

/// Rate limiters for a single tenant environment (prod or non-prod).
#[derive(Clone)]
pub struct TenantEnvRateLimiters {
    pub api: RateLimiter,
    pub metering_api: RateLimiter,
    pub metering_eps: RateLimiter,
    /// Per customer, on the client API.
    pub client: RateLimiter,
    /// Per publishable key, on the client API's public routes.
    pub publishable: RateLimiter,
    pub usage_costs: RateLimiter,
    /// API v2's entitlement and wallet checks.
    pub checks: RateLimiter,
}

/// Holds separate rate limiters for production and non-production environments.
#[derive(Clone)]
pub struct RateLimiters {
    pub prod: TenantEnvRateLimiters,
    pub non_prod: TenantEnvRateLimiters,
}

const USAGE_COSTS_BUCKET: &str = "rest:usage_costs";
const NON_PROD_USAGE_COSTS_BUCKET: &str = "rest:non_prod:usage_costs";
const METERING_EPS_BUCKET: &str = "rest:metering:eps";
const NON_PROD_METERING_EPS_BUCKET: &str = "rest:non_prod:metering:eps";
const CHECKS_BUCKET: &str = "rest:checks";
const NON_PROD_CHECKS_BUCKET: &str = "rest:non_prod:checks";

/// An entitlement or wallet check of API v2: `…/entitlements/check`,
/// `…/entitlements/{feature}/check`, `…/wallets/check`.
pub fn is_check(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v2/customers/") else {
        return false;
    };
    let segments: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
    matches!(
        segments.as_slice(),
        [_, "entitlements", "check"] | [_, "entitlements", _, "check"] | [_, "wallets", "check"]
    )
}

/// Build the per-environment, pre-configured limiters used by both the
/// request-rate middleware and the in-handler EPS check.
pub fn build_rest_rate_limiters(base: &RateLimiter, config: &RestRateLimitConfig) -> RateLimiters {
    RateLimiters {
        prod: TenantEnvRateLimiters {
            api: base
                .with_config(RateLimitConfig::per_second(config.prod_rps).with_bucket("rest:api")),
            metering_api: base.with_config(
                RateLimitConfig::per_second(config.prod_metering_rps).with_bucket("rest:metering"),
            ),
            metering_eps: base.with_config(
                RateLimitConfig::per_second(config.prod_metering_eps)
                    .with_bucket(METERING_EPS_BUCKET),
            ),
            client: base.with_config(
                RateLimitConfig::per_second(config.client_prod_rps).with_bucket("rest:client"),
            ),
            publishable: base.with_config(
                RateLimitConfig::per_second(config.publishable_prod_rps)
                    .with_bucket("rest:client:public"),
            ),
            usage_costs: base.with_config(
                RateLimitConfig::per_minute(config.prod_usage_costs_rpm)
                    .with_bucket(USAGE_COSTS_BUCKET),
            ),
            checks: base.with_config(
                RateLimitConfig::per_second(config.prod_check_rps).with_bucket(CHECKS_BUCKET),
            ),
        },
        non_prod: TenantEnvRateLimiters {
            api: base.with_config(
                RateLimitConfig::per_second(config.non_prod_rps).with_bucket("rest:non_prod:api"),
            ),
            metering_api: base.with_config(
                RateLimitConfig::per_second(config.non_prod_metering_rps)
                    .with_bucket("rest:non_prod:metering"),
            ),
            metering_eps: base.with_config(
                RateLimitConfig::per_second(config.non_prod_metering_eps)
                    .with_bucket(NON_PROD_METERING_EPS_BUCKET),
            ),
            client: base.with_config(
                RateLimitConfig::per_second(config.client_non_prod_rps)
                    .with_bucket("rest:non_prod:client"),
            ),
            publishable: base.with_config(
                RateLimitConfig::per_second(config.publishable_non_prod_rps)
                    .with_bucket("rest:non_prod:client:public"),
            ),
            usage_costs: base.with_config(
                RateLimitConfig::per_minute(config.non_prod_usage_costs_rpm)
                    .with_bucket(NON_PROD_USAGE_COSTS_BUCKET),
            ),
            checks: base.with_config(
                RateLimitConfig::per_second(config.non_prod_check_rps)
                    .with_bucket(NON_PROD_CHECKS_BUCKET),
            ),
        },
    }
}

/// Build the axum middleware state for request-per-second rate limiting.
pub fn build_rate_limit_state(limiters: &RateLimiters) -> RateLimitState<String> {
    let limiters = limiters.clone();
    RateLimitState::new(move |req| {
        req.extensions().get::<AuthorizedAsTenant>().map(|auth| {
            // v2 forwards v1's event routes, under the same limits.
            let path = req.uri().path();
            let is_metering =
                path.starts_with("/api/v1/events/") || path.starts_with("/api/v2/events/");

            let env = match auth.tenant_env {
                TenantEnv::Production => &limiters.prod,
                TenantEnv::NonProduction => &limiters.non_prod,
            };
            let limiter = if is_metering {
                &env.metering_api
            } else if is_check(path) {
                &env.checks
            } else {
                &env.api
            };

            (auth.tenant_id.to_string(), limiter.clone())
        })
    })
    .with_filter(|path| path.starts_with("/api/"))
}

/// Client API requests are limited per customer, as they carry no tenant credential; the public
/// routes per publishable key, which every visitor of a site shares.
pub fn build_client_rate_limit_state(limiters: &RateLimiters) -> RateLimitState<String> {
    let limiters = limiters.clone();
    RateLimitState::new(move |req| {
        let customer = req.extensions().get::<AuthorizedAsCustomer>().map(|auth| {
            let limiter = match auth.tenant_env {
                TenantEnv::Production => &limiters.prod.client,
                TenantEnv::NonProduction => &limiters.non_prod.client,
            };
            (
                format!("{}:{}", auth.tenant_id, auth.customer_id),
                limiter.clone(),
            )
        });
        customer.or_else(|| {
            req.extensions()
                .get::<AuthorizedAsPublishable>()
                .map(|auth| {
                    let limiter = match auth.tenant_env {
                        TenantEnv::Production => &limiters.prod.publishable,
                        TenantEnv::NonProduction => &limiters.non_prod.publishable,
                    };
                    (format!("pk:{}", auth.key_id), limiter.clone())
                })
        })
    })
    .with_filter(|path| path.starts_with(CLIENT_API_PREFIX))
}

/// Check the per-event rate limit for the events ingestion endpoint: the environment's default,
/// unless the organization's `metering_eps_rate_limit` entitlement sets its own.
///
/// Consumes `event_count` tokens from the EPS bucket for the tenant's environment, independently
/// of the per-request RPS bucket. A batch above [`rate_limiter::MAX_GRANT_BUCKETS`] buckets is
/// refused whole (`413`), to be split: no reasonable wait would let it through.
pub async fn rate_limit_eps(
    limiters: &RateLimiters,
    entitlements: &dyn Entitlements,
    auth: &AuthorizedAsTenant,
    event_count: usize,
) -> Result<(), RestApiError> {
    let (limiter, bucket) = match auth.tenant_env {
        TenantEnv::Production => (&limiters.prod.metering_eps, METERING_EPS_BUCKET),
        TenantEnv::NonProduction => (
            &limiters.non_prod.metering_eps,
            NON_PROD_METERING_EPS_BUCKET,
        ),
    };
    let per_second = entitlements
        .resolve_tenant(auth.organization_id, auth.tenant_id)
        .await
        .metering_eps_rate_limit();
    let limiter = org_limiter(limiter, bucket, per_second.map(RateLimitConfig::per_second));

    match limiter
        .check_batch(&auth.tenant_id, event_count as f64)
        .await
    {
        Ok(RateLimitResult::Allowed { .. }) => Ok(()),
        Ok(RateLimitResult::RateLimited { retry_after, .. }) => {
            Err(RestApiError::RetryAfter(retry_after))
        }
        Err(BatchTooLarge { max }) => Err(RestApiError::PayloadTooLarge(format!(
            "A batch of {event_count} events is more than the events-per-second limit lets one \
             request count ({max}): split it into batches of at most {max} events"
        ))),
    }
}

/// Check the per-tenant quota of the usage reads, which read live usage: the environment's
/// default, unless the tenant's `usage_costs_rate_limit` entitlement sets its own.
pub async fn rate_limit_usage_costs(
    state: &AppState,
    auth: &AuthorizedAsTenant,
) -> Result<(), RestApiError> {
    rate_limit_usage_costs_of(
        state,
        auth.organization_id,
        auth.tenant_id,
        auth.tenant_env.clone(),
    )
    .await
}

/// As [`rate_limit_usage_costs`], for a tenant read without a tenant credential.
pub async fn rate_limit_usage_costs_of(
    state: &AppState,
    organization_id: OrganizationId,
    tenant_id: TenantId,
    tenant_env: TenantEnv,
) -> Result<(), RestApiError> {
    rate_limit_usage_costs_with(
        &state.rest_rate_limiters,
        state.feature_resolver.as_ref(),
        organization_id,
        tenant_id,
        tenant_env,
    )
    .await
}

/// As [`rate_limit_usage_costs_of`], on limiters built outside the API's state.
pub async fn rate_limit_usage_costs_with(
    limiters: &RateLimiters,
    entitlements: &dyn Entitlements,
    organization_id: OrganizationId,
    tenant_id: TenantId,
    tenant_env: TenantEnv,
) -> Result<(), RestApiError> {
    let (limiter, bucket) = match tenant_env {
        TenantEnv::Production => (&limiters.prod.usage_costs, USAGE_COSTS_BUCKET),
        TenantEnv::NonProduction => (&limiters.non_prod.usage_costs, NON_PROD_USAGE_COSTS_BUCKET),
    };
    let per_minute = entitlements
        .resolve_tenant(organization_id, tenant_id)
        .await
        .usage_costs_rate_limit();
    let limiter = org_limiter(limiter, bucket, per_minute.map(RateLimitConfig::per_minute));

    match limiter.check(&tenant_id).await {
        RateLimitResult::Allowed { .. } => Ok(()),
        RateLimitResult::RateLimited { retry_after, .. } => {
            Err(RestApiError::RetryAfter(retry_after))
        }
    }
}

/// The environment's limiter, or one at the organization's own rate in the same bucket.
fn org_limiter(default: &RateLimiter, bucket: &str, rate: Option<RateLimitConfig>) -> RateLimiter {
    match rate {
        Some(rate) => default.with_config(rate.with_bucket(bucket)),
        None => default.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_organization_rate_replaces_the_default_in_the_same_bucket() {
        let limiters =
            build_rest_rate_limiters(&RateLimiter::default(), &RestRateLimitConfig::default());
        let default = &limiters.prod.usage_costs;

        let kept = org_limiter(default, USAGE_COSTS_BUCKET, None);
        assert_eq!(kept.config().capacity, 600.0);

        let overridden = org_limiter(
            default,
            USAGE_COSTS_BUCKET,
            Some(RateLimitConfig::per_minute(1_200)),
        );
        assert_eq!(overridden.config().capacity, 1_200.0);
        assert_eq!(overridden.config().refill_rate, 20.0);
        assert_eq!(
            overridden.config().bucket.as_deref(),
            default.config().bucket.as_deref()
        );
    }

    #[test]
    fn an_organization_eps_replaces_the_default_in_the_same_bucket() {
        let limiters =
            build_rest_rate_limiters(&RateLimiter::default(), &RestRateLimitConfig::default());
        let default = &limiters.prod.metering_eps;
        assert_eq!(default.config().capacity, 5_000.0);

        let overridden = org_limiter(
            default,
            METERING_EPS_BUCKET,
            Some(RateLimitConfig::per_second(50_000)),
        );
        assert_eq!(overridden.config().capacity, 50_000.0);
        assert_eq!(overridden.config().refill_rate, 50_000.0);
        assert_eq!(
            overridden.config().bucket.as_deref(),
            default.config().bucket.as_deref()
        );
    }

    #[test]
    fn checks_take_a_bucket_of_their_own() {
        assert!(is_check("/api/v2/customers/cus_1/entitlements/check"));
        assert!(is_check("/api/v2/customers/acme/entitlements/sso/check"));
        assert!(is_check("/api/v2/customers/acme/wallets/check"));
        assert!(!is_check("/api/v2/customers/acme/entitlements"));
        assert!(!is_check("/api/v1/customers/acme/wallets/check"));
        assert!(!is_check("/api/v2/coupons/SPRING/check"));
        assert!(!is_check(
            "/api/v2/customers/acme/entitlements/resources/site/check"
        ));
        assert!(!is_check(
            "/api/v2/customers/acme/resources/entitlements/check"
        ));
        let limiters =
            build_rest_rate_limiters(&RateLimiter::default(), &RestRateLimitConfig::default());
        assert_eq!(limiters.prod.checks.config().capacity, 1_000.0);
        assert_eq!(
            limiters.prod.checks.config().bucket.as_deref(),
            Some(CHECKS_BUCKET)
        );
    }
}
