//! The v2 document as published and served (ADR-0013 §3), finished as JSON once the routes and
//! the edition's modules are merged: what utoipa's model cannot hold (`components.headers`, a
//! response header by reference) and what an SDK generator reads off the document to send the
//! common headers itself, page a list and require an `Idempotency-Key`, in a key order that
//! never changes from one generation to the next.
//!
//! - The headers every request may send (`Meteroid-Version`, `Idempotency-Key`,
//!   `X-Request-Id`) are documented once, in `components.parameters`. The SDK sends the version
//!   and the request id itself, so no operation declares them; an operation taking a key declares
//!   `Idempotency-Key` by reference, required where its `x-idempotency` is `required`.
//! - The headers responses carry (`Meteroid-Version`, `Request-Id`, `Idempotent-Replayed` where
//!   a key is taken, `ETag` on a conditional read) are `components.headers`, referenced by each
//!   response. The request rate's `RateLimit-*` and `Retry-After` are documented on the `429`.
//! - A response other than a success with a body of its own, alike on several operations, is
//!   written once in `components.responses` and referenced, with the operation's description.
//! - Every operation answers `400`, `401`, `429`, `500` and `503` as problems
//!   (`components.responses`, each with examples), the `401` with its `WWW-Authenticate`, the
//!   `429` with the rate limit's headers and limits. One taking a key also answers `409
//!   idempotency_request_in_progress` and `422 idempotency_key_reused`.
//! - Every list's `after` says what a cursor is, how long it reads and what refuses one.
//! - Every POST but a preview and the entitlement check carries `x-idempotency: required |
//!   optional`, and so does a PATCH taking a key (`idempotency::KEYED_PATCHES`); every list
//!   paged by cursor carries `x-pagination`.
//! - Every object a JSON body holds is closed (`additionalProperties: false`): the body extractor
//!   refuses a field it does not have (`v2::extract`). One a response flattens (`allOf`) is left
//!   open, as closing it would refuse the response's own fields.
//! - Every enum a response holds is open: it lists its values as `enum` and again as
//!   `x-extensible-enum`, which tells a generated client to accept a value it does not know. An
//!   enum only requests hold is closed (`enum` alone), as is a tag (a single value).
//! - A property a response schema does not require is left out when it has no value, never sent
//!   as `null`: it is not nullable. One sent as `null` is required (`#[schema(required)]`).
//! - The bounds the handlers check (`v2::bounds`, the codes' own checks) are the schemas'
//!   (`maxLength`, `pattern`, `maxItems`, `minimum`…), and a currency is `^[A-Z]{3}$`.
use crate::v2::envelope::{CALLER_REQUEST_ID_HEADER, REQUEST_ID_HEADER};
use crate::v2::idempotency::{
    HOLDS_SECRET_EXTENSION, IDEMPOTENCY_KEY_HEADER, KEYED_PATCHES, REPLAYED_HEADER, keyless_post,
};
use crate::v2::pagination::{DEFAULT_LIMIT, MAX_LIMIT};
use crate::v2::problem::PROBLEM_CONTENT_TYPE;
use crate::v2::version::{VERSION_HEADER, VERSIONS};
use meteroid_app::config::RestRateLimitConfig;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Whether an operation takes an `Idempotency-Key`: `required` or `optional`. A GET, a PUT, a
/// DELETE, a preview, the entitlement check and a PATCH but those of
/// `idempotency::KEYED_PATCHES` take none, and carry no such extension.
pub const IDEMPOTENCY_EXTENSION: &str = "x-idempotency";

/// The values of an open enum, which may grow without a new version (Zalando's convention, which
/// the compatibility check reads: a value added to a response is not a break).
pub const EXTENSIBLE_ENUM: &str = "x-extensible-enum";

/// What each value of an enum means, in `enum`'s order (openapi-generator's convention).
pub const ENUM_DESCRIPTIONS: &str = "x-enum-descriptions";

/// How a list is paged: the query parameter taking the cursor, the response fields giving the
/// next one and telling whether more follow, the items and the page size.
pub const PAGINATION_EXTENSION: &str = "x-pagination";

/// The operations refusing a request without an `Idempotency-Key` (`400
/// idempotency_key_required`): the writes that can invoice, credit or record money, and the usage
/// counted by the app, which a retry must never apply twice.
pub const KEY_REQUIRED: &[&str] = &[
    "create_subscription",
    "activate_subscription",
    "change_plan",
    "change_quantity",
    "change_level",
    "amend_subscription",
    "cancel_subscription",
    "end_trial",
    "create_invoice",
    "record_invoice_payment",
    "reverse_invoice_payment",
    "create_credit_note",
    "create_credit_grant",
    "create_top_up",
    "report_entitlement_usage",
    "apply_subscription_offer",
    "redeem_subscription_coupon",
    "edit_timeline",
];

/// Bodies v1 defines (and an edition's module shares with its v1 routes), published in v2 under
/// v2's names: `<Verb><Noun>` for a request, its result for a response. v1's document keeps
/// theirs.
pub const RENAMED_SCHEMAS: &[(&str, &str)] = &[("EventChangeResponse", "EventChange")];

/// The schema a retry's replay reads as when the first response was not kept.
const REPLAY_MARKER: &str = "IdempotentReplayMarker";
/// The `components.parameters` entry an operation whose `x-idempotency` is `required` declares:
/// `Idempotency-Key`, required. An `optional` one declares [`IDEMPOTENCY_KEY_HEADER`]'s.
const REQUIRED_KEY_PARAMETER: &str = "Idempotency-Key-Required";

/// The headers the request rate's limiter adds to every response it counted
/// (`rate_limiter::middleware::axum`).
const RATE_LIMIT_HEADERS: [&str; 5] = [
    "RateLimit-Limit",
    "RateLimit-Remaining",
    "RateLimit-Reset",
    "RateLimit-Policy",
    "RateLimit",
];
const RETRY_AFTER_HEADER: &str = "Retry-After";
const ETAG_HEADER: &str = "ETag";

/// The request id the examples of problems carry.
const EXAMPLE_REQUEST_ID: &str = "req_0194f3c2a7b84e6f9d1c5a2b3e4f6a7b";

/// The problem responses every operation documents, by status, as `components.responses`.
const COMMON_PROBLEMS: &[(&str, &str, &str)] = &[
    (
        "400",
        "BadRequest",
        "The request could not be read: a malformed body or parameter (`invalid_request`), or an \
         unsupported `Meteroid-Version` (`unsupported_version`). An operation whose \
         `x-idempotency` is `required` refuses a request without an `Idempotency-Key` \
         (`idempotency_key_required`, the header named in `errors`).",
    ),
    (
        "401",
        "Unauthorized",
        "The API key is missing, unknown or revoked.",
    ),
    (
        "403",
        "Forbidden",
        "The API key may not do this: its permissions or a delegated access (`forbidden`). Or the \
         organization's plan or edition does not include what was asked, or it is turned off \
         (`feature_not_available`): an operation's own `403` says what it gates.",
    ),
    (
        "429",
        "TooManyRequests",
        "Too many requests: retry later, with the same `Idempotency-Key` for a POST.",
    ),
    (
        "500",
        "InternalError",
        "Something failed on Meteroid's side (`internal_error`). Retry with the same \
         `Idempotency-Key`; quote the `request_id` to support if it persists.",
    ),
    (
        "503",
        "Unavailable",
        "A service the request needs is unavailable for now, the database or metering \
         (`unavailable`): retry later, with the same `Idempotency-Key` for a POST.",
    ),
];

/// The problem responses an operation taking an `Idempotency-Key` documents beside its own, by
/// status, as `components.responses`: their codes, and what an operation's own response of that
/// status adds.
const KEYED_PROBLEMS: &[(&str, &str, &[&str], &str)] = &[
    (
        "409",
        "IdempotencyConflict",
        &[
            "idempotency_request_in_progress",
            "idempotency_response_lost",
        ],
        "The first request with this `Idempotency-Key` is still running \
         (`idempotency_request_in_progress`): retry later with the same key. Or it was applied \
         but its response was lost (`idempotency_response_lost`): read the resource for its \
         result, never send it again with a new key.",
    ),
    (
        "422",
        "IdempotencyKeyReused",
        &["idempotency_key_reused"],
        "This `Idempotency-Key` was sent with another request (`idempotency_key_reused`): a \
         new request takes a new key.",
    ),
];

/// The problem response an operation taking query parameters documents when it has no `422` of
/// its own: a parameter it refuses.
const QUERY_PROBLEM: (&str, &str, &str) = (
    "422",
    "InvalidParameter",
    "A query parameter is refused (`validation_failed`): out of its bounds, not one of its \
     values, or sent with another it excludes, named in `errors`.",
);

/// What a list's `after` says, on every list paged by cursor: what a list's own text adds follows
/// it.
pub const CURSOR_DESCRIPTION: &str = "The `next_cursor` of the previous page; omit it for the \
     first page. Send it back as is, with the same filters and `order`: pages never repeat or \
     skip an item as the list changes. A cursor from another list is refused \
     (`422 validation_failed`, `invalid` at `after`).";

/// The text of a list's `after` the document replaces with [`CURSOR_DESCRIPTION`].
const PLAIN_CURSOR: &str = "The `next_cursor` of the previous page.";

/// The limits of the request rate and those counted within a request, at their defaults
/// (`RestRateLimitConfig`, and the Enterprise event corrections'), for the `429` response.
fn rate_limits() -> String {
    let limits = RestRateLimitConfig::default();
    let grouped = |count: u64| {
        let digits = count.to_string();
        let mut out = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                out.push(',');
            }
            out.push(digit);
        }
        out
    };
    format!(
        "Too many requests: retry later, with the same `Idempotency-Key` for a POST.\n\n\
         Limits are token buckets per tenant environment, shared by its API keys. Defaults, \
         production / other environments (`RATE_LIMIT_REST_*` when self-hosted):\n\n\
         - Requests: {} / {} a second, on every route but those below.\n\
         - Entitlement and wallet checks (`…/check`): {} / {} a second.\n\
         - Event routes (`/api/v2/events/…`): {} / {} requests a second.\n\
         - Events ingested: {} / {} a second, unless your plan sets its own.\n\
         - Usage reads (`/usage/summary`, `…/usage…`): {} / {} a minute, unless your plan sets \
         its own.\n\
         - Event corrections (`…/void`, `…/amend`): 600 / 120 a minute.\n\n\
         The first three send the `RateLimit` headers, and `Retry-After` on a `429`. The others \
         answer `429 rate_limited` with `Retry-After`.",
        grouped(limits.prod_rps),
        grouped(limits.non_prod_rps),
        grouped(limits.prod_check_rps),
        grouped(limits.non_prod_check_rps),
        grouped(limits.prod_metering_rps),
        grouped(limits.non_prod_metering_rps),
        grouped(limits.prod_metering_eps),
        grouped(limits.non_prod_metering_eps),
        grouped(limits.prod_usage_costs_rpm),
        grouped(limits.non_prod_usage_costs_rpm),
    )
}

const METHODS: [&str; 5] = ["get", "put", "post", "delete", "patch"];

const KEY_ORDER: [&str; 6] = ["openapi", "info", "servers", "paths", "components", "tags"];

/// Finishes the JSON of the routes' document (`openapi::spec_json`).
pub fn finish(root: &mut Map<String, Value>) {
    rename_schemas(root);
    close_bodies(root);
    drop_retired_event_types(root);
    root.insert("servers".to_owned(), servers());
    let paged = paged_lists(root);
    if let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) {
        for (path, item) in paths.iter_mut() {
            let Some(item) = item.as_object_mut() else {
                continue;
            };
            for method in METHODS {
                if let Some(operation) = item.get_mut(method).and_then(Value::as_object_mut) {
                    finish_operation(path, method, operation, &paged);
                }
            }
        }
    }
    let components = root
        .entry("components")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(components) = components.as_object_mut() {
        components.insert("responses".to_owned(), problem_responses());
        components.insert("parameters".to_owned(), request_headers());
        components.insert("headers".to_owned(), response_headers());
    }
    share_responses(root);
    finish_schemas(root);
    describe_problem_codes(root);
    share_query_parameters(root);
    let mut rest = std::mem::take(root);
    for key in KEY_ORDER {
        if let Some(value) = rest.remove(key) {
            root.insert(key.to_owned(), value);
        }
    }
    root.extend(rest);
}

/// The query parameters most lists send alike, written once in `components.parameters` under
/// their name.
const SHARED_QUERY_PARAMETERS: [&str; 3] = ["limit", "after", "order"];

/// Writes each of [`SHARED_QUERY_PARAMETERS`] once, as most operations send it, and has those
/// operations reference it. An operation that describes it its own way keeps it inline.
fn share_query_parameters(root: &mut Map<String, Value>) {
    // Each reading of a parameter and how many operations send it, in the order first sent.
    let mut readings: BTreeMap<&str, Vec<(Value, usize)>> = BTreeMap::new();
    for operation in operations(root) {
        for parameter in operation
            .get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = shared_query_parameter(parameter) else {
                continue;
            };
            let readings = readings.entry(name).or_default();
            match readings
                .iter_mut()
                .find(|(reading, _)| reading == parameter)
            {
                Some((_, uses)) => *uses += 1,
                None => readings.push((parameter.clone(), 1)),
            }
        }
    }
    let shared: BTreeMap<&str, Value> = readings
        .into_iter()
        .filter_map(|(name, readings)| {
            // The most sent; of two sent alike, the first.
            readings
                .into_iter()
                .rev()
                .filter(|(_, uses)| *uses > 1)
                .max_by_key(|(_, uses)| *uses)
                .map(|(reading, _)| (name, reading))
        })
        .collect();
    if shared.is_empty() {
        return;
    }
    let mut written = Map::new();
    if let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) {
        for item in paths.values_mut().filter_map(Value::as_object_mut) {
            for method in METHODS {
                let Some(parameters) = item
                    .get_mut(method)
                    .and_then(|operation| operation.get_mut("parameters"))
                    .and_then(Value::as_array_mut)
                else {
                    continue;
                };
                for parameter in parameters.iter_mut() {
                    let Some(name) = shared_query_parameter(parameter) else {
                        continue;
                    };
                    if shared.get(name) == Some(&*parameter) {
                        let inline = std::mem::replace(
                            parameter,
                            json!({"$ref": format!("#/components/parameters/{name}")}),
                        );
                        written.entry(name).or_insert(inline);
                    }
                }
            }
        }
    }
    if let Some(parameters) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("parameters"))
        .and_then(Value::as_object_mut)
    {
        parameters.extend(written);
    }
}

/// The name of `parameter` when it is one of [`SHARED_QUERY_PARAMETERS`], sent in the query.
fn shared_query_parameter(parameter: &Value) -> Option<&'static str> {
    if parameter["in"] != "query" {
        return None;
    }
    SHARED_QUERY_PARAMETERS
        .into_iter()
        .find(|name| parameter["name"] == *name)
}

/// The name of a response written once in `components.responses`, by status.
fn response_name(status: &str) -> &'static str {
    match status {
        "202" => "Accepted",
        "204" => "NoContent",
        "304" => "NotModified",
        "400" => "BadRequest",
        "401" => "Unauthorized",
        "402" => "PaymentRequired",
        "403" => "Forbidden",
        "404" => "NotFound",
        "409" => "Conflict",
        "413" => "ContentTooLarge",
        "415" => "UnsupportedMediaType",
        "422" => "UnprocessableContent",
        "429" => "TooManyRequests",
        "503" => "Unavailable",
        _ => "Response",
    }
}

/// Writes once each response several operations answer alike, but for its description, and
/// references it from each: the operation's own description stays beside the reference
/// (OpenAPI 3.1). A `200` or `201` holds its operation's own body and stays where it is.
fn share_responses(root: &mut Map<String, Value>) {
    type At = (String, String, String);
    let mut groups: BTreeMap<(String, String), Vec<(At, String)>> = BTreeMap::new();
    let Some(paths) = root.get("paths").and_then(Value::as_object) else {
        return;
    };
    for (path, item) in paths {
        for method in METHODS {
            let Some(responses) = item
                .pointer(&format!("/{method}/responses"))
                .and_then(Value::as_object)
            else {
                continue;
            };
            for (status, response) in responses {
                let Some(response) = response.as_object() else {
                    continue;
                };
                if response.contains_key("$ref") || matches!(status.as_str(), "200" | "201") {
                    continue;
                }
                let mut body = response.clone();
                let description = body
                    .remove("description")
                    .and_then(|text| text.as_str().map(str::to_owned))
                    .unwrap_or_default();
                let at = (path.clone(), (*method).to_owned(), status.clone());
                groups
                    .entry((status.clone(), Value::Object(body).to_string()))
                    .or_default()
                    .push((at, description));
            }
        }
    }
    let mut shared = root
        .get("components")
        .and_then(|components| components.get("responses"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut groups: Vec<_> = groups.into_iter().filter(|(_, at)| at.len() > 1).collect();
    groups.sort_by(|((a, a_body), a_at), ((b, b_body), b_at)| {
        a.cmp(b)
            .then(b_at.len().cmp(&a_at.len()))
            .then(a_body.cmp(b_body))
    });
    let mut references = Vec::new();
    for ((status, body), at) in groups {
        let mut body: Map<String, Value> = serde_json::from_str(&body).expect("a response");
        let keyed = body
            .get("headers")
            .is_some_and(|headers| headers.get(REPLAYED_HEADER).is_some());
        let base = format!(
            "{}{}",
            response_name(&status),
            if keyed { "WithKey" } else { "" }
        );
        let name = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}{n}")))
            .find(|name| !shared.contains_key(name))
            .expect("a free name");
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (_, description) in &at {
            *counts.entry(description).or_default() += 1;
        }
        let common = counts
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(text, _)| (*text).to_owned())
            .unwrap_or_default();
        let mut response = Map::new();
        response.insert("description".to_owned(), Value::String(common.clone()));
        response.append(&mut body);
        shared.insert(name.clone(), Value::Object(response));
        for (at, description) in at {
            let mut reference = Map::new();
            reference.insert(
                "$ref".to_owned(),
                json!(format!("#/components/responses/{name}")),
            );
            if description != common {
                reference.insert("description".to_owned(), Value::String(description));
            }
            references.push((at, Value::Object(reference)));
        }
    }
    if let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) {
        for ((path, method, status), reference) in references {
            if let Some(response) = paths
                .get_mut(&path)
                .and_then(|item| item.pointer_mut(&format!("/{method}/responses/{status}")))
            {
                *response = reference;
            }
        }
    }
    if let Some(components) = root.get_mut("components").and_then(Value::as_object_mut) {
        let mut sorted: Vec<(String, Value)> = shared.into_iter().collect();
        sorted.sort_by(|(a, _), (b, _)| a.cmp(b));
        components.insert(
            "responses".to_owned(),
            Value::Object(sorted.into_iter().collect()),
        );
    }
}

/// What each problem code means: `x-enum-descriptions` in `enum`'s order, for a generator's
/// docstrings, and a list in the description, for a reader.
fn describe_problem_codes(root: &mut Map<String, Value>) {
    use crate::v2::problem::ProblemCode;
    let Some(schema) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(|schemas| schemas.get_mut("ProblemCode"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let described: Vec<(String, &str)> = schema
        .get("enum")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|value| {
            let description = ProblemCode::ALL
                .iter()
                .find(|code| code.as_str() == value)
                .map(|code| code.description())
                .unwrap_or_default();
            (value.to_owned(), description)
        })
        .collect();
    let listed: Vec<String> = described
        .iter()
        .map(|(value, description)| format!("- `{value}`: {description}"))
        .collect();
    let intro = schema
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let description = format!("{intro}\n\n{}", listed.join("\n"));
    schema.insert("description".to_owned(), json!(description));
    schema.insert(
        ENUM_DESCRIPTIONS.to_owned(),
        Value::Array(described.iter().map(|(_, text)| json!(text)).collect()),
    );
}

/// What the schemas say once every operation and webhook holding them is in the document: run
/// by [`finish`], and again by [`attach_webhooks`] for the schemas only a webhook holds.
fn finish_schemas(root: &mut Map<String, Value>) {
    describe_properties(root);
    open_enums(root);
    never_null(root);
    constrain(root);
}

/// Gives a description its property, where a generator reads it for the field's docstring: an
/// optional reference's (`oneOf: [{$ref, description}, {type: null}]`, as utoipa writes a
/// documented `Option<_>`) moves up to the property, and a variant's tag says which variant of
/// which union it names.
fn describe_properties(root: &mut Map<String, Value>) {
    let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let mut tags = Vec::new();
    for (union, schema) in schemas.iter() {
        let Some(property) = schema["discriminator"]["propertyName"].as_str() else {
            continue;
        };
        for (tag, target) in schema["discriminator"]["mapping"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if let Some(variant) = target
                .as_str()
                .and_then(|target| target.strip_prefix(SCHEMA_REF))
            {
                tags.push((
                    variant.to_owned(),
                    property.to_owned(),
                    tag.clone(),
                    union.clone(),
                ));
            }
        }
    }
    for (variant, property, tag, union) in tags {
        if let Some(declared) = schemas
            .get_mut(&variant)
            .and_then(|schema| schema.get_mut("properties"))
            .and_then(|properties| properties.get_mut(&property))
            .and_then(Value::as_object_mut)
            && !declared.contains_key("description")
        {
            declared.insert(
                "description".to_owned(),
                json!(format!("`{tag}`: names this variant of `{union}`.")),
            );
        }
    }
    for schema in schemas.values_mut() {
        hoist_descriptions(schema);
    }
}

fn hoist_descriptions(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
                for property in properties.values_mut() {
                    let Some(property) = property.as_object_mut() else {
                        continue;
                    };
                    if property.contains_key("description") {
                        continue;
                    }
                    let Some(members) = property.get_mut("oneOf").and_then(Value::as_array_mut)
                    else {
                        continue;
                    };
                    if members.len() != 2 || !members.iter().any(|member| member["type"] == "null")
                    {
                        continue;
                    }
                    let described = members
                        .iter_mut()
                        .filter_map(Value::as_object_mut)
                        .find_map(|member| member.remove("description"));
                    if let Some(description) = described {
                        property.insert("description".to_owned(), description);
                    }
                }
            }
            object.values_mut().for_each(hoist_descriptions);
        }
        Value::Array(items) => items.iter_mut().for_each(hoist_descriptions),
        _ => {}
    }
}

/// v1 event types v2 does not list: never emitted any more, refused on v2's writes.
pub const RETIRED_EVENT_TYPES: [&str; 1] = ["entitlement.too_many_groups"];

fn drop_retired_event_types(root: &mut Map<String, Value>) {
    if let Some(values) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(|schemas| schemas.get_mut("EventType"))
        .and_then(|event_type| event_type.get_mut("enum"))
        .and_then(Value::as_array_mut)
    {
        values.retain(|value| {
            !value
                .as_str()
                .is_some_and(|name| RETIRED_EVENT_TYPES.contains(&name))
        });
    }
}

/// Where the API is served; every path starts with `/api/v2`.
fn servers() -> Value {
    json!([
        {"url": "https://api.meteroid.com", "description": "Meteroid Cloud"},
        {
            "url": "{base_url}",
            "description": "A self-hosted instance: its REST API's external URL",
            "variables": {"base_url": {"default": "http://localhost:8084"}}
        }
    ])
}

fn schema_ref(name: &str) -> String {
    format!("#/components/schemas/{name}")
}

fn references<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::Object(object) => {
            if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                out.push(reference);
            }
            object.values().for_each(|value| references(value, out));
        }
        Value::Array(items) => items.iter().for_each(|value| references(value, out)),
        _ => {}
    }
}

/// The schemas a JSON request body holds, by name, followed through their references.
fn body_schemas(root: &Map<String, Value>) -> BTreeSet<String> {
    let mut found = Vec::new();
    for operation in operations(root) {
        let content = operation
            .pointer("/requestBody/content")
            .and_then(Value::as_object);
        for (content_type, media) in content.into_iter().flatten() {
            if content_type.ends_with("json") {
                references(media, &mut found);
            }
        }
    }
    held_through(root, found)
}

/// The schemas a response holds, an operation's, a shared one's or a webhook's payload, by name,
/// followed through their references.
fn response_schemas(root: &Map<String, Value>) -> BTreeSet<String> {
    let mut found = Vec::new();
    for operation in operations(root) {
        if let Some(responses) = operation.get("responses") {
            references(responses, &mut found);
        }
    }
    if let Some(shared) = root.get("components").and_then(|c| c.get("responses")) {
        references(shared, &mut found);
    }
    if let Some(webhooks) = root.get("webhooks") {
        references(webhooks, &mut found);
    }
    held_through(root, found)
}

fn operations(root: &Map<String, Value>) -> impl Iterator<Item = &Value> {
    root.get("paths")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
        .flat_map(|item| METHODS.into_iter().filter_map(|method| item.get(method)))
}

/// The schemas `found` references, and those they reference in turn, by name.
fn held_through(root: &Map<String, Value>, found: Vec<&str>) -> BTreeSet<String> {
    let schemas = root
        .get("components")
        .and_then(|components| components.get("schemas"))
        .and_then(Value::as_object);
    let mut held = BTreeSet::new();
    let mut next: Vec<String> = found.into_iter().map(str::to_owned).collect();
    while let Some(reference) = next.pop() {
        let Some(name) = reference.strip_prefix("#/components/schemas/") else {
            continue;
        };
        if !held.insert(name.to_owned()) {
            continue;
        }
        if let Some(schema) = schemas.and_then(|schemas| schemas.get(name)) {
            let mut inner = Vec::new();
            references(schema, &mut inner);
            next.extend(inner.into_iter().map(str::to_owned));
        }
    }
    held
}

/// Opens every enum a response holds (ADR-0013 §3), in the responses and the schemas they hold.
fn open_enums(root: &mut Map<String, Value>) {
    let held = response_schemas(root);
    if let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) {
        for item in paths.values_mut() {
            for method in METHODS {
                if let Some(responses) = item.pointer_mut(&format!("/{method}/responses")) {
                    open_enum(responses);
                }
            }
        }
    }
    let Some(components) = root.get_mut("components").and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(shared) = components.get_mut("responses") {
        open_enum(shared);
    }
    if let Some(schemas) = components.get_mut("schemas").and_then(Value::as_object_mut) {
        for (name, schema) in schemas.iter_mut() {
            if held.contains(name) {
                open_named_enum(schema);
                open_enum(schema);
            }
        }
    }
}

/// A named enum schema is open even with one value (`CheckHint`): only a property's single value,
/// a discriminator's tag, stays closed.
fn open_named_enum(schema: &mut Value) {
    if let Some(object) = schema.as_object_mut()
        && let Some(values) = object.get("enum").and_then(Value::as_array).cloned()
    {
        object.insert(EXTENSIBLE_ENUM.to_owned(), Value::Array(values));
    }
}

/// Marks the enums of `value` open, listing their values in `x-extensible-enum` beside `enum`:
/// a generator types the known values and a client built for openness keeps any other.
fn open_enum(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(values) = object
                .get("enum")
                .and_then(Value::as_array)
                .filter(|values| values.len() > 1)
                .cloned()
            {
                object.insert(EXTENSIBLE_ENUM.to_owned(), Value::Array(values));
            }
            object.values_mut().for_each(open_enum);
        }
        Value::Array(items) => items.iter_mut().for_each(open_enum),
        _ => {}
    }
}

/// Makes every property a response schema does not require not nullable: serialized with
/// `skip_serializing_if`, it is left out, never `null`. A schema a merge patch holds keeps its
/// `null`, which removes what it names (`billing_address.line2`).
fn never_null(root: &mut Map<String, Value>) {
    let held = response_schemas(root);
    let patched = merge_patch_schemas(root);
    let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for (name, schema) in schemas.iter_mut() {
        if held.contains(name) && !patched.contains(name) {
            optional_never_null(schema);
        }
    }
}

/// The schemas a merge patch body holds, by name, followed through their references.
fn merge_patch_schemas(root: &Map<String, Value>) -> BTreeSet<String> {
    let mut found = Vec::new();
    for operation in operations(root) {
        let content = operation
            .pointer("/requestBody/content")
            .and_then(Value::as_object);
        for (content_type, media) in content.into_iter().flatten() {
            if content_type.contains("merge-patch") {
                references(media, &mut found);
            }
        }
    }
    held_through(root, found)
}

/// [`never_null`] in `schema` and the schemas it holds inline.
fn optional_never_null(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    let required: BTreeSet<String> = object
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
        for (name, property) in properties.iter_mut() {
            if !required.contains(name) {
                not_null(property);
            }
            optional_never_null(property);
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(inner) = object.get_mut(key) {
            optional_never_null(inner);
        }
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        for member in object
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            optional_never_null(member);
        }
    }
}

/// `schema` without `null`: dropped from its types and values, and a `oneOf`/`anyOf` of it and
/// one other schema becomes that schema.
fn not_null(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    if let Some(Value::Array(types)) = object.get_mut("type") {
        types.retain(|kind| kind.as_str() != Some("null"));
        if types.len() == 1 {
            let only = types.remove(0);
            object.insert("type".to_owned(), only);
        }
    }
    for key in ["enum", EXTENSIBLE_ENUM] {
        if let Some(Value::Array(values)) = object.get_mut(key) {
            values.retain(|value| !value.is_null());
        }
    }
    if object.get("default").is_some_and(Value::is_null) {
        object.remove("default");
    }
    for key in ["oneOf", "anyOf"] {
        let Some(members) = object.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        let before = members.len();
        members.retain(|member| member["type"] != "null");
        if members.len() == before || members.len() != 1 {
            continue;
        }
        let only = members.remove(0);
        object.remove(key);
        if let Value::Object(only) = only {
            for (field, value) in only {
                object.entry(field).or_insert(value);
            }
        }
    }
}

/// What a property's schema says beside its type: a bound a handler checks, or what a map's
/// values are. Merged into the property, `{schema: {property: what}}`.
fn constraints() -> Vec<(&'static str, &'static str, Value)> {
    use crate::v2::bounds::{
        BILLING_DAY_ANCHORS, MAX_ADD_ONS, MAX_CHARGES, MAX_CHECKOUT_EXPIRY_HOURS, MAX_COUNTRIES,
        MAX_COUPONS, MAX_DESCRIPTION_CHARS, MAX_DIMENSIONS, MAX_ENTITLEMENTS, MAX_EVENT_TYPES,
        MAX_FILTERS, MAX_KEYS, MAX_LINES, MAX_LOW_BALANCE_THRESHOLDS, MAX_NAME_CHARS,
        MAX_NET_TERMS_DAYS, MAX_OPTIONS, MAX_PLANS, MAX_RATES_PER_WRITE, MAX_VALUES,
    };
    use crate::v2::charges::{MAX_DIMENSION_RATES, MAX_LEVELS, MAX_PRICES, MAX_TIERS};
    use meteroid_domain::catalog_codes::MAX_CODE_LEN;

    let name = json!({"minLength": 1, "maxLength": MAX_NAME_CHARS});
    let short = json!({"maxLength": MAX_NAME_CHARS});
    let description = json!({"maxLength": MAX_DESCRIPTION_CHARS});
    let most = |count: usize| json!({"maxItems": count});
    let catalog_code = json!({
        "minLength": 1,
        "maxLength": MAX_CODE_LEN,
        "pattern": "^[a-z0-9][a-z0-9_-]*$"
    });
    let net_terms = json!({"minimum": 0, "maximum": MAX_NET_TERMS_DAYS});
    let day = json!({
        "minimum": BILLING_DAY_ANCHORS.start(),
        "maximum": BILLING_DAY_ANCHORS.end()
    });
    let decimals = json!({"additionalProperties": {"type": "string", "format": "decimal"}});
    let mut found = Vec::new();
    let mut add = |schemas: &[&'static str], property: &'static str, what: &Value| {
        found.extend(
            schemas
                .iter()
                .map(|schema| (*schema, property, what.clone())),
        );
    };
    add(
        &[
            "CreateAddOn",
            "CreateFeature",
            "CreateManagedQuantity",
            "CreateMetric",
            "CreatePlan",
            "CreateProduct",
            "CreateProductFamily",
            "CreateRateCard",
            "CreateResourceType",
            "OptionInput",
            "UpdateAddOn",
            "UpdateFeature",
            "UpdateManagedQuantity",
            "UpdateMetric",
            "UpdatePlan",
            "UpdateProduct",
            "UpdateProductFamily",
            "UpdateRateCard",
            "UpdateResourceType",
        ],
        "name",
        &name,
    );
    add(&["Charge", "CreateCustomer", "PutResource"], "name", &short);
    add(&["CreateFeature", "UpdateFeature"], "unit", &short);
    add(
        &[
            "CreateAddOn",
            "CreateCoupon",
            "CreateFeature",
            "CreateMetric",
            "CreatePlan",
            "CreateProduct",
            "UpdateAddOn",
            "UpdateCoupon",
            "UpdateFeature",
            "UpdateMetric",
            "UpdatePlan",
            "UpdateProduct",
        ],
        "description",
        &description,
    );
    add(
        &["EntitlementInput", "UpdateEntitlementOverride"],
        "reason",
        &description,
    );
    add(
        &[
            "CreateAddOn",
            "CreatePlan",
            "CreateProduct",
            "CreateProductFamily",
            "CreateMetric",
            "CreateRateCard",
        ],
        "code",
        &catalog_code,
    );
    add(
        &["CreateFeature"],
        "code",
        &json!({
            "minLength": 1,
            "maxLength": crate::v2::features::MAX_CODE_LENGTH,
            "pattern": "^[a-z0-9][a-z0-9_-]*$"
        }),
    );
    add(
        &["CreateCoupon"],
        "code",
        &json!({
            "minLength": 1,
            "maxLength": crate::v2::coupons::MAX_CODE_CHARS,
            "pattern": "^[A-Za-z0-9_-]+$"
        }),
    );
    add(&["PlanDraft"], "options", &most(MAX_OPTIONS));
    add(&["PlanDraft"], "charges", &most(MAX_CHARGES));
    add(&["CreateCharges"], "add", &most(MAX_CHARGES));
    add(&["CreateCharges"], "override", &most(MAX_CHARGES));
    add(&["CreateCharges"], "remove", &most(MAX_CHARGES));
    add(&["ChargeChanges"], "add", &most(MAX_CHARGES));
    add(&["ChargeChanges"], "edit", &most(MAX_CHARGES));
    add(&["ChargeChanges"], "remove", &most(MAX_CHARGES));
    add(&["AddOnChanges"], "add", &most(MAX_ADD_ONS));
    add(&["AddOnChanges"], "edit", &most(MAX_ADD_ONS));
    add(&["AddOnChanges"], "remove", &most(MAX_ADD_ONS));
    add(
        &[
            "CheckCoupon",
            "CreateCheckoutSession",
            "CreateSubscription",
            "OfferDiscountGrantInput",
            "PlanDraft",
        ],
        "add_ons",
        &most(MAX_ADD_ONS),
    );
    add(
        &["CreateCheckoutSession", "CreateSubscription"],
        "coupons",
        &most(MAX_COUPONS),
    );
    add(
        &["CreateAddOn", "PlanDraft", "UpdateAddOn", "UpdateProduct"],
        "entitlements",
        &most(MAX_ENTITLEMENTS),
    );
    add(
        &["CreateFeature", "UpdateFeature"],
        "defaults",
        &most(MAX_ENTITLEMENTS),
    );
    add(
        &["CreateSubscription"],
        "entitlement_overrides",
        &most(MAX_ENTITLEMENTS),
    );
    add(&["SetRates"], "rates", &most(MAX_RATES_PER_WRITE));
    add(&["SetRates"], "remove", &most(MAX_RATES_PER_WRITE));
    add(&["Charge"], "prices", &most(MAX_PRICES));
    add(
        &["GraduatedModel", "VolumeModel"],
        "tiers",
        &most(MAX_TIERS),
    );
    add(&["LevelsModel"], "levels", &most(MAX_LEVELS));
    add(
        &["DimensionRatesModel"],
        "rates",
        &most(MAX_DIMENSION_RATES),
    );
    add(
        &["InvoicingInput", "InvoicingPatch", "PlanDraft"],
        "net_terms",
        &net_terms,
    );
    add(
        &[
            "CheckoutSession",
            "CreateCheckoutSession",
            "CreateQuote",
            "CreateSubscription",
            "Quote",
            "Subscription",
        ],
        "billing_day_anchor",
        &day,
    );
    add(
        &["CreateCheckoutSession"],
        "expires_in_hours",
        &json!({"minimum": 0, "maximum": MAX_CHECKOUT_EXPIRY_HOURS}),
    );
    add(
        &[
            "ChangePlan",
            "CreateCheckoutSession",
            "CreateQuote",
            "CreateSubscription",
            "Quote",
        ],
        "quantities",
        &decimals,
    );
    add(
        &[
            "ChangePlan",
            "CreateCheckoutSession",
            "CreateQuote",
            "CreateSubscription",
            "Quote",
            "Subscription",
        ],
        "levels",
        &decimals,
    );
    add(&["ChangePlan"], "prices", &decimals);
    add(
        &["CreateInvoice", "IssueCreditNote", "UpdateInvoice"],
        "lines",
        &most(MAX_LINES),
    );
    add(&["CreditedLine"], "sub_lines", &most(MAX_LINES));
    add(
        &["CreateMetric", "UpdateMetric"],
        "filters",
        &most(MAX_FILTERS),
    );
    add(
        &["Filter", "CouponPropertyMatch"],
        "values",
        &most(MAX_VALUES),
    );
    add(&["CouponEligibility"], "properties", &most(MAX_VALUES));
    add(&["CouponEligibility"], "countries", &most(MAX_COUNTRIES));
    add(
        &["CouponAppliesTo", "CouponAppliesToPatch"],
        "plans",
        &most(MAX_PLANS),
    );
    add(
        &["CouponAppliesTo", "CouponAppliesToPatch"],
        "add_ons",
        &most(MAX_ADD_ONS),
    );
    add(&["CreateCreditGrant"], "products", &most(MAX_PLANS));
    add(
        &["CreateResourceType", "UpdateResourceType"],
        "keys",
        &most(MAX_KEYS),
    );
    add(
        &["CreateWebhookEndpoint", "UpdateWebhookEndpoint"],
        "event_types",
        &most(MAX_EVENT_TYPES),
    );
    add(
        &["CreateWebhookEndpoint", "UpdateWebhookEndpoint"],
        "headers",
        &most(meteroid_app::services::webhooks_out::MAX_HEADERS),
    );
    add(
        &["CreateWebhookEndpoint", "UpdateWebhookEndpoint"],
        "rate_limit_per_sec",
        &json!({
            "minimum": 1,
            "maximum": meteroid_app::services::webhooks_out::MAX_RATE_LIMIT_PER_SEC
        }),
    );
    let positive = json!({"minimum": 1});
    add(
        &["CreateCreditGrant", "CreateTopUp", "CreditedLine"],
        "amount",
        &positive,
    );
    add(&["Minimum"], "amount", &json!({"minimum": 0}));
    add(&["CreateAddOn", "UpdateAddOn"], "max_instances", &positive);
    add(&["PlanDraft"], "billing_cycles", &positive);
    add(
        &[
            "ChangePlan",
            "CheckCoupon",
            "CreateCheckoutSession",
            "CreateSubscription",
            "SwitchWithoutPaymentMethodInput",
            "TrialSwitchesInput",
        ],
        "version",
        &positive,
    );
    add(
        &["IngestEvents"],
        "events",
        &json!({"minItems": 1, "maxItems": crate::v2::events::MAX_EVENTS}),
    );
    add(
        &["UpdateWallet"],
        "low_balance_thresholds",
        &most(MAX_LOW_BALANCE_THRESHOLDS),
    );
    add(
        &["CreateRateCard"],
        "dimensions",
        &json!({"minItems": 1, "maxItems": MAX_DIMENSIONS}),
    );
    add(
        &["UpdateSubscription"],
        "entitlement_overrides",
        &most(MAX_ENTITLEMENTS),
    );
    add(
        &["PlanOwnOffer"],
        "grants",
        &most(crate::v2::offers::MAX_GRANTS),
    );
    found
}

/// What a currency is everywhere: an ISO 4217 code, upper-case. These name a credit unit's code
/// in place of a currency's.
const NOT_A_CURRENCY: &[(&str, &str)] = &[
    ("AutoTopUpConsentChangedEventData", "currency"),
    ("AutoTopUpFailedEventData", "currency"),
];
const CURRENCY_PATTERN: &str = "^[A-Z]{3}$";

/// Merges [`constraints`] into their properties, present in this edition's document, and
/// gives every currency its pattern.
fn constrain(root: &mut Map<String, Value>) {
    let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for (schema, property, what) in constraints() {
        if let Some(target) = schemas
            .get_mut(schema)
            .and_then(|schema| schema.get_mut("properties"))
            .and_then(|properties| properties.get_mut(property))
        {
            merge(target, what);
        }
    }
    for (name, schema) in schemas.iter_mut() {
        currencies(name, schema);
    }
}

fn merge(target: &mut Value, what: Value) {
    match (target, what) {
        (Value::Object(target), Value::Object(what)) => {
            for (key, value) in what {
                let nested = value.is_object() && target.get(&key).is_some_and(Value::is_object);
                if let Some(existing) = target.get_mut(&key).filter(|_| nested) {
                    merge(existing, value);
                } else {
                    target.insert(key, value);
                }
            }
        }
        (target, what) => *target = what,
    }
}

/// Gives the currencies `schema` (named `name`) holds, inline included, their pattern.
fn currencies(name: &str, schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    if let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) {
        for (property, value) in properties.iter_mut() {
            let currency = property == "currency" || property.ends_with("_currency");
            let target = match property.as_str() {
                _ if currency && !NOT_A_CURRENCY.contains(&(name, property.as_str())) => {
                    Some(&mut *value)
                }
                "currencies" => value.get_mut("items"),
                _ => None,
            };
            if let Some(target) = target.and_then(Value::as_object_mut)
                && is_string(target)
            {
                target.insert("pattern".to_owned(), json!(CURRENCY_PATTERN));
            }
            currencies(name, value);
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(inner) = object.get_mut(key) {
            currencies(name, inner);
        }
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        for member in object
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            currencies(name, member);
        }
    }
}

fn is_string(schema: &Map<String, Value>) -> bool {
    match schema.get("type") {
        Some(Value::String(kind)) => kind == "string",
        Some(Value::Array(kinds)) => kinds.iter().any(|kind| kind.as_str() == Some("string")),
        _ => false,
    }
}

/// Closes every object a JSON request body holds but those a response flattens (`allOf`).
fn close_bodies(root: &mut Map<String, Value>) {
    let held = body_schemas(root);
    let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let mut flattened = Vec::new();
    for schema in schemas.values() {
        schema_all_of(schema, &mut flattened);
    }
    for name in held {
        if flattened
            .iter()
            .any(|reference| reference == &schema_ref(&name))
        {
            continue;
        }
        if let Some(schema) = schemas.get_mut(&name).and_then(Value::as_object_mut)
            && schema.contains_key("properties")
            && !schema.contains_key("additionalProperties")
        {
            schema.insert("additionalProperties".to_owned(), Value::Bool(false));
        }
    }
}

/// The schemas `value` composes with `allOf`.
fn schema_all_of(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            if let Some(parts) = object.get("allOf") {
                let mut found = Vec::new();
                references(parts, &mut found);
                out.extend(found.into_iter().map(str::to_owned));
            }
            object.values().for_each(|value| schema_all_of(value, out));
        }
        Value::Array(items) => items.iter().for_each(|value| schema_all_of(value, out)),
        _ => {}
    }
}

/// Renames [`RENAMED_SCHEMAS`] whose new name is free, and every reference to them (`$ref`s and
/// discriminator mappings); the schemas stay sorted by name, as utoipa writes them.
fn rename_schemas(root: &mut Map<String, Value>) {
    let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let mut renamed = Vec::new();
    for (from, to) in RENAMED_SCHEMAS {
        if schemas.contains_key(*to) {
            continue;
        }
        if let Some(schema) = schemas.remove(*from) {
            schemas.insert((*to).to_owned(), schema);
            renamed.push((schema_ref(from), schema_ref(to)));
        }
    }
    if renamed.is_empty() {
        return;
    }
    let mut sorted: Vec<(String, Value)> = std::mem::take(schemas).into_iter().collect();
    sorted.sort_by(|(a, _), (b, _)| a.cmp(b));
    schemas.extend(sorted);
    for (_, value) in root.iter_mut() {
        rewrite_refs(value, &renamed);
    }
}

fn rewrite_refs(value: &mut Value, renamed: &[(String, String)]) {
    match value {
        Value::String(text) => {
            if let Some((_, to)) = renamed
                .iter()
                .find(|(from, _)| from.as_str() == text.as_str())
            {
                *text = to.clone();
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| rewrite_refs(item, renamed)),
        Value::Object(map) => map
            .iter_mut()
            .for_each(|(_, item)| rewrite_refs(item, renamed)),
        _ => {}
    }
}

/// The schemas of a page of a list: `{data, next_cursor, has_more}`.
fn paged_lists(root: &Map<String, Value>) -> BTreeSet<String> {
    root.get("components")
        .and_then(|components| components.get("schemas"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, schema)| {
            ["data", "next_cursor", "has_more"]
                .iter()
                .all(|field| schema["properties"].get(*field).is_some())
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn finish_operation(
    path: &str,
    method: &str,
    operation: &mut Map<String, Value>,
    paged: &BTreeSet<String>,
) {
    // OAuth's endpoints authenticate the client in the request: no key claims a key there.
    let keyed = (method == "post"
        && !path.ends_with("/preview")
        && !keyless_post(path)
        && !path.starts_with(crate::v2::OAUTH_PREFIX))
        || (method == "patch" && KEYED_PATCHES.contains(&path));
    let idempotency = keyed.then(|| {
        let id = operation
            .get("operationId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if KEY_REQUIRED.contains(&id) {
            "required"
        } else {
            "optional"
        }
    });
    let pages = method == "get" && page_parameters(operation) && answers_a_page(operation, paged);
    let queried = operation
        .get("parameters")
        .and_then(Value::as_array)
        .is_some_and(|parameters| parameters.iter().any(|p| p["in"] == "query"));
    // Its retry with the same key always replays an `IdempotentReplayMarker`: the response holds
    // a secret never kept (`idempotency::holds_secret`), so its success is either.
    let replayed_as_marker = operation
        .remove(HOLDS_SECRET_EXTENSION)
        .is_some_and(|holds| holds == Value::Bool(true))
        && idempotency.is_some();
    if let Some(responses) = operation
        .get_mut("responses")
        .and_then(Value::as_object_mut)
    {
        for (status, name, _) in COMMON_PROBLEMS {
            let reference = json!({"$ref": format!("#/components/responses/{name}")});
            // An API key's refusal is the common one; OAuth's endpoints keep RFC 6749's.
            if *status == "401" && !path.starts_with(crate::v2::OAUTH_PREFIX) {
                responses.insert((*status).to_owned(), reference);
            } else {
                responses.entry(*status).or_insert(reference);
            }
        }
        if idempotency.is_some() {
            for (status, name, codes, note) in KEYED_PROBLEMS {
                keyed_problem(responses, status, name, codes, note);
            }
        }
        if queried {
            let (status, name, _) = QUERY_PROBLEM;
            responses
                .entry(status)
                .or_insert_with(|| json!({"$ref": format!("#/components/responses/{name}")}));
        }
        if replayed_as_marker {
            answer_or_marker(responses);
        }
        let conditional = responses.contains_key("304");
        for (status, response) in responses.iter_mut() {
            if let Some(response) = response.as_object_mut()
                && !response.contains_key("$ref")
            {
                let mut names = vec![VERSION_HEADER, REQUEST_ID_HEADER];
                if idempotency.is_some() {
                    names.push(REPLAYED_HEADER);
                }
                if status == "429" {
                    names.extend(RATE_LIMIT_HEADERS);
                    names.push(RETRY_AFTER_HEADER);
                }
                if conditional && matches!(status.as_str(), "200" | "304") {
                    names.push(ETAG_HEADER);
                }
                response.insert("headers".to_owned(), Value::Object(header_refs(&names)));
            }
        }
        let mut sorted: Vec<(String, Value)> = std::mem::take(responses).into_iter().collect();
        sorted.sort_by(|(a, _), (b, _)| a.cmp(b));
        responses.extend(sorted);
    }
    if let Some(idempotency) = idempotency {
        let parameter = if idempotency == "required" {
            REQUIRED_KEY_PARAMETER
        } else {
            IDEMPOTENCY_KEY_HEADER
        };
        let parameters = operation
            .entry("parameters")
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(parameters) = parameters.as_array_mut() {
            parameters.push(json!({"$ref": format!("#/components/parameters/{parameter}")}));
        }
        operation.insert(IDEMPOTENCY_EXTENSION.to_owned(), json!(idempotency));
    }
    if pages {
        operation.insert(
            PAGINATION_EXTENSION.to_owned(),
            json!({
                "cursor": "after",
                "next_cursor": "next_cursor",
                "has_more": "has_more",
                "items": "data",
                "limit": "limit"
            }),
        );
    }
}

/// Declares `limit` (1 to 100, 20 by default) and `after` alike on every list; whether the
/// operation takes both.
fn page_parameters(operation: &mut Map<String, Value>) -> bool {
    let mut limit = false;
    let mut after = false;
    for parameter in operation
        .get_mut("parameters")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let Some(parameter) = parameter.as_object_mut() else {
            continue;
        };
        if parameter.get("in").and_then(Value::as_str) != Some("query") {
            continue;
        }
        let name = parameter
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        match name.as_deref() {
            Some("limit") => {
                limit = true;
                parameter.entry("description").or_insert_with(|| {
                    json!(format!(
                        "How many items, 1 to {MAX_LIMIT}; {DEFAULT_LIMIT} by default."
                    ))
                });
                parameter.insert(
                    "schema".to_owned(),
                    json!({
                        "type": "integer",
                        "format": "int32",
                        "minimum": 1,
                        "maximum": MAX_LIMIT,
                        "default": DEFAULT_LIMIT
                    }),
                );
            }
            Some("after") => {
                after = true;
                let own = parameter
                    .get("description")
                    .and_then(Value::as_str)
                    .map(|text| text.strip_prefix(PLAIN_CURSOR).unwrap_or(text).trim())
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned);
                let described = match own {
                    Some(own) => format!("{CURSOR_DESCRIPTION} {own}"),
                    None => CURSOR_DESCRIPTION.to_owned(),
                };
                parameter.insert("description".to_owned(), json!(described));
            }
            _ => {}
        }
    }
    limit && after
}

fn answers_a_page(operation: &Map<String, Value>, paged: &BTreeSet<String>) -> bool {
    operation
        .get("responses")
        .and_then(|responses| {
            responses["200"]["content"]["application/json"]["schema"]["$ref"].as_str()
        })
        .and_then(|reference| reference.strip_prefix("#/components/schemas/"))
        .is_some_and(|name| paged.contains(name))
}

/// Documents the problems of the key at `status`: the shared response `name`, or what an
/// operation's own response of that status adds to its description, unless it names the `codes`.
fn keyed_problem(
    responses: &mut Map<String, Value>,
    status: &str,
    name: &str,
    codes: &[&str],
    note: &str,
) {
    if !responses.contains_key(status) {
        responses.insert(
            status.to_owned(),
            json!({"$ref": format!("#/components/responses/{name}")}),
        );
        return;
    }
    let Some(own) = responses
        .get_mut(status)
        .and_then(Value::as_object_mut)
        .filter(|own| !own.contains_key("$ref"))
    else {
        return;
    };
    let listed = codes
        .iter()
        .map(|code| format!("`{code}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let described = match own.get("description").and_then(Value::as_str) {
        Some(text) if codes.iter().all(|code| text.contains(code)) => return,
        Some(text) if !text.trim().is_empty() => format!(
            "{}. Also {listed}: see the `Idempotency-Key` header.",
            text.trim().trim_end_matches('.')
        ),
        _ => note.to_owned(),
    };
    own.insert("description".to_owned(), Value::String(described));
}

/// Gives each JSON success the replay marker as the other answer it may be.
fn answer_or_marker(responses: &mut Map<String, Value>) {
    for (status, response) in responses.iter_mut() {
        if !status.starts_with('2') {
            continue;
        }
        if let Some(schema) = response.pointer_mut("/content/application~1json/schema") {
            let answer = schema.take();
            *schema = json!({"oneOf": [answer, {"$ref": schema_ref(REPLAY_MARKER)}]});
        }
    }
}

fn header_refs(names: &[&str]) -> Map<String, Value> {
    names
        .iter()
        .map(|name| {
            (
                (*name).to_owned(),
                json!({"$ref": format!("#/components/headers/{name}")}),
            )
        })
        .collect()
}

fn problem_responses() -> Value {
    let mut responses = Map::new();
    let keyed = KEYED_PROBLEMS
        .iter()
        .map(|(status, name, _, description)| (status, name, description));
    let (query_status, query_name, query_description) = &QUERY_PROBLEM;
    for (status, name, description) in COMMON_PROBLEMS
        .iter()
        .map(|(status, name, description)| (status, name, description))
        .chain(keyed)
        .chain([(query_status, query_name, query_description)])
    {
        let mut content = Map::new();
        content.insert(
            PROBLEM_CONTENT_TYPE.to_owned(),
            json!({
                "schema": {"$ref": schema_ref("Problem")},
                "examples": problem_examples(name)
            }),
        );
        let mut headers = header_refs(&[VERSION_HEADER, REQUEST_ID_HEADER]);
        headers.extend(problem_headers(status));
        let description = if *status == "429" {
            rate_limits()
        } else {
            (*description).to_owned()
        };
        responses.insert(
            (*name).to_owned(),
            json!({
                "description": description,
                "headers": headers,
                "content": content
            }),
        );
    }
    Value::Object(responses)
}

/// The headers a common problem carries beside every response's: a `401` its challenge, a `429`
/// the rate limit's state (`rate_limiter::middleware::axum`).
fn problem_headers(status: &str) -> Map<String, Value> {
    let mut headers = Map::new();
    match status {
        "401" => {
            headers.insert(
                "WWW-Authenticate".to_owned(),
                json!({
                    "description": "`Bearer`: the API key is sent as `Authorization: Bearer <key>`.",
                    "schema": {"type": "string"}
                }),
            );
        }
        "429" => {
            headers.extend(header_refs(&[RETRY_AFTER_HEADER]));
            headers.extend(header_refs(&RATE_LIMIT_HEADERS));
        }
        _ => {}
    }
    headers
}

/// The headers a request may send, documented once: the SDK sends them itself.
fn request_headers() -> Value {
    let header = |name: &str, description: String, schema: Value| {
        json!({
            "name": name,
            "in": "header",
            "required": false,
            "description": description,
            "schema": schema
        })
    };
    let mut parameters = Map::new();
    parameters.insert(
        VERSION_HEADER.to_owned(),
        header(
            VERSION_HEADER,
            format!(
                "The API version to serve, as a date: the latest version published on or before \
                 it. Left out, the latest published, which moves when a new version is: send it \
                 to keep a version. A date before the first, {}, after the latest, {}, or not a \
                 date, is refused (`400 unsupported_version`): pin a published version, never \
                 today's date. Published: {}.",
                VERSIONS[0],
                VERSIONS[VERSIONS.len() - 1],
                VERSIONS.join(", ")
            ),
            json!({"type": "string", "format": "date"}),
        ),
    );
    let mut key = header(
        IDEMPOTENCY_KEY_HEADER,
        format!(
            "Makes a retry safe on operations whose `{IDEMPOTENCY_EXTENSION}` is `required` \
             (`400 idempotency_key_required` without it) or `optional`. Kept 24 hours.\n\
             - Same key and request: the first response is replayed (`{REPLAYED_HEADER}: \
             true`), or an `{REPLAY_MARKER}` if it was not kept.\n\
             - Same key, other request: `422 idempotency_key_reused`.\n\
             - First still running: `409 idempotency_request_in_progress`.\n\
             - First applied, response lost: `409 idempotency_response_lost`; read the resource."
        ),
        json!({"type": "string", "minLength": 1, "maxLength": 255}),
    );
    if let Some(key) = key.as_object_mut() {
        key.insert(
            "x-replay-marker".to_owned(),
            json!({"$ref": schema_ref(REPLAY_MARKER)}),
        );
    }
    let mut required_key = key.clone();
    required_key["required"] = Value::Bool(true);
    parameters.insert(IDEMPOTENCY_KEY_HEADER.to_owned(), key);
    parameters.insert(REQUIRED_KEY_PARAMETER.to_owned(), required_key);
    parameters.insert(
        CALLER_REQUEST_ID_HEADER.to_owned(),
        header(
            CALLER_REQUEST_ID_HEADER,
            format!(
                "Your id of the request, up to 128 visible ASCII characters: answered as \
                 `{REQUEST_ID_HEADER}` and in a problem's `request_id`. One is generated when \
                 left out."
            ),
            json!({"type": "string", "maxLength": 128}),
        ),
    );
    Value::Object(parameters)
}

/// The headers every response carries.
fn response_headers() -> Value {
    let mut headers = Map::new();
    headers.insert(
        VERSION_HEADER.to_owned(),
        json!({
            "description": "The version the request was served at.",
            "schema": {"type": "string", "format": "date"}
        }),
    );
    headers.insert(
        REQUEST_ID_HEADER.to_owned(),
        json!({
            "description": format!(
                "The id of the request: the `{CALLER_REQUEST_ID_HEADER}` sent, else a generated \
                 one. Quote it to support."
            ),
            "schema": {"type": "string"}
        }),
    );
    headers.insert(
        REPLAYED_HEADER.to_owned(),
        json!({
            "description": format!(
                "`true` on the replay of the first response to a request with the same \
                 `{IDEMPOTENCY_KEY_HEADER}`: its status and body, or an `{REPLAY_MARKER}` when \
                 the first response was not kept (read the resource by its `id`)."
            ),
            "schema": {"type": "boolean"}
        }),
    );
    let counted = "Sent on every response the request rate counted, when the instance limits it \
                   (Meteroid Cloud does; a self-hosted instance may not).";
    let integer = json!({"type": "integer", "format": "int64", "minimum": 0});
    for (name, description, schema) in [
        (
            "RateLimit-Limit",
            "Requests the bucket holds when full.",
            integer.clone(),
        ),
        (
            "RateLimit-Remaining",
            "Requests left in the bucket: `0` on a refusal.",
            integer.clone(),
        ),
        (
            "RateLimit-Reset",
            "The Unix time, in seconds, the bucket is full again.",
            integer.clone(),
        ),
        (
            "RateLimit-Policy",
            "The bucket as the IETF httpapi draft's structured field: \
             `\"<policy>\";q=<requests>;w=<window seconds>`.",
            json!({"type": "string"}),
        ),
        (
            "RateLimit",
            "What is left of it as the draft's structured field: \
             `\"<policy>\";r=<requests left>;t=<seconds until full>`.",
            json!({"type": "string"}),
        ),
    ] {
        headers.insert(
            name.to_owned(),
            json!({"description": format!("{description} {counted}"), "schema": schema}),
        );
    }
    headers.insert(
        RETRY_AFTER_HEADER.to_owned(),
        json!({
            "description": "Seconds to wait before retrying, on a `429` from the request rate or \
                a limit counted within the request (events per second, usage reads, event \
                corrections). A daily limit (top-ups) says when in `detail` instead.",
            "schema": integer
        }),
    );
    headers.insert(
        ETAG_HEADER.to_owned(),
        json!({
            "description": "The version of what was read, quoted: send it back as \
                `If-None-Match` to be answered `304` while it has not changed.",
            "schema": {"type": "string"}
        }),
    );
    Value::Object(headers)
}

/// The examples of a shared problem response, by the code each shows.
fn problem_examples(response: &str) -> Value {
    use crate::v2::problem::{Problem, ProblemCode};
    use http::StatusCode;

    let mut shown: Vec<(&str, Problem)> = Vec::new();
    match response {
        "BadRequest" => {
            shown.push((
                "A body that is not JSON",
                Problem::invalid_request(
                    "Failed to parse the request body as JSON: expected `,` or `}` at line 1 \
                     column 24",
                ),
            ));
            if let Err(problem) = crate::v2::version::resolve(Some("12/01/2026")) {
                shown.push(("A `Meteroid-Version` that is not a date", problem));
            }
            shown.push((
                "A money write without an `Idempotency-Key`",
                Problem::key_required(
                    "An invoice is created with an Idempotency-Key: a retry must never bill twice",
                ),
            ));
        }
        "Unauthorized" => shown.push((
            "An unknown API key",
            Problem::new(StatusCode::UNAUTHORIZED, ProblemCode::Unauthorized, ""),
        )),
        "Forbidden" => {
            shown.push((
                "An API key without the permission",
                Problem::new(
                    StatusCode::FORBIDDEN,
                    ProblemCode::Forbidden,
                    "The API key may not write invoices",
                ),
            ));
            shown.push((
                "A feature not in the plan",
                Problem::feature_not_available("Minimum commitments are not included in your plan"),
            ));
        }
        "TooManyRequests" => shown.push((
            "The request rate refused the request",
            Problem::new(
                StatusCode::TOO_MANY_REQUESTS,
                ProblemCode::RateLimited,
                "Rate limit exceeded. Retry after 1 seconds",
            ),
        )),
        "InternalError" => shown.push(("An internal error", Problem::internal())),
        "Unavailable" => shown.push((
            "The database cannot be reached",
            Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ProblemCode::Unavailable,
                meteroid_domain::errors::StoreError::DatabaseConnectionError.to_string(),
            ),
        )),
        "IdempotencyConflict" => {
            shown.push((
                "A retry while the first request runs",
                Problem::conflict(
                    ProblemCode::IdempotencyRequestInProgress,
                    crate::v2::idempotency::IN_PROGRESS_DETAIL,
                ),
            ));
            shown.push((
                "A retry of a request applied whose response was lost",
                Problem::conflict(
                    ProblemCode::IdempotencyResponseLost,
                    crate::v2::idempotency::RESPONSE_LOST_DETAIL,
                ),
            ));
        }
        "IdempotencyKeyReused" => shown.push((
            "A key sent again with another body",
            Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ProblemCode::IdempotencyKeyReused,
                crate::v2::idempotency::KEY_REUSED_DETAIL,
            ),
        )),
        "InvalidParameter" => shown.push((
            "A page size out of its bounds",
            Problem::field("limit", "invalid", "limit is 1 to 100"),
        )),
        _ => {}
    }
    let mut examples = Map::new();
    for (summary, mut problem) in shown {
        problem.request_id = Some(EXAMPLE_REQUEST_ID.to_owned());
        examples.insert(
            problem.code.as_str().to_owned(),
            json!({"summary": summary, "value": problem}),
        );
    }
    Value::Object(examples)
}

/// The edition's webhooks (those its v1 document publishes) in v2's payloads (ADR-0013 §15):
/// each event type's payload is an envelope schema, `<Data>Event`, whose `data` is the resource's
/// own schema (`Invoice`) or the notification's (`WalletFundedEventData`, copied from
/// `webhook_payloads::WebhookPayloadsDoc` with what it names that v2 does not hold yet). v1's
/// payload schemas stay in v1's document. The `Webhooks` tag gains what it says of versions
/// (`webhook_payloads::VERSIONS_NOTE`), a paragraph of its own.
pub fn attach_webhooks(v2: &mut Map<String, Value>, v1: &Map<String, Value>) {
    use crate::v2::webhook_payloads::{
        DELIVERY_NOTE, VERSIONS_NOTE, WebhookPayloadsDoc, data_schema, envelope_schema, read_as,
    };
    use crate::webhooks::out_model::WebhookOutEventTypeEnum;
    use std::str::FromStr;
    use utoipa::OpenApi;

    let Some(published) = v1.get("webhooks").and_then(Value::as_object) else {
        return;
    };
    let notices = serde_json::to_value(WebhookPayloadsDoc::openapi())
        .expect("the payloads' document serializes");
    let notices = notices["components"]["schemas"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let schemas = v2
        .entry("components")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .expect("components is an object")
        .entry("schemas")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .expect("schemas is an object");

    let mut webhooks = Map::new();
    let mut union = Map::new();
    for name in published.keys() {
        let Ok(event) = WebhookOutEventTypeEnum::from_str(name) else {
            continue;
        };
        if RETIRED_EVENT_TYPES.contains(&name.as_str()) {
            continue;
        }
        let data = data_schema(event);
        let mut stack = schema_refs(&envelope_of(name, data));
        while let Some(needed) = stack.pop() {
            if schemas.contains_key(&needed) {
                continue;
            }
            if let Some(schema) = notices.get(&needed) {
                stack.extend(schema_refs(schema));
                schemas.insert(needed, schema.clone());
            }
        }
        let envelope = envelope_schema(event);
        schemas
            .entry(envelope.clone())
            .or_insert_with(|| envelope_of(name, data));
        union.insert(name.clone(), json!(schema_ref(&envelope)));
        let reads = match read_as(event) {
            Some(get) => {
                format!("`data` is the resource as `{get}` reads it, when the event is processed.")
            }
            None => "`data` is what the notification observed.".to_owned(),
        };
        webhooks.insert(
            name.clone(),
            json!({
                "post": {
                    "summary": format!("{name} webhook"),
                    "description": format!("{}\n\n{reads}", event.description()),
                    "operationId": format!("webhook_{}", name.replace('.', "_")),
                    "tags": [WEBHOOK_EVENTS_TAG],
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {"$ref": schema_ref(&envelope)}
                            }
                        }
                    },
                    "responses": {
                        "200": {"description": "Received: any 2xx answer acknowledges it"}
                    }
                }
            }),
        );
    }
    let members: Vec<Value> = union
        .values()
        .map(|reference| json!({ "$ref": reference }))
        .collect();
    schemas.insert(
        "WebhookEvent".to_owned(),
        json!({
            "description": "Any event's payload, told apart by its `type`: what an endpoint \
                receives, whichever event types it subscribes to.",
            "oneOf": members,
            "discriminator": {"propertyName": "type", "mapping": union}
        }),
    );
    // An event type no webhook here documents cannot be received from this edition.
    if let Some(event_type) = schemas.get_mut("EventType").and_then(Value::as_object_mut) {
        for key in ["enum", EXTENSIBLE_ENUM] {
            if let Some(values) = event_type.get_mut(key).and_then(Value::as_array_mut) {
                values.retain(|value| {
                    value
                        .as_str()
                        .is_some_and(|name| webhooks.contains_key(name))
                });
            }
        }
    }
    // The schemas added beside the routes' keep the document's order: by name.
    let mut sorted: Vec<(String, Value)> = std::mem::take(schemas).into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    schemas.extend(sorted);
    v2.insert("webhooks".to_owned(), Value::Object(webhooks));

    if let Some(tag) = v2
        .get_mut("tags")
        .and_then(Value::as_array_mut)
        .and_then(|tags| tags.iter_mut().find(|tag| tag["name"] == "Webhooks"))
        .and_then(Value::as_object_mut)
    {
        let described = match tag.get("description").and_then(Value::as_str) {
            Some(description) => format!("{description}\n\n{DELIVERY_NOTE}\n\n{VERSIONS_NOTE}"),
            None => format!("{DELIVERY_NOTE}\n\n{VERSIONS_NOTE}"),
        };
        tag.insert("description".to_owned(), Value::String(described));
    }
    if let Some(tags) = v2.get_mut("tags").and_then(Value::as_array_mut)
        && !tags.iter().any(|tag| tag["name"] == WEBHOOK_EVENTS_TAG)
    {
        let at = tags
            .iter()
            .position(|tag| {
                tag["name"]
                    .as_str()
                    .is_some_and(|name| name > WEBHOOK_EVENTS_TAG)
            })
            .unwrap_or(tags.len());
        tags.insert(
            at,
            json!({"name": WEBHOOK_EVENTS_TAG, "description": WEBHOOK_EVENTS_DESCRIPTION}),
        );
    }
    finish_schemas(v2);
}

/// The tag of the webhooks, apart from the `Webhooks` tag of the endpoints' operations: a
/// generator making a class per tag would make one of both, the operations lost.
pub const WEBHOOK_EVENTS_TAG: &str = "Webhook events";
const WEBHOOK_EVENTS_DESCRIPTION: &str = "The events Meteroid POSTs to a webhook endpoint, one \
     payload schema per event type. How a delivery is signed and which payload version an \
     endpoint receives are told under `Webhooks`.";

/// The payload of the event type `name` in v2's shape, `data` of the schema `data`.
fn envelope_of(name: &str, data: &str) -> Value {
    let mut envelope = json!({
        "type": "object",
        "description": format!(
            "The payload of `{name}` in API v2's shape, sent to an endpoint whose \
             `api_version` is `{}` or later; `data` is a `{data}`.",
            crate::v2::version::V2_WEBHOOK_PAYLOADS
        ),
        "required": ["id", "type", "created_at", "api_version", "data"],
        "properties": {
            "id": {
                "$ref": schema_ref("EventId"),
                "description": "The event's id, also its `webhook-id` header: the same on every \
                    retry and to every endpoint."
            },
            "type": {
                "type": "string",
                "enum": [name],
                "description": "The event type, which tells the payloads of `WebhookEvent` apart."
            },
            "created_at": {
                "type": "string",
                "format": "date-time",
                "description": "When the event was recorded."
            },
            "api_version": {
                "type": "string",
                "description": "The version the payload is rendered at: the endpoint's \
                    `api_version` when the event was processed.",
                "example": crate::v2::version::V2_WEBHOOK_PAYLOADS
            },
            "data": {"$ref": schema_ref(data)}
        }
    });
    if crate::v2::webhook_payloads::PREVIOUS_ATTRIBUTES_EVENTS.contains(&name) {
        envelope["properties"]["previous_attributes"] = json!({
            "$ref": schema_ref("PreviousAttributes"),
            "description": "What the change replaced. Absent when it replaced none of the \
                attributes listed there."
        });
    }
    envelope
}

const SCHEMA_REF: &str = "#/components/schemas/";

/// The schemas a value names, by `$ref` or in a discriminator's mapping.
fn schema_refs(value: &Value) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        match value {
            Value::String(text) => {
                if let Some(name) = text.strip_prefix(SCHEMA_REF) {
                    found.push(name.to_owned());
                }
            }
            Value::Array(items) => stack.extend(items),
            Value::Object(map) => stack.extend(map.values()),
            _ => {}
        }
    }
    found
}

/// The document's examples checked against their schemas (`every_example_reads_as_its_schema`),
/// shared with the Enterprise edition's document, which a module's tests build.
/// The pointers of the schemas documented as a raw UUID: v2 names every Meteroid id in its
/// prefixed form, so a path or a reference that reads it back never meets one.
pub fn uuid_fields(spec: &Value) -> Vec<String> {
    fn walk(value: &Value, at: &str, found: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if map.get("format").and_then(Value::as_str) == Some("uuid") {
                    found.push(at.to_owned());
                }
                for (key, child) in map {
                    walk(child, &format!("{at}/{key}"), found);
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    walk(child, &format!("{at}/{index}"), found);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(spec, "", &mut found);
    found
}

pub mod example_check {
    use super::EXTENSIBLE_ENUM;
    use super::METHODS;
    use serde_json::{Map, Value, json};
    use std::collections::BTreeSet;

    /// Every operation of the document: its method, its path and itself.
    pub fn operations(spec: &Value) -> Vec<(&str, &str, &Map<String, Value>)> {
        spec["paths"]
            .as_object()
            .expect("paths")
            .iter()
            .flat_map(|(path, item)| {
                METHODS.into_iter().filter_map(move |method| {
                    item.get(method)
                        .and_then(Value::as_object)
                        .map(|operation| (method, path.as_str(), operation))
                })
            })
            .collect()
    }

    pub fn resolves<'a>(spec: &'a Value, reference: &str) -> Option<&'a Value> {
        reference
            .strip_prefix('#')
            .and_then(|pointer| spec.pointer(pointer))
    }

    /// Where each example of the document is, the schema it shows and itself: a request body's
    /// and a response's, `example` or each of `examples`.
    pub fn examples(spec: &Value) -> Vec<(String, &Value, &Value)> {
        let mut found = Vec::new();
        for (method, path, operation) in operations(spec) {
            let id = operation["operationId"].as_str().unwrap_or(path);
            let mut media = Vec::new();
            if let Some(content) = operation
                .get("requestBody")
                .and_then(|body| body["content"].as_object())
            {
                media.extend(
                    content
                        .iter()
                        .map(|(kind, media)| (format!("request {kind}"), media)),
                );
            }
            for (status, response) in operation["responses"].as_object().expect("responses") {
                if let Some(content) = response["content"].as_object() {
                    media.extend(
                        content
                            .iter()
                            .map(|(kind, media)| (format!("{status} {kind}"), media)),
                    );
                }
            }
            for (at, media) in media {
                let schema = &media["schema"];
                if let Some(example) = media.get("example") {
                    found.push((format!("{method} {id} {at}"), schema, example));
                }
                for (name, example) in media["examples"].as_object().into_iter().flatten() {
                    found.push((
                        format!("{method} {id} {at} {name}"),
                        schema,
                        &example["value"],
                    ));
                }
            }
        }
        let shared = spec["components"]["responses"].as_object();
        for (name, response) in shared.into_iter().flatten() {
            for (kind, media) in response["content"].as_object().into_iter().flatten() {
                for (shown, example) in media["examples"].as_object().into_iter().flatten() {
                    found.push((
                        format!("{name} {kind} {shown}"),
                        &media["schema"],
                        &example["value"],
                    ));
                }
            }
        }
        found
    }

    /// The properties `schema` declares, its `allOf` parts' included, followed through
    /// references.
    pub fn declared<'a>(spec: &'a Value, schema: &'a Value, out: &mut BTreeSet<&'a str>) {
        let schema = schema["$ref"]
            .as_str()
            .and_then(|reference| resolves(spec, reference))
            .unwrap_or(schema);
        out.extend(
            schema["properties"]
                .as_object()
                .into_iter()
                .flat_map(|properties| properties.keys().map(String::as_str)),
        );
        for part in schema["allOf"].as_array().into_iter().flatten() {
            declared(spec, part, out);
        }
    }

    pub fn is_type(value: &Value, kind: &str) -> bool {
        match kind {
            "null" => value.is_null(),
            "boolean" => value.is_boolean(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "string" => value.is_string(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => true,
        }
    }

    /// Checks `value` against `schema`, structurally: references, `allOf`, `oneOf` (by its
    /// discriminator when it has one, else exactly one member) and `anyOf`, types, enums,
    /// required properties, items, bounds and the formats the document uses (dates, decimals,
    /// ids by their prefix). An example names no property its schema does not declare, unless
    /// `additionalProperties` holds a schema: stricter than JSON Schema, so a misspelled
    /// optional field is caught. `open` is set for an `allOf` part, its siblings' properties.
    pub fn check(
        spec: &Value,
        schema: &Value,
        value: &Value,
        at: &str,
        open: Option<&BTreeSet<&str>>,
        errors: &mut Vec<String>,
    ) {
        if let Some(reference) = schema["$ref"].as_str() {
            match resolves(spec, reference) {
                Some(target) => check(spec, target, value, at, open, errors),
                None => errors.push(format!("{at}: {reference} does not resolve")),
            }
            return;
        }
        if let Some(parts) = schema["allOf"].as_array() {
            let mut all = BTreeSet::new();
            declared(spec, schema, &mut all);
            if let Some(open) = open {
                all.extend(open.iter().copied());
            }
            for part in parts {
                check(spec, part, value, at, Some(&all), errors);
            }
        }
        if let Some(members) = schema["oneOf"].as_array() {
            let tag = schema["discriminator"]["propertyName"]
                .as_str()
                .and_then(|property| value.get(property))
                .and_then(Value::as_str);
            match (tag, schema["discriminator"]["mapping"].as_object()) {
                (Some(tag), Some(mapping)) => match mapping.get(tag) {
                    Some(target) => check(spec, &json!({"$ref": target}), value, at, open, errors),
                    None => errors.push(format!("{at}: no variant is tagged `{tag}`")),
                },
                _ => {
                    let matching: Vec<Vec<String>> = members
                        .iter()
                        .map(|member| {
                            let mut refused = Vec::new();
                            check(spec, member, value, at, open, &mut refused);
                            refused
                        })
                        .collect();
                    let matched = matching.iter().filter(|refused| refused.is_empty()).count();
                    if matched != 1 {
                        errors.push(format!(
                            "{at}: {matched} members of oneOf match {value}: {matching:?}"
                        ));
                    }
                }
            }
        }
        if let Some(members) = schema["anyOf"].as_array() {
            let mut refusals = Vec::new();
            let matched = members.iter().any(|member| {
                let mut refused = Vec::new();
                check(spec, member, value, at, open, &mut refused);
                refusals.extend(refused.iter().cloned());
                refused.is_empty()
            });
            if !matched {
                errors.push(format!("{at}: no member of anyOf matches: {refusals:?}"));
            }
        }
        let types: Vec<&str> = match &schema["type"] {
            Value::String(kind) => vec![kind.as_str()],
            Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !types.is_empty() && !types.iter().any(|kind| is_type(value, kind)) {
            errors.push(format!("{at}: {value} is not {types:?}"));
            return;
        }
        // An example names a value an open enum lists, as a closed one's.
        if let Some(allowed) = schema["enum"]
            .as_array()
            .or_else(|| schema[EXTENSIBLE_ENUM].as_array())
            && !allowed.contains(value)
        {
            errors.push(format!("{at}: {value} is not one of {allowed:?}"));
        }
        if let (Some(bound), Some(number)) = (schema["minimum"].as_f64(), value.as_f64())
            && number < bound
        {
            errors.push(format!("{at}: {number} is below {bound}"));
        }
        if let (Some(bound), Some(number)) = (schema["maximum"].as_f64(), value.as_f64())
            && number > bound
        {
            errors.push(format!("{at}: {number} is above {bound}"));
        }
        if let Some(text) = value.as_str() {
            check_format(schema, text, at, errors);
        }
        match value {
            Value::Object(object) => {
                for required in schema["required"].as_array().into_iter().flatten() {
                    let required = required.as_str().unwrap_or_default();
                    if !object.contains_key(required) {
                        errors.push(format!("{at}: `{required}` is required"));
                    }
                }
                let properties = schema["properties"].as_object();
                let extra = &schema["additionalProperties"];
                for (key, item) in object {
                    let at = format!("{at}/{key}");
                    match properties.and_then(|properties| properties.get(key)) {
                        Some(property) => check(spec, property, item, &at, None, errors),
                        None if extra.is_object() => check(spec, extra, item, &at, None, errors),
                        None if extra == &Value::Bool(true) => {}
                        None if properties.is_some()
                            && !open.is_some_and(|open| open.contains(key.as_str())) =>
                        {
                            errors.push(format!("{at}: not a property of its schema"));
                        }
                        None => {}
                    }
                }
            }
            Value::Array(items) => {
                if let Some(schema) = schema.get("items") {
                    for (index, item) in items.iter().enumerate() {
                        check(spec, schema, item, &format!("{at}/{index}"), None, errors);
                    }
                }
            }
            _ => {}
        }
    }

    /// The formats the document gives its strings, checked: an id by the prefix of its schema's
    /// own example.
    pub fn check_format(schema: &Value, text: &str, at: &str, errors: &mut Vec<String>) {
        let read = match schema["format"].as_str() {
            Some("date") => chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok(),
            Some("date-time") => chrono::DateTime::parse_from_rfc3339(text).is_ok(),
            Some("decimal") => text.parse::<rust_decimal::Decimal>().is_ok(),
            Some("MeteroidId") => {
                let prefix = schema["examples"][0]
                    .as_str()
                    .and_then(|example| example.rsplit_once('_'))
                    .map(|(prefix, _)| format!("{prefix}_"));
                prefix.is_none_or(|prefix| {
                    text.strip_prefix(&prefix).is_some_and(|rest| {
                        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric())
                    })
                })
            }
            _ => true,
        };
        if !read {
            errors.push(format!(
                "{at}: `{text}` is not a {}",
                schema["format"].as_str().unwrap_or_default()
            ));
        }
        if let Some(most) = schema["maxLength"].as_u64()
            && text.chars().count() as u64 > most
        {
            errors.push(format!("{at}: longer than {most}"));
        }
        if let Some(least) = schema["minLength"].as_u64()
            && (text.chars().count() as u64) < least
        {
            errors.push(format!("{at}: shorter than {least}"));
        }
    }

    /// Every way an example of `spec` does not read as its schema; empty when all do.
    pub fn example_errors(spec: &Value) -> Vec<String> {
        let mut errors = Vec::new();
        for (at, schema, example) in examples(spec) {
            check(spec, schema, example, &at, None, &mut errors);
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::example_check::{check, examples, operations, resolves};
    use super::*;
    use meteroid_rest_common::spec::EditionSpec;

    fn published() -> Value {
        crate::v2::spec_json(&crate::v2::spec(&EditionSpec::core()))
    }

    #[test]
    fn no_field_is_a_raw_uuid() {
        assert_eq!(super::uuid_fields(&published()), Vec::<String>::new());
    }

    #[test]
    fn the_sdk_sends_the_common_headers_itself() {
        let spec = published();
        for (method, path, operation) in operations(&spec) {
            let headers: Vec<&Value> = operation
                .get("parameters")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|parameter| parameter["in"] == "header")
                // A conditional read's `If-None-Match` is the caller's, per call: kept on it.
                .filter(|parameter| {
                    !(parameter["name"] == "If-None-Match"
                        && operation["responses"].get("304").is_some())
                })
                .collect();
            assert!(headers.is_empty(), "{method} {path}: {headers:?}");
            for (status, response) in operation["responses"].as_object().expect("responses") {
                if response.get("$ref").is_some() {
                    continue;
                }
                for name in [VERSION_HEADER, REQUEST_ID_HEADER] {
                    let reference = response["headers"][name]["$ref"]
                        .as_str()
                        .unwrap_or_else(|| panic!("{method} {path} {status}: {name}"));
                    assert!(resolves(&spec, reference).is_some(), "{reference}");
                }
            }
        }
        for name in [
            VERSION_HEADER,
            IDEMPOTENCY_KEY_HEADER,
            CALLER_REQUEST_ID_HEADER,
        ] {
            assert_eq!(spec["components"]["parameters"][name]["in"], "header");
        }
        assert!(
            spec["servers"]
                .as_array()
                .is_some_and(|servers| !servers.is_empty())
        );
    }

    #[test]
    fn a_post_says_whether_it_takes_a_key() {
        let spec = published();
        let operations = operations(&spec);
        // Served by the `phases` module, in the Enterprise document only.
        const ENTERPRISE: &[&str] = &[
            "apply_subscription_offer",
            "redeem_subscription_coupon",
            "edit_timeline",
        ];
        for id in KEY_REQUIRED {
            let Some((method, path, operation)) = operations
                .iter()
                .find(|(_, _, operation)| operation["operationId"] == *id)
            else {
                assert!(ENTERPRISE.contains(id), "{id} is no operation");
                continue;
            };
            assert_eq!(*method, "post", "{id}: {path}");
            assert_eq!(
                operation.get(IDEMPOTENCY_EXTENSION).and_then(Value::as_str),
                Some("required"),
                "{id}"
            );
        }
        const ENTERPRISE_PATCHES: &[&str] = &["/api/v2/cost-cards/{id_or_code}/rates"];
        for keyed in KEYED_PATCHES {
            assert!(
                ENTERPRISE_PATCHES.contains(keyed)
                    || operations
                        .iter()
                        .any(|(method, path, _)| *method == "patch" && path == keyed),
                "{keyed} is no PATCH"
            );
        }
        for (method, path, operation) in &operations {
            let taken = operation.get(IDEMPOTENCY_EXTENSION).and_then(Value::as_str);
            if *method == "patch" && KEYED_PATCHES.contains(path) {
                assert_eq!(taken, Some("optional"), "{method} {path}");
            } else if *method != "post"
                || path.ends_with("/preview")
                || keyless_post(path)
                || path.starts_with(crate::v2::OAUTH_PREFIX)
            {
                assert_eq!(taken, None, "{method} {path}");
            } else {
                assert!(
                    matches!(taken, Some("required" | "optional")),
                    "{method} {path}"
                );
                let created = operation["responses"]
                    .as_object()
                    .expect("responses")
                    .values()
                    .find(|response| response.get("$ref").is_none())
                    .expect("a response of its own");
                assert!(created["headers"][REPLAYED_HEADER].is_object(), "{path}");
            }
        }
    }

    #[test]
    fn every_list_paged_by_cursor_says_how() {
        let spec = published();
        let mut paged = 0;
        for (method, path, operation) in operations(&spec) {
            let parameters: Vec<&Value> = operation
                .get("parameters")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|parameter| match parameter["$ref"].as_str() {
                    Some(reference) => resolves(&spec, reference).expect("the parameter resolves"),
                    None => parameter,
                })
                .filter(|parameter| parameter["in"] == "query")
                .collect();
            let named = |name: &str| {
                parameters
                    .iter()
                    .find(|parameter| parameter["name"] == name)
            };
            if let Some(limit) = named("limit") {
                assert_eq!(
                    limit["schema"],
                    json!({"type": "integer", "format": "int32", "minimum": 1, "maximum": 100, "default": 20}),
                    "{method} {path}"
                );
            }
            if named("after").is_some() {
                paged += 1;
                assert_eq!(
                    operation
                        .get(PAGINATION_EXTENSION)
                        .map(|pagination| &pagination["cursor"]),
                    Some(&json!("after")),
                    "{method} {path}"
                );
            } else {
                assert!(
                    operation.get(PAGINATION_EXTENSION).is_none(),
                    "{method} {path}"
                );
            }
        }
        assert!(paged > 20, "{paged} lists");
        let wallets = &spec["components"]["schemas"]["WalletList"]["properties"];
        assert!(
            wallets.get("next_cursor").is_none(),
            "the wallets are never paged"
        );
    }

    #[test]
    fn a_response_answered_alike_is_written_once_with_each_description() {
        let problem = |description: &str| {
            json!({
                "description": description,
                "headers": {VERSION_HEADER: {"$ref": "#/components/headers/Meteroid-Version"}},
                "content": {"application/problem+json": {"schema": {"$ref": "#/x"}}}
            })
        };
        let mut root = json!({
            "paths": {
                "/a": {"get": {"responses": {"404": problem("No such a"), "200": {"description": "A"}}}},
                "/b": {"get": {"responses": {"404": problem("No such a")}}},
                "/c": {"get": {"responses": {"404": problem("No such c")}}},
                "/d": {"get": {"responses": {"409": problem("Taken")}}}
            },
            "components": {"responses": {}}
        });
        share_responses(root.as_object_mut().unwrap());
        let shared = &root["components"]["responses"]["NotFound"];
        assert_eq!(shared["description"], "No such a");
        assert!(shared["headers"][VERSION_HEADER].is_object());
        assert_eq!(
            root["paths"]["/b"]["get"]["responses"]["404"],
            json!({"$ref": "#/components/responses/NotFound"})
        );
        assert_eq!(
            root["paths"]["/c"]["get"]["responses"]["404"],
            json!({"$ref": "#/components/responses/NotFound", "description": "No such c"})
        );
        assert_eq!(
            root["paths"]["/a"]["get"]["responses"]["200"]["description"],
            "A"
        );
        assert_eq!(
            root["paths"]["/d"]["get"]["responses"]["409"]["description"],
            "Taken"
        );
    }

    #[test]
    fn every_operation_answers_the_common_problems() {
        let spec = published();
        for (method, path, operation) in operations(&spec) {
            for (status, _, _) in COMMON_PROBLEMS {
                let response = &operation["responses"][*status];
                let response = response["$ref"]
                    .as_str()
                    .and_then(|reference| resolves(&spec, reference))
                    .unwrap_or(response);
                assert_eq!(
                    response["content"][PROBLEM_CONTENT_TYPE]["schema"]["$ref"],
                    "#/components/schemas/Problem",
                    "{method} {path} {status}"
                );
            }
        }
    }

    #[test]
    fn the_common_problems_document_their_headers() {
        let spec = published();
        let responses = &spec["components"]["responses"];
        assert_eq!(
            responses["Unauthorized"]["headers"]["WWW-Authenticate"]["schema"]["type"],
            "string"
        );
        for name in [
            "Retry-After",
            "RateLimit-Limit",
            "RateLimit-Remaining",
            "RateLimit-Reset",
            "RateLimit-Policy",
            "RateLimit",
            VERSION_HEADER,
        ] {
            assert!(
                responses["TooManyRequests"]["headers"][name].is_object(),
                "{name}"
            );
        }
        let marker =
            spec["components"]["parameters"][IDEMPOTENCY_KEY_HEADER]["x-replay-marker"]["$ref"]
                .as_str()
                .expect("the marker is named");
        let marker = resolves(&spec, marker).expect("the marker resolves");
        assert!(marker["properties"]["id"].is_object());
    }

    /// An SDK names its methods by the operation ids: none carries a version, and a PATCH whose
    /// body is a merge patch says so.
    #[test]
    fn operation_ids_and_patches_read_as_sdk_methods() {
        let spec = published();
        for (method, path, operation) in operations(&spec) {
            let id = operation["operationId"].as_str().expect("an operation id");
            assert!(
                !id.split('_').any(|word| word.len() > 1
                    && word.starts_with('v')
                    && word[1..].parse::<u32>().is_ok()),
                "{method} {path}: {id}"
            );
            if method == "patch" {
                let content = operation["requestBody"]["content"]
                    .as_object()
                    .expect("a body");
                let declared: Vec<&String> = content.keys().collect();
                let expected = if path.ends_with("/rates") {
                    "application/json"
                } else {
                    "application/merge-patch+json"
                };
                assert_eq!(declared, vec![expected], "{method} {path}");
            }
        }
        let finalize = &spec["paths"]["/api/v2/invoices/{id}/finalize"]["post"];
        assert_eq!(finalize["operationId"], "finalize_invoice");
        assert!(
            spec["paths"]["/api/v2/customers/{id_or_external_id}"]
                .get("delete")
                .is_none()
        );
    }

    #[test]
    fn every_object_a_body_holds_is_closed() {
        let spec = published();
        let root = spec.as_object().expect("a document");
        let mut flattened = Vec::new();
        for schema in spec["components"]["schemas"]
            .as_object()
            .expect("schemas")
            .values()
        {
            schema_all_of(schema, &mut flattened);
        }
        let held = body_schemas(root);
        assert!(held.contains("CreateSubscription") && held.contains("PlanDraft"));
        for name in held {
            let schema = &spec["components"]["schemas"][&name];
            if schema.get("properties").is_none()
                || flattened
                    .iter()
                    .any(|reference| reference == &schema_ref(&name))
            {
                continue;
            }
            assert_eq!(schema["additionalProperties"], false, "{name}");
        }
    }

    #[test]
    fn every_enum_a_response_holds_is_open() {
        let spec = published();
        let root = spec.as_object().expect("a document");
        let event_types = &spec["components"]["schemas"]["EventType"];
        assert!(
            event_types[EXTENSIBLE_ENUM]
                .as_array()
                .is_some_and(|values| values.contains(&json!("invoice.paid")))
        );
        assert_eq!(event_types["enum"], event_types[EXTENSIBLE_ENUM]);
        let held = response_schemas(root);
        let (mut open, mut tags) = (0, 0);
        for name in &held {
            let mut enums = Vec::new();
            enums_of(&spec["components"]["schemas"][name], &mut enums);
            for schema in enums {
                if schema["enum"]
                    .as_array()
                    .is_some_and(|values| values.len() > 1)
                {
                    assert_eq!(schema[EXTENSIBLE_ENUM], schema["enum"], "{name}");
                    open += 1;
                } else {
                    tags += 1;
                }
            }
        }
        assert!(open > 50 && tags > 0, "{open} open enums, {tags} tags");
        for name in body_schemas(root).difference(&held) {
            let mut enums = Vec::new();
            enums_of(&spec["components"]["schemas"][name], &mut enums);
            for schema in enums {
                assert!(schema.get(EXTENSIBLE_ENUM).is_none(), "{name} is only sent");
            }
        }
        let mut parameters = Vec::new();
        for (_, _, operation) in operations(&spec) {
            if let Some(listed) = operation.get("parameters") {
                enums_of(listed, &mut parameters);
            }
        }
        assert!(
            parameters.iter().any(|schema| schema["enum"]
                .as_array()
                .is_some_and(|values| values.len() > 1)
                && schema.get(EXTENSIBLE_ENUM).is_none()),
            "what a request sends stays closed"
        );
    }

    /// The schemas of `value` listing an `enum`.
    fn enums_of<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
        match value {
            Value::Object(object) => {
                if object.get("enum").is_some_and(Value::is_array) {
                    out.push(value);
                }
                object.values().for_each(|value| enums_of(value, out));
            }
            Value::Array(items) => items.iter().for_each(|value| enums_of(value, out)),
            _ => {}
        }
    }

    #[test]
    fn a_response_never_sends_null_for_what_it_leaves_out() {
        let spec = published();
        let root = spec.as_object().expect("a document");
        let schemas = &spec["components"]["schemas"];
        let patched = merge_patch_schemas(root);
        assert!(
            patched.contains("Address"),
            "a merge patch removes a field by null"
        );
        for name in response_schemas(root).difference(&patched) {
            let schema = &schemas[name];
            let required: Vec<&Value> = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .collect();
            for (property, value) in schema["properties"].as_object().into_iter().flatten() {
                if required.contains(&&json!(property)) {
                    continue;
                }
                let mut nulls = value.clone();
                not_null(&mut nulls);
                assert_eq!(&nulls, value, "{name}.{property} is optional and nullable");
            }
        }
        let coupon = &schemas["Coupon"];
        assert!(
            coupon["required"]
                .as_array()
                .is_some_and(|required| required.contains(&json!("offer"))),
            "a field sent as null is required: {coupon}"
        );
        assert!(
            coupon["properties"]["offer"]["oneOf"]
                .as_array()
                .is_some_and(|members| members.iter().any(|member| member["type"] == "null"))
        );
        let page = &schemas["CustomerList"];
        assert!(
            page["required"]
                .as_array()
                .is_some_and(|required| required.contains(&json!("next_cursor")))
        );
    }

    #[test]
    fn every_operation_taking_a_key_declares_it_and_its_problems() {
        let spec = published();
        for (method, path, operation) in operations(&spec) {
            let Some(taken) = operation.get(IDEMPOTENCY_EXTENSION).and_then(Value::as_str) else {
                continue;
            };
            let declared: Vec<&str> = operation["parameters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|parameter| parameter["$ref"].as_str())
                .filter_map(|reference| resolves(&spec, reference))
                .filter(|parameter| parameter["name"] == IDEMPOTENCY_KEY_HEADER)
                .map(|parameter| {
                    if parameter["required"] == true {
                        "required"
                    } else {
                        "optional"
                    }
                })
                .collect();
            assert_eq!(declared, vec![taken], "{method} {path}");
            for (status, _, codes, _) in KEYED_PROBLEMS {
                let response = &operation["responses"][*status];
                for code in *codes {
                    let documented = response["$ref"].as_str().is_some()
                        || response["description"]
                            .as_str()
                            .is_some_and(|text| text.contains(code));
                    assert!(documented, "{method} {path}: {status} {code}");
                }
            }
            let conflict = &spec["components"]["responses"]["IdempotencyConflict"]["content"]
                [PROBLEM_CONTENT_TYPE]["examples"];
            assert!(conflict["idempotency_response_lost"]["value"].is_object());
            let missing_key = operation["responses"]
                .as_object()
                .expect("responses")
                .values()
                .filter_map(|response| response["description"].as_str())
                .any(|text| text.contains("no Idempotency-Key"));
            assert!(!missing_key, "{method} {path}: a missing key is a 400");
        }
        let bad_request = &spec["components"]["responses"]["BadRequest"];
        let shown = &bad_request["content"][PROBLEM_CONTENT_TYPE]["examples"];
        assert_eq!(
            shown["idempotency_key_required"]["value"]["errors"][0]["path"],
            IDEMPOTENCY_KEY_HEADER
        );
        for (_, name, _) in COMMON_PROBLEMS {
            let examples = &spec["components"]["responses"][*name]["content"][PROBLEM_CONTENT_TYPE]
                ["examples"];
            assert!(
                examples
                    .as_object()
                    .is_some_and(|examples| !examples.is_empty()),
                "{name}"
            );
        }
    }

    /// The operations of `spec` whose every 2xx may be a replay marker, and those of which only
    /// some 2xx may.
    fn replayed_as_marker(spec: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
        let (mut all, mut some) = (BTreeSet::new(), BTreeSet::new());
        for (_, _, operation) in operations(spec) {
            let id = operation["operationId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let marked: Vec<bool> = operation["responses"]
                .as_object()
                .expect("responses")
                .iter()
                .filter(|(status, response)| {
                    status.starts_with('2')
                        && !response["content"]["application/json"]["schema"].is_null()
                })
                .map(|(_, response)| {
                    response["content"]["application/json"]["schema"]["oneOf"]
                        .as_array()
                        .is_some_and(|members| {
                            members
                                .iter()
                                .any(|member| member["$ref"] == schema_ref(REPLAY_MARKER))
                        })
                })
                .collect();
            if !marked.is_empty() && marked.iter().all(|marked| *marked) {
                all.insert(id);
            } else if marked.iter().any(|marked| *marked) {
                some.insert(id);
            }
        }
        (all, some)
    }

    /// The routes marking their response `HoldsSecret` say so (`x-holds-secret`), and the
    /// document answers each of their successes as the response or a marker; the extension
    /// itself is not published.
    #[test]
    fn a_reply_holding_a_secret_may_be_a_marker() {
        let spec = published();
        let (all, some) = replayed_as_marker(&spec);
        assert_eq!(
            all,
            BTreeSet::from(
                [
                    "create_portal_token",
                    "create_webhook_endpoint",
                    "rotate_webhook_endpoint_secret",
                ]
                .map(str::to_owned)
            )
        );
        assert!(some.is_empty(), "{some:?}");
        assert!(
            !spec.to_string().contains(HOLDS_SECRET_EXTENSION),
            "an input of the document only"
        );
    }

    #[test]
    fn responses_document_the_headers_they_carry() {
        let spec = published();
        for (method, path, operation) in operations(&spec) {
            let conditional = operation["responses"].get("304").is_some();
            for (status, response) in operation["responses"].as_object().expect("responses") {
                if response.get("$ref").is_some() {
                    continue;
                }
                let headers = &response["headers"];
                for name in RATE_LIMIT_HEADERS {
                    assert_eq!(
                        headers[name]["$ref"].is_string(),
                        status == "429",
                        "{method} {path} {status}"
                    );
                }
                assert_eq!(
                    headers.get(RETRY_AFTER_HEADER).is_some(),
                    status == "429",
                    "{method} {path} {status}"
                );
                if conditional && status == "200" {
                    assert!(headers[ETAG_HEADER].is_object(), "{method} {path}");
                }
            }
        }
        for name in RATE_LIMIT_HEADERS
            .into_iter()
            .chain([RETRY_AFTER_HEADER, ETAG_HEADER])
        {
            assert!(
                spec["components"]["headers"][name]["schema"].is_object(),
                "{name}"
            );
        }
    }

    #[test]
    fn schemas_say_the_bounds_the_handlers_check() {
        let spec = published();
        let schemas = &spec["components"]["schemas"];
        for (schema, property, what) in constraints() {
            let declared = &schemas[schema]["properties"][property];
            assert!(declared.is_object(), "{schema}.{property} is no property");
            for (key, value) in what.as_object().expect("an object") {
                if value.is_object() {
                    continue;
                }
                assert_eq!(&declared[key], value, "{schema}.{property}.{key}");
            }
        }
        assert_eq!(
            schemas["CreateSubscription"]["properties"]["billing_day_anchor"]["minimum"],
            1
        );
        assert_eq!(
            schemas["CreateSubscription"]["properties"]["quantities"]["additionalProperties"]["format"],
            "decimal"
        );
        assert_eq!(
            schemas["Invoice"]["properties"]["currency"]["pattern"],
            CURRENCY_PATTERN
        );
        assert_eq!(
            schemas["CreateCustomer"]["properties"]["currency"]["pattern"],
            CURRENCY_PATTERN
        );
    }

    #[test]
    fn every_reference_resolves() {
        fn references<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
            match value {
                Value::Object(map) => {
                    for (key, value) in map {
                        match (key.as_str(), value) {
                            ("$ref", Value::String(reference)) => out.push(reference),
                            _ => references(value, out),
                        }
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| references(item, out)),
                _ => {}
            }
        }
        let spec = published();
        let mut found = Vec::new();
        references(&spec, &mut found);
        let dangling: BTreeSet<&str> = found
            .into_iter()
            .filter(|reference| resolves(&spec, reference).is_none())
            .collect();
        assert!(dangling.is_empty(), "{dangling:?}");
    }

    /// A generator makes one type per variant: each tag maps to a schema of its own, which
    /// exists, declares that tag, and is a member of the union; no member is left inline.
    #[test]
    fn every_discriminator_maps_each_tag_to_its_own_variant() {
        let spec = published();
        let schemas = spec["components"]["schemas"].as_object().expect("schemas");
        for (union, schema) in schemas {
            let Some(discriminator) = schema.get("discriminator") else {
                continue;
            };
            let property = discriminator["propertyName"].as_str().expect("a property");
            let mapping = discriminator["mapping"].as_object().expect("a mapping");
            let members: BTreeSet<&str> = schema["oneOf"]
                .as_array()
                .expect("oneOf")
                .iter()
                .map(|member| {
                    member["$ref"]
                        .as_str()
                        .unwrap_or_else(|| panic!("{union}: a member is inline: {member}"))
                })
                .collect();
            let targets: BTreeSet<&str> = mapping.values().filter_map(Value::as_str).collect();
            assert_eq!(
                targets.len(),
                mapping.len(),
                "{union}: two tags map to one schema"
            );
            assert_eq!(targets, members, "{union}: every member is mapped");
            for (tag, target) in mapping {
                let target = target.as_str().expect("a reference");
                let variant = resolves(&spec, target)
                    .unwrap_or_else(|| panic!("{union}: {tag} maps to the missing {target}"));
                if let Some(declared) = variant["properties"].get(property) {
                    assert_eq!(declared["enum"], json!([tag]), "{union}: {target}");
                }
            }
        }
        for name in [
            "CalendarReset",
            "FixedWindowReset",
            "SlidingWindowReset",
            "BillingCycleReset",
            "NeverReset",
            "OnValue",
            "OffValue",
            "LimitValue",
            "UnlimitedValue",
            "NumberValue",
            "TextValue",
            "JsonValue",
            "BooleanFeature",
            "Duration",
            "CouponStatus",
        ] {
            assert!(schemas.contains_key(name), "{name}");
        }
        for gone in ["Window", "ResetUnit", "Box", "Usage", "CouponDuration"] {
            assert!(!schemas.contains_key(gone), "{gone}");
        }
        assert_eq!(
            schemas["CalendarReset"]["properties"]["interval"]["minimum"].as_f64(),
            Some(1.0)
        );
    }

    #[test]
    fn bodies_v1_shares_take_v2_names() {
        let unfinished = crate::openapi::spec_json(&crate::v2::spec(&EditionSpec::core()));
        let before = unfinished["components"]["schemas"]
            .as_object()
            .expect("schemas");
        for (from, to) in RENAMED_SCHEMAS {
            assert!(
                !before.contains_key(*to),
                "{to} is taken: {from} cannot take it"
            );
        }
        let spec = published();
        let schemas = spec["components"]["schemas"].as_object().expect("schemas");
        assert!(
            schemas.contains_key("IngestEvents") && !schemas.contains_key("IngestEventsRequest")
        );
        assert_eq!(
            spec["paths"]["/api/v2/events/ingest"]["post"]["requestBody"]["content"]["application/json"]
                ["schema"]["$ref"],
            "#/components/schemas/IngestEvents"
        );
        let names: Vec<&String> = schemas.keys().collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "schemas stay sorted");
    }

    /// A `403` names the feature refused, never the gate (ADR-0013 §3); the offers' texts end
    /// alike.
    #[test]
    fn no_problem_text_names_an_internal_gate() {
        let published = serde_json::to_string(&published()).expect("a document");
        let gate = meteroid_app::features::gates::MULTIPLE_PHASES.as_str();
        assert!(!published.contains(gate), "the document names `{gate}`");
        for text in [
            crate::v2::offers::OFFERS_NOT_IN_PLAN,
            crate::v2::offers::OFFER_COUPONS_NOT_IN_PLAN,
            crate::v2::offers::RUNNING_OFFERS_NOT_IN_PLAN,
            crate::v2::offers::PAID_TRIAL_SWITCH_NOT_IN_PLAN,
        ] {
            assert!(!text.contains(gate), "{text}");
            assert!(text.ends_with("not included in your plan"), "{text}");
        }
    }

    /// Integrators read the v2 and client documents: none of the engine's own words, the v1
    /// document's list and the entitlement engine's.
    #[test]
    fn the_documents_say_no_engine_jargon() {
        let client = crate::client::client_api(utoipa::openapi::OpenApiBuilder::new().build()).1;
        for (document, spec) in [
            ("v2", published()),
            ("client", crate::openapi::spec_json(&client)),
        ] {
            let published = serde_json::to_string(&spec).expect("a document");
            for jargon in [
                "live_balance",
                "pending_usage",
                "available_balance",
                "available_usage_only",
                "upcoming_grants",
                "actor_id",
                "Freshness SLO",
                "bounded",
                "overshoot",
                "monitor",
                "projection",
                "watermark",
                "quiesce",
                "answer cache",
                "metering backend",
                "p95",
                "overflow",
                "fence",
                "lineage",
                "engine",
                "readout",
                "own level",
                "resource_override",
                "FeatureScope",
                "PathLevel",
                "RowLevel",
                "PathResource",
            ] {
                assert!(
                    !published.contains(jargon),
                    "the {document} document says {jargon:?}"
                );
            }
        }
    }

    #[test]
    fn every_example_reads_as_its_schema() {
        let spec = published();
        assert!(!examples(&spec).is_empty());
        let errors = super::example_check::example_errors(&spec);
        assert!(errors.is_empty(), "{errors:#?}");
    }

    /// The check refuses what an example could get wrong.
    #[test]
    fn the_example_check_refuses_a_wrong_example() {
        let spec = published();
        let customer = json!({"$ref": "#/components/schemas/Customer"});
        let refused = |value: Value| {
            let mut errors = Vec::new();
            check(&spec, &customer, &value, "customer", None, &mut errors);
            errors
        };
        let mut good = crate::v2::examples::response("get_customer");
        assert_eq!(refused(good.clone()), Vec::<String>::new());
        good["nickname"] = json!("nw");
        assert!(refused(good.clone())[0].contains("nickname"));
        good.as_object_mut().unwrap().remove("nickname");
        good["type"] = json!("partnership");
        assert!(!refused(good.clone()).is_empty());
        good["type"] = json!("company");
        good["id"] = json!("sub_2LjsL3pvKFIUjovfWsyd2S");
        assert!(!refused(good.clone()).is_empty());
        good.as_object_mut().unwrap().remove("id");
        assert!(refused(good)[0].contains("`id` is required"));
    }

    /// The first integration (customers, plans, subscriptions, invoices, events, webhook
    /// endpoints) shows a request and a response for each operation: a JSON body sent has its
    /// example, and so has its JSON success (a `202` read-back fallback is not the story's).
    #[test]
    fn the_first_integration_is_shown_by_example() {
        let spec = published();
        let mut missing = Vec::new();
        for (method, path, operation) in operations(&spec) {
            let id = operation["operationId"].as_str().unwrap_or(path);
            if !crate::v2::examples::SHOWN.contains(&id) {
                continue;
            }
            let shown =
                |media: &Value| media.get("example").is_some() || media.get("examples").is_some();
            let sent = operation
                .get("requestBody")
                .and_then(|body| body["content"].as_object());
            for (kind, media) in sent.into_iter().flatten() {
                if kind.ends_with("json") && !shown(media) {
                    missing.push(format!("{method} {id} request {kind}"));
                }
            }
            for (status, response) in operation["responses"].as_object().expect("responses") {
                if !status.starts_with('2') || status == "202" {
                    continue;
                }
                for (kind, media) in response["content"].as_object().into_iter().flatten() {
                    if kind.ends_with("json") && !shown(media) {
                        missing.push(format!("{method} {id} {status} {kind}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
        let ids: BTreeSet<&str> = operations(&spec)
            .iter()
            .filter_map(|(_, _, operation)| operation["operationId"].as_str())
            .collect();
        for id in crate::v2::examples::SHOWN {
            assert!(ids.contains(id), "{id} is no operation");
        }
    }

    /// Every JSON body core's operations take is shown by a request example.
    #[test]
    fn every_request_body_is_shown_by_example() {
        let spec = published();
        let missing: Vec<String> = operations(&spec)
            .into_iter()
            .filter_map(|(method, path, operation)| {
                let content = operation.get("requestBody")?.get("content")?.as_object()?;
                let shown = content
                    .iter()
                    .filter(|(kind, _)| kind.ends_with("json"))
                    .all(|(_, media)| {
                        media.get("example").is_some() || media.get("examples").is_some()
                    });
                (!shown).then(|| format!("{method} {path}"))
            })
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
    }

    /// A generator reads a field's docstring off its property: an optional reference's is
    /// there, and a variant's tag says what it names.
    #[test]
    fn properties_carry_their_descriptions() {
        let spec = published();
        let schemas = &spec["components"]["schemas"];
        let address = &schemas["Customer"]["properties"]["billing_address"];
        assert!(address["description"].is_string(), "{address}");
        let mut buried = Vec::new();
        for (name, schema) in schemas.as_object().expect("schemas") {
            for (field, property) in schema["properties"].as_object().into_iter().flatten() {
                let mut members = property["oneOf"].as_array().into_iter().flatten();
                if members.any(|member| member.get("description").is_some()) {
                    buried.push(format!("{name}.{field}"));
                }
            }
        }
        assert!(buried.is_empty(), "{buried:?}");
        assert_eq!(
            schemas["PerUnitModel"]["properties"]["type"]["description"],
            "`per_unit`: names this variant of `PriceModel`."
        );
        assert!(schemas["CustomerList"]["description"].is_string());
        assert!(schemas["ProductRef"]["description"].is_string());
    }

    #[test]
    fn every_problem_code_is_described() {
        let spec = published();
        let codes = &spec["components"]["schemas"]["ProblemCode"];
        let values = codes["enum"].as_array().expect("enum");
        let described = codes[ENUM_DESCRIPTIONS].as_array().expect("descriptions");
        assert_eq!(values.len(), described.len());
        assert!(
            described
                .iter()
                .all(|text| text.as_str().is_some_and(|text| !text.is_empty())),
            "{described:?}"
        );
        for value in ["invoice_not_draft", "subscription_ended", "conflict"] {
            assert!(values.contains(&json!(value)), "{value}");
        }
    }

    #[test]
    fn webhook_payloads_are_v2s() {
        let spec = crate::v2::published_spec_json(
            &crate::v2::spec(&EditionSpec::core()),
            &EditionSpec::core(),
        );
        let schemas = spec["components"]["schemas"].as_object().unwrap();
        let webhooks = spec["webhooks"].as_object().expect("webhooks");
        assert!(
            webhooks.contains_key("invoice.paid"),
            "{:?}",
            webhooks.keys()
        );
        for (name, item) in webhooks {
            let reference =
                item["post"]["requestBody"]["content"]["application/json"]["schema"]["$ref"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{name} names its payload"));
            let envelope = &schemas[reference.trim_start_matches(SCHEMA_REF)];
            assert_eq!(
                envelope["required"],
                json!(["id", "type", "created_at", "api_version", "data"]),
                "{name}"
            );
            let data = envelope["properties"]["data"]["$ref"].as_str().unwrap();
            assert!(
                schemas.contains_key(data.trim_start_matches(SCHEMA_REF)),
                "{name}: {data}"
            );
        }
        assert!(
            !schemas.keys().any(|name| name.starts_with("V1")),
            "v1's payload schemas stay in v1's document"
        );
        let names: Vec<&String> = schemas.keys().collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "schemas stay sorted");
        assert_eq!(
            schemas["InvoicePaidEvent"]["properties"]["data"]["$ref"],
            "#/components/schemas/Invoice",
            "an invoice's events carry the invoice as its GET reads it"
        );
        assert_eq!(
            schemas["InvoicePaidEvent"]["properties"]["type"]["enum"],
            json!(["invoice.paid"])
        );
        let union = &schemas["WebhookEvent"];
        assert_eq!(union["discriminator"]["propertyName"], "type");
        assert_eq!(
            union["oneOf"].as_array().map(Vec::len),
            Some(webhooks.len()),
            "one member per event type"
        );
        assert_eq!(
            union["discriminator"]["mapping"]["invoice.paid"],
            "#/components/schemas/InvoicePaidEvent"
        );
        let listed: BTreeSet<&str> = schemas["EventType"][EXTENSIBLE_ENUM]
            .as_array()
            .expect("event types")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let documented: BTreeSet<&str> = webhooks.keys().map(String::as_str).collect();
        assert_eq!(
            listed, documented,
            "every event type listed has its payload"
        );
        let tag = spec["tags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tag| tag["name"] == "Webhooks")
            .unwrap();
        assert!(
            tag["description"]
                .as_str()
                .unwrap()
                .ends_with(crate::v2::webhook_payloads::VERSIONS_NOTE)
        );
        for (name, item) in webhooks {
            assert_eq!(item["post"]["tags"], json!([WEBHOOK_EVENTS_TAG]), "{name}");
        }
        let tags: Vec<&str> = spec["tags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tag| tag["name"].as_str())
            .collect();
        let mut sorted = tags.clone();
        sorted.sort();
        assert_eq!(tags, sorted, "tags stay sorted");
        assert!(tags.contains(&WEBHOOK_EVENTS_TAG));
        let mut enums = Vec::new();
        enums_of(&schemas["EventActorType"], &mut enums);
        assert_eq!(
            enums[0]["enum"], enums[0][EXTENSIBLE_ENUM],
            "a webhook's enums are open"
        );
    }
}
