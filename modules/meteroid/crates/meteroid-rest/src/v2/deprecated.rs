//! Paths renamed after the v2 release, still served at their old name until [`SUNSET`], left out
//! of every document (ADR 0013 §2, ADR 0009 decision 149). Each answer from an old path carries
//! `Deprecation` (RFC 9745), `Sunset` (RFC 8594) and a `Link` to the path replacing it.
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::{Next, from_fn};
use axum::response::Response;
use axum::routing::MethodRouter;

/// When the renamed paths were deprecated, 2026-12-15, as RFC 9745's `@<epoch seconds>`.
pub const DEPRECATED_AT: &str = "@1797292800";
/// The day the renamed paths stop being served.
pub const SUNSET: &str = "Tue, 15 Jun 2027 00:00:00 GMT";

const DEPRECATION: HeaderName = HeaderName::from_static("deprecation");
const SUNSET_HEADER: HeaderName = HeaderName::from_static("sunset");

/// The segment after a v2 resource's id: `phases` of `/api/v2/subscriptions/{id}/phases`.
const RENAMED_SEGMENT: usize = 5;

/// `routes`, served at an old path whose segment after the resource's id was `from`, now `to`.
pub fn renamed<S>(routes: MethodRouter<S>, from: &'static str, to: &'static str) -> MethodRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    routes.layer(from_fn(move |req: Request, next: Next| async move {
        let successor = successor(req.uri().path(), from, to);
        let mut response = next.run(req).await;
        mark(&mut response, successor.as_deref());
        response
    }))
}

fn successor(path: &str, from: &str, to: &str) -> Option<String> {
    let mut segments: Vec<&str> = path.split('/').collect();
    (segments.get(RENAMED_SEGMENT) == Some(&from)).then(|| {
        segments[RENAMED_SEGMENT] = to;
        segments.join("/")
    })
}

fn mark(response: &mut Response, successor: Option<&str>) {
    let headers = response.headers_mut();
    headers.insert(DEPRECATION, HeaderValue::from_static(DEPRECATED_AT));
    headers.insert(SUNSET_HEADER, HeaderValue::from_static(SUNSET));
    if let Some(link) = successor.and_then(|path| {
        HeaderValue::from_str(&format!("<{path}>; rel=\"successor-version\"")).ok()
    }) {
        headers.insert(axum::http::header::LINK, link);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_successor_renames_the_segment_after_the_id() {
        assert_eq!(
            successor(
                "/api/v2/subscriptions/sub_1/phases/preview",
                "phases",
                "timeline"
            )
            .as_deref(),
            Some("/api/v2/subscriptions/sub_1/timeline/preview")
        );
        assert_eq!(
            successor("/api/v2/subscriptions/phases/phases", "phases", "timeline").as_deref(),
            Some("/api/v2/subscriptions/phases/timeline")
        );
        assert_eq!(
            successor("/api/v2/subscriptions/sub_1", "phases", "timeline"),
            None
        );
    }
}
