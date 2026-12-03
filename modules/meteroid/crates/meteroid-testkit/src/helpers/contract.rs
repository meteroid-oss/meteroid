//! Checks each `/api/v2` answer a test reads against the committed spec: a declared status, a body
//! valid against its schema, in the subset of JSON Schema the documents use.
use lazy_regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

const SPECS: [&str; 2] = ["spec/api/v2/openapi.json", "ee/spec/api/v2/openapi.json"];

struct Spec {
    root: Value,
    /// Each path's segments, `None` for a template.
    paths: Vec<(String, Vec<Option<String>>)>,
}

static LOADED: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    SPECS
        .iter()
        .filter_map(|relative| std::fs::read_to_string(repository.join(relative)).ok())
        .map(|text| {
            let root: Value = serde_json::from_str(&text).expect("a committed v2 spec");
            let paths = root["paths"]
                .as_object()
                .map(|paths| {
                    paths
                        .keys()
                        .map(|path| {
                            let segments = path
                                .split('/')
                                .map(|s| (!s.starts_with('{')).then(|| s.to_owned()))
                                .collect();
                            (path.clone(), segments)
                        })
                        .collect()
                })
                .unwrap_or_default();
            Spec { root, paths }
        })
        .collect()
});

static PATTERNS: LazyLock<Mutex<HashMap<String, Regex>>> = LazyLock::new(Default::default);

/// Whether a test turned the check off: `METEROID_SKIP_API_CONTRACT=1`.
fn skipped() -> bool {
    std::env::var("METEROID_SKIP_API_CONTRACT").is_ok_and(|v| v == "1")
}

/// Panics when an answer to `method path` breaks the spec. Paths no spec documents (unreleased
/// routes, v1) are not checked.
pub fn check(method: &str, url: &str, status: u16, content_type: Option<&str>, body: &Value) {
    if skipped() {
        return;
    }
    if let Err(problem) = verify(method, url, status, content_type, body) {
        panic!("{method} {url} answered {status} against the v2 spec: {problem}\n{body:#}");
    }
}

fn verify(
    method: &str,
    url: &str,
    status: u16,
    content_type: Option<&str>,
    body: &Value,
) -> Result<(), String> {
    let path = url_path(url);
    // The router's answer to a method the edition serves not: no operation answered it.
    if !path.starts_with("/api/v2/") || status == 405 {
        return Ok(());
    }
    let method = method.to_ascii_lowercase();
    let Some((spec, operation)) = LOADED
        .iter()
        .find_map(|spec| operation_of(spec, &path, &method).map(|operation| (spec, operation)))
    else {
        return Ok(());
    };
    let responses = &operation["responses"];
    let response = responses
        .get(status.to_string())
        .or_else(|| responses.get(format!("{}XX", status / 100)))
        .or_else(|| responses.get("default"))
        .ok_or_else(|| format!("status {status} is not declared"))?;
    let response = resolve(&spec.root, response);
    let Some(content) = response.get("content").and_then(Value::as_object) else {
        return Ok(());
    };
    let media = content_type
        .map(|t| t.split(';').next().unwrap_or(t).trim().to_owned())
        .filter(|t| t.contains("json"));
    let Some(media) = media else {
        return Ok(());
    };
    let Some(declared) = content.get(&media).or_else(|| {
        content
            .iter()
            .find(|(name, _)| name.contains("json"))
            .map(|(_, v)| v)
    }) else {
        return Err(format!("content type {media} is not declared"));
    };
    let Some(schema) = declared.get("schema") else {
        return Ok(());
    };
    let mut errors = Vec::new();
    validate(&spec.root, schema, body, "", &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn url_path(url: &str) -> String {
    let without_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = without_scheme
        .find('/')
        .map_or("/", |at| &without_scheme[at..]);
    path.split(['?', '#']).next().unwrap_or(path).to_owned()
}

/// The operation of `path`, a literal segment preferred to a template.
fn operation_of<'a>(spec: &'a Spec, path: &str, method: &str) -> Option<&'a Value> {
    let segments: Vec<&str> = path.split('/').collect();
    spec.paths
        .iter()
        .filter(|(_, template)| {
            template.len() == segments.len()
                && template
                    .iter()
                    .zip(&segments)
                    .all(|(t, s)| t.as_deref().is_none_or(|t| t == *s))
        })
        .max_by_key(|(_, template)| template.iter().filter(|t| t.is_some()).count())
        .and_then(|(key, _)| spec.root["paths"][key].get(method))
}

fn resolve<'a>(root: &'a Value, mut node: &'a Value) -> &'a Value {
    while let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        node = reference
            .strip_prefix('#')
            .and_then(|pointer| root.pointer(pointer))
            .unwrap_or(&Value::Null);
    }
    node
}

fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn type_matches(declared: &Value, value: &Value) -> bool {
    let actual = type_of(value);
    let one = |t: &str| t == actual || (t == "number" && actual == "integer");
    match declared {
        Value::String(t) => one(t),
        Value::Array(types) => types.iter().filter_map(Value::as_str).any(one),
        _ => true,
    }
}

fn validate(root: &Value, schema: &Value, value: &Value, at: &str, errors: &mut Vec<String>) {
    let schema = resolve(root, schema);
    let Some(schema) = schema.as_object() else {
        return;
    };
    if let Some(declared) = schema.get("type")
        && !type_matches(declared, value)
    {
        errors.push(format!(
            "{at}: a {} where {declared} is declared",
            type_of(value)
        ));
        return;
    }
    if let Some(all) = schema.get("allOf").and_then(Value::as_array) {
        for part in all {
            validate(root, part, value, at, errors);
        }
    }
    if let Some(variants) = schema.get("oneOf").and_then(Value::as_array) {
        one_of(root, schema, variants, value, at, errors);
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array)
        && !schema.contains_key(EXTENSIBLE)
        && !values.contains(value)
    {
        errors.push(format!(
            "{at}: {value} is not one of {}",
            Value::Array(values.clone())
        ));
    }
    match value {
        Value::Object(object) => properties(root, schema, object, at, errors),
        Value::Array(items) => {
            if let Some(max) = schema.get("maxItems").and_then(Value::as_u64)
                && items.len() as u64 > max
            {
                errors.push(format!("{at}: {} items, at most {max}", items.len()));
            }
            if let Some(item) = schema.get("items") {
                for (index, element) in items.iter().enumerate() {
                    validate(root, item, element, &format!("{at}/{index}"), errors);
                }
            }
        }
        Value::String(text) => string(schema, text, at, errors),
        Value::Number(number) => {
            let n = number.as_f64().unwrap_or_default();
            if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
                && n < min
            {
                errors.push(format!("{at}: {n} below its minimum {min}"));
            }
            if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
                && n > max
            {
                errors.push(format!("{at}: {n} above its maximum {max}"));
            }
        }
        _ => {}
    }
}

pub(crate) const EXTENSIBLE: &str = "x-extensible-enum";

fn one_of(
    root: &Value,
    schema: &Map<String, Value>,
    variants: &[Value],
    value: &Value,
    at: &str,
    errors: &mut Vec<String>,
) {
    if let Some(discriminator) = schema.get("discriminator") {
        let property = discriminator["propertyName"].as_str().unwrap_or_default();
        let Some(tag) = value.get(property).and_then(Value::as_str) else {
            errors.push(format!("{at}: no discriminator `{property}`"));
            return;
        };
        let mapped = discriminator["mapping"].get(tag).and_then(Value::as_str);
        let variant = variants.iter().find(|variant| {
            let reference = variant.get("$ref").and_then(Value::as_str);
            match (mapped, reference) {
                (Some(mapped), Some(reference)) => mapped == reference,
                _ => {
                    let mut errors = Vec::new();
                    validate(root, variant, value, at, &mut errors);
                    errors.is_empty()
                }
            }
        });
        match variant {
            Some(variant) => validate(root, variant, value, at, errors),
            None => errors.push(format!("{at}: `{property}` {tag} maps to no variant")),
        }
        return;
    }
    let mut reasons = Vec::new();
    for variant in variants {
        let mut found = Vec::new();
        validate(root, variant, value, at, &mut found);
        if found.is_empty() {
            return;
        }
        reasons.push(found.join(", "));
    }
    errors.push(format!(
        "{at}: matches no variant ({})",
        reasons.join(" | ")
    ));
}

fn properties(
    root: &Value,
    schema: &Map<String, Value>,
    object: &Map<String, Value>,
    at: &str,
    errors: &mut Vec<String>,
) {
    for required in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !object.contains_key(required) {
            errors.push(format!("{at}/{required}: required, absent"));
        }
    }
    let declared = schema.get("properties").and_then(Value::as_object);
    for (name, field) in object {
        let here = format!("{at}/{name}");
        match declared.and_then(|declared| declared.get(name)) {
            Some(property) => validate(root, property, field, &here, errors),
            None => match schema.get("additionalProperties") {
                Some(Value::Bool(false)) => errors.push(format!("{here}: not declared")),
                Some(extra @ Value::Object(_)) => validate(root, extra, field, &here, errors),
                _ => {}
            },
        }
        if let Some(names) = schema.get("propertyNames") {
            validate(root, names, &Value::String(name.clone()), &here, errors);
        }
    }
}

fn string(schema: &Map<String, Value>, text: &str, at: &str, errors: &mut Vec<String>) {
    let length = text.chars().count() as u64;
    if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
        && length < min
    {
        errors.push(format!("{at}: {length} characters, at least {min}"));
    }
    if let Some(max) = schema.get("maxLength").and_then(Value::as_u64)
        && length > max
    {
        errors.push(format!("{at}: {length} characters, at most {max}"));
    }
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        let mut patterns = PATTERNS.lock().unwrap_or_else(|e| e.into_inner());
        let compiled = patterns
            .entry(pattern.to_owned())
            .or_insert_with(|| Regex::new(pattern).expect("a spec pattern"));
        if !compiled.is_match(text) {
            errors.push(format!("{at}: {text:?} does not match {pattern}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errors(schema: Value, value: Value) -> Vec<String> {
        let root = json!({"components": {"schemas": {"Currency": {"type": "string", "pattern": "^[A-Z]{3}$"}}}});
        let mut errors = Vec::new();
        validate(&root, &schema, &value, "", &mut errors);
        errors
    }

    #[test]
    fn a_pattern_a_required_property_and_a_closed_enum_are_checked() {
        let schema = json!({"type": "object", "required": ["currency", "kind"], "properties": {
            "currency": {"$ref": "#/components/schemas/Currency"},
            "kind": {"type": "string", "enum": ["a"]},
            "open": {"type": "string", "enum": ["a"], "x-extensible-enum": ["a"]}}});
        assert!(
            errors(
                schema.clone(),
                json!({"currency": "EUR", "kind": "a", "open": "b"})
            )
            .is_empty()
        );
        let found = errors(schema, json!({"currency": "LLM_CREDIT", "open": "b"}));
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn a_nullable_type_and_a_discriminated_variant() {
        assert!(errors(json!({"type": ["string", "null"]}), Value::Null).is_empty());
        let schema = json!({"oneOf": [
            {"type": "object", "required": ["type", "n"], "properties": {"type": {"type": "string", "enum": ["x"]}, "n": {"type": "integer"}}},
            {"type": "object", "required": ["type"], "properties": {"type": {"type": "string", "enum": ["y"]}}}
        ], "discriminator": {"propertyName": "type"}});
        assert!(errors(schema.clone(), json!({"type": "x", "n": 1})).is_empty());
        assert!(!errors(schema, json!({"type": "x", "n": "1"})).is_empty());
    }

    #[test]
    fn a_url_reads_as_its_path() {
        assert_eq!(url_path("http://h:1/api/v2/plans/a?x=1"), "/api/v2/plans/a");
    }
}
