//! Where a released operation of API v2 shows: in the reference and the SDKs (the default), in the
//! reference only, or in neither while still served.
//!
//! - [`Visibility::DocsOnly`]: documented, never an SDK method, written `x-perseid-ignore: true`
//!   (our SDK generator, perseid, skips it). For operations another tool calls, configured with a
//!   URL: the OAuth 2.0 token endpoints (any OAuth library calls them), Segment's destination.
//! - [`Visibility::Hidden`]: served, in neither the reference nor the SDKs, written
//!   `x-internal: true` (Scalar and perseid skip it). For an operation callers may not build on.
//!
//! A route not released at all is not hidden: it is held back (`crate::unreleased`), refused and
//! left out of every document.
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    DocsOnly,
    Hidden,
}

impl Visibility {
    /// The extension an operation of this visibility carries.
    pub fn extension(self) -> &'static str {
        match self {
            Visibility::DocsOnly => "x-perseid-ignore",
            Visibility::Hidden => "x-internal",
        }
    }
}

/// A family of operations shown otherwise than everywhere, with why.
pub struct Placed {
    /// A path prefix, matched on a segment boundary (`/api/v2/oauth` holds `/api/v2/oauth/token`,
    /// never `/api/v2/oauth-apps`).
    pub prefix: &'static str,
    pub visibility: Visibility,
    pub why: &'static str,
}

/// The operations not shown everywhere (decided at the API v2 release review, 2026-12-02).
pub const PLACED: &[Placed] = &[
    Placed {
        prefix: "/api/v2/oauth",
        visibility: Visibility::DocsOnly,
        why: "The OAuth 2.0 token, introspection and revocation endpoints: an OAuth library calls \
              them, form-encoded, with the app's credentials.",
    },
    Placed {
        prefix: "/api/v2/events/segment",
        visibility: Visibility::DocsOnly,
        why: "Called by Segment's Webhooks destination, configured with its URL and a key.",
    },
];

/// Where `path` shows, `None` everywhere.
pub fn visibility(path: &str) -> Option<Visibility> {
    PLACED
        .iter()
        .find(|placed| {
            path.strip_prefix(placed.prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .map(|placed| placed.visibility)
}

const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// Writes each placed operation's extension in a published or served document.
pub fn mark_visibility(root: &mut Map<String, Value>) {
    let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) else {
        return;
    };
    for (path, item) in paths.iter_mut() {
        let Some(visibility) = visibility(path) else {
            continue;
        };
        let Some(item) = item.as_object_mut() else {
            continue;
        };
        for method in METHODS {
            if let Some(operation) = item.get_mut(method).and_then(Value::as_object_mut) {
                operation.insert(visibility.extension().to_owned(), Value::Bool(true));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_prefix_holds_its_subpaths_only() {
        assert_eq!(
            visibility("/api/v2/oauth/token"),
            Some(Visibility::DocsOnly)
        );
        assert_eq!(
            visibility("/api/v2/events/segment"),
            Some(Visibility::DocsOnly)
        );
        assert_eq!(visibility("/api/v2/oauth-apps"), None);
        assert_eq!(visibility("/api/v2/oauth-apps/{id}"), None);
        assert_eq!(visibility("/api/v2/events/ingest"), None);
    }

    #[test]
    fn no_route_is_both_placed_and_held_back() {
        for placed in PLACED {
            assert!(placed.prefix.starts_with("/api/v2/"), "{}", placed.prefix);
            assert!(!placed.prefix.ends_with('/'), "{}", placed.prefix);
            assert!(!placed.why.is_empty(), "{}", placed.prefix);
            assert!(
                !crate::unreleased::is_unreleased(placed.prefix),
                "{}",
                placed.prefix
            );
        }
    }

    #[test]
    fn each_operation_carries_its_extension() {
        let mut root = json!({"paths": {
            "/api/v2/oauth/token": {"post": {}, "parameters": []},
            "/api/v2/oauth-apps": {"get": {}},
        }});
        mark_visibility(root.as_object_mut().unwrap());
        assert_eq!(
            root["paths"]["/api/v2/oauth/token"]["post"]["x-perseid-ignore"],
            true
        );
        assert!(root["paths"]["/api/v2/oauth/token"]["parameters"].is_array());
        assert!(
            root["paths"]["/api/v2/oauth-apps"]["get"]
                .get("x-perseid-ignore")
                .is_none()
        );
    }
}
