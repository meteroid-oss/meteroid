//! The catalog file: resource types, products, the metrics features count, and features with their
//! default rows and custom properties, as a tenant should hold them. Plans,
//! add-ons, overrides and the metrics only plans price are not described here.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// As the server keeps it.
const MAX_GROUP: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("the catalog doesn't parse: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(default)]
    pub conditions: BTreeMap<String, Condition>,
    #[serde(default)]
    pub resource_types: BTreeMap<String, ResourceType>,
    #[serde(default)]
    pub product_families: BTreeMap<String, ProductFamily>,
    #[serde(default)]
    pub products: BTreeMap<String, Product>,
    #[serde(default)]
    pub features: BTreeMap<String, Feature>,
    /// The metrics features count, by code; one no feature counts belongs to the product.
    #[serde(default)]
    pub metrics: BTreeMap<String, Metric>,
    /// The custom properties defined on the tenant's features, by key.
    #[serde(default)]
    pub feature_properties: BTreeMap<String, FeatureProperty>,
    /// Defaults every matching feature gets, where its level can read the condition.
    #[serde(default)]
    pub defaults: Vec<DefaultTemplate>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct DefaultTemplate {
    /// The features of this kind that have a product.
    pub kind: FeatureKind,
    /// Only these products' features; every product's when left out.
    pub products: Option<Vec<String>>,
    #[serde(default)]
    pub except: Vec<String>,
    pub value: Option<String>,
    pub limit: Option<u64>,
    pub number: Option<String>,
    pub reach: Option<Reach>,
    pub when: Option<String>,
    pub condition: Option<Condition>,
}

impl DefaultTemplate {
    fn row(&self) -> Row {
        Row {
            value: self.value.clone(),
            limit: self.limit,
            number: self.number.clone(),
            effect: None,
            reach: self.reach,
            level: None,
            when: self.when.clone(),
            condition: self.condition.clone(),
        }
    }

    fn applies_to(&self, code: &str, feature: &Feature) -> bool {
        feature.kind == self.kind
            && !self.except.iter().any(|e| e == code)
            && feature.product.as_ref().is_some_and(|p| {
                self.products
                    .as_ref()
                    .is_none_or(|ps| ps.iter().any(|x| x == p))
            })
    }
}

/// `{"tenant.environment": ["sandbox", "qa"]}`: every attribute holds one of its values.
pub type Condition = BTreeMap<String, Vec<String>>;

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ResourceType {
    pub name: String,
    pub plural_name: String,
    pub keys: Vec<String>,
    #[serde(default)]
    pub attributes: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ProductFamily {
    pub name: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Product {
    pub name: String,
    pub description: Option<String>,
    /// A family of `[product_families]`; the tenant's default family when left out.
    pub family: Option<String>,
    /// Rows every boolean feature of the product gets, where its level can hold them.
    #[serde(default)]
    pub defaults: Vec<Row>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FeatureKind {
    Boolean,
    Limit,
    Number,
}

/// Who a default row reaches: where its product is held, or every customer.
#[derive(Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    #[default]
    Held,
    Everyone,
}

impl Reach {
    pub fn as_str(self) -> &'static str {
        match self {
            Reach::Held => "held",
            Reach::Everyone => "everyone",
        }
    }
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CountedBy {
    App,
    Events,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub name: String,
    pub description: Option<String>,
    pub product: Option<String>,
    #[serde(rename = "type")]
    pub kind: FeatureKind,
    pub counted_by: Option<CountedBy>,
    pub metric: Option<String>,
    pub unit: Option<String>,
    pub applies_per: Option<String>,
    /// Features of one product sharing a group are listed together, as one row.
    pub group: Option<String>,
    #[serde(default)]
    pub defaults: Vec<Row>,
    /// Values of `[feature_properties]`; a property left out holds its default.
    #[serde(default)]
    pub custom_properties: BTreeMap<String, toml::Value>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Aggregation {
    Count,
    Latest,
    Max,
    Min,
    Mean,
    Sum,
    CountDistinct,
}

impl Aggregation {
    pub fn as_str(self) -> &'static str {
        match self {
            Aggregation::Count => "count",
            Aggregation::Latest => "latest",
            Aggregation::Max => "max",
            Aggregation::Min => "min",
            Aggregation::Mean => "mean",
            Aggregation::Sum => "sum",
            Aggregation::CountDistinct => "count_distinct",
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Equal,
    NotEqual,
    In,
    NotIn,
}

/// Only the events whose `property` matches count; filters are ANDed.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MetricFilter {
    pub property: String,
    pub op: FilterOp,
    pub values: Vec<String>,
}

/// `"customer"`, a resource type's code, or `{ resource_type = "tenant", property = "tenant_id" }`.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(untagged)]
pub enum Attribution {
    Code(String),
    ResourceType(ResourceAttribution),
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResourceAttribution {
    pub resource_type: String,
    /// The event property holding the resource's key; the type's keys when left out.
    pub property: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Metric {
    pub name: String,
    pub description: Option<String>,
    /// The code its usage events carry; the metric's code when left out.
    pub event_code: Option<String>,
    pub aggregation: Aggregation,
    /// The event property aggregated, for all but a count.
    pub aggregation_key: Option<String>,
    #[serde(default)]
    pub filters: Vec<MetricFilter>,
    /// Whose subscriptions bill its events; the customer's when left out.
    pub attributed_to: Option<Attribution>,
}

/// Whose subscriptions bill a metric's events, as the API reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attributed {
    Customer,
    ResourceType {
        code: String,
        property: Option<String>,
    },
}

impl Attributed {
    pub fn input(&self) -> Value {
        match self {
            Attributed::Customer => json!({"type": "customer"}),
            Attributed::ResourceType { code, property } => {
                let mut attribution = json!({"type": "resource_type", "resource_type": code});
                if let Some(property) = property {
                    attribution["property"] = json!(property);
                }
                attribution
            }
        }
    }

    pub fn is_to(&self, resource_type: &str) -> bool {
        matches!(self, Attributed::ResourceType { code, .. } if code == resource_type)
    }
}

impl fmt::Display for Attributed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Attributed::Customer => write!(f, "customer"),
            Attributed::ResourceType {
                code,
                property: None,
            } => write!(f, "{code}"),
            Attributed::ResourceType {
                code,
                property: Some(property),
            } => write!(f, "{code} by {property}"),
        }
    }
}

/// A metric as the tenant should hold it.
#[derive(Debug, Clone)]
pub struct DesiredMetric {
    pub code: String,
    pub spec: Metric,
    pub event_code: String,
    pub attributed_to: Attributed,
}

impl DesiredMetric {
    pub fn input(&self) -> Value {
        let mut body = json!({
            "code": self.code,
            "event_code": self.event_code,
            "name": self.spec.name,
            "aggregation": self.spec.aggregation.as_str(),
            "attributed_to": self.attributed_to.input(),
        });
        if let Some(description) = &self.spec.description {
            body["description"] = json!(description);
        }
        if let Some(key) = &self.spec.aggregation_key {
            body["aggregation_key"] = json!(key);
        }
        if !self.spec.filters.is_empty() {
            body["filters"] = json!(self.spec.filters);
        }
        body
    }
}

/// What a property's value is, as API v2 names it.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Text,
    Number,
    Boolean,
    Date,
    Datetime,
    SingleSelect,
    MultiSelect,
    Json,
    Url,
    Email,
}

impl PropertyType {
    pub fn as_str(self) -> &'static str {
        match self {
            PropertyType::Text => "text",
            PropertyType::Number => "number",
            PropertyType::Boolean => "boolean",
            PropertyType::Date => "date",
            PropertyType::Datetime => "datetime",
            PropertyType::SingleSelect => "single_select",
            PropertyType::MultiSelect => "multi_select",
            PropertyType::Json => "json",
            PropertyType::Url => "url",
            PropertyType::Email => "email",
        }
    }

    fn is_select(self) -> bool {
        matches!(self, PropertyType::SingleSelect | PropertyType::MultiSelect)
    }
}

/// A select's choice: `"unlisted"`, or `{ value = "unlisted", label = "Unlisted" }`.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum PropertyOption {
    Value(String),
    Labelled(LabelledOption),
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LabelledOption {
    pub value: String,
    pub label: Option<String>,
}

impl PropertyOption {
    pub fn value(&self) -> &str {
        match self {
            PropertyOption::Value(value) => value,
            PropertyOption::Labelled(option) => &option.value,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            PropertyOption::Value(_) => None,
            PropertyOption::Labelled(option) => option.label.as_deref(),
        }
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct FeatureProperty {
    pub name: String,
    pub description: Option<String>,
    #[serde(rename = "type")]
    pub kind: PropertyType,
    /// A select's choices.
    #[serde(default)]
    pub options: Vec<PropertyOption>,
    /// A number's bounds, inclusive.
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// A text's longest, in characters.
    pub max_length: Option<u32>,
    #[serde(default)]
    pub required: bool,
    /// What a feature that names no value holds.
    pub default: Option<toml::Value>,
}

/// A feature property as the tenant should define it, its default as the API holds it.
#[derive(Debug, Clone)]
pub struct DesiredProperty {
    pub key: String,
    pub spec: FeatureProperty,
    pub default: Option<Value>,
}

impl DesiredProperty {
    pub fn config(&self) -> Value {
        let mut config = json!({});
        if self.spec.kind.is_select() {
            let options: Vec<Value> = self
                .spec
                .options
                .iter()
                .map(|option| {
                    let mut o = json!({"value": option.value()});
                    if let Some(label) = option.label() {
                        o["label"] = json!(label);
                    }
                    o
                })
                .collect();
            config["options"] = json!(options);
        }
        if let Some(min) = self.spec.min {
            config["min"] = json!(min);
        }
        if let Some(max) = self.spec.max {
            config["max"] = json!(max);
        }
        if let Some(max_length) = self.spec.max_length {
            config["max_length"] = json!(max_length);
        }
        config
    }

    pub fn input(&self) -> Value {
        let mut body = json!({
            "entity_type": "feature",
            "key": self.key,
            "name": self.spec.name,
            "type": self.spec.kind.as_str(),
            "config": self.config(),
            "required": self.spec.required,
        });
        if let Some(description) = &self.spec.description {
            body["description"] = json!(description);
        }
        if let Some(default) = &self.default {
            body["default_value"] = default.clone();
        }
        body
    }

    /// Two values compare as the API holds them: a number by its value, a multi-select as a set.
    pub fn same(&self, a: &Value, b: &Value) -> bool {
        match self.spec.kind {
            PropertyType::Number => match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) => a == b,
                _ => a == b,
            },
            PropertyType::MultiSelect => {
                let set = |v: &Value| {
                    v.as_array()
                        .map(|items| items.iter().map(canonical).collect::<BTreeSet<_>>())
                };
                match (set(a), set(b)) {
                    (Some(a), Some(b)) => a == b,
                    _ => a == b,
                }
            }
            _ => a == b,
        }
    }
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// `on`, `off` or `unlimited`; else one of `limit`, `number`.
    pub value: Option<String>,
    pub limit: Option<u64>,
    pub number: Option<String>,
    pub effect: Option<String>,
    /// A default's: `everyone` reaches customers that don't hold its product too; `held` when
    /// left out. Where both reach, the held row wins.
    pub reach: Option<Reach>,
    /// `customer`: across all the customer's resources, on a feature applying per resource.
    pub level: Option<String>,
    /// A named condition of `[conditions]`.
    pub when: Option<String>,
    pub condition: Option<Condition>,
}

/// A default row as the API reads it back, so a read and the catalog compare as equal.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DesiredRow {
    pub value: String,
    pub effect: String,
    pub level: String,
    pub resource_type: Option<String>,
    pub condition: Option<Vec<(String, Vec<String>)>>,
    pub reach: Reach,
}

impl DesiredRow {
    pub fn input(&self, feature: &str) -> Value {
        let mut row = json!({
            "feature": feature,
            "value": serde_json::from_str::<Value>(&self.value).expect("a value is JSON"),
            "effect": self.effect,
            "level": self.level,
        });
        if let Some(resource_type) = &self.resource_type {
            row["resource_type"] = json!(resource_type);
        }
        if let Some(condition) = &self.condition {
            row["condition"] = condition
                .iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect::<serde_json::Map<_, _>>()
                .into();
        }
        row["reach"] = json!(self.reach.as_str());
        row
    }
}

/// A feature as the tenant should hold it, its rows resolved.
#[derive(Debug, Clone)]
pub struct DesiredFeature {
    pub code: String,
    pub spec: Feature,
    pub defaults: Vec<DesiredRow>,
    /// The values the file gives, as the API holds them.
    pub custom_properties: BTreeMap<String, Value>,
}

impl DesiredFeature {
    pub fn type_input(&self) -> Value {
        match self.spec.kind {
            FeatureKind::Boolean => json!({"type": "boolean"}),
            FeatureKind::Number => json!({"type": "value", "value_type": "number"}),
            FeatureKind::Limit => {
                let mut t = json!({"type": "limit", "counted_by": match self.spec.counted_by {
                    Some(CountedBy::Events) => "events",
                    _ => "app",
                }});
                if let Some(metric) = &self.spec.metric {
                    t["metric"] = json!(metric);
                }
                t
            }
        }
    }
}

/// A row a feature can't hold yet: its condition reads a resource the feature isn't per.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRow {
    pub feature: String,
    /// `product <code>`, `rule <n>` or `feature`.
    pub source: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct Resolved {
    pub features: Vec<DesiredFeature>,
    pub metrics: Vec<DesiredMetric>,
    pub properties: Vec<DesiredProperty>,
    pub skipped: Vec<SkippedRow>,
}

impl Catalog {
    pub fn parse(text: &str) -> Result<Self, CatalogError> {
        let catalog: Catalog = toml::from_str(text)?;
        catalog.resolve()?;
        Ok(catalog)
    }

    /// Every feature with its default rows: the product's rows it can hold, then its own.
    pub fn resolve(&self) -> Result<Resolved, CatalogError> {
        let mut errors = Vec::new();
        let mut features = Vec::new();
        let mut skipped = Vec::new();

        for (code, resource_type) in &self.resource_types {
            if resource_type.keys.is_empty() {
                errors.push(format!("resource type {code}: no keys"));
            }
        }
        let mut properties = Vec::new();
        for (key, spec) in &self.feature_properties {
            match property(key, spec) {
                Ok(property) => properties.push(property),
                Err(e) => errors.push(format!("feature property {key}: {e}")),
            }
        }
        let mut metrics = BTreeMap::new();
        for (code, spec) in &self.metrics {
            match self.metric(code, spec) {
                Ok(metric) => {
                    metrics.insert(code.clone(), metric);
                }
                Err(e) => errors.push(format!("metric {code}: {e}")),
            }
            let counted = self.features.values().any(|f| {
                f.counted_by == Some(CountedBy::Events)
                    && f.metric.as_deref() == Some(code.as_str())
            });
            if !counted {
                errors.push(format!(
                    "metric {code}: no feature counts it; a metric plans only price stays in the product"
                ));
            }
        }
        for (code, product) in &self.products {
            if let Some(family) = &product.family
                && !self.product_families.contains_key(family)
            {
                errors.push(format!("product {code}: unknown family {family}"));
            }
        }
        for (code, feature) in &self.features {
            if let Some(product) = &feature.product
                && !self.products.contains_key(product)
            {
                errors.push(format!("feature {code}: unknown product {product}"));
            }
            if let Some(rt) = &feature.applies_per
                && !self.resource_types.contains_key(rt)
            {
                errors.push(format!("feature {code}: unknown resource type {rt}"));
            }
            if feature
                .group
                .as_ref()
                .is_some_and(|g| g.trim().is_empty() || g.chars().count() > MAX_GROUP)
            {
                errors.push(format!(
                    "feature {code}: a group has 1 to {MAX_GROUP} characters"
                ));
            }
            if feature.kind == FeatureKind::Limit && feature.counted_by.is_none() {
                errors.push(format!("feature {code}: a limit needs counted_by"));
            }
            if feature.kind != FeatureKind::Limit
                && (feature.counted_by.is_some() || feature.metric.is_some())
            {
                errors.push(format!(
                    "feature {code}: counted_by and metric are a limit's"
                ));
            }
            match (feature.counted_by, &feature.metric) {
                (Some(CountedBy::Events), None) => errors.push(format!(
                    "feature {code}: counted by events names its metric"
                )),
                (Some(CountedBy::App), Some(_)) => errors.push(format!(
                    "feature {code}: a limit counted by the app has no metric"
                )),
                _ => {}
            }
            // The server refuses a per-type limit on events its metric bills to someone else.
            if let (Some(metric), Some(rt)) = (&feature.metric, &feature.applies_per)
                && let Some(declared) = metrics.get(metric)
                && !declared.attributed_to.is_to(rt)
            {
                errors.push(format!(
                    "feature {code} applies per {rt}, so its metric {metric} is attributed_to {rt}"
                ));
            }

            let mut defaults = Vec::new();
            let product = feature
                .product
                .as_ref()
                .and_then(|p| self.products.get(p).map(|spec| (p, spec)));
            if let Some((product_code, product)) = product {
                for row in &product.defaults {
                    if feature.kind != FeatureKind::Boolean {
                        continue;
                    }
                    match self.row(code, feature, row) {
                        Ok(row) => defaults.push(row),
                        Err(RowError::Level(reason)) => skipped.push(SkippedRow {
                            feature: code.clone(),
                            source: format!("product {product_code}"),
                            reason,
                        }),
                        Err(RowError::Invalid(e)) => {
                            errors.push(format!("product {product_code}, feature {code}: {e}"))
                        }
                    }
                }
            }
            for row in &feature.defaults {
                match self.row(code, feature, row) {
                    Ok(row) => defaults.push(row),
                    Err(RowError::Level(e) | RowError::Invalid(e)) => {
                        errors.push(format!("feature {code}: {e}"))
                    }
                }
            }

            let templates = self
                .defaults
                .iter()
                .enumerate()
                .filter(|(_, t)| t.applies_to(code, feature))
                .map(|(i, t)| (format!("defaults {}", i + 1), t.row()));
            for (source, row) in templates {
                match self.row(code, feature, &row) {
                    Ok(row) => defaults.push(row),
                    Err(RowError::Level(reason)) => skipped.push(SkippedRow {
                        feature: code.clone(),
                        source,
                        reason,
                    }),
                    Err(RowError::Invalid(e)) => {
                        errors.push(format!("{source}, feature {code}: {e}"))
                    }
                }
            }

            defaults.sort();
            let mut keys = BTreeSet::new();
            if !defaults
                .iter()
                .all(|r| keys.insert((&r.level, &r.resource_type, &r.condition, r.reach)))
            {
                errors.push(format!("feature {code}: two default rows of one key"));
            }

            let mut custom_properties = BTreeMap::new();
            for (key, raw) in &feature.custom_properties {
                let Some(spec) = self.feature_properties.get(key) else {
                    errors.push(format!("feature {code}: unknown feature property {key}"));
                    continue;
                };
                match property_value(spec, raw) {
                    Ok(value) => {
                        custom_properties.insert(key.clone(), value);
                    }
                    Err(e) => errors.push(format!("feature {code}: {key}: {e}")),
                }
            }
            for (key, spec) in &self.feature_properties {
                if spec.required
                    && spec.default.is_none()
                    && !feature.custom_properties.contains_key(key)
                {
                    errors.push(format!(
                        "feature {code}: feature property {key} is required and has no default"
                    ));
                }
            }
            features.push(DesiredFeature {
                code: code.clone(),
                spec: feature.clone(),
                defaults,
                custom_properties,
            });
        }

        if errors.is_empty() {
            Ok(Resolved {
                features,
                metrics: metrics.into_values().collect(),
                properties,
                skipped,
            })
        } else {
            Err(CatalogError::Invalid(errors.join("\n")))
        }
    }

    fn metric(&self, code: &str, spec: &Metric) -> Result<DesiredMetric, String> {
        let spaced = |s: &str| s.trim().is_empty() || s.trim() != s;
        if spec.name.trim().is_empty() {
            return Err("a metric has a name".into());
        }
        if spec.event_code.as_deref().is_some_and(spaced) {
            return Err("an event_code is not blank and has no surrounding spaces".into());
        }
        match (spec.aggregation, spec.aggregation_key.as_deref()) {
            (Aggregation::Count, Some(_)) => {
                return Err("a count reads no aggregation_key".into());
            }
            (Aggregation::Count, None) => {}
            (aggregation, None) => {
                return Err(format!(
                    "a {} names the aggregation_key it reads",
                    aggregation.as_str()
                ));
            }
            (_, Some(key)) if spaced(key) => {
                return Err("an aggregation_key is not blank and has no surrounding spaces".into());
            }
            _ => {}
        }
        for filter in &spec.filters {
            if spaced(filter.property.as_str()) {
                return Err(
                    "a filter's property is not blank and has no surrounding spaces".into(),
                );
            }
            if filter.values.is_empty() {
                return Err(format!("filter on {}: no values", filter.property));
            }
        }
        let (rt, property) = match &spec.attributed_to {
            None => (None, None),
            Some(Attribution::Code(code)) if code == "customer" => (None, None),
            Some(Attribution::Code(code)) => (Some(code), None),
            Some(Attribution::ResourceType(a)) => (Some(&a.resource_type), a.property.as_ref()),
        };
        let attributed_to = match rt {
            None => Attributed::Customer,
            Some(rt) => {
                if !self.resource_types.contains_key(rt) {
                    return Err(format!("attributed_to: unknown resource type {rt}"));
                }
                if property.is_some_and(|p| spaced(p.as_str())) {
                    return Err(
                        "attributed_to: a property is not blank and has no surrounding spaces"
                            .into(),
                    );
                }
                Attributed::ResourceType {
                    code: rt.clone(),
                    property: property.cloned(),
                }
            }
        };
        Ok(DesiredMetric {
            code: code.to_string(),
            spec: spec.clone(),
            event_code: spec.event_code.clone().unwrap_or_else(|| code.to_string()),
            attributed_to,
        })
    }

    fn row(&self, code: &str, feature: &Feature, row: &Row) -> Result<DesiredRow, RowError> {
        let value = value(feature.kind, row).map_err(RowError::Invalid)?;
        let condition = match (&row.when, &row.condition) {
            (Some(_), Some(_)) => {
                return Err(RowError::Invalid("both when and condition".into()));
            }
            (Some(name), None) => Some(
                self.conditions
                    .get(name)
                    .cloned()
                    .ok_or_else(|| RowError::Invalid(format!("unknown condition {name}")))?,
            ),
            (None, condition) => condition.clone(),
        };
        let (level, resource_type) = match (row.level.as_deref(), &feature.applies_per) {
            (Some("customer"), Some(_)) if feature.kind == FeatureKind::Boolean => {
                return Err(RowError::Invalid(
                    "level customer: an on/off feature takes no level".into(),
                ));
            }
            (Some("customer") | None, None) | (Some("customer"), Some(_)) => {
                ("customer".to_string(), None)
            }
            (None, Some(rt)) => ("resource_type".to_string(), Some(rt.clone())),
            (Some(other), _) => {
                return Err(RowError::Invalid(format!("level {other}: only customer")));
            }
        };
        let condition = match condition {
            Some(condition) => Some(self.condition(code, &resource_type, condition)?),
            None => None,
        };
        let effect = row.effect.clone().unwrap_or_else(|| "set".into());
        if effect != "set" {
            return Err(RowError::Invalid(format!(
                "effect {effect}: a default row takes set"
            )));
        }
        Ok(DesiredRow {
            value,
            effect,
            level,
            resource_type,
            condition,
            reach: row.reach.unwrap_or_default(),
        })
    }

    fn condition(
        &self,
        code: &str,
        level: &Option<String>,
        condition: Condition,
    ) -> Result<Vec<(String, Vec<String>)>, RowError> {
        let mut out = Vec::new();
        for (attribute, mut values) in condition {
            let Some((rt, name)) = attribute.split_once('.') else {
                return Err(RowError::Invalid(format!(
                    "condition {attribute}: type.attribute"
                )));
            };
            let declared = self
                .resource_types
                .get(rt)
                .and_then(|t| t.attributes.get(name))
                .ok_or_else(|| RowError::Invalid(format!("condition {attribute}: undeclared")))?;
            if let Some(v) = values.iter().find(|v| !declared.contains(v)) {
                return Err(RowError::Invalid(format!(
                    "condition {attribute}: {v} undeclared"
                )));
            }
            if level.as_deref() != Some(rt) {
                return Err(RowError::Level(format!(
                    "{code} doesn't apply per {rt}, so a row can't read {attribute}"
                )));
            }
            values.sort();
            values.dedup();
            out.push((attribute, values));
        }
        Ok(out)
    }
}

enum RowError {
    /// The row reads a resource its level doesn't have.
    Level(String),
    Invalid(String),
}

fn value(kind: FeatureKind, row: &Row) -> Result<String, String> {
    let given = [
        row.value.is_some(),
        row.limit.is_some(),
        row.number.is_some(),
    ]
    .iter()
    .filter(|g| **g)
    .count();
    if given != 1 {
        return Err("a row takes one of value, limit, number".into());
    }
    let v = match (kind, row.value.as_deref(), row.limit, &row.number) {
        (FeatureKind::Boolean, Some(v @ ("on" | "off")), _, _) => json!({"type": v}),
        (FeatureKind::Limit, Some(v @ ("unlimited" | "off")), _, _) => json!({"type": v}),
        (FeatureKind::Limit, None, Some(n), _) => json!({"type": "limit", "limit": n.to_string()}),
        (FeatureKind::Number, None, None, Some(n)) => {
            json!({"type": "number", "number": normalize_decimal(n)})
        }
        _ => return Err(format!("a value not of a {kind:?} feature")),
    };
    Ok(canonical(&v))
}

const PROPERTY_KEY_MAX: usize = 128;

fn property(key: &str, spec: &FeatureProperty) -> Result<DesiredProperty, String> {
    if key.is_empty()
        || key.len() > PROPERTY_KEY_MAX
        || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "a key is 1 to {PROPERTY_KEY_MAX} letters, digits and underscores"
        ));
    }
    let kind = spec.kind.as_str();
    if spec.kind.is_select() {
        if spec.options.is_empty() {
            return Err(format!("a {kind} needs options"));
        }
        let mut values = BTreeSet::new();
        for option in &spec.options {
            if option.value().trim().is_empty() {
                return Err("an option's value is blank".into());
            }
            if !values.insert(option.value()) {
                return Err(format!("option {} twice", option.value()));
            }
        }
    } else if !spec.options.is_empty() {
        return Err("options are a select's".into());
    }
    if spec.kind != PropertyType::Number && (spec.min.is_some() || spec.max.is_some()) {
        return Err("min and max are a number's".into());
    }
    if let (Some(min), Some(max)) = (spec.min, spec.max)
        && min > max
    {
        return Err(format!("min {min} above max {max}"));
    }
    if spec.kind != PropertyType::Text && spec.max_length.is_some() {
        return Err("max_length is a text's".into());
    }
    let default = spec
        .default
        .as_ref()
        .map(|raw| property_value(spec, raw).map_err(|e| format!("default: {e}")))
        .transpose()?;
    Ok(DesiredProperty {
        key: key.to_string(),
        spec: spec.clone(),
        default,
    })
}

/// A value checked as the API checks it, and normalized as it stores it.
fn property_value(spec: &FeatureProperty, raw: &toml::Value) -> Result<Value, String> {
    let value = json_of(raw)?;
    let kind = spec.kind.as_str();
    let not = || format!("{value} is not a {kind}");
    let option = |s: &str| {
        if spec.options.iter().any(|o| o.value() == s) {
            Ok(())
        } else {
            Err(format!("{s} is not an option"))
        }
    };
    match spec.kind {
        PropertyType::Text => {
            let s = value.as_str().ok_or_else(not)?;
            if let Some(max) = spec.max_length
                && s.chars().count() > max as usize
            {
                return Err(format!("longer than {max} characters"));
            }
        }
        PropertyType::Url => {
            let s = value.as_str().ok_or_else(not)?;
            let web = url::Url::parse(s)
                .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host());
            if !web {
                return Err(not());
            }
        }
        PropertyType::Email => {
            let s = value.as_str().ok_or_else(not)?;
            if !validator::ValidateEmail::validate_email(&s) {
                return Err(not());
            }
        }
        PropertyType::Number => {
            let n = value.as_f64().ok_or_else(not)?;
            if spec.min.is_some_and(|min| n < min) || spec.max.is_some_and(|max| n > max) {
                return Err(format!("{n} is out of its bounds"));
            }
        }
        PropertyType::Boolean => {
            value.as_bool().ok_or_else(not)?;
        }
        PropertyType::Date => {
            let s = value.as_str().ok_or_else(not)?;
            let date = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| not())?;
            return Ok(json!(date.format("%Y-%m-%d").to_string()));
        }
        // Offset-less, it is UTC; the API holds it in UTC, to the second.
        PropertyType::Datetime => {
            let s = value.as_str().ok_or_else(not)?;
            let at = chrono::DateTime::parse_from_rfc3339(s)
                .map(|at| at.with_timezone(&chrono::Utc))
                .ok()
                .or_else(|| {
                    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"]
                        .iter()
                        .find_map(|f| {
                            chrono::NaiveDateTime::parse_from_str(s, f)
                                .ok()
                                .map(|naive| naive.and_utc())
                        })
                })
                .ok_or_else(not)?;
            return Ok(json!(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
        }
        PropertyType::SingleSelect => option(value.as_str().ok_or_else(not)?)?,
        PropertyType::MultiSelect => {
            for item in value.as_array().ok_or_else(not)? {
                option(item.as_str().ok_or_else(not)?)?;
            }
        }
        PropertyType::Json => {}
    }
    Ok(value)
}

/// A TOML value as JSON; a TOML date or datetime as the string it is written as.
fn json_of(raw: &toml::Value) -> Result<Value, String> {
    Ok(match raw {
        toml::Value::String(s) => json!(s),
        toml::Value::Integer(n) => json!(n),
        toml::Value::Float(x) => serde_json::Number::from_f64(*x)
            .map(Value::Number)
            .ok_or_else(|| format!("{x} is not a JSON number"))?,
        toml::Value::Boolean(b) => json!(b),
        toml::Value::Datetime(at) => json!(at.to_string()),
        toml::Value::Array(items) => {
            Value::Array(items.iter().map(json_of).collect::<Result<_, _>>()?)
        }
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(k, v)| Ok((k.clone(), json_of(v)?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}

/// JSON with every object's keys sorted, so two reads of one value compare as equal.
pub fn canonical(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                Value::Object(
                    keys.into_iter()
                        .map(|k| (k.clone(), sorted(&map[k])))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(value).to_string()
}

/// `"1000.0"` → `"1000"`, as the API reads decimals.
pub fn normalize_decimal(raw: &str) -> String {
    let raw = raw.trim();
    if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = r#"
[conditions]
trial = { "tenant.environment" = ["sandbox", "qa"] }

[resource_types.tenant]
name = "Tenant"
plural_name = "Tenants"
keys = ["tenant_id"]
attributes = { environment = ["production", "sandbox", "qa"] }

[products.intel]
name = "Intelligence"
defaults = [{ value = "on", when = "trial" }]

[features.analytics]
name = "Analytics"
product = "intel"
type = "boolean"
applies_per = "tenant"

[features.signals]
name = "Signals"
product = "intel"
type = "boolean"

[features.seats]
name = "Seats"
product = "intel"
type = "limit"
counted_by = "app"
defaults = [{ limit = 3 }]
"#;

    fn feature<'a>(resolved: &'a Resolved, code: &str) -> &'a DesiredFeature {
        resolved.features.iter().find(|f| f.code == code).unwrap()
    }

    #[test]
    fn a_product_row_lands_on_the_features_that_apply_per_its_resource() {
        let resolved = Catalog::parse(CATALOG).unwrap().resolve().unwrap();
        assert_eq!(
            feature(&resolved, "analytics").defaults,
            [DesiredRow {
                value: r#"{"type":"on"}"#.into(),
                effect: "set".into(),
                level: "resource_type".into(),
                resource_type: Some("tenant".into()),
                condition: Some(vec![(
                    "tenant.environment".into(),
                    vec!["qa".into(), "sandbox".into()]
                )]),
                reach: Reach::Held,
            }]
        );
        assert!(feature(&resolved, "signals").defaults.is_empty());
        assert_eq!(
            resolved.skipped,
            [SkippedRow {
                feature: "signals".into(),
                source: "product intel".into(),
                reason: "signals doesn't apply per tenant, so a row can't read tenant.environment"
                    .into(),
            }]
        );
        assert_eq!(
            feature(&resolved, "seats").defaults[0].value,
            r#"{"limit":"3","type":"limit"}"#
        );
    }

    #[test]
    fn a_feature_row_off_its_level_is_refused() {
        let text = CATALOG.replace(
            "type = \"boolean\"\n\n[features.seats]",
            "type = \"boolean\"\ndefaults = [{ value = \"on\", when = \"trial\" }]\n\n[features.seats]",
        );
        let err = Catalog::parse(&text).unwrap_err().to_string();
        assert!(err.contains("feature signals"), "{err}");
    }

    #[test]
    fn an_on_off_row_across_all_resources_is_refused() {
        let text = CATALOG.replace(
            "type = \"boolean\"\n\n[features.seats]",
            "type = \"boolean\"\napplies_per = \"tenant\"\ndefaults = [{ value = \"on\", level = \"customer\" }]\n\n[features.seats]",
        );
        let err = Catalog::parse(&text).unwrap_err().to_string();
        assert!(err.contains("takes no level"), "{err}");
    }

    #[test]
    fn undeclared_condition_values_and_wrong_values_are_refused() {
        let text = CATALOG.replace("[\"sandbox\", \"qa\"]", "[\"sandbox\", \"demo\"]");
        assert!(
            Catalog::parse(&text)
                .unwrap_err()
                .to_string()
                .contains("demo undeclared")
        );
        let text = CATALOG.replace("{ limit = 3 }", "{ value = \"on\" }");
        assert!(Catalog::parse(&text).is_err());
    }

    const TEMPLATES: &str = r#"
[conditions]
exploration = { "tenant.environment" = ["sandbox"] }

[resource_types.tenant]
name = "Tenant"
plural_name = "Tenants"
keys = ["tenant_id"]
attributes = { environment = ["production", "sandbox", "qa"] }

[products.intel]
name = "Intelligence"

[[defaults]]
kind = "boolean"
except = ["priority"]
value = "on"
reach = "everyone"
when = "exploration"

[features.analytics]
name = "Analytics"
product = "intel"
type = "boolean"
applies_per = "tenant"
defaults = [{ value = "on" }]

[features.priority]
name = "Priority"
product = "intel"
type = "boolean"
applies_per = "tenant"

[features.sso]
name = "SSO"
product = "intel"
type = "boolean"
"#;

    #[test]
    fn template_defaults_land_where_their_level_reads_the_condition() {
        let resolved = Catalog::parse(TEMPLATES).unwrap().resolve().unwrap();
        let rows = |code: &str| -> Vec<(Reach, bool)> {
            feature(&resolved, code)
                .defaults
                .iter()
                .map(|r| (r.reach, r.condition.is_some()))
                .collect()
        };
        assert_eq!(
            rows("analytics"),
            [(Reach::Held, false), (Reach::Everyone, true)]
        );
        assert!(rows("priority").is_empty(), "left out by the template");
        assert_eq!(
            resolved.skipped,
            [SkippedRow {
                feature: "sso".into(),
                source: "defaults 1".into(),
                reason: "sso doesn't apply per tenant, so a row can't read tenant.environment"
                    .into(),
            }]
        );
    }

    #[test]
    fn a_group_is_kept_and_a_blank_one_refused() {
        let text = CATALOG.replace(
            "[features.seats]\nname = \"Seats\"",
            "[features.seats]\nname = \"Seats\"\ngroup = \"Team limits\"",
        );
        let resolved = Catalog::parse(&text).unwrap().resolve().unwrap();
        assert_eq!(
            feature(&resolved, "seats").spec.group.as_deref(),
            Some("Team limits")
        );
        let blank = text.replace("\"Team limits\"", "\" \"");
        assert!(
            Catalog::parse(&blank)
                .unwrap_err()
                .to_string()
                .contains("a group has 1 to 64 characters")
        );
    }

    #[test]
    fn a_default_takes_set_only() {
        let text = CATALOG.replace(
            "defaults = [{ limit = 3 }]",
            "defaults = [{ limit = 3, effect = \"cap_at\" }]",
        );
        assert!(
            Catalog::parse(&text)
                .unwrap_err()
                .to_string()
                .contains("effect cap_at")
        );
    }

    #[test]
    fn a_default_reaches_everyone_or_where_held() {
        let text = CATALOG.replace(
            "defaults = [{ limit = 3 }]",
            "defaults = [{ limit = 1, reach = \"everyone\" }, { limit = 3 }]",
        );
        let resolved = Catalog::parse(&text).unwrap().resolve().unwrap();
        let seats = &feature(&resolved, "seats").defaults;
        let reaches: Vec<(Reach, &str)> =
            seats.iter().map(|r| (r.reach, r.value.as_str())).collect();
        assert_eq!(
            reaches,
            [
                (Reach::Everyone, r#"{"limit":"1","type":"limit"}"#),
                (Reach::Held, r#"{"limit":"3","type":"limit"}"#),
            ]
        );
        assert_eq!(seats[0].input("seats")["reach"], "everyone");
        assert_eq!(seats[1].input("seats")["reach"], "held");

        let twice = CATALOG.replace(
            "defaults = [{ limit = 3 }]",
            "defaults = [{ limit = 1, reach = \"everyone\" }, { limit = 3, reach = \"everyone\" }]",
        );
        assert!(
            Catalog::parse(&twice)
                .unwrap_err()
                .to_string()
                .contains("two default rows of one key")
        );
    }

    const PROPERTIES: &str = r#"
[feature_properties.visibility]
name = "Visibility"
type = "single_select"
options = ["public", { value = "unlisted", label = "Unlisted" }]
default = "public"

[feature_properties.since]
name = "Since"
type = "datetime"

[features.analytics]
name = "Analytics"
type = "boolean"
custom_properties = { visibility = "unlisted", since = "2026-11-30T10:00:00+01:00" }

[features.signals]
name = "Signals"
type = "boolean"
"#;

    #[test]
    fn feature_properties_resolve_as_the_api_holds_them() {
        let resolved = Catalog::parse(PROPERTIES).unwrap().resolve().unwrap();
        let visibility = resolved
            .properties
            .iter()
            .find(|p| p.key == "visibility")
            .unwrap();
        assert_eq!(
            visibility.input(),
            json!({
                "entity_type": "feature",
                "key": "visibility",
                "name": "Visibility",
                "type": "single_select",
                "config": {"options": [{"value": "public"}, {"value": "unlisted", "label": "Unlisted"}]},
                "required": false,
                "default_value": "public",
            })
        );
        assert_eq!(
            feature(&resolved, "analytics").custom_properties,
            BTreeMap::from([
                ("since".to_string(), json!("2026-11-30T09:00:00Z")),
                ("visibility".to_string(), json!("unlisted")),
            ])
        );
        assert!(feature(&resolved, "signals").custom_properties.is_empty());
    }

    #[test]
    fn a_feature_property_and_its_values_are_checked_as_the_api_checks_them() {
        let refused = |from: &str, to: &str| {
            assert_eq!(PROPERTIES.matches(from).count(), 1, "{from}");
            Catalog::parse(&PROPERTIES.replace(from, to))
                .unwrap_err()
                .to_string()
        };
        let cases = [
            (
                "visibility = \"unlisted\"",
                "visibility = \"hidden\"",
                "feature analytics: visibility: hidden is not an option",
            ),
            (
                "visibility = \"unlisted\"",
                "visibility = true",
                "feature analytics: visibility: true is not a single_select",
            ),
            (
                "custom_properties = { visibility",
                "custom_properties = { listed = true, visibility",
                "feature analytics: unknown feature property listed",
            ),
            (
                "2026-11-30T10:00:00+01:00",
                "2026-11-31T10:00:00Z",
                "feature analytics: since: \"2026-11-31T10:00:00Z\" is not a datetime",
            ),
            (
                "default = \"public\"",
                "default = \"everyone\"",
                "feature property visibility: default: everyone is not an option",
            ),
            (
                "options = [\"public\", ",
                "options = [\"public\", \"public\", ",
                "feature property visibility: option public twice",
            ),
            (
                "options = [\"public\", { value = \"unlisted\", label = \"Unlisted\" }]\n",
                "",
                "feature property visibility: a single_select needs options",
            ),
            (
                "type = \"datetime\"",
                "type = \"datetime\"\noptions = [\"a\"]",
                "feature property since: options are a select's",
            ),
            (
                "[feature_properties.since]",
                "[feature_properties.\"since-date\"]",
                "feature property since-date: a key is 1 to 128 letters, digits and underscores",
            ),
            (
                "type = \"datetime\"",
                "type = \"datetime\"\nrequired = true",
                "feature signals: feature property since is required and has no default",
            ),
        ];
        for (from, to, expected) in cases {
            let err = refused(from, to);
            assert!(err.contains(expected), "{expected}\nin: {err}");
        }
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
attributed_to = "tenant"

[metrics.api_calls]
name = "API calls"
event_code = "api_call"
aggregation = "count"
filters = [{ property = "status", op = "not_in", values = ["500", "503"] }]

[features.workflow_steps]
name = "Workflow steps"
type = "limit"
counted_by = "events"
metric = "workflow_steps"
applies_per = "tenant"
defaults = [{ limit = 100 }]

[features.api_calls]
name = "API calls"
type = "limit"
counted_by = "events"
metric = "api_calls"
defaults = [{ limit = 1000 }]
"#;

    fn metric<'a>(resolved: &'a Resolved, code: &str) -> &'a DesiredMetric {
        resolved.metrics.iter().find(|m| m.code == code).unwrap()
    }

    #[test]
    fn a_metric_resolves_as_the_api_creates_it() {
        let resolved = Catalog::parse(METRICS).unwrap().resolve().unwrap();
        assert_eq!(
            metric(&resolved, "workflow_steps").input(),
            json!({
                "code": "workflow_steps",
                "event_code": "workflow_steps",
                "name": "Workflow steps",
                "aggregation": "sum",
                "aggregation_key": "steps",
                "attributed_to": {"type": "resource_type", "resource_type": "tenant"},
            })
        );
        assert_eq!(
            metric(&resolved, "api_calls").input(),
            json!({
                "code": "api_calls",
                "event_code": "api_call",
                "name": "API calls",
                "aggregation": "count",
                "filters": [{"property": "status", "op": "not_in", "values": ["500", "503"]}],
                "attributed_to": {"type": "customer"},
            })
        );

        let keyed = Catalog::parse(&METRICS.replace(
            "attributed_to = \"tenant\"",
            "attributed_to = { resource_type = \"tenant\", property = \"tenant_key\" }",
        ))
        .unwrap()
        .resolve()
        .unwrap();
        let attributed = &metric(&keyed, "workflow_steps").attributed_to;
        assert_eq!(
            attributed.input(),
            json!({"type": "resource_type", "resource_type": "tenant", "property": "tenant_key"})
        );
        assert_eq!(attributed.to_string(), "tenant by tenant_key");
    }

    #[test]
    fn a_metric_is_one_a_feature_counts_attributed_where_the_feature_applies() {
        let refused = |from: &str, to: &str| {
            assert_eq!(METRICS.matches(from).count(), 1, "{from}");
            Catalog::parse(&METRICS.replace(from, to))
                .unwrap_err()
                .to_string()
        };
        let cases = [
            (
                "metric = \"api_calls\"\n",
                "",
                "metric api_calls: no feature counts it",
            ),
            (
                "counted_by = \"events\"\nmetric = \"api_calls\"",
                "counted_by = \"app\"\nmetric = \"api_calls\"",
                "metric api_calls: no feature counts it",
            ),
            (
                "counted_by = \"events\"\nmetric = \"api_calls\"",
                "counted_by = \"events\"",
                "feature api_calls: counted by events names its metric",
            ),
            (
                "attributed_to = \"tenant\"",
                "attributed_to = \"customer\"",
                "feature workflow_steps applies per tenant, so its metric workflow_steps is attributed_to tenant",
            ),
            (
                "attributed_to = \"tenant\"",
                "",
                "feature workflow_steps applies per tenant, so its metric workflow_steps is attributed_to tenant",
            ),
            (
                "attributed_to = \"tenant\"",
                "attributed_to = \"site\"",
                "metric workflow_steps: attributed_to: unknown resource type site",
            ),
            (
                "aggregation_key = \"steps\"\n",
                "",
                "metric workflow_steps: a sum names the aggregation_key it reads",
            ),
            (
                "aggregation = \"count\"",
                "aggregation = \"count\"\naggregation_key = \"status\"",
                "metric api_calls: a count reads no aggregation_key",
            ),
            (
                "values = [\"500\", \"503\"]",
                "values = []",
                "metric api_calls: filter on status: no values",
            ),
        ];
        for (from, to, expected) in cases {
            let err = refused(from, to);
            assert!(err.contains(expected), "{expected}\nin: {err}");
        }

        // A metric the file doesn't declare is the tenant's: `plan` checks it there.
        let undeclared = METRICS.replace(
            "[metrics.api_calls]\nname = \"API calls\"\nevent_code = \"api_call\"\naggregation = \"count\"\nfilters = [{ property = \"status\", op = \"not_in\", values = [\"500\", \"503\"] }]\n",
            "",
        );
        let resolved = Catalog::parse(&undeclared).unwrap().resolve().unwrap();
        assert_eq!(resolved.metrics.len(), 1);
    }

    #[test]
    fn a_product_names_a_declared_family() {
        let declared = CATALOG.replace(
            "[products.intel]\nname = \"Intelligence\"",
            "[product_families.insight]\nname = \"Insight\"\n\n[products.intel]\nname = \"Intelligence\"\nfamily = \"insight\"",
        );
        Catalog::parse(&declared).unwrap();
        let unknown = CATALOG.replace(
            "[products.intel]\nname = \"Intelligence\"",
            "[products.intel]\nname = \"Intelligence\"\nfamily = \"insight\"",
        );
        assert!(
            Catalog::parse(&unknown)
                .unwrap_err()
                .to_string()
                .contains("product intel: unknown family insight")
        );
    }
}
