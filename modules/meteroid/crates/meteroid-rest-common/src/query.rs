use crate::extract::Rejection;
use axum::extract::FromRequestParts;
use http::request::Parts;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, de};
use std::fmt;
use std::str::FromStr;

/// Serde deserialization decorator to map empty Strings to None,
pub fn empty_string_as_none<'de, D, T>(de: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
    T::Err: fmt::Display,
{
    let opt = Option::<String>::deserialize(de)?;
    match opt.as_deref() {
        None | Some("") => Ok(None),
        Some(s) => FromStr::from_str(s).map_err(de::Error::custom).map(Some),
    }
}

/// Custom Query extractor that uses serde_qs for proper array parameter handling.
/// This supports repeated query params like `status=A&status=B` being parsed as Vec.
#[derive(Debug, Clone, Copy, Default)]
pub struct QueryParams<T>(pub T);

impl<T, S> FromRequestParts<S> for QueryParams<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Rejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parse_query(parts.uri.query().unwrap_or_default())
            .map(QueryParams)
            .map_err(|e| Rejection::bad_request(format!("Failed to deserialize query string: {e}")))
    }
}

/// Lists arrive comma-joined (OpenAPI `style: form, explode: false`, the separator sometimes
/// percent-encoded) or as repeated keys. A comma splits a value only where the value as sent does
/// not read: the fewest keys split, so a comma in a search stays in it.
fn parse_query<T: DeserializeOwned>(query: &str) -> Result<T, serde_html_form::de::Error> {
    let joined: Vec<&str> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(_, value)| has_separator(value))
        .map(|(key, _)| key)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .take(4)
        .collect();
    let first = serde_html_form::from_str(query);
    if first.is_ok() || joined.is_empty() {
        return first;
    }
    let mut subsets: Vec<u32> = (1..(1u32 << joined.len())).collect();
    subsets.sort_by_key(|subset| subset.count_ones());
    let mut last = first;
    for subset in subsets {
        let split: Vec<&str> = (0..joined.len())
            .filter(|i| subset & (1 << i) != 0)
            .map(|i| joined[i])
            .collect();
        last = serde_html_form::from_str(&expand_csv_query_values(query, &split));
        if last.is_ok() {
            break;
        }
    }
    last
}

fn has_separator(value: &str) -> bool {
    value.contains(',') || value.contains("%2C") || value.contains("%2c")
}

/// Expands the comma-joined values of the keys `split` into repeated-key form: `k=a,b,c` →
/// `k=a&k=b&k=c`.
fn expand_csv_query_values(query: &str, split: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        match pair.split_once('=') {
            Some((k, v)) if split.contains(&k) && has_separator(v) => {
                let normalized = v.replace("%2C", ",").replace("%2c", ",");
                out.extend(
                    normalized
                        .split(',')
                        .filter(|piece| !piece.is_empty())
                        .map(|piece| format!("{k}={piece}")),
                );
            }
            _ => out.push(pair.to_owned()),
        }
    }
    out.join("&")
}

impl<T> axum_valid::HasValidate for QueryParams<T> {
    type Validate = T;
    fn get_validate(&self) -> &T {
        &self.0
    }
}

#[cfg(test)]
mod query_rewrite_tests {
    use super::{expand_csv_query_values, parse_query};
    use serde::Deserialize;

    fn all(query: &str) -> String {
        expand_csv_query_values(query, &["statuses", "k"])
    }

    #[test]
    fn passes_simple_pairs_through() {
        assert_eq!(all("a=1&b=2"), "a=1&b=2");
    }

    #[test]
    fn expands_only_the_csv_pair() {
        assert_eq!(
            all("page=0&statuses=A,B&per_page=10&statuses=C"),
            "page=0&statuses=A&statuses=B&per_page=10&statuses=C"
        );
    }

    #[test]
    fn preserves_repeated_keys_and_empty_values() {
        assert_eq!(all("k=a&k=b"), "k=a&k=b");
        assert_eq!(all("k="), "k=");
        assert_eq!(all(""), "");
    }

    #[test]
    fn drops_empty_csv_pieces_and_reads_encoded_commas() {
        assert_eq!(all("k=a,,b,"), "k=a&k=b");
        assert_eq!(
            all("statuses=ACTIVE%2CTRIAL_ACTIVE,PAUSED"),
            "statuses=ACTIVE&statuses=TRIAL_ACTIVE&statuses=PAUSED"
        );
    }

    #[derive(Deserialize, Debug, PartialEq)]
    #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
    enum Status {
        Active,
        Paused,
    }

    #[derive(Deserialize, Debug, PartialEq)]
    struct Filters {
        search: Option<String>,
        #[serde(default)]
        statuses: Vec<Status>,
    }

    #[test]
    fn a_comma_splits_a_list_only() {
        let read: Filters = parse_query("search=Acme,%20Inc&statuses=ACTIVE%2CPAUSED").unwrap();
        assert_eq!(read.search.as_deref(), Some("Acme, Inc"));
        assert_eq!(read.statuses, vec![Status::Active, Status::Paused]);
        let read: Filters = parse_query("statuses=ACTIVE&statuses=PAUSED").unwrap();
        assert_eq!(read.statuses, vec![Status::Active, Status::Paused]);
        assert!(parse_query::<Filters>("statuses=ACTIVE,GONE").is_err());
    }
}
