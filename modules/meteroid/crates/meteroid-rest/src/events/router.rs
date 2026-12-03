use crate::AppState;
use crate::events::mapping;
use crate::events::model::{IngestEventsRequest, IngestEventsResponse};
use crate::rate_limit::{RateLimiters, rate_limit_eps};
use crate::v2::events::MAX_EVENTS;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use metering_grpc::meteroid::metering::v1 as grpc;
use meteroid_app::errors::RestApiError;
use meteroid_app::features::Entitlements;
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_rest_common::extract::{ApiJson, ApiValid};
use meteroid_store::clients::usage;
use meteroid_store::{Services, Store};

/// Ingest events
///
/// Ingest usage events for metering and billing purposes.
///
/// Events are deduplicated by `(event_id, customer_id)` — re-sending the same pair will not be
/// double-counted. The first copy received is kept and later copies are ignored, whatever they change.
///
/// By default, any invalid event rejects the entire batch. Set `allow_partial_failures` to `true` to ingest valid events and receive per-event failure details in the response body.
#[utoipa::path(
    post,
    tag = "Events",
    path = "/api/v1/events/ingest",
    request_body = IngestEventsRequest,
    responses(
        (status = 200, description = "Events ingested successfully", body = IngestEventsResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(
        ("bearer_auth" = [])
    )
)]
#[axum::debug_handler]
pub async fn ingest_events(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiValid(ApiJson(request)): ApiValid<ApiJson<IngestEventsRequest>>,
) -> Result<impl IntoResponse, RestApiError> {
    let response = ingest(
        &app_state,
        &authorized_state,
        request
            .events
            .into_iter()
            .map(mapping::rest_event_to_grpc)
            .collect(),
        request.allow_backfilling.unwrap_or(false),
        !request.allow_partial_failures.unwrap_or(false),
    )
    .await?;
    Ok((
        StatusCode::OK,
        Json(mapping::usage_client_response_to_rest(response)),
    ))
}

/// Metering's ingestion of `events`, already checked, counted against the tenant's events per
/// second: v1's and v2's, each reading its own body into them.
pub(crate) async fn ingest(
    app_state: &AppState,
    authorized_state: &AuthorizedAsTenant,
    events: Vec<grpc::Event>,
    allow_backfilling: bool,
    fail_on_error: bool,
) -> Result<usage::IngestEventsResult, RestApiError> {
    let ingested = ingest_checked(
        &app_state.store,
        &app_state.services,
        &app_state.rest_rate_limiters,
        app_state.feature_resolver.as_ref(),
        authorized_state,
        events,
        allow_backfilling,
        fail_on_error,
    )
    .await?;
    crate::usage::model::forget_tenant_usage(
        &app_state.subscription_usage,
        authorized_state.tenant_id,
    );
    Ok(ingested)
}

/// [`ingest`] for a module's endpoint, with its own limiters: built over the same backend and
/// buckets, they count against the tenant's one events-per-second quota.
pub async fn ingest_checked(
    store: &Store,
    services: &Services,
    limiters: &RateLimiters,
    entitlements: &dyn Entitlements,
    authorized_state: &AuthorizedAsTenant,
    events: Vec<grpc::Event>,
    allow_backfilling: bool,
    fail_on_error: bool,
) -> Result<usage::IngestEventsResult, RestApiError> {
    rate_limit_eps(limiters, entitlements, authorized_state, events.len()).await?;
    let keep_last_events = keep_last(store, authorized_state).await?;
    send(
        services,
        authorized_state,
        events,
        allow_backfilling,
        fail_on_error,
        keep_last_events,
    )
    .await
}

/// What became of a batch ingested in chunks: the events metering refused, and where it stopped
/// when a chunk could not be ingested.
#[derive(Debug, Default)]
pub struct ChunkedIngest {
    pub failures: Vec<usage::IngestEventsFailure>,
    pub stopped: Option<Stopped>,
}

/// A chunk metering did not take: the events before `sent` were ingested, the others not sent.
#[derive(Debug)]
pub struct Stopped {
    pub sent: usize,
    pub error: RestApiError,
}

/// A batch larger than metering takes in one call, in chunks of [`MAX_EVENTS`], partial failures
/// on. The events per second are counted once for the whole batch, before any chunk: a `429`
/// (its `Retry-After` one the batch can meet) or a `413` (a batch to split) ingests nothing.
pub async fn ingest_chunked(
    store: &Store,
    services: &Services,
    limiters: &RateLimiters,
    entitlements: &dyn Entitlements,
    authorized_state: &AuthorizedAsTenant,
    events: Vec<grpc::Event>,
    allow_backfilling: bool,
) -> Result<ChunkedIngest, RestApiError> {
    let mut ingested = ChunkedIngest::default();
    if events.is_empty() {
        return Ok(ingested);
    }
    rate_limit_eps(limiters, entitlements, authorized_state, events.len()).await?;
    let keep_last_events = keep_last(store, authorized_state).await?;
    for (number, chunk) in events.chunks(MAX_EVENTS).enumerate() {
        match send(
            services,
            authorized_state,
            chunk.to_vec(),
            allow_backfilling,
            false,
            keep_last_events,
        )
        .await
        {
            Ok(result) => ingested.failures.extend(result.failures),
            Err(error) => {
                ingested.stopped = Some(Stopped {
                    sent: number * MAX_EVENTS,
                    error,
                });
                break;
            }
        }
    }
    Ok(ingested)
}

async fn keep_last(
    store: &Store,
    authorized_state: &AuthorizedAsTenant,
) -> Result<bool, RestApiError> {
    store
        .keep_last_events(authorized_state.tenant_id)
        .await
        .map_err(RestApiError::from)
}

async fn send(
    services: &Services,
    authorized_state: &AuthorizedAsTenant,
    events: Vec<grpc::Event>,
    allow_backfilling: bool,
    fail_on_error: bool,
    keep_last_events: bool,
) -> Result<usage::IngestEventsResult, RestApiError> {
    services
        .usage_clients()
        .ingest_events(
            &authorized_state.tenant_id,
            usage::IngestEventsRequest {
                events,
                allow_backfilling,
                fail_on_error,
                keep_last_events,
            },
        )
        .await
        .map_err(RestApiError::from)
}
