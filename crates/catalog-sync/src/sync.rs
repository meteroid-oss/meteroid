//! Compares a tenant's catalog, read through API v2, with the catalog file, and writes the
//! difference. What the file doesn't name is reported, and archived only with `prune`; a metric
//! never is.

use std::collections::BTreeSet;
use std::fmt;

use anyhow::{Context, bail};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::catalog::{
    Attributed, Catalog, DesiredFeature, DesiredMetric, DesiredProperty, DesiredRow, Reach,
    canonical,
};

const DEFINITIONS: &str = "/api/v2/custom-property-definitions";
const METRICS: &str = "/api/v2/metrics";

pub struct Client {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl Client {
    pub fn new(base_url: &str, api_key: &str) -> Self {
        Self {
            http: http_client_tracing::client(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> anyhow::Result<(StatusCode, Value)> {
        let mut request = self
            .http
            .request(method.clone(), format!("{}{path}", self.base_url))
            .bearer_auth(&self.api_key);
        if let Some(body) = body {
            if method == Method::POST {
                let key = Sha256::digest(format!("{method} {path} {body}"));
                request = request.header("Idempotency-Key", hex::encode(&key[..16]));
            }
            request = request.json(body);
        }
        let response = http_client_tracing::send(request)
            .await
            .with_context(|| format!("{method} {path}"))?;
        let status = response.status();
        let text = response.text().await?;
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        Ok((status, body))
    }

    async fn get(&self, path: &str) -> anyhow::Result<Option<Value>> {
        match self.call(Method::GET, path, None).await? {
            (StatusCode::NOT_FOUND, _) => Ok(None),
            (status, body) if status.is_success() => Ok(Some(body)),
            (status, body) => bail!("GET {path}: {status} {body}"),
        }
    }

    async fn list(&self, path: &str) -> anyhow::Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let sep = if path.contains('?') { '&' } else { '?' };
            let page_path = match &after {
                Some(cursor) => format!("{path}{sep}limit=100&after={cursor}"),
                None if path.starts_with("/api/v2/resource-types") => path.to_string(),
                None => format!("{path}{sep}limit=100"),
            };
            let page = self
                .get(&page_path)
                .await?
                .with_context(|| format!("GET {page_path}: 404"))?;
            items.extend(page["data"].as_array().cloned().unwrap_or_default());
            match (page["has_more"].as_bool(), page["next_cursor"].as_str()) {
                (Some(true), Some(cursor)) => after = Some(cursor.to_string()),
                _ => return Ok(items),
            }
        }
    }

    async fn write(&self, method: Method, path: &str, body: &Value) -> anyhow::Result<Value> {
        match self.call(method.clone(), path, Some(body)).await? {
            (status, body) if status.is_success() => Ok(body),
            (status, answer) => bail!("{method} {path}: {status} {answer:#}\nsent: {body:#}"),
        }
    }

    async fn archive(&self, path: &str) -> anyhow::Result<()> {
        match self.call(Method::POST, path, None).await? {
            (status, _) if status.is_success() => Ok(()),
            (status, answer) => bail!("POST {path}: {status} {answer:#}"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Change {
    Create {
        kind: &'static str,
        code: String,
        path: String,
        body: Value,
    },
    Update {
        kind: &'static str,
        code: String,
        path: String,
        fields: Vec<String>,
        body: Value,
    },
    /// `POST {path}`, `…/archive`: with `prune`, what the file no longer names, or a feature
    /// replaced under its code.
    Archive {
        kind: &'static str,
        code: String,
        path: String,
    },
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::Create { kind, code, .. } => write!(f, "+ create {kind} {code}"),
            Change::Update {
                kind, code, fields, ..
            } => write!(f, "~ update {kind} {code}: {}", fields.join(", ")),
            Change::Archive { kind, code, .. } => write!(f, "- archive {kind} {code}"),
        }
    }
}

/// What the tenant lacks, what can't be written from the file, and what the file doesn't name.
#[derive(Debug, Default)]
pub struct Plan {
    pub changes: Vec<Change>,
    /// Differences an update can't make: a fixed field, an archived object.
    pub conflicts: Vec<String>,
    /// In the tenant, not in the file, left as it is: without `prune`, which archives them.
    pub unmanaged: Vec<String>,
    pub notes: Vec<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.conflicts.is_empty()
    }
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for change in &self.changes {
            writeln!(f, "{change}")?;
        }
        for conflict in &self.conflicts {
            writeln!(f, "! {conflict}")?;
        }
        for unmanaged in &self.unmanaged {
            if unmanaged.starts_with("product ") {
                writeln!(f, "? not in the catalog file, left as it is: {unmanaged}")?;
            } else {
                writeln!(
                    f,
                    "? not in the catalog file, --prune archives it: {unmanaged}"
                )?;
            }
        }
        for note in &self.notes {
            writeln!(f, "  note: {note}")?;
        }
        if self.is_empty() {
            writeln!(f, "The tenant matches the catalog file.")?;
        }
        Ok(())
    }
}

fn str_or_null(value: &Value) -> Option<&str> {
    value.as_str()
}

/// A reference read as `{code, ...}`, or a code as written.
fn code_of(value: &Value) -> Option<&str> {
    value.as_str().or_else(|| value["code"].as_str())
}

fn attributed_to(metric: &Value, resource_type: &str) -> bool {
    let attribution = &metric["attributed_to"];
    attribution["type"] == "resource_type"
        && code_of(&attribution["resource_type"]) == Some(resource_type)
}

fn attribution_of(read: &Value) -> Attributed {
    match read["type"].as_str() {
        Some("resource_type") => Attributed::ResourceType {
            code: code_of(&read["resource_type"])
                .unwrap_or_default()
                .to_string(),
            property: read["property"].as_str().map(str::to_string),
        },
        _ => Attributed::Customer,
    }
}

/// Filters compared as the API applies them: ANDed, each value list a set.
fn filter_set(filters: &Value) -> BTreeSet<(String, String, BTreeSet<String>)> {
    filters
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let values = f["values"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            (
                f["property"].as_str().unwrap_or_default().to_string(),
                f["op"].as_str().unwrap_or_default().to_string(),
                values,
            )
        })
        .collect()
}

fn opt(value: &Option<String>) -> Value {
    value.as_ref().map_or(Value::Null, |v| json!(v))
}

/// What the file no longer names: archived last, once the objects it names have moved off them.
/// Never a product: plans and add-ons charge products the dashboard created, outside the file.
#[derive(Default)]
struct Unnamed {
    prune: bool,
    features: Vec<Change>,
    resource_types: Vec<Change>,
    feature_properties: Vec<Change>,
}

impl Unnamed {
    /// `path` archives it.
    fn found(&mut self, plan: &mut Plan, kind: &'static str, code: &str, path: String) {
        if !self.prune || kind == "product" {
            plan.unmanaged.push(format!("{kind} {code}"));
            return;
        }
        let archive = Change::Archive {
            kind,
            code: code.to_string(),
            path,
        };
        match kind {
            "feature" => self.features.push(archive),
            "feature property" => self.feature_properties.push(archive),
            _ => self.resource_types.push(archive),
        }
    }
}

/// `prune` archives the features, resource types and feature properties the file no longer names
/// (never a product), and replaces a feature whose type or level changed: the old one archived, a
/// new one created under its code.
pub async fn plan(client: &Client, catalog: &Catalog, prune: bool) -> anyhow::Result<Plan> {
    let resolved = catalog.resolve()?;
    let mut plan = Plan::default();
    let mut unnamed = Unnamed {
        prune,
        ..Unnamed::default()
    };
    for skipped in &resolved.skipped {
        plan.notes.push(format!(
            "{}: {}'s row left out, {}",
            skipped.feature, skipped.source, skipped.reason
        ));
    }

    let types = client.list("/api/v2/resource-types").await?;
    for (code, spec) in &catalog.resource_types {
        let path = format!("/api/v2/resource-types/{code}");
        let Some(read) = types.iter().find(|t| t["code"] == code.as_str()) else {
            plan.changes.push(Change::Create {
                kind: "resource type",
                code: code.clone(),
                path: "/api/v2/resource-types".into(),
                body: json!({"code": code, "name": spec.name, "plural_name": spec.plural_name,
                             "keys": spec.keys, "attributes": spec.attributes}),
            });
            continue;
        };
        if read["archived"] == true {
            plan.conflicts.push(format!(
                "resource type {code} is archived: unarchive it first"
            ));
            continue;
        }
        let mut body = json!({});
        let mut fields = Vec::new();
        if read["name"] != spec.name.as_str() {
            body["name"] = json!(spec.name);
            fields.push("name".into());
        }
        if read["plural_name"] != spec.plural_name.as_str() {
            body["plural_name"] = json!(spec.plural_name);
            fields.push("plural_name".into());
        }
        if read["keys"] != json!(spec.keys) {
            body["keys"] = json!(spec.keys);
            fields.push("keys".into());
        }
        let sorted = |v: &Value| -> Vec<(String, BTreeSet<String>)> {
            v.as_object()
                .map(|m| {
                    let mut a: Vec<_> = m
                        .iter()
                        .map(|(k, vals)| {
                            let set = vals
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect();
                            (k.clone(), set)
                        })
                        .collect();
                    a.sort();
                    a
                })
                .unwrap_or_default()
        };
        if sorted(&read["attributes"]) != sorted(&json!(spec.attributes)) {
            body["attributes"] = json!(spec.attributes);
            fields.push("attributes".into());
        }
        if !fields.is_empty() {
            plan.changes.push(Change::Update {
                kind: "resource type",
                code: code.clone(),
                path,
                fields,
                body,
            });
        }
    }
    for t in &types {
        if let Some(code) = t["code"].as_str()
            && t["archived"] != true
            && !catalog.resource_types.contains_key(code)
        {
            unnamed.found(
                &mut plan,
                "resource type",
                code,
                format!("/api/v2/resource-types/{code}/archive"),
            );
        }
    }

    let families = client.list("/api/v2/product-families").await?;
    for (code, spec) in &catalog.product_families {
        let Some(read) = families.iter().find(|f| f["code"] == code.as_str()) else {
            plan.changes.push(Change::Create {
                kind: "product family",
                code: code.clone(),
                path: "/api/v2/product-families".into(),
                body: json!({"code": code, "name": spec.name}),
            });
            continue;
        };
        if read["archived"] == true {
            plan.conflicts.push(format!(
                "product family {code} is archived: unarchive it first"
            ));
        } else if read["name"] != spec.name.as_str() {
            plan.changes.push(Change::Update {
                kind: "product family",
                code: code.clone(),
                path: format!("/api/v2/product-families/{code}"),
                fields: vec!["name".into()],
                body: json!({"name": spec.name}),
            });
        }
    }

    for (code, spec) in &catalog.products {
        let path = format!("/api/v2/products/{code}");
        let Some(read) = client.get(&path).await? else {
            let mut body = json!({"code": code, "name": spec.name});
            if let Some(d) = &spec.description {
                body["description"] = json!(d);
            }
            if let Some(family) = &spec.family {
                body["family"] = json!(family);
            }
            plan.changes.push(Change::Create {
                kind: "product",
                code: code.clone(),
                path: "/api/v2/products".into(),
                body,
            });
            continue;
        };
        if read["archived"] == true {
            plan.conflicts
                .push(format!("product {code} is archived: unarchive it first"));
            continue;
        }
        if let Some(family) = &spec.family
            && code_of(&read["family"]) != Some(family.as_str())
        {
            plan.conflicts.push(format!(
                "product {code} is in family {}, the file says {family}: a product's family isn't patched",
                code_of(&read["family"]).unwrap_or("none")
            ));
        }
        let mut body = json!({});
        let mut fields = Vec::new();
        if read["name"] != spec.name.as_str() {
            body["name"] = json!(spec.name);
            fields.push("name".into());
        }
        if str_or_null(&read["description"]) != spec.description.as_deref() {
            body["description"] = opt(&spec.description);
            fields.push("description".into());
        }
        if !fields.is_empty() {
            plan.changes.push(Change::Update {
                kind: "product",
                code: code.clone(),
                path,
                fields,
                body,
            });
        }
    }
    for p in client.list("/api/v2/products").await? {
        if let Some(code) = p["code"].as_str()
            && !catalog.products.contains_key(code)
        {
            unnamed.found(
                &mut plan,
                "product",
                code,
                format!("/api/v2/products/{code}/archive"),
            );
        }
    }

    let listed = client
        .list("/api/v2/features?status=active&status=disabled")
        .await?;
    // With `prune`, the features the file doesn't name are archived in the same apply.
    let outside: Vec<&Value> = if prune {
        Vec::new()
    } else {
        listed
            .iter()
            .filter(|f| {
                f["code"]
                    .as_str()
                    .is_some_and(|c| !catalog.features.contains_key(c))
            })
            .collect()
    };
    // Never archived, nor reported when the file doesn't name them: plans may price them.
    for desired in &resolved.metrics {
        match client.get(&format!("{METRICS}/{}", desired.code)).await? {
            None => plan.changes.push(Change::Create {
                kind: "metric",
                code: desired.code.clone(),
                path: METRICS.into(),
                body: desired.input(),
            }),
            Some(read) => metric(desired, &read, &outside, &mut plan),
        }
    }

    // Before the features, whose values are checked against them.
    let definitions = client
        .list(&format!(
            "{DEFINITIONS}?entity_type=feature&include_archived=true"
        ))
        .await?;
    for property in &resolved.properties {
        feature_property(property, &definitions, &mut plan)?;
    }
    for d in &definitions {
        if let (Some(key), Some(id)) = (d["key"].as_str(), d["id"].as_str())
            && d["archived"] != true
            && !catalog.feature_properties.contains_key(key)
        {
            unnamed.found(
                &mut plan,
                "feature property",
                key,
                format!("{DEFINITIONS}/{id}/archive"),
            );
        }
    }

    for desired in &resolved.features {
        feature(
            client,
            desired,
            &resolved.metrics,
            &resolved.properties,
            prune,
            &mut plan,
        )
        .await?;
    }
    for f in listed {
        if let Some(code) = f["code"].as_str()
            && !catalog.features.contains_key(code)
        {
            unnamed.found(
                &mut plan,
                "feature",
                code,
                format!("/api/v2/features/{code}/archive"),
            );
        }
    }
    plan.changes.extend(
        unnamed
            .features
            .into_iter()
            .chain(unnamed.resource_types)
            .chain(unnamed.feature_properties),
    );
    Ok(plan)
}

/// `outside`: the features the file doesn't name, which keep counting the metric as they are.
fn metric(desired: &DesiredMetric, read: &Value, outside: &[&Value], plan: &mut Plan) {
    let code = &desired.code;
    let spec = &desired.spec;
    if read["archived"] == true {
        plan.conflicts
            .push(format!("metric {code} is archived: unarchive it first"));
        return;
    }
    for (field, want) in [
        ("event_code", json!(desired.event_code)),
        ("aggregation", json!(spec.aggregation.as_str())),
        ("aggregation_key", opt(&spec.aggregation_key)),
    ] {
        if read[field] != want {
            plan.conflicts.push(format!(
                "metric {code}: {field} is {}, the file says {want}; it is fixed once created",
                read[field]
            ));
        }
    }

    let mut body = json!({});
    let mut fields = Vec::new();
    if read["name"] != spec.name.as_str() {
        body["name"] = json!(spec.name);
        fields.push("name".to_string());
    }
    if str_or_null(&read["description"]) != spec.description.as_deref() {
        body["description"] = opt(&spec.description);
        fields.push("description".to_string());
    }
    if filter_set(&read["filters"]) != filter_set(&json!(spec.filters)) {
        body["filters"] = json!(spec.filters);
        fields.push("filters".to_string());
    }
    let held = attribution_of(&read["attributed_to"]);
    if held != desired.attributed_to {
        // It moves which subscriptions bill the events: a per-type limit outside the file would
        // count events billed elsewhere.
        for f in outside {
            if code_of(&f["type"]["metric"]) == Some(code.as_str())
                && let Some(rt) = code_of(&f["applies_per"])
                && !desired.attributed_to.is_to(rt)
            {
                plan.conflicts.push(format!(
                    "metric {code}: feature {}, not in the file, counts it per {rt}: archive it \
                     before attributing the metric to {}",
                    f["code"].as_str().unwrap_or_default(),
                    desired.attributed_to
                ));
            }
        }
        body["attributed_to"] = desired.attributed_to.input();
        fields.push(format!(
            "attributed_to ({held} → {})",
            desired.attributed_to
        ));
    }
    if !fields.is_empty() {
        plan.changes.push(Change::Update {
            kind: "metric",
            code: code.clone(),
            path: format!("{METRICS}/{code}"),
            fields,
            body,
        });
    }
}

fn feature_property(
    property: &DesiredProperty,
    definitions: &[Value],
    plan: &mut Plan,
) -> anyhow::Result<()> {
    let key = &property.key;
    let spec = &property.spec;
    let held: Vec<&Value> = definitions
        .iter()
        .filter(|d| d["key"] == key.as_str())
        .collect();
    let Some(read) = held.iter().copied().find(|d| d["archived"] != true) else {
        if held.is_empty() {
            plan.changes.push(Change::Create {
                kind: "feature property",
                code: key.clone(),
                path: DEFINITIONS.into(),
                body: property.input(),
            });
        } else {
            plan.conflicts.push(format!(
                "feature property {key} is archived: unarchive it first"
            ));
        }
        return Ok(());
    };
    let want_type = json!(spec.kind.as_str());
    if read["type"] != want_type {
        plan.conflicts.push(format!(
            "feature property {key}: type is {}, the file says {want_type}; it is fixed once created",
            read["type"]
        ));
    }

    let mut body = json!({});
    let mut fields = Vec::new();
    if read["name"] != spec.name.as_str() {
        body["name"] = json!(spec.name);
        fields.push("name".to_string());
    }
    if str_or_null(&read["description"]) != spec.description.as_deref() {
        body["description"] = opt(&spec.description);
        fields.push("description".to_string());
    }
    let config = property.config();
    if Config::of(&read["config"]) != Config::of(&config) {
        body["config"] = config;
        fields.push("config".to_string());
    }
    if read["required"].as_bool() != Some(spec.required) {
        body["required"] = json!(spec.required);
        fields.push("required".to_string());
    }
    if !same_value(
        property,
        held_value(&read["default_value"]),
        property.default.as_ref(),
    ) {
        body["default_value"] = property.default.clone().unwrap_or(Value::Null);
        fields.push("default_value".to_string());
    }
    if !fields.is_empty() {
        let id = read["id"]
            .as_str()
            .with_context(|| format!("feature property {key}: a definition without an id"))?;
        plan.changes.push(Change::Update {
            kind: "feature property",
            code: key.clone(),
            path: format!("{DEFINITIONS}/{id}"),
            fields,
            body,
        });
    }
    Ok(())
}

/// A definition's config as compared: a select's options in order, a number's bounds, a text's
/// longest.
#[derive(PartialEq)]
struct Config {
    options: Vec<(Value, Value)>,
    min: Option<f64>,
    max: Option<f64>,
    max_length: Option<u64>,
}

impl Config {
    fn of(config: &Value) -> Self {
        Config {
            options: config["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|o| (o["value"].clone(), o["label"].clone()))
                .collect(),
            min: config["min"].as_f64(),
            max: config["max"].as_f64(),
            max_length: config["max_length"].as_u64(),
        }
    }
}

fn held_value(value: &Value) -> Option<&Value> {
    (!value.is_null()).then_some(value)
}

fn same_value(property: &DesiredProperty, a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => property.same(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The patch of a feature's values: for each property the file defines, the file's value, else
/// its default; a value the tenant lacks reads as the default. Other keys are left alone.
fn custom_properties_patch(
    read: &Value,
    desired: &DesiredFeature,
    properties: &[DesiredProperty],
) -> Option<(Value, Vec<String>)> {
    let mut patch = serde_json::Map::new();
    let mut fields = Vec::new();
    for property in properties {
        let key = &property.key;
        let want = desired
            .custom_properties
            .get(key)
            .or(property.default.as_ref());
        let held = held_value(&read[key]).or(property.default.as_ref());
        if !same_value(property, held, want) {
            patch.insert(key.clone(), want.cloned().unwrap_or(Value::Null));
            fields.push(format!("custom_properties.{key}"));
        }
    }
    if patch.is_empty() {
        None
    } else {
        Some((Value::Object(patch), fields))
    }
}

async fn feature(
    client: &Client,
    desired: &DesiredFeature,
    metrics: &[DesiredMetric],
    properties: &[DesiredProperty],
    prune: bool,
    plan: &mut Plan,
) -> anyhow::Result<()> {
    let code = &desired.code;
    let spec = &desired.spec;
    let path = format!("/api/v2/features/{code}");
    let defaults: Vec<Value> = desired.defaults.iter().map(|r| r.input(code)).collect();
    // A metric of the file is written before the features, as `validate` checked it.
    if let Some(metric) = &spec.metric
        && !metrics.iter().any(|m| &m.code == metric)
    {
        match client.get(&format!("{METRICS}/{metric}")).await? {
            None => plan.conflicts.push(format!(
                "feature {code} counts metric {metric}, which the tenant doesn't have: declare it \
                 in [metrics] or create it first"
            )),
            // The server refuses a per-type limit on events its metric bills to someone else.
            Some(read) => {
                if let Some(rt) = &spec.applies_per
                    && !attributed_to(&read, rt)
                {
                    plan.conflicts.push(format!(
                        "feature {code} counts metric {metric}, which isn't attributed to resource \
                         type {rt}: attribute it to {rt} first, or declare it in [metrics]"
                    ));
                }
            }
        }
    }
    let create = |plan: &mut Plan| {
        let mut body = json!({"code": code, "name": spec.name, "type": desired.type_input(),
                              "defaults": defaults});
        for (key, value) in [
            ("description", &spec.description),
            ("product", &spec.product),
            ("unit", &spec.unit),
            ("applies_per", &spec.applies_per),
            ("group", &spec.group),
        ] {
            if let Some(value) = value {
                body[key] = json!(value);
            }
        }
        if !desired.custom_properties.is_empty() {
            body["custom_properties"] = json!(desired.custom_properties);
        }
        plan.changes.push(Change::Create {
            kind: "feature",
            code: code.clone(),
            path: "/api/v2/features".into(),
            body,
        });
    };
    let Some(read) = client.get(&path).await? else {
        create(&mut *plan);
        return Ok(());
    };

    match read["status"].as_str() {
        Some("archived") => {
            plan.conflicts.push(format!(
                "feature {code} is archived: unarchive it, or create it by hand"
            ));
            return Ok(());
        }
        Some("disabled") => plan
            .notes
            .push(format!("feature {code} is disabled: it entitles no one")),
        _ => {}
    }

    let want = desired.type_input();
    let mut fixed_differ = Vec::new();
    for fixed in ["type", "value_type", "counted_by", "metric"] {
        let read_value = &read["type"][fixed];
        let want_value = &want[fixed];
        let differs = match fixed {
            "metric" => code_of(read_value) != code_of(want_value),
            _ => read_value != want_value,
        };
        if differs && !(want_value.is_null() && fixed != "type") {
            fixed_differ.push(format!(
                "feature {code}: {fixed} is {read_value}, the file says {want_value}"
            ));
        }
    }
    // The server refuses a level change while the feature has rows, its own defaults included.
    let read_level = code_of(&read["applies_per"]);
    if read_level != spec.applies_per.as_deref() {
        fixed_differ.push(format!(
            "feature {code}: applies per {}, the file says {}",
            read_level.unwrap_or("customer"),
            spec.applies_per.as_deref().unwrap_or("customer")
        ));
    }
    if !fixed_differ.is_empty() {
        if prune {
            // An archived feature frees its code; its plan, add-on and customer rows stay on it.
            plan.changes.push(Change::Archive {
                kind: "feature",
                code: code.clone(),
                path: format!("{path}/archive"),
            });
            create(&mut *plan);
            plan.notes.push(format!(
                "feature {code} replaced: the rows plans, add-ons and customers give it stay on the archived one"
            ));
            return Ok(());
        }
        plan.conflicts.extend(
            fixed_differ
                .into_iter()
                .map(|d| format!("{d}; it is fixed once created: --prune replaces the feature")),
        );
    }

    let mut body = json!({});
    let mut fields = Vec::new();
    if read["name"] != spec.name.as_str() {
        body["name"] = json!(spec.name);
        fields.push("name".to_string());
    }
    for (key, want) in [
        ("description", &spec.description),
        ("unit", &spec.unit),
        ("group", &spec.group),
    ] {
        if str_or_null(&read[key]) != want.as_deref() {
            body[key] = opt(want);
            fields.push(key.to_string());
        }
    }
    if code_of(&read["product"]) != spec.product.as_deref() {
        body["product"] = opt(&spec.product);
        fields.push("product".to_string());
    }
    if !rows_match(&read["defaults"], &desired.defaults) {
        body["defaults"] = json!(defaults);
        fields.push("defaults".to_string());
    }
    if let Some((patch, changed)) =
        custom_properties_patch(&read["custom_properties"], desired, properties)
    {
        body["custom_properties"] = patch;
        fields.extend(changed);
    }
    if !fields.is_empty() {
        plan.changes.push(Change::Update {
            kind: "feature",
            code: code.clone(),
            path: path.clone(),
            fields,
            body,
        });
    }
    Ok(())
}

fn rows_match(read: &Value, want: &[DesiredRow]) -> bool {
    let mut read_rows: Vec<Option<DesiredRow>> = read
        .as_array()
        .into_iter()
        .flatten()
        .map(read_row)
        .collect();
    read_rows.sort();
    let mut want_rows: Vec<Option<DesiredRow>> = want.iter().cloned().map(Some).collect();
    want_rows.sort();
    read_rows == want_rows
}

/// A row as read, `None` when it holds what the file can't say (dates, a policy).
fn read_row(row: &Value) -> Option<DesiredRow> {
    if !row["valid_from"].is_null() || !row["valid_until"].is_null() || !row["policy"].is_null() {
        return None;
    }
    let condition = row["condition"].as_object().map(|m| {
        let mut c: Vec<(String, Vec<String>)> = m
            .iter()
            .map(|(k, v)| {
                let mut values: Vec<String> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                values.sort();
                (k.clone(), values)
            })
            .collect();
        c.sort();
        c
    });
    // A server without `reach` holds only the defaults where held.
    let reach = match row["reach"].as_str() {
        Some("everyone") => Reach::Everyone,
        Some(_) => Reach::Held,
        None if row["owner"]["type"] == "feature_everyone" => Reach::Everyone,
        None => Reach::Held,
    };
    Some(DesiredRow {
        value: canonical(&row["value"]),
        effect: row["effect"].as_str()?.to_string(),
        level: row["level"].as_str()?.to_string(),
        resource_type: code_of(&row["resource_type"]).map(str::to_string),
        condition,
        reach,
    })
}

/// Writes the plan's changes in order: resource types, product families, products, metrics,
/// feature properties, features, then the archives of what the file no longer names.
pub async fn apply(client: &Client, plan: &Plan) -> anyhow::Result<()> {
    for change in &plan.changes {
        match change {
            Change::Create { path, body, .. } => {
                client.write(Method::POST, path, body).await?;
            }
            Change::Update { path, body, .. } => {
                client.write(Method::PATCH, path, body).await?;
            }
            Change::Archive { path, .. } => client.archive(path).await?,
        }
        println!("{change}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Resolved;

    const CATALOG: &str = r#"
[feature_properties.visibility]
name = "Visibility"
type = "single_select"
options = ["public", "unlisted"]
default = "public"

[feature_properties.tier]
name = "Tier"
type = "number"

[features.analytics]
name = "Analytics"
type = "boolean"
custom_properties = { visibility = "unlisted" }

[features.signals]
name = "Signals"
type = "boolean"
custom_properties = { tier = 2 }
"#;

    fn resolved(text: &str) -> Resolved {
        Catalog::parse(text).unwrap().resolve().unwrap()
    }

    fn patch(resolved: &Resolved, code: &str, held: Value) -> Option<(Value, Vec<String>)> {
        let desired = resolved.features.iter().find(|f| f.code == code).unwrap();
        custom_properties_patch(&held, desired, &resolved.properties)
    }

    fn visibility(resolved: &Resolved) -> &DesiredProperty {
        resolved
            .properties
            .iter()
            .find(|p| p.key == "visibility")
            .unwrap()
    }

    #[test]
    fn a_value_the_tenant_lacks_reads_as_its_default_and_other_keys_are_left_alone() {
        let r = resolved(CATALOG);
        assert_eq!(patch(&r, "signals", json!({"tier": 2.0})), None);
        assert_eq!(
            patch(
                &r,
                "signals",
                json!({"visibility": "public", "tier": 2, "owner": "billing"})
            ),
            None
        );
        assert_eq!(
            patch(&r, "analytics", json!({"visibility": "unlisted"})),
            None
        );
        assert_eq!(
            patch(&r, "analytics", json!({})),
            Some((
                json!({"visibility": "unlisted"}),
                vec!["custom_properties.visibility".to_string()]
            ))
        );
    }

    #[test]
    fn a_value_removed_from_the_file_goes_back_to_its_default_or_away() {
        let r =
            resolved(&CATALOG.replace("custom_properties = { visibility = \"unlisted\" }\n", ""));
        assert_eq!(
            patch(&r, "analytics", json!({"visibility": "unlisted"})),
            Some((
                json!({"visibility": "public"}),
                vec!["custom_properties.visibility".to_string()]
            ))
        );
        let r = resolved(&CATALOG.replace("custom_properties = { tier = 2 }\n", ""));
        assert_eq!(
            patch(&r, "signals", json!({"tier": 2})),
            Some((
                json!({"tier": null}),
                vec!["custom_properties.tier".to_string()]
            ))
        );
    }

    #[test]
    fn a_definition_is_patched_where_it_differs_its_type_and_archive_are_conflicts() {
        let r = resolved(CATALOG);
        let property = visibility(&r);
        let mut read = property.input();
        read["id"] = json!("cpd_1");
        read["archived"] = json!(false);
        let mut plan = Plan::default();
        feature_property(property, std::slice::from_ref(&read), &mut plan).unwrap();
        assert!(plan.is_empty(), "{plan}");

        read["name"] = json!("Listing");
        read["default_value"] = json!("unlisted");
        read["config"]["options"][1]["label"] = json!("Unlisted");
        read["type"] = json!("text");
        let mut plan = Plan::default();
        feature_property(property, std::slice::from_ref(&read), &mut plan).unwrap();
        let changes: Vec<String> = plan.changes.iter().map(ToString::to_string).collect();
        assert_eq!(
            changes,
            ["~ update feature property visibility: name, config, default_value"]
        );
        assert_eq!(
            plan.conflicts,
            [
                r#"feature property visibility: type is "text", the file says "single_select"; it is fixed once created"#
            ]
        );
        let Change::Update { path, body, .. } = &plan.changes[0] else {
            panic!("{plan}");
        };
        assert_eq!(path, "/api/v2/custom-property-definitions/cpd_1");
        assert_eq!(
            body,
            &json!({
                "name": "Visibility",
                "config": {"options": [{"value": "public"}, {"value": "unlisted"}]},
                "default_value": "public",
            })
        );

        read["archived"] = json!(true);
        let mut plan = Plan::default();
        feature_property(property, &[read], &mut plan).unwrap();
        assert_eq!(
            plan.conflicts,
            ["feature property visibility is archived: unarchive it first"]
        );
        assert!(plan.changes.is_empty());

        let mut plan = Plan::default();
        feature_property(property, &[], &mut plan).unwrap();
        let changes: Vec<String> = plan.changes.iter().map(ToString::to_string).collect();
        assert_eq!(changes, ["+ create feature property visibility"]);
    }

    const METRICS: &str = r#"
[resource_types.tenant]
name = "Tenant"
plural_name = "Tenants"
keys = ["tenant_id"]

[metrics.workflow_steps]
name = "Workflow steps"
aggregation = "sum"
aggregation_key = "steps"
filters = [
  { property = "environment", op = "in", values = ["production", "staging"] },
  { property = "kind", op = "not_equal", values = ["test"] },
]
attributed_to = "tenant"

[features.workflow_steps]
name = "Workflow steps"
type = "limit"
counted_by = "events"
metric = "workflow_steps"
applies_per = "tenant"
defaults = [{ limit = 100 }]
"#;

    /// The metric as the API reads it back once created from the file.
    fn held_metric(desired: &DesiredMetric) -> Value {
        let mut read = desired.input();
        read["id"] = json!("bm_1");
        read["archived"] = json!(false);
        read
    }

    fn metric_plan(desired: &DesiredMetric, read: &Value, outside: &[&Value]) -> Plan {
        let mut plan = Plan::default();
        metric(desired, read, outside, &mut plan);
        plan
    }

    #[test]
    fn a_metric_is_patched_where_it_differs_and_a_new_attribution_is_spelled_out() {
        let r = resolved(METRICS);
        let desired = &r.metrics[0];
        let mut read = held_metric(desired);
        read["filters"] = json!([
            {"property": "kind", "op": "not_equal", "values": ["test"]},
            {"property": "environment", "op": "in", "values": ["staging", "production"]},
        ]);
        let plan = metric_plan(desired, &read, &[]);
        assert!(plan.is_empty(), "filters compare as a set: {plan}");

        read["name"] = json!("Steps");
        read["attributed_to"] = json!({"type": "customer"});
        read["filters"] = json!([]);
        let plan = metric_plan(desired, &read, &[]);
        let changes: Vec<String> = plan.changes.iter().map(ToString::to_string).collect();
        assert_eq!(
            changes,
            ["~ update metric workflow_steps: name, filters, attributed_to (customer → tenant)"]
        );
        assert!(plan.conflicts.is_empty(), "{plan}");
        let Change::Update { path, body, .. } = &plan.changes[0] else {
            panic!("{plan}");
        };
        assert_eq!(path, "/api/v2/metrics/workflow_steps");
        assert_eq!(
            body["attributed_to"],
            json!({"type": "resource_type", "resource_type": "tenant"})
        );
        assert_eq!(body["filters"], desired.input()["filters"]);

        let mut read = held_metric(desired);
        read["attributed_to"] =
            json!({"type": "resource_type", "resource_type": "tenant", "property": "tenant_key"});
        let changes: Vec<String> = metric_plan(desired, &read, &[])
            .changes
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            changes,
            ["~ update metric workflow_steps: attributed_to (tenant by tenant_key → tenant)"]
        );
    }

    #[test]
    fn a_metric_s_fixed_fields_and_archive_are_conflicts_never_a_replacement() {
        let r = resolved(METRICS);
        let desired = &r.metrics[0];
        let mut read = held_metric(desired);
        read["event_code"] = json!("steps");
        read["aggregation"] = json!("max");
        read["aggregation_key"] = json!("step_count");
        let plan = metric_plan(desired, &read, &[]);
        assert!(plan.changes.is_empty(), "{plan}");
        assert_eq!(
            plan.conflicts,
            [
                r#"metric workflow_steps: event_code is "steps", the file says "workflow_steps"; it is fixed once created"#,
                r#"metric workflow_steps: aggregation is "max", the file says "sum"; it is fixed once created"#,
                r#"metric workflow_steps: aggregation_key is "step_count", the file says "steps"; it is fixed once created"#,
            ]
        );

        let mut read = held_metric(desired);
        read["archived"] = json!(true);
        assert_eq!(
            metric_plan(desired, &read, &[]).conflicts,
            ["metric workflow_steps is archived: unarchive it first"]
        );
    }

    #[test]
    fn a_new_attribution_waits_for_a_per_type_limit_outside_the_file_counting_the_metric() {
        let r = resolved(METRICS);
        let desired = &r.metrics[0];
        let mut read = held_metric(desired);
        read["attributed_to"] = json!({"type": "resource_type", "resource_type": "site"});
        let per_site = json!({"code": "legacy_steps", "type": {"type": "limit", "counted_by": "events",
                               "metric": "workflow_steps"}, "applies_per": {"code": "site"}});
        let per_customer = json!({"code": "steps_total", "type": {"type": "limit", "counted_by": "events",
                                   "metric": "workflow_steps"}});
        let plan = metric_plan(desired, &read, &[&per_site, &per_customer]);
        assert_eq!(
            plan.conflicts,
            [
                "metric workflow_steps: feature legacy_steps, not in the file, counts it per site: \
                 archive it before attributing the metric to tenant"
            ]
        );

        // Unchanged, the attribution is not checked against them.
        let plan = metric_plan(desired, &held_metric(desired), &[&per_site]);
        assert!(plan.is_empty(), "{plan}");
    }
}
