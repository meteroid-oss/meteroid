use common_grpc::GrpcServiceMethod;
use common_grpc::middleware::common::auth::API_KEY_HEADER;

use common_grpc::middleware::client::LayeredClientService;
use common_grpc::middleware::server::auth::api_token_validator::{
    ApiTokenSecretDigest, ApiTokenValidator,
};
use futures::TryFutureExt;
use futures::future::BoxFuture;
use hyper::{HeaderMap, Request, Response};
use quick_cache::sync::Cache;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tonic::body::Body;
use tonic::{Code, Status};
use tower::{BoxError, Service};
use tower_layer::Layer;
use tracing::{error, log, warn};

use common_grpc::middleware::common::filters::Filter;

use common_domain::ids::{ApiTokenId, OrganizationId, TenantId};
use common_grpc::middleware::server::auth::{
    AuthenticatedState, AuthorizedAsTenant, AuthorizedState, TenantActor, TenantEnv,
};
use meteroid_grpc::meteroid::api::tenants::v1::TenantEnvironmentEnum;
use meteroid_grpc::meteroid::internal::v1::internal_service_client::InternalServiceClient;
use meteroid_grpc::meteroid::internal::v1::{ReportApiKeyUsageRequest, ResolveApiKeyRequest};
use uuid::Uuid;

/// Set on API-key requests by [`ApiAuthMiddleware`], read by the ingest path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TenantIngestSettings {
    pub keep_last_events: bool,
}

#[derive(Clone)]
struct ResolvedApiKey {
    organization_id: OrganizationId,
    tenant_id: TenantId,
    tenant_env: TenantEnv,
    settings: TenantIngestSettings,
    ingest_denied: bool,
    expires_at_unix: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ApiAuthMiddleware<S> {
    inner: S,
    filter: Option<Filter>,
    internal_client: InternalServiceClient<LayeredClientService>,
}

#[derive(Debug, Clone)]
pub struct ExternalApiAuthLayer {
    internal_client: InternalServiceClient<LayeredClientService>,
    filter: Option<Filter>,
}

impl ExternalApiAuthLayer {
    #[allow(clippy::new_without_default)]
    pub fn new(internal_client: InternalServiceClient<LayeredClientService>) -> Self {
        ExternalApiAuthLayer {
            internal_client,
            filter: None,
        }
    }

    pub fn filter(mut self, filter: Filter) -> Self {
        self.filter = Some(filter);
        self
    }
}

impl<S> Layer<S> for ExternalApiAuthLayer {
    type Service = ApiAuthMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ApiAuthMiddleware {
            inner,
            filter: self.filter,
            internal_client: self.internal_client.clone(),
        }
    }
}

impl<S, ReqBody> Service<Request<ReqBody>> for ApiAuthMiddleware<S>
where
    S: Service<Request<ReqBody>, Response = Response<Body>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Into<BoxError>,
    ReqBody: Send + 'static,
{
    type Response = S::Response;
    type Error = BoxError;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx).map_err(Into::into)
    }

    fn call(&mut self, mut request: Request<ReqBody>) -> Self::Future {
        if !self.filter.is_none_or(|f| f(request.uri().path())) {
            let mut inner = self.inner.clone();
            return Box::pin(async move { inner.call(request).await.map_err(Into::into) });
        }

        // tonic wraps services in `tower::buffer::Buffer`; swap in a clone so the readied
        // service is the one we call. See tower-rs/tower#547 (comment 767629149).
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);

        let _sm = GrpcServiceMethod::extract(request.uri());

        let metadata = request.headers().clone();
        let internal_client = self.internal_client.clone();

        let future = async move {
            let (authenticated_state, settings) = if metadata.contains_key(API_KEY_HEADER) {
                validate_api_key(&metadata, &internal_client)
                    .await
                    .map_err(|e| BoxError::from(e) as BoxError)
            } else {
                Err(Box::new(Status::unauthenticated("No authentication provided")) as BoxError)
            }?;

            let authorized_state = match authenticated_state {
                AuthenticatedState::ApiKey {
                    tenant_id,
                    id,
                    organization_id,
                    tenant_env,
                } => Ok(AuthorizedState::Tenant(AuthorizedAsTenant {
                    tenant_id,
                    organization_id,
                    actor: TenantActor::ApiKey(id),
                    tenant_env,
                })),
                _ => Err(Box::new(Status::permission_denied(
                    "Only Api Key authentication is enabled for this service",
                )) as BoxError),
            }?;

            request.extensions_mut().insert(authorized_state);
            request.extensions_mut().insert(settings);

            inner.call(request).await.map_err(Into::into)
        };

        // The status keeps its code, so clients can retry an Unavailable instead of dropping
        // events on what would otherwise read as a 401.
        let future = future.or_else(|e: BoxError| async move {
            let status = Status::from_error(e);
            log::warn!("Error in metering auth middleware: {status}");
            Ok(status.into_http())
        });

        Box::pin(future)
    }
}

const FRESH_FOR: Duration = Duration::from_secs(15);
const SERVE_STALE_FOR: Duration = Duration::from_secs(10 * 60);

static API_KEY_CACHE: LazyLock<ApiKeyCache> =
    LazyLock::new(|| ApiKeyCache::new(FRESH_FOR, SERVE_STALE_FOR));

// The key must include the presented secret: keying on the token id alone lets anyone
// quoting a known id reuse the entry a legitimate request populated, skipping validate_hash.
type CacheKey = (Uuid, ApiTokenSecretDigest);

#[derive(Clone)]
struct CachedKey {
    resolved: ResolvedApiKey,
    fetched_at: Instant,
}

/// A key is resolved again once older than `fresh_for`. While the API cannot answer (a restart),
/// its last answer is served for up to `serve_stale_for`, so ingestion outlives the outage.
struct ApiKeyCache {
    entries: Cache<CacheKey, CachedKey>,
    fresh_for: Duration,
    serve_stale_for: Duration,
}

impl ApiKeyCache {
    fn new(fresh_for: Duration, serve_stale_for: Duration) -> Self {
        Self {
            entries: Cache::new(50_000),
            fresh_for,
            serve_stale_for,
        }
    }

    async fn resolve(
        &self,
        internal_client: &InternalServiceClient<LayeredClientService>,
        validator: &ApiTokenValidator,
        api_key_id: &Uuid,
    ) -> Result<ResolvedApiKey, Status> {
        let key = (*api_key_id, validator.secret_digest());
        let cached = self.entries.get(&key);
        if let Some(cached) = &cached
            && cached.fetched_at.elapsed() < self.fresh_for
        {
            return Ok(cached.resolved.clone());
        }

        match resolve_api_key(internal_client, validator, api_key_id).await {
            Ok(resolved) => {
                let fetched_at = Instant::now();
                self.entries.insert(
                    key,
                    CachedKey {
                        resolved: resolved.clone(),
                        fetched_at,
                    },
                );
                Ok(resolved)
            }
            Err(status) if status.code() == Code::Unavailable => match cached {
                Some(cached) if cached.fetched_at.elapsed() < self.serve_stale_for => {
                    warn!("Serving a stale api key resolution: {status}");
                    Ok(cached.resolved)
                }
                _ => Err(status),
            },
            Err(status) => {
                self.entries.remove(&key);
                Err(status)
            }
        }
    }
}

/// `Unauthenticated` when the key is not valid, `Unavailable` when it could not be checked.
async fn resolve_api_key(
    internal_client: &InternalServiceClient<LayeredClientService>,
    validator: &ApiTokenValidator,
    api_key_id: &Uuid,
) -> Result<ResolvedApiKey, Status> {
    let res = internal_client
        .clone()
        .resolve_api_key(ResolveApiKeyRequest {
            api_key_id: api_key_id.to_string(),
        })
        .await
        .map_err(|err| match err.code() {
            Code::NotFound | Code::InvalidArgument => Status::unauthenticated("Invalid API key"),
            _ => {
                error!("Failed to resolve api key: {:?}", err);
                Status::unavailable("The API key could not be verified, retry later")
                    .set_source(Arc::new(err))
                    .clone()
            }
        })?;

    let inner = res.into_inner();

    validator
        .validate_hash(&inner.hash)
        .map_err(|_e| Status::unauthenticated("Unauthorized. Invalid hash"))?;

    // Fire-and-forget usage stamp; debounced by the cache's freshness window.
    {
        let mut client = internal_client.clone();
        let api_key_id = api_key_id.to_string();
        tokio::spawn(async move {
            let res = client
                .report_api_key_usage(ReportApiKeyUsageRequest { api_key_id })
                .await;
            if let Err(err) = res {
                error!("Failed to report api key usage: {:?}", err);
            }
        });
    }

    let tenant_uuid = TenantId::from_proto(inner.tenant_id)?;

    let organization_uuid = OrganizationId::from_proto(inner.organization_id)?;

    let tenant_env = match TenantEnvironmentEnum::try_from(inner.environment) {
        Ok(TenantEnvironmentEnum::Production) | Err(_) => TenantEnv::Production,
        Ok(_) => TenantEnv::NonProduction,
    };

    Ok(ResolvedApiKey {
        organization_id: organization_uuid,
        tenant_id: tenant_uuid,
        tenant_env,
        settings: TenantIngestSettings {
            keep_last_events: inner.keep_last_events,
        },
        ingest_denied: inner.ingest_denied,
        expires_at_unix: inner.expires_at_unix,
    })
}

pub async fn validate_api_key(
    header_map: &HeaderMap,
    internal_client: &InternalServiceClient<LayeredClientService>,
) -> Result<(AuthenticatedState, TenantIngestSettings), Status> {
    validate_api_key_in(&API_KEY_CACHE, header_map, internal_client).await
}

async fn validate_api_key_in(
    cache: &ApiKeyCache,
    header_map: &HeaderMap,
    internal_client: &InternalServiceClient<LayeredClientService>,
) -> Result<(AuthenticatedState, TenantIngestSettings), Status> {
    let api_key = header_map
        .get(API_KEY_HEADER)
        .ok_or(Status::unauthenticated("Missing API key"))?
        .to_str()
        .map_err(|_| Status::unauthenticated("Invalid API key"))?;

    let validator = ApiTokenValidator::parse_api_key(api_key)
        .map_err(|_| Status::unauthenticated("Invalid API key format."))?;

    let id = ApiTokenId::from_const(validator.extract_identifier().map_err(|_| {
        Status::unauthenticated("Invalid API key format. Failed to extract identifier")
    })?);

    let resolved = cache.resolve(internal_client, &validator, &id).await?;

    if resolved
        .expires_at_unix
        .is_some_and(|at| at <= chrono::Utc::now().timestamp())
    {
        return Err(Status::unauthenticated("This API key has expired"));
    }
    if resolved.ingest_denied {
        return Err(Status::permission_denied(
            "This API key has no write access to usage",
        ));
    }

    Ok((
        AuthenticatedState::ApiKey {
            id,
            tenant_id: resolved.tenant_id,
            organization_id: resolved.organization_id,
            tenant_env: resolved.tenant_env,
        },
        resolved.settings,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use argon2::password_hash::{PasswordHasher, SaltString};
    use common_config::auth::InternalAuthConfig;
    use common_grpc::middleware::client::build_layered_client_service;
    use hyper::http::{HeaderName, HeaderValue};
    use meteroid_grpc::meteroid::internal::v1::internal_service_server::{
        InternalService, InternalServiceServer,
    };
    use meteroid_grpc::meteroid::internal::v1::{
        GetBillingClockRequest, GetBillingClockResponse, ListBillableMetricsRequest,
        ListBillableMetricsResponse, ReportApiKeyUsageRequest, ReportApiKeyUsageResponse,
        ResolveApiKeyResponse, ResolveCustomerAliasesRequest, ResolveCustomerAliasesResponse,
    };
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tonic::transport::Endpoint;
    use tonic::transport::server::TcpIncoming;

    const SECRET: &str = "9XzHg0EYO2Usy9ITU6bbhBnkYYbx";
    const WRONG_SECRET: &str = "0000000000000000000000000000";

    struct MockInternal {
        hash: String,
        resolve_calls: Arc<AtomicUsize>,
        fail_with: Arc<Mutex<Option<Code>>>,
        ingest_denied: bool,
        expires_at_unix: Option<i64>,
    }

    #[tonic::async_trait]
    impl InternalService for MockInternal {
        async fn resolve_customer_aliases(
            &self,
            _: tonic::Request<ResolveCustomerAliasesRequest>,
        ) -> Result<tonic::Response<ResolveCustomerAliasesResponse>, Status> {
            Err(Status::unimplemented("unused"))
        }

        async fn resolve_api_key(
            &self,
            _: tonic::Request<ResolveApiKeyRequest>,
        ) -> Result<tonic::Response<ResolveApiKeyResponse>, Status> {
            self.resolve_calls.fetch_add(1, Ordering::SeqCst);
            if let Some(code) = *self.fail_with.lock().unwrap() {
                return Err(Status::new(code, "mock failure"));
            }
            Ok(tonic::Response::new(ResolveApiKeyResponse {
                tenant_id: Uuid::from_u128(1).to_string(),
                organization_id: Uuid::from_u128(2).to_string(),
                hash: self.hash.clone(),
                environment:
                    meteroid_grpc::meteroid::api::tenants::v1::TenantEnvironmentEnum::Sandbox as i32,
                keep_last_events: true,
                ingest_denied: self.ingest_denied,
                expires_at_unix: self.expires_at_unix,
            }))
        }

        async fn report_api_key_usage(
            &self,
            _: tonic::Request<ReportApiKeyUsageRequest>,
        ) -> Result<tonic::Response<ReportApiKeyUsageResponse>, Status> {
            Ok(tonic::Response::new(ReportApiKeyUsageResponse {}))
        }

        async fn list_billable_metrics(
            &self,
            _: tonic::Request<ListBillableMetricsRequest>,
        ) -> Result<tonic::Response<ListBillableMetricsResponse>, Status> {
            Err(Status::unimplemented("unused"))
        }

        async fn get_billing_clock(
            &self,
            _: tonic::Request<GetBillingClockRequest>,
        ) -> Result<tonic::Response<GetBillingClockResponse>, Status> {
            Err(Status::unimplemented("unused"))
        }
    }

    fn argon2_hash(secret: &str) -> String {
        let salt = SaltString::encode_b64(b"meteroid-auth-test").unwrap();
        argon2::Argon2::default()
            .hash_password(secret.as_bytes(), &salt)
            .unwrap()
            .to_string()
    }

    /// Two API keys sharing one token id: the real one, and one with a forged secret.
    fn key_pair() -> (String, String) {
        let id_part = base62::encode(Uuid::now_v7().as_u128());
        (
            format!("pv_sand_{SECRET}/{id_part}"),
            format!("pv_sand_{WRONG_SECRET}/{id_part}"),
        )
    }

    fn headers(api_key: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static(API_KEY_HEADER),
            HeaderValue::from_str(api_key).unwrap(),
        );
        headers
    }

    struct Mock {
        client: InternalServiceClient<LayeredClientService>,
        resolve_calls: Arc<AtomicUsize>,
        fail_with: Arc<Mutex<Option<Code>>>,
    }

    impl Mock {
        fn resolve_calls(&self) -> usize {
            self.resolve_calls.load(Ordering::SeqCst)
        }

        fn fail_with(&self, code: Code) {
            *self.fail_with.lock().unwrap() = Some(code);
        }
    }

    async fn spawn_internal_service() -> Mock {
        spawn_internal_service_with(false, None).await
    }

    async fn spawn_internal_service_with(
        ingest_denied: bool,
        expires_at_unix: Option<i64>,
    ) -> Mock {
        let resolve_calls = Arc::new(AtomicUsize::new(0));
        let fail_with = Arc::new(Mutex::new(None));
        let incoming = TcpIncoming::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = incoming.local_addr().unwrap();

        let service = InternalServiceServer::new(MockInternal {
            hash: argon2_hash(SECRET),
            resolve_calls: resolve_calls.clone(),
            fail_with: fail_with.clone(),
            ingest_denied,
            expires_at_unix,
        });

        tokio::spawn(async move {
            tonic::transport::Server::builder()
                .add_service(service)
                .serve_with_incoming(incoming)
                .await
                .unwrap();
        });

        Mock {
            client: client_to(&format!("http://{addr}")),
            resolve_calls,
            fail_with,
        }
    }

    fn client_to(url: &str) -> InternalServiceClient<LayeredClientService> {
        let channel = Endpoint::from_shared(url.to_string())
            .unwrap()
            .connect_lazy();

        InternalServiceClient::new(build_layered_client_service(
            channel,
            &InternalAuthConfig {
                hmac_secret: "secret".to_string().into(),
            },
        ))
    }

    /// An internal client whose API is down: nothing listens on its port.
    fn unreachable_client() -> InternalServiceClient<LayeredClientService> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        client_to(&format!("http://{addr}"))
    }

    /// Regression: the validation cache used to be keyed on the token id alone, so once a
    /// legitimate request warmed it, any request quoting that id authenticated without the
    /// secret ever reaching argon2.
    #[tokio::test]
    async fn cached_token_id_does_not_authenticate_a_forged_secret() {
        let mock = spawn_internal_service().await;
        let (valid_key, forged_key) = key_pair();

        validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .expect("valid key should authenticate and warm the cache");

        let forged = validate_api_key(&headers(&forged_key), &mock.client).await;

        assert!(
            forged.is_err(),
            "a forged secret must not reuse the cache entry of a known token id"
        );
        assert_eq!(
            mock.resolve_calls(),
            2,
            "the forged secret must miss the cache and be argon2-verified"
        );
    }

    #[tokio::test]
    async fn repeated_valid_requests_are_served_from_the_cache() {
        let mock = spawn_internal_service().await;
        let (valid_key, _) = key_pair();

        let first = validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .unwrap();
        let second = validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .unwrap();

        match (first, second) {
            (
                (AuthenticatedState::ApiKey { tenant_id: a, .. }, settings_a),
                (AuthenticatedState::ApiKey { tenant_id: b, .. }, settings_b),
            ) => {
                assert_eq!(a, b);
                assert!(
                    settings_a.keep_last_events,
                    "the flag comes from ResolveApiKey"
                );
                assert_eq!(settings_a, settings_b, "the cached result keeps the flag");
            }
            _ => panic!("expected api key authentication"),
        }
        assert_eq!(
            mock.resolve_calls(),
            1,
            "the second valid request must not hit the internal service again"
        );
    }

    #[tokio::test]
    async fn a_forged_secret_never_populates_a_usable_entry() {
        let mock = spawn_internal_service().await;
        let (_, forged_key) = key_pair();

        assert!(
            validate_api_key(&headers(&forged_key), &mock.client)
                .await
                .is_err()
        );
        assert!(
            validate_api_key(&headers(&forged_key), &mock.client)
                .await
                .is_err()
        );

        assert_eq!(
            mock.resolve_calls(),
            2,
            "failed validations must not be cached"
        );
    }

    #[tokio::test]
    async fn a_key_without_usage_write_cannot_ingest() {
        let mock = spawn_internal_service_with(true, None).await;
        let (valid_key, _) = key_pair();

        let err = validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .err()
            .expect("denied");
        assert_eq!(err.code(), tonic::Code::PermissionDenied);
    }

    #[tokio::test]
    async fn an_expired_key_cannot_ingest() {
        let expired = chrono::Utc::now().timestamp() - 1;
        let mock = spawn_internal_service_with(false, Some(expired)).await;
        let (valid_key, _) = key_pair();

        let err = validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .err()
            .expect("expired");
        assert_eq!(err.code(), tonic::Code::Unauthenticated);
    }

    #[tokio::test]
    async fn an_unreachable_api_is_retryable_not_unauthenticated() {
        let (valid_key, _) = key_pair();

        let err = validate_api_key(&headers(&valid_key), &unreachable_client())
            .await
            .err()
            .expect("the key cannot be verified");
        assert_eq!(err.code(), Code::Unavailable);
    }

    #[tokio::test]
    async fn an_unknown_key_is_unauthenticated() {
        let mock = spawn_internal_service().await;
        mock.fail_with(Code::NotFound);
        let (valid_key, _) = key_pair();

        let err = validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .err()
            .expect("unknown");
        assert_eq!(err.code(), Code::Unauthenticated);
    }

    #[tokio::test]
    async fn an_api_error_is_retryable() {
        let mock = spawn_internal_service().await;
        mock.fail_with(Code::Internal);
        let (valid_key, _) = key_pair();

        let err = validate_api_key(&headers(&valid_key), &mock.client)
            .await
            .err()
            .expect("the key cannot be verified");
        assert_eq!(err.code(), Code::Unavailable);
    }

    #[tokio::test]
    async fn an_expired_entry_is_served_while_the_api_is_down() {
        let cache = ApiKeyCache::new(Duration::ZERO, SERVE_STALE_FOR);
        let mock = spawn_internal_service().await;
        let (valid_key, _) = key_pair();

        validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
            .await
            .expect("warms the cache");
        mock.fail_with(Code::Internal);

        validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
            .await
            .expect("the last answer is served while the API cannot answer");
        assert_eq!(
            mock.resolve_calls(),
            2,
            "an expired entry is resolved again"
        );
    }

    #[tokio::test]
    async fn an_entry_past_the_stale_window_is_not_served() {
        let cache = ApiKeyCache::new(Duration::ZERO, Duration::ZERO);
        let mock = spawn_internal_service().await;
        let (valid_key, _) = key_pair();

        validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
            .await
            .unwrap();
        mock.fail_with(Code::Internal);

        let err = validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
            .await
            .err()
            .expect("too old to serve");
        assert_eq!(err.code(), Code::Unavailable);
    }

    #[tokio::test]
    async fn a_revoked_key_is_dropped_from_the_cache() {
        let cache = ApiKeyCache::new(Duration::ZERO, SERVE_STALE_FOR);
        let mock = spawn_internal_service().await;
        let (valid_key, _) = key_pair();

        validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
            .await
            .unwrap();
        mock.fail_with(Code::NotFound);
        assert!(
            validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
                .await
                .is_err()
        );

        mock.fail_with(Code::Internal);
        let err = validate_api_key_in(&cache, &headers(&valid_key), &mock.client)
            .await
            .err()
            .expect("a revoked key is not served stale");
        assert_eq!(err.code(), Code::Unavailable);
    }

    #[tokio::test]
    async fn the_middleware_answers_the_grpc_status() {
        let inner = tower::service_fn(|_: Request<Body>| async {
            Ok::<_, BoxError>(Response::new(Body::empty()))
        });
        let mut middleware = ExternalApiAuthLayer::new(unreachable_client()).layer(inner);
        let (valid_key, _) = key_pair();

        let mut request = Request::new(Body::empty());
        *request.headers_mut() = headers(&valid_key);
        let response = middleware.call(request).await.unwrap();

        assert_eq!(
            response.headers().get("grpc-status").unwrap(),
            &(Code::Unavailable as i32).to_string(),
            "an outage must not read as a 401 the client will not retry"
        );
    }
}
