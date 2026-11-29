//! The routes v2.3.3 served answer its error body, `{code, message}`, rather than API v2's
//! `application/problem+json`: a front end written against v2.3.3 keeps reading its errors.
use crate::v2::problem::PROBLEM_CONTENT_TYPE;
use axum::Json;
use axum::body::Body;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http::{Method, Request, StatusCode, header};
use meteroid_rest_common::error::{ErrorCode, RestErrorResponse};

const V2_3_3_ROUTES: &[&str] = &[
    "/api/client/v1/customer",
    "/api/client/v1/entitlements",
    "/api/client/v1/subscriptions",
];
const PROBLEM_LIMIT: usize = 64 * 1024;

pub fn is_v2_3_3_route(method: &Method, path: &str) -> bool {
    let path = path.trim_end_matches('/');
    *method == Method::GET && (V2_3_3_ROUTES.contains(&path) || is_v2_3_3_check(path))
}

/// `/api/client/v1/entitlements/{feature}/check`.
fn is_v2_3_3_check(path: &str) -> bool {
    path.strip_prefix("/api/client/v1/entitlements/")
        .and_then(|rest| rest.strip_suffix("/check"))
        .is_some_and(|feature| !feature.is_empty() && !feature.contains('/'))
}

/// The code v2.3.3 answered for a problem's.
fn legacy_code(problem_code: &str, status: StatusCode) -> ErrorCode {
    match problem_code {
        "unauthorized" => ErrorCode::Unauthorized,
        "token_expired" => ErrorCode::TokenExpired,
        "forbidden" => ErrorCode::Forbidden,
        "not_found" => ErrorCode::NotFound,
        "conflict" => ErrorCode::Conflict,
        "rate_limited" => ErrorCode::TooManyRequests,
        "resource_required" => ErrorCode::ResourceRequired,
        _ if status.is_client_error() => ErrorCode::BadRequest,
        _ => ErrorCode::InternalServerError,
    }
}

fn is_problem(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with(PROBLEM_CONTENT_TYPE))
}

/// `problem`, a problem+json body, as v2.3.3's error body.
fn legacy_body(problem: &[u8], status: StatusCode) -> RestErrorResponse {
    let problem: serde_json::Value = serde_json::from_slice(problem).unwrap_or_default();
    let text = |field: &str| problem[field].as_str().filter(|text| !text.is_empty());
    RestErrorResponse {
        code: legacy_code(text("code").unwrap_or_default(), status),
        message: text("detail")
            .or_else(|| text("title"))
            .unwrap_or_default()
            .to_owned(),
    }
}

/// Rewrites a problem answered on a v2.3.3 route, whoever answered it (auth, rate limit,
/// handler), keeping its status and its other headers.
pub async fn legacy_errors(req: Request<Body>, next: Next) -> Response {
    let legacy = is_v2_3_3_route(req.method(), req.uri().path());
    let response = next.run(req).await;
    if !legacy || !is_problem(&response) {
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, PROBLEM_LIMIT)
        .await
        .unwrap_or_default();
    let mut answer = (parts.status, Json(legacy_body(&bytes, parts.status))).into_response();
    for (name, value) in &parts.headers {
        if name != header::CONTENT_TYPE && name != header::CONTENT_LENGTH {
            answer.headers_mut().append(name.clone(), value.clone());
        }
    }
    *answer.extensions_mut() = parts.extensions;
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_routes_v2_3_3_served_answer_its_errors() {
        for path in V2_3_3_ROUTES {
            assert!(is_v2_3_3_route(&Method::GET, path), "{path}");
        }
        assert!(is_v2_3_3_route(&Method::GET, "/api/client/v1/customer/"));
        assert!(is_v2_3_3_route(
            &Method::GET,
            "/api/client/v1/entitlements/sso/check"
        ));
        for (method, path) in [
            (Method::POST, "/api/client/v1/entitlements/check"),
            (Method::POST, "/api/client/v1/entitlements/sso/check"),
            (Method::GET, "/api/client/v1/entitlements/check"),
            (Method::GET, "/api/client/v1/entitlements//check"),
            (Method::GET, "/api/client/v1/entitlements/a/b/check"),
            (Method::GET, "/api/client/v1/pricing-pages/cloud"),
            (Method::POST, "/api/client/v1/customer"),
        ] {
            assert!(!is_v2_3_3_route(&method, path), "{method} {path}");
        }
    }

    #[test]
    fn a_problem_reads_as_v2_3_3_answered_it() {
        let expired = legacy_body(
            br#"{"code":"token_expired","title":"The token expired","detail":"Token expired"}"#,
            StatusCode::UNAUTHORIZED,
        );
        assert_eq!(expired.code, ErrorCode::TokenExpired);
        assert_eq!(expired.message, "Token expired");
        let untitled = legacy_body(
            br#"{"code":"validation_failed","title":"A field of the request is refused","detail":""}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        );
        assert_eq!(untitled.code, ErrorCode::BadRequest);
        assert_eq!(untitled.message, "A field of the request is refused");
        let unreadable = legacy_body(b"oops", StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(unreadable.code, ErrorCode::InternalServerError);
        assert_eq!(
            serde_json::to_value(&expired).unwrap(),
            serde_json::json!({"code": "TOKEN_EXPIRED", "message": "Token expired"})
        );
    }
}
