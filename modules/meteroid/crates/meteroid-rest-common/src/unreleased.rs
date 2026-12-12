//! API routes that are built but **not released yet**.
//!
//! Each entry is refused as an unknown route (`404`) by the server (`refuse_unreleased`, inside
//! the auth layer, so an authenticated call reads it as any unknown path), and left out of every
//! published and served document (`strip_unreleased`): its operations, the webhook events only it
//! emits, and the tags and schemas nothing else uses.
//!
//! **On the release that ships one, delete its entry here**, regenerate each edition's specs and
//! check what reappears. Nothing else hides these routes. The list names Enterprise paths: core
//! only matches prefixes and never depends on the modules.
use std::collections::BTreeSet;

use serde_json::{Map, Value};

/// A family of routes held back, with why, for whoever releases it.
pub struct Unreleased {
    /// A path prefix, matched on a segment boundary (`/api/v2/workflows` also holds
    /// `/api/v2/workflows/{id}`, never `/api/v2/workflowsx`).
    pub prefix: &'static str,
    /// The webhook event types only these routes' feature emits, left out of the documents.
    pub webhook_events: &'static [&'static str],
    pub why: &'static str,
    /// Served all the same to a token granted SQL (`DelegatedSqlAccess`: an MCP token), whose
    /// server's spec holds these routes.
    pub served_to_sql_grants: bool,
}

/// The routes held back from the API (decided at the API v2 release review, 2026-12-02).
pub const UNRELEASED: &[Unreleased] = &[
    Unreleased {
        prefix: "/api/v2/workflows",
        webhook_events: &[
            "workflow_run.started",
            "workflow_run.succeeded",
            "workflow_run.failed",
        ],
        why: "Workflows (Enterprise `workflows` module): not in the v2 release.",
        served_to_sql_grants: false,
    },
    Unreleased {
        prefix: "/api/v2/workflow-runs",
        webhook_events: &[],
        why: "Workflows (Enterprise `workflows` module): not in the v2 release.",
        served_to_sql_grants: false,
    },
    Unreleased {
        prefix: "/api/v2/cost-cards",
        webhook_events: &[],
        why: "Cost cards (Enterprise `intelligence` module): not in the v2 release.",
        served_to_sql_grants: false,
    },
    Unreleased {
        prefix: "/api/v2/cost-categories",
        webhook_events: &[],
        why: "Cost cards (Enterprise `intelligence` module): not in the v2 release.",
        served_to_sql_grants: false,
    },
    Unreleased {
        prefix: "/api/v2/unit-economics",
        webhook_events: &[],
        why: "Unit economics (Enterprise `intelligence` module): not in the v2 release.",
        served_to_sql_grants: false,
    },
    Unreleased {
        prefix: "/api/v1/sql",
        webhook_events: &["sql.scheduled_run.completed"],
        why: "The SQL API (Enterprise `intelligence` module): added after 2.3.3, so never on v1 \
              (frozen at 2.3.3), and not in the v2 release.",
        served_to_sql_grants: true,
    },
];

fn holds(entry: &Unreleased, path: &str) -> bool {
    path.strip_prefix(entry.prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether `path` is a route held back.
pub fn is_unreleased(path: &str) -> bool {
    UNRELEASED.iter().any(|entry| holds(entry, path))
}

/// Whether the server refuses `path` to a request, granted SQL (`DelegatedSqlAccess`) or not.
pub fn is_refused(path: &str, sql_granted: bool) -> bool {
    UNRELEASED
        .iter()
        .any(|entry| holds(entry, path) && !(sql_granted && entry.served_to_sql_grants))
}

fn unreleased_webhook_events() -> impl Iterator<Item = &'static str> {
    UNRELEASED
        .iter()
        .flat_map(|entry| entry.webhook_events.iter().copied())
}

const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// The tags the operations and webhooks of a document use.
fn used_tags(root: &Map<String, Value>) -> BTreeSet<String> {
    ["paths", "webhooks"]
        .iter()
        .filter_map(|key| root.get(*key).and_then(Value::as_object))
        .flat_map(|items| items.values())
        .filter_map(Value::as_object)
        .flat_map(|item| METHODS.iter().filter_map(|method| item.get(*method)))
        .filter_map(|operation| operation.get("tags").and_then(Value::as_array))
        .flatten()
        .filter_map(|tag| tag.as_str().map(str::to_owned))
        .collect()
}

/// The component schemas a document references from anywhere but the schemas themselves, and
/// those they reference in turn.
fn referenced_schemas(root: &Map<String, Value>) -> BTreeSet<String> {
    fn collect(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    match (key.as_str(), value) {
                        ("$ref", Value::String(reference)) => {
                            if let Some(name) = reference.strip_prefix("#/components/schemas/") {
                                out.push(name.to_owned());
                            }
                        }
                        _ => collect(value, out),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|value| collect(value, out)),
            _ => {}
        }
    }
    let schemas = root
        .get("components")
        .and_then(|components| components.get("schemas"))
        .and_then(Value::as_object);
    let mut pending = Vec::new();
    for (key, value) in root {
        match (key.as_str(), value) {
            ("components", Value::Object(components)) => {
                for (kind, value) in components {
                    if kind != "schemas" {
                        collect(value, &mut pending);
                    }
                }
            }
            _ => collect(value, &mut pending),
        }
    }
    let mut seen = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if seen.insert(name.clone())
            && let Some(schema) = schemas.and_then(|schemas| schemas.get(&name))
        {
            collect(schema, &mut pending);
        }
    }
    seen
}

/// Leaves the routes held back out of a published or served document (a JSON OpenAPI root): their
/// paths, their webhook events, and the tags and schemas only they used. Whatever else the
/// document holds unused stays as it was.
pub fn strip_unreleased(root: &mut Map<String, Value>) {
    let tags_before = used_tags(root);
    let schemas_before = referenced_schemas(root);

    if let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) {
        paths.retain(|path, _| !is_unreleased(path));
    }
    if let Some(webhooks) = root.get_mut("webhooks").and_then(Value::as_object_mut) {
        for event in unreleased_webhook_events() {
            webhooks.remove(event);
        }
    }
    // A union of event payloads (`WebhookEvent`) names them in its discriminator mapping, and the
    // event type enum lists them: both lose them, so their payload schemas are dropped below.
    if let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    {
        for schema in schemas.values_mut() {
            drop_unreleased_variants(schema);
        }
    }

    let tags_after = used_tags(root);
    if let Some(tags) = root.get_mut("tags").and_then(Value::as_array_mut) {
        tags.retain(|tag| {
            let name = tag.get("name").and_then(Value::as_str).unwrap_or_default();
            tags_after.contains(name) || !tags_before.contains(name)
        });
    }
    let schemas_after = referenced_schemas(root);
    if let Some(schemas) = root
        .get_mut("components")
        .and_then(|components| components.get_mut("schemas"))
        .and_then(Value::as_object_mut)
    {
        schemas.retain(|name, _| schemas_after.contains(name) || !schemas_before.contains(name));
    }
}

fn drop_unreleased_variants(schema: &mut Value) {
    for key in ["enum", "x-extensible-enum"] {
        if let Some(values) = schema.get_mut(key).and_then(Value::as_array_mut) {
            values.retain(|value| {
                !value
                    .as_str()
                    .is_some_and(|value| unreleased_webhook_events().any(|event| event == value))
            });
        }
    }
    let Some(mapping) = schema
        .pointer_mut("/discriminator/mapping")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let refs: Vec<Value> = unreleased_webhook_events()
        .filter_map(|event| mapping.remove(event))
        .collect();
    if refs.is_empty() {
        return;
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(variants) = schema.get_mut(key).and_then(Value::as_array_mut) {
            variants.retain(|variant| !refs.contains(variant.get("$ref").unwrap_or(&Value::Null)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_prefix_holds_its_subpaths_only() {
        assert!(is_unreleased("/api/v2/workflows"));
        assert!(is_unreleased("/api/v2/workflows/wf_1/invoke"));
        assert!(is_unreleased("/api/v1/sql/query"));
        assert!(!is_unreleased("/api/v2/workflowsx"));
        assert!(!is_unreleased("/api/v2/events/ingest"));
        assert!(!is_unreleased("/api/v2/rate-cards"));
        assert!(!is_unreleased("/api/v2/sql"));
    }

    #[test]
    fn a_sql_grant_reaches_the_sql_routes_only() {
        assert!(is_refused("/api/v1/sql/query", false));
        assert!(!is_refused("/api/v1/sql/query", true));
        assert!(is_refused("/api/v2/workflows", true));
        assert!(!is_refused("/api/v2/plans", false));
    }

    #[test]
    fn every_entry_is_an_api_path_without_a_trailing_slash() {
        for entry in UNRELEASED {
            assert!(entry.prefix.starts_with("/api/"), "{}", entry.prefix);
            assert!(!entry.prefix.ends_with('/'), "{}", entry.prefix);
            assert!(!entry.why.is_empty(), "{}", entry.prefix);
        }
    }

    #[test]
    fn stripping_leaves_out_what_only_the_routes_held_back_used() {
        let mut root = json!({
            "paths": {
                "/api/v2/workflows": {"get": {"tags": ["Workflows"], "responses": {"200": {
                    "content": {"application/json": {"schema": {"$ref": "#/components/schemas/WorkflowList"}}}
                }}}},
                "/api/v2/plans": {"get": {"tags": ["Plans"], "responses": {"200": {
                    "content": {"application/json": {"schema": {"$ref": "#/components/schemas/PlanList"}}}
                }}}}
            },
            "webhooks": {
                "workflow_run.failed": {"post": {"tags": ["Webhook events"]}},
                "invoice.paid": {"post": {"tags": ["Webhook events"]}}
            },
            "components": {"schemas": {
                "WorkflowList": {"properties": {"data": {"items": {"$ref": "#/components/schemas/Workflow"}}}},
                "Workflow": {"type": "object"},
                "PlanList": {"type": "object"},
                "Unused": {"type": "object"}
            }},
            "tags": [{"name": "Plans"}, {"name": "Workflows"}, {"name": "Declared"}, {"name": "Webhook events"}]
        });
        let root = root.as_object_mut().unwrap();
        strip_unreleased(root);
        assert_eq!(
            root["paths"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["/api/v2/plans"]
        );
        assert_eq!(
            root["webhooks"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["invoice.paid"]
        );
        let schemas: Vec<_> = root["components"]["schemas"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(schemas, ["PlanList", "Unused"]);
        let tags: Vec<_> = root["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tag| tag["name"].as_str().unwrap())
            .collect();
        assert_eq!(tags, ["Plans", "Declared", "Webhook events"]);
    }

    #[test]
    fn an_event_union_loses_the_variants_held_back_and_their_payloads() {
        let mut root = json!({
            "paths": {"/api/v2/webhooks/events": {"get": {"responses": {"200": {
                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/WebhookEvent"}}}
            }}}}, "/api/v2/webhooks/event-types": {"get": {"responses": {"200": {
                "content": {"application/json": {"schema": {"$ref": "#/components/schemas/EventType"}}}
            }}}}},
            "components": {"schemas": {
                "WebhookEvent": {
                    "oneOf": [
                        {"$ref": "#/components/schemas/InvoicePaidEvent"},
                        {"$ref": "#/components/schemas/WorkflowRunFailedEvent"}
                    ],
                    "discriminator": {"propertyName": "type", "mapping": {
                        "invoice.paid": "#/components/schemas/InvoicePaidEvent",
                        "workflow_run.failed": "#/components/schemas/WorkflowRunFailedEvent"
                    }}
                },
        "EventType": {"type": "string", "enum": ["invoice.paid", "workflow_run.failed"]},
                "InvoicePaidEvent": {"type": "object"},
                "WorkflowRunFailedEvent": {"properties": {"data": {"$ref": "#/components/schemas/WorkflowRunEventData"}}},
                "WorkflowRunEventData": {"type": "object"}
            }}
        });
        let root = root.as_object_mut().unwrap();
        strip_unreleased(root);
        let schemas = &root["components"]["schemas"];
        assert_eq!(
            schemas.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["WebhookEvent", "EventType", "InvoicePaidEvent"]
        );
        assert_eq!(
            schemas["WebhookEvent"]["oneOf"],
            json!([{"$ref": "#/components/schemas/InvoicePaidEvent"}])
        );
        assert_eq!(
            schemas["WebhookEvent"]["discriminator"]["mapping"],
            json!({"invoice.paid": "#/components/schemas/InvoicePaidEvent"})
        );
        assert_eq!(schemas["EventType"]["enum"], json!(["invoice.paid"]));
    }
}
