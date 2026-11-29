//! `Idempotency-Key` on every v2 `POST` but the reads ([`reads_only`]) and those of
//! [`UNKEYED_POSTS`], and on the `PATCH`es of [`KEYED_PATCHES`] (ADR-0013 §3), on v1's
//! `api_idempotency_key` claims: the first
//! call with a key runs and its response is kept; a retry with the same request replays
//! it (`Idempotent-Replayed: true`), with its status, its content type and its body as they were;
//! the same key with another request is refused (422), and a retry while the first still runs is
//! refused (409). A call that fails before it writes releases its key; once a handler marks its
//! write made ([`Committed`], [`committed_write`]), or one of its store transactions that wrote
//! committed ([`WriteMark`]), the key keeps the response, whatever its status. The call runs in a
//! task of its own: a client gone mid-request never leaves its key claimed without an answer. A
//! key left unanswered by a crash answers 409 for 10 minutes; then a retry runs the request again,
//! unless one of its store transactions wrote and committed: that retry answers 409
//! `idempotency_response_lost`, the write never made twice. Writes made outside a store
//! transaction, or in a task the handler spawns, leave no mark and are not covered.
//! Keys are forgotten after 24 hours.
use crate::AppState;
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::version::ApiVersion;
use axum::Json;
use axum::body::Body;
use axum::extract::{MatchedPath, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::{HeaderValue, Method, Request, StatusCode, response::Parts};
use meteroid_store::domain::credit::ApiIdempotency;
use meteroid_store::repositories::{
    ApiIdempotentResponsesInterface, ApiResponseClaim, V2_OPERATION, WriteMark,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const IDEMPOTENCY_KEY_HEADER: &str = "Idempotency-Key";
/// The PATCHes taking an `Idempotency-Key` as a POST does, by path: those whose body lists
/// changes rather than a merge patch, which a retry would apply again (`x-idempotency:
/// optional`). Any other PATCH, a PUT and a DELETE take none.
pub const KEYED_PATCHES: &[&str] = &[
    "/api/v2/rate-cards/{id_or_code}/rates",
    "/api/v2/cost-cards/{id_or_code}/rates",
];
/// The POSTs taking no key though they are no read, by path: asked again they answer the same
/// (a payment link reuses its live token), so a retry needs none.
pub const UNKEYED_POSTS: &[&str] = &["/api/v2/invoices/{id}/payment-link"];
/// The extension an operation's `#[utoipa::path]` carries (`extensions(("x-holds-secret" =
/// json!(true)))`) when it marks its response [`HoldsSecret`]: its document answers a marker too.
pub const HOLDS_SECRET_EXTENSION: &str = "x-holds-secret";
pub const REPLAYED_HEADER: &str = "Idempotent-Replayed";
pub const KEY_REUSED_DETAIL: &str =
    "This Idempotency-Key was used with another request: use a new key for a new request";
pub const RESPONSE_LOST_DETAIL: &str = "The first request with this Idempotency-Key was applied \
     but its response was lost: read the resource for its result rather than sending it again \
     with a new key";
pub const IN_PROGRESS_DETAIL: &str =
    "The first request with this Idempotency-Key is still running: retry later";
const BODY_LIMIT: usize = 1024 * 1024;
/// A response larger than this is kept as a marker: its retry is told to read the resource.
const STORED_RESPONSE_LIMIT: usize = 512 * 1024;
/// A marker kept in a response's place is JSON, whatever the response was.
const MARKER_CONTENT_TYPE: &str = "application/json";

/// What a marker says of the first response: it was not kept.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IdempotentReplay {
    ResponseNotKept,
}

/// What a retry with an `Idempotency-Key` replays when the first response was not kept (larger
/// than 512 KB, or holding a secret): its write was made and never runs again; read the resource
/// for its result, by `id` when the first response named one.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct IdempotentReplayMarker {
    /// `response_not_kept`: what tells a marker from the response it stands for.
    pub idempotent_replay: IdempotentReplay,
    /// The first response's status, which the replay answers with too.
    pub status: u16,
    /// The `id` of the first response, when it was a JSON object with one: the resource the
    /// write created or changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Why the response was not kept, and how to read the result, for a person to read.
    pub detail: String,
}

/// A response extension a handler sets once the store committed its write: the response is kept
/// for the key's retries whatever its status, and the key is never released (a retry must not
/// write again).
#[derive(Debug, Clone, Copy)]
pub struct Committed;

/// `response` marked as answering a committed write.
pub fn committed(mut response: Response) -> Response {
    response.extensions_mut().insert(Committed);
    response
}

/// What a write answers (`202`) when it was made but could not be read back: it is never made
/// again on a retry; read the resource by `id`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct WriteAccepted {
    /// The resource the write created or changed, when the write named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// What to do, for a person to read.
    pub detail: String,
}

/// The `id` of what a write returned: its own, or that of the resource it names.
fn written_id(known: &serde_json::Value) -> Option<String> {
    let id = |value: &serde_json::Value| value.get("id")?.as_str().map(str::to_owned);
    id(known).or_else(|| known.as_object()?.values().find_map(id))
}

/// The answer to a write the store committed (ADR-0013 §3: a committed write never answers an
/// error for what it reads back): `read`, what was written as v2 reads it back, or when that read
/// failed `202` [`WriteAccepted`] naming the id of `known()`, what the write itself returned.
/// Marked [`Committed`] either way: its key keeps it, a retry replays it and never writes again.
/// A handler calls it once its last write returned; a refusal before that answers as an error and
/// releases the key.
pub fn committed_write<T: Serialize, K: Serialize>(
    status: StatusCode,
    read: Result<T, Problem>,
    known: impl FnOnce() -> K,
) -> Response {
    let response = match read {
        Ok(body) => (status, Json(body)).into_response(),
        Err(problem) => {
            log::warn!("A v2 write was made but is not read back: {problem:?}");
            let id = serde_json::to_value(known())
                .ok()
                .as_ref()
                .and_then(written_id);
            (
                StatusCode::ACCEPTED,
                Json(WriteAccepted {
                    id,
                    detail: "The write was made but could not be read back: read the resource \
                             for its result"
                        .to_owned(),
                }),
            )
                .into_response()
        }
    };
    committed(response)
}

/// A response extension a handler sets when its body holds a secret (a webhook signing secret):
/// the key keeps a marker in its place, never the secret, and its retry is told to read the
/// resource, the secret having a read of its own. Its operation carries
/// [`HOLDS_SECRET_EXTENSION`], so the document says a retry may answer the marker.
#[derive(Debug, Clone, Copy)]
pub struct HoldsSecret;

/// `response` marked as holding a secret, which the key never keeps.
pub fn holds_secret(mut response: Response) -> Response {
    response.extensions_mut().insert(HoldsSecret);
    response
}

/// A JSON value with its object keys sorted, so two bodies alike but for key order fingerprint
/// alike.
fn canonical(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            serde_json::Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, canonical(value)))
                    .collect(),
            )
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(canonical).collect())
        }
        other => other,
    }
}

/// A request sent without `Meteroid-Version`, in its fingerprint: its retry replays across a
/// deploy publishing a new version, which it would follow.
const UNPINNED: &str = "unpinned";

/// The request a key names: its method, path, the version it pins (`Meteroid-Version` as
/// resolved, or [`UNPINNED`]) and its body.
fn fingerprint(
    method: &Method,
    path: &str,
    version: Option<ApiVersion>,
    body: &[u8],
) -> Result<[u8; 32], Problem> {
    let body = if body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice::<serde_json::Value>(body)
            .map(canonical)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(body).into()))
    };
    let version = version.map_or_else(|| UNPINNED.to_owned(), |version| version.as_header());
    meteroid_app::rest::writes::fingerprint(&(method.as_str(), path, version, body))
        .map_err(|_| Problem::internal())
}

/// Whether the request takes an `Idempotency-Key`: a POST but one of [`keyless_post`], or a
/// PATCH of [`KEYED_PATCHES`], decided on the route matched (as the document names its path), so
/// a code named `preview` in a write's path keeps the write keyed.
fn takes_key(req: &Request<Body>) -> bool {
    let matched = req
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    match *req.method() {
        Method::POST => !keyless_post(matched.unwrap_or_else(|| req.uri().path())),
        Method::PATCH => matched.is_some_and(|path| KEYED_PATCHES.contains(&path)),
        _ => false,
    }
}

/// A POST that only reads: the entitlement check, a usage estimate, a coupon's check, a
/// preview, matched on its whole path (template or path) as the API key's permissions are. It
/// takes no key, so no answer is kept.
pub fn reads_only(path: &str) -> bool {
    crate::api_key_permissions::is_read_only_post_path(path)
}

/// A POST taking no key: one that only reads ([`reads_only`]), or one of [`UNKEYED_POSTS`].
pub fn keyless_post(path: &str) -> bool {
    reads_only(path) || UNKEYED_POSTS.contains(&path)
}

pub async fn idempotency(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    if !takes_key(&req) {
        return next.run(req).await;
    }
    let Some(key) = req
        .headers()
        .get(IDEMPOTENCY_KEY_HEADER)
        .map(|value| value.to_str().map(str::to_owned))
    else {
        return next.run(req).await;
    };
    let Ok(key) = key else {
        return Problem::field(
            IDEMPOTENCY_KEY_HEADER,
            "invalid",
            "An Idempotency-Key is visible ASCII",
        )
        .into_response();
    };
    let Some(auth) = req.extensions().get::<AuthorizedAsTenant>().cloned() else {
        return next.run(req).await;
    };

    let (parts, body) = req.into_parts();
    let bytes = match axum::body::to_bytes(body, BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return Problem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                ProblemCode::PayloadTooLarge,
                "The request body is larger than 1 MB",
            )
            .into_response();
        }
    };
    let path = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| parts.uri.path());
    let version = parts
        .headers
        .contains_key(crate::v2::version::VERSION_HEADER)
        .then(|| parts.extensions.get::<ApiVersion>().copied())
        .flatten();
    let identity = match fingerprint(&parts.method, path, version, &bytes).and_then(|fp| {
        ApiIdempotency::new(V2_OPERATION, &key, fp).map_err(|error| {
            Problem::field(
                IDEMPOTENCY_KEY_HEADER,
                "invalid",
                crate::v2::problem::store_message(error.current_context()),
            )
        })
    }) {
        Ok(identity) => identity,
        Err(problem) => return problem.into_response(),
    };

    match state
        .store
        .claim_api_response(auth.tenant_id, &identity)
        .await
    {
        Err(error) => Problem::from(error).into_response(),
        Ok(ApiResponseClaim::Mismatch) => Problem::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::IdempotencyKeyReused,
            KEY_REUSED_DETAIL,
        )
        .into_response(),
        Ok(ApiResponseClaim::InFlight) => Problem::conflict(
            ProblemCode::IdempotencyRequestInProgress,
            IN_PROGRESS_DETAIL,
        )
        .into_response(),
        Ok(ApiResponseClaim::ResponseLost) => response_lost().into_response(),
        Ok(ApiResponseClaim::Replay {
            status,
            content_type,
            body,
        }) => replayed(status, content_type.as_deref(), body),
        Ok(ApiResponseClaim::Fresh) => {
            // A task of its own: a client gone mid-request cancels neither the write nor `settle`.
            let mark = WriteMark::new(auth.tenant_id, &identity);
            let task = {
                let (state, auth, identity) = (state.clone(), auth.clone(), identity.clone());
                let settled = mark.clone();
                meteroid_store::domain::workflow_origin::spawn_in_origin(mark.clone().scope(
                    async move {
                        let response = next
                            .run(Request::from_parts(parts, Body::from(bytes)))
                            .await;
                        settle(&state, &auth, &identity, &settled, response).await
                    },
                ))
            };
            match task.await {
                Ok(response) => response,
                Err(error) => {
                    log::error!("A v2 request with an Idempotency-Key failed: {error}");
                    let response = Problem::internal().into_response();
                    if !mark.recorded() {
                        release(&state, &auth, &identity).await;
                        return response;
                    }
                    // A write of it committed: the key keeps the failure, never released.
                    let (parts, body) = response.into_parts();
                    let bytes = axum::body::to_bytes(body, STORED_RESPONSE_LIMIT)
                        .await
                        .unwrap_or_default();
                    keep_response(
                        &state,
                        &auth,
                        &identity,
                        parts.status,
                        content_type_of(&parts),
                        &bytes,
                    )
                    .await;
                    Response::from_parts(parts, Body::from(bytes))
                }
            }
        }
    }
}

/// The answer to a retry whose first call committed a write and was lost before its response
/// was kept: the write is never made twice, its result is read from the resource.
fn response_lost() -> Problem {
    Problem::conflict(ProblemCode::IdempotencyResponseLost, RESPONSE_LOST_DETAIL)
}

const KEEP_ATTEMPTS: u32 = 3;

/// Keeps the response for the key's retries, trying again on a failure: a response not kept
/// leaves its retries answering 409 rather than replaying it.
async fn keep_response(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    identity: &ApiIdempotency,
    status: StatusCode,
    content_type: Option<&str>,
    body: &[u8],
) {
    for attempt in 1..=KEEP_ATTEMPTS {
        match state
            .store
            .store_api_response(
                auth.tenant_id,
                identity,
                status.as_u16(),
                content_type,
                body,
            )
            .await
        {
            Ok(()) => return,
            Err(error) if attempt == KEEP_ATTEMPTS => {
                log::error!("Failed to keep a response for its Idempotency-Key: {error:?}");
            }
            Err(error) => {
                log::warn!(
                    "Failed to keep a response for its Idempotency-Key (attempt {attempt}): {error:?}"
                );
                tokio::time::sleep(std::time::Duration::from_millis(200 * u64::from(attempt)))
                    .await;
            }
        }
    }
}

/// The response kept for a key, replayed as it was first answered: its status, its content type
/// (a problem stays a problem, the envelope reads its fields) and its body.
fn replayed(status: u16, content_type: Option<&str>, body: Vec<u8>) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    let mut response = (status, body).into_response();
    // Kept before the content type was (or never sent): every v2 answer but a problem is JSON.
    let content_type = content_type
        .and_then(|value| HeaderValue::from_str(value).ok())
        .unwrap_or_else(|| HeaderValue::from_static("application/json"));
    response
        .headers_mut()
        .insert(http::header::CONTENT_TYPE, content_type);
    response
        .headers_mut()
        .insert(REPLAYED_HEADER, HeaderValue::from_static("true"));
    response
}

fn content_type_of(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
}

/// Whether the key keeps `response` for its retries: a success, or any answer to a committed
/// write (marked so, or one of whose store transactions wrote and committed). Any other is a
/// failure that wrote nothing, and releases the key.
fn keeps(response: &Response, mark: &WriteMark) -> bool {
    response.extensions().get::<Committed>().is_some()
        || response.status().is_success()
        || mark.recorded()
}

async fn release(state: &AppState, auth: &AuthorizedAsTenant, identity: &ApiIdempotency) {
    if let Err(error) = state
        .store
        .release_api_response(auth.tenant_id, identity)
        .await
    {
        log::error!("Failed to release an idempotency key: {error:?}");
    }
}

/// The `id` of a JSON object response.
fn id_of(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

fn marker(status: StatusCode, body: &[u8], detail: &str) -> Vec<u8> {
    serde_json::to_vec(&IdempotentReplayMarker {
        idempotent_replay: IdempotentReplay::ResponseNotKept,
        status: status.as_u16(),
        id: id_of(body),
        detail: detail.to_owned(),
    })
    .unwrap_or_default()
}

/// What a retry of a response too large to keep replays: the write was made, read its result.
fn too_large_marker(status: StatusCode, body: &[u8]) -> Vec<u8> {
    marker(
        status,
        body,
        "The first response with this Idempotency-Key was too large to keep: its write was made, \
         read the resource for its result",
    )
}

/// What a retry of a response holding a secret replays: the write was made, read its result.
fn secret_marker(status: StatusCode, body: &[u8]) -> Vec<u8> {
    marker(
        status,
        body,
        "The first response with this Idempotency-Key held a secret, which is never kept: its \
         write was made, read the resource and its secret for its result",
    )
}

/// Keeps a successful response, or any answering a committed write, for the key's retries;
/// releases the key of a failed one that wrote nothing.
async fn settle(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    identity: &ApiIdempotency,
    mark: &WriteMark,
    response: Response,
) -> Response {
    let holds_secret = response.extensions().get::<HoldsSecret>().is_some();
    if !keeps(&response, mark) {
        release(state, auth, identity).await;
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = match axum::body::to_bytes(body, BODY_LIMIT * 16).await {
        Ok(bytes) => bytes,
        Err(error) => {
            // Unreadable: the write is done all the same, its retry must not run it again.
            log::error!("A v2 response could not be read for its Idempotency-Key: {error}");
            let marker = too_large_marker(parts.status, &[]);
            keep_response(
                state,
                auth,
                identity,
                parts.status,
                Some(MARKER_CONTENT_TYPE),
                &marker,
            )
            .await;
            return Problem::internal().into_response();
        }
    };
    let (content_type, kept) = if holds_secret {
        (
            Some(MARKER_CONTENT_TYPE),
            secret_marker(parts.status, &bytes),
        )
    } else if bytes.len() > STORED_RESPONSE_LIMIT {
        log::warn!(
            "A v2 response of {} bytes was kept as a marker for its Idempotency-Key",
            bytes.len()
        );
        (
            Some(MARKER_CONTENT_TYPE),
            too_large_marker(parts.status, &bytes),
        )
    } else {
        (content_type_of(&parts), bytes.to_vec())
    };
    keep_response(state, auth, identity, parts.status, content_type, &kept).await;
    Response::from_parts(parts, Body::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2::problem::PROBLEM_CONTENT_TYPE;
    use common_domain::ids::{BaseId, TenantId};

    /// The mark of a run none of whose transactions wrote.
    fn unmarked() -> WriteMark {
        let claimed = ApiIdempotency::new(V2_OPERATION, "key", [0; 32]).unwrap();
        WriteMark::new(TenantId::new(), &claimed)
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// What `settle` keeps of `response`: its parts and its body.
    fn kept(response: Response) -> (Parts, Vec<u8>) {
        assert!(keeps(&response, &unmarked()), "the key keeps it");
        let (parts, body) = response.into_parts();
        let bytes = block_on(axum::body::to_bytes(body, BODY_LIMIT)).unwrap();
        (parts, bytes.to_vec())
    }

    fn body_of(response: Response) -> serde_json::Value {
        let bytes = block_on(axum::body::to_bytes(response.into_body(), BODY_LIMIT)).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn a_write_not_read_back_is_accepted_and_its_retry_replays_it() {
        let answer = committed_write(
            StatusCode::CREATED,
            Err::<serde_json::Value, _>(Problem::internal()),
            || serde_json::json!({"id": "prod_1", "name": "Seats"}),
        );
        assert_eq!(answer.status(), StatusCode::ACCEPTED, "never an error");
        let (parts, body) = kept(answer);
        assert_eq!(content_type_of(&parts), Some("application/json"));

        let replay = replayed(parts.status.as_u16(), content_type_of(&parts), body.clone());
        assert_eq!(replay.status(), StatusCode::ACCEPTED);
        assert_eq!(replay.headers().get(REPLAYED_HEADER).unwrap(), "true");
        assert_eq!(
            replay.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let accepted: WriteAccepted = serde_json::from_value(body_of(replay)).unwrap();
        assert_eq!(accepted.id.as_deref(), Some("prod_1"));
        let named = serde_json::json!({"inserted": 1, "rate_card": {"id": "rc_1"}});
        assert_eq!(written_id(&named).as_deref(), Some("rc_1"));
    }

    #[test]
    fn a_write_read_back_answers_as_read() {
        let answer = committed_write(
            StatusCode::OK,
            Ok(serde_json::json!({"id": "prod_1", "family": "core"})),
            || serde_json::json!({"id": "prod_1"}),
        );
        assert!(answer.extensions().get::<Committed>().is_some());
        let (_, body) = kept(answer);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"id": "prod_1", "family": "core"})
        );
    }

    #[test]
    fn a_failure_that_wrote_nothing_releases_its_key() {
        assert!(!keeps(&Problem::internal().into_response(), &unmarked()));
        assert!(!keeps(
            &Problem::conflict(ProblemCode::Conflict, "taken").into_response(),
            &unmarked()
        ));
    }

    #[test]
    fn a_problem_kept_replays_as_the_problem_it_was() {
        let first = committed(
            Problem::conflict(
                ProblemCode::Conflict,
                "Invoice inv_1 was created as a draft but not issued",
            )
            .into_response(),
        );
        let (parts, body) = kept(first);
        assert_eq!(content_type_of(&parts), Some(PROBLEM_CONTENT_TYPE));

        let replay = replayed(parts.status.as_u16(), content_type_of(&parts), body);
        assert_eq!(
            replay.headers().get(http::header::CONTENT_TYPE).unwrap(),
            PROBLEM_CONTENT_TYPE
        );
        // As the envelope answers it: the problem's own fields, the retry's request id.
        let answered = block_on(crate::v2::envelope::as_problem(replay, "req_retry"));
        assert_eq!(answered.status(), StatusCode::CONFLICT);
        let problem = body_of(answered);
        assert_eq!(problem["code"], "conflict");
        assert_eq!(
            problem["detail"],
            "Invoice inv_1 was created as a draft but not issued"
        );
        assert_eq!(problem["request_id"], "req_retry");
    }

    #[test]
    fn a_marker_names_what_the_write_made() {
        let marker: serde_json::Value = serde_json::from_slice(&secret_marker(
            StatusCode::CREATED,
            br#"{"id":"whep_1","secret":"whsec_x"}"#,
        ))
        .unwrap();
        assert_eq!(marker["idempotent_replay"], "response_not_kept");
        assert_eq!(marker["status"], 201);
        assert_eq!(marker["id"], "whep_1");
        assert!(!marker.to_string().contains("whsec_x"));
        let unnamed: IdempotentReplayMarker =
            serde_json::from_slice(&too_large_marker(StatusCode::OK, b"[1, 2]")).unwrap();
        assert_eq!(unnamed.id, None);
    }

    #[test]
    fn a_response_kept_without_its_content_type_replays_as_json() {
        let replay = replayed(200, None, br#"{"id":"plan_1"}"#.to_vec());
        assert_eq!(
            replay.headers().get(http::header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
    }

    #[test]
    fn a_coupons_check_only_reads() {
        assert!(reads_only("/api/v2/coupons/WINTER20/check"));
        assert!(reads_only("/api/v2/coupons/{id_or_code}/check"));
        assert!(!reads_only("/api/v2/coupons/check"));
        assert!(!reads_only("/api/v2/coupons/check/archive"));
        assert!(!reads_only("/api/v2/subscriptions/sub_1/coupons/check"));
    }

    #[test]
    fn a_preview_only_reads() {
        assert!(reads_only("/api/v2/subscriptions/sub_1/cancel/preview"));
        assert!(reads_only(
            "/api/v2/subscriptions/sub_1/plan-change/preview"
        ));
        assert!(!reads_only("/api/v2/subscriptions/sub_1/cancel"));
        assert!(reads_only(
            "/api/v2/subscriptions/{id_or_external_id}/quantities/{quantity_code}/preview"
        ));
    }

    /// A managed quantity or a levels product whose code is `preview`: its write is no preview.
    #[test]
    fn a_write_to_a_code_named_preview_is_keyed() {
        for path in [
            "/api/v2/subscriptions/sub_1/quantities/preview",
            "/api/v2/subscriptions/sub_1/levels/preview",
            "/api/v2/subscriptions/{id_or_external_id}/quantities/{quantity_code}",
            "/api/v2/subscriptions/{id_or_external_id}/levels/{product_code}",
        ] {
            assert!(!reads_only(path), "{path}");
            assert!(!keyless_post(path), "{path}");
        }
        assert!(reads_only(
            "/api/v2/subscriptions/sub_1/quantities/preview/preview"
        ));
    }

    #[test]
    fn a_payment_link_takes_no_key() {
        assert!(keyless_post("/api/v2/invoices/{id}/payment-link"));
        assert!(!reads_only("/api/v2/invoices/{id}/payment-link"));
    }

    #[test]
    fn bodies_alike_but_for_key_order_fingerprint_alike() {
        let version = Some(crate::v2::version::default_version());
        let a = fingerprint(
            &Method::POST,
            "/api/v2/plans",
            version,
            br#"{"a":1,"b":{"c":2,"d":3}}"#,
        );
        let b = fingerprint(
            &Method::POST,
            "/api/v2/plans",
            version,
            br#"{"b":{"d":3,"c":2},"a":1}"#,
        );
        let other = fingerprint(
            &Method::POST,
            "/api/v2/products",
            version,
            br#"{"a":1,"b":{"c":2,"d":3}}"#,
        );
        assert_eq!(a.unwrap(), b.unwrap());
        assert_ne!(
            fingerprint(&Method::POST, "/api/v2/plans", version, br#"{"a":1}"#).unwrap(),
            other.unwrap()
        );
    }

    #[test]
    fn the_same_body_at_another_version_is_another_request() {
        let body = br#"{"a":1}"#;
        let at = |date: &str| {
            let version = ApiVersion(chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap());
            fingerprint(&Method::POST, "/api/v2/plans", Some(version), body).unwrap()
        };
        assert_eq!(at("2026-12-01"), at("2026-12-01"));
        assert_ne!(at("2026-12-01"), at("2027-06-01"));
        assert_ne!(
            at("2026-12-01"),
            fingerprint(&Method::POST, "/api/v2/plans", None, body).unwrap()
        );
    }
}
