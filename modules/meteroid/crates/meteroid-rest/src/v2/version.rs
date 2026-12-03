//! Dated versions inside v2 (ADR-0013 §2). A request names one with `Meteroid-Version:
//! YYYY-MM-DD`; it resolves to the latest version published on or before that date, the latest
//! when none is sent, and the resolved version is echoed on every response. A date after the
//! latest is refused: it would move to a version not published yet once one is.
//!
//! Handlers always speak the latest shape. A breaking change adds its date to [`VERSIONS`] and a
//! transformer that rewrites requests up from, and responses down to, the version a caller is
//! pinned on, keyed on the [`ApiVersion`] the middleware put in the request extensions.
//! One version at release, `2026-12-04`, also the first of v2's webhook payloads
//! (`V2_WEBHOOK_PAYLOADS`, §15). `2026-11-30`, v2's date before its release
//! (`PRERELEASE_VERSION`), reads as it.
use crate::v2::problem::{Problem, ProblemCode};
use chrono::NaiveDate;
use http::StatusCode;

pub use meteroid_rest_common::api_versions::{V2_WEBHOOK_PAYLOADS, VERSIONS};

pub const VERSION_HEADER: &str = "Meteroid-Version";

/// The version a request is served at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ApiVersion(pub NaiveDate);

impl ApiVersion {
    pub fn as_header(&self) -> String {
        self.0.format("%Y-%m-%d").to_string()
    }
}

fn published() -> impl Iterator<Item = NaiveDate> {
    VERSIONS.iter().map(|version| {
        NaiveDate::parse_from_str(version, "%Y-%m-%d").expect("a published version is a date")
    })
}

/// What a request sending no `Meteroid-Version` is served at: the latest version, as a webhook
/// endpoint created without one is pinned to.
pub fn default_version() -> ApiVersion {
    latest_version()
}

/// The latest published version: what a webhook endpoint created without a `Meteroid-Version`
/// pins, so a new integration gets the current payloads.
pub fn latest_version() -> ApiVersion {
    ApiVersion(published().last().expect("v2 has a version"))
}

/// The version `asked` resolves to: the latest published on or before it, none after the latest.
pub fn resolve(asked: Option<&str>) -> Result<ApiVersion, Problem> {
    let Some(asked) = asked.map(str::trim).filter(|asked| !asked.is_empty()) else {
        return Ok(default_version());
    };
    let refused = |detail: String| {
        Problem::new(
            StatusCode::BAD_REQUEST,
            ProblemCode::UnsupportedVersion,
            detail,
        )
    };
    let date = NaiveDate::parse_from_str(asked, "%Y-%m-%d").map_err(|_| {
        refused(format!(
            "{VERSION_HEADER} is a date, YYYY-MM-DD; '{asked}' is not one"
        ))
    })?;
    let latest = latest_version();
    if date > latest.0 {
        return Err(refused(format!(
            "{asked} is after the latest version of the API, {}: pin a published version, not \
             today's date",
            latest.as_header()
        )));
    }
    meteroid_rest_common::api_versions::version_at(date)
        .map(|version| {
            ApiVersion(
                NaiveDate::parse_from_str(version, "%Y-%m-%d")
                    .expect("a published version is a date"),
            )
        })
        .ok_or_else(|| {
            refused(format!(
                "{asked} is before the first version of the API, {}",
                VERSIONS[0]
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_resolves_to_the_version_in_force_then() {
        assert_eq!(resolve(None).unwrap().as_header(), "2026-12-04");
        assert_eq!(
            resolve(Some("2026-12-04")).unwrap().as_header(),
            "2026-12-04"
        );
        // v2's date before its release.
        assert_eq!(
            resolve(Some("2026-11-30")).unwrap().as_header(),
            "2026-12-04"
        );
        assert_eq!(resolve(None).unwrap(), latest_version());
        assert!(resolve(Some("2026-11-29")).is_err());
        assert!(resolve(Some("latest")).is_err());
    }

    /// A date after the latest version would move to the next one once it is published.
    #[test]
    fn a_date_after_the_latest_version_is_refused() {
        for asked in ["2026-12-05", "2026-12-15", "2027-03-15", "2099-01-01"] {
            let problem = resolve(Some(asked)).unwrap_err();
            assert_eq!(problem.code, ProblemCode::UnsupportedVersion, "{asked}");
            assert!(
                problem
                    .detail
                    .as_deref()
                    .unwrap_or_default()
                    .contains("2026-12-04"),
                "{asked}"
            );
        }
    }
}
