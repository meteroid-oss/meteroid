//! `catalog-sync` against API v2: a first apply creates the catalog, a second plan finds nothing
//! to write, and edits to the file come back as updates or, for fixed fields, as conflicts; with
//! `prune`, what the file no longer names is archived and a feature whose type or level changed
//! replaced.
use crate::data::ids::CUST_UBER_ID;
use crate::helpers::rest_v2::fixture;
use catalog_sync::sync::Change;
use catalog_sync::{Catalog, Client, apply, plan};

const CATALOG: &str = r#"
[conditions]
trial = { "tenant.environment" = ["sandbox", "qa"] }

[resource_types.tenant]
name = "Tenant"
plural_name = "Tenants"
keys = ["tenant_id"]
attributes = { environment = ["production", "sandbox", "qa"] }

[product_families.insight]
name = "Insight"

[products.intel]
name = "Intelligence"
description = "Know your revenue."
family = "insight"
defaults = [{ value = "on" }]

[[defaults]]
kind = "boolean"
value = "on"
reach = "everyone"
when = "trial"

[features.analytics]
name = "Analytics"
product = "intel"
type = "boolean"
applies_per = "tenant"

[features.signals]
name = "Signals"
product = "intel"
type = "boolean"

[features.mfa]
name = "Required MFA"
type = "boolean"
defaults = [{ value = "on" }]

[features.entities]
name = "Invoicing entities"
type = "limit"
counted_by = "app"
unit = "invoicing entities"
applies_per = "tenant"
defaults = [{ limit = 1 }]

[features.alerts]
name = "Alert definitions"
type = "limit"
counted_by = "app"
defaults = [{ value = "unlimited" }]

[features.rate]
name = "Rate"
type = "number"
unit = "requests per minute"
defaults = [{ number = "60.0" }]

[features.seats]
name = "Seats"
product = "intel"
type = "limit"
counted_by = "app"
defaults = [{ limit = 1, reach = "everyone" }, { limit = 10 }]
"#;

fn codes(plan: &catalog_sync::Plan) -> Vec<String> {
    plan.changes.iter().map(ToString::to_string).collect()
}

/// `text` without its table `header` (up to the next table).
fn without(text: &str, header: &str) -> String {
    let start = text.find(header).unwrap();
    let rest = start + header.len();
    let end = text[rest..]
        .find("\n[")
        .map_or(text.len(), |i| rest + i + 1);
    format!("{}{}", &text[..start], &text[end..])
}

#[tokio::test]
async fn test_catalog_sync_applies_then_finds_nothing_to_write() {
    let f = fixture().await;
    let client = Client::new(&f.url(""), &f.api_key);

    let catalog = Catalog::parse(CATALOG).unwrap();
    let first = plan(&client, &catalog, false).await.unwrap();
    assert!(first.conflicts.is_empty(), "{first}");
    assert_eq!(
        codes(&first),
        [
            "+ create resource type tenant",
            "+ create product family insight",
            "+ create product intel",
            "+ create feature alerts",
            "+ create feature analytics",
            "+ create feature entities",
            "+ create feature mfa",
            "+ create feature rate",
            "+ create feature seats",
            "+ create feature signals",
        ]
    );
    apply(&client, &first).await.unwrap();

    let second = plan(&client, &catalog, false).await.unwrap();
    assert!(second.is_empty(), "{second}");

    // A default for everyone reaches a customer that doesn't hold Intelligence.
    let seats = f.get("/api/v2/features/seats").await;
    let everyone = seats.body["defaults"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["reach"] == "everyone")
        .unwrap_or_else(|| panic!("{:#}", seats.body));
    assert_eq!(everyone["owner"]["type"], "feature_everyone");
    assert_eq!(
        everyone["value"],
        serde_json::json!({"type": "limit", "limit": "1"})
    );
    let snapshot = f
        .get(&format!("/api/v2/customers/{CUST_UBER_ID}/entitlements"))
        .await;
    let seats_of_uber = snapshot.body["entitlements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["feature"]["code"] == "seats")
        .map(|e| e["value"].clone());
    assert_eq!(
        seats_of_uber,
        Some(serde_json::json!({"type": "limit", "limit": "1"}))
    );

    // The template's default reaches everyone: analytics opens in a sandbox tenant even where
    // Intelligence isn't held.
    let analytics = f.get("/api/v2/features/analytics").await;
    let row = analytics.body["defaults"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["reach"] == "everyone")
        .unwrap_or_else(|| panic!("{:#}", analytics.body));
    assert_eq!(
        row["condition"]["tenant.environment"],
        serde_json::json!(["qa", "sandbox"])
    );
    assert_eq!(row["level"], "resource_type");
    assert_eq!(row["owner"]["type"], "feature_everyone");
    let analytics_in = |environment: &str| {
        let path = format!(
            "/api/v2/customers/{CUST_UBER_ID}/entitlements?resource[type]=tenant&resource[key]=t1\
             &attributes[tenant.environment]={environment}"
        );
        let f = &f;
        async move {
            let snapshot = f.get(&path).await;
            assert_eq!(
                snapshot.status,
                reqwest::StatusCode::OK,
                "{:#}",
                snapshot.body
            );
            snapshot.body["entitlements"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["feature"]["code"] == "analytics")
                .map(|e| e["value"].clone())
        }
    };
    assert_eq!(
        analytics_in("sandbox").await,
        Some(serde_json::json!({"type": "on"}))
    );
    assert_ne!(
        analytics_in("production").await,
        Some(serde_json::json!({"type": "on"})),
        "outside its environments the default gives nothing"
    );

    // Edits: a name, a default and a product's description are updates; a type, or the level of a
    // feature holding rows (its defaults), is a conflict.
    let edited_text = CATALOG
        .replace(
            "[features.mfa]\nname = \"Required MFA\"\ntype = \"boolean\"",
            "[features.mfa]\nname = \"Required MFA\"\ntype = \"boolean\"\napplies_per = \"tenant\"",
        )
        .replace("name = \"Signals\"", "name = \"Customer signals\"")
        .replace("defaults = [{ limit = 1 }]", "defaults = [{ limit = 2 }]")
        .replace("Know your revenue.", "Know where revenue comes from.")
        .replace(
            "[features.rate]\nname = \"Rate\"\ntype = \"number\"",
            "[features.rate]\nname = \"Rate\"\ntype = \"limit\"\ncounted_by = \"app\"",
        )
        .replace("{ number = \"60.0\" }", "{ limit = 60 }");
    let edited = Catalog::parse(&edited_text).unwrap();
    let third = plan(&client, &edited, false).await.unwrap();
    assert_eq!(
        codes(&third),
        [
            "~ update product intel: description",
            "~ update feature entities: defaults",
            "~ update feature mfa: defaults",
            "~ update feature rate: defaults",
            "~ update feature signals: name",
        ]
    );
    assert!(
        third
            .conflicts
            .iter()
            .any(|c| c.starts_with("feature mfa: applies per customer, the file says tenant")),
        "{third}"
    );
    assert!(
        third
            .conflicts
            .iter()
            .any(|c| c.starts_with("feature rate: type")),
        "{third}"
    );
    let without_conflict: Vec<Change> = third
        .changes
        .into_iter()
        .filter(|c| {
            let c = c.to_string();
            !c.contains("feature rate") && !c.contains("feature mfa")
        })
        .collect();
    apply(
        &client,
        &catalog_sync::Plan {
            changes: without_conflict,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let fourth = plan(&client, &edited, false).await.unwrap();
    assert_eq!(
        codes(&fourth),
        [
            "~ update feature mfa: defaults",
            "~ update feature rate: defaults"
        ]
    );

    // Prune: alerts left the file and is archived, after everything else; rate, whose type
    // changed, and mfa, whose level changed, are archived and created again under their code. A
    // product made outside the file, as plans' charges are, is only listed.
    let charged = f
        .post(
            "/api/v2/products",
            serde_json::json!({"code": "platform_fee", "name": "Platform fee"}),
        )
        .await;
    assert!(charged.status.is_success(), "{:#}", charged.body);
    let pruned = Catalog::parse(&without(&edited_text, "[features.alerts]")).unwrap();
    let kept = plan(&client, &pruned, false).await.unwrap();
    assert!(
        kept.unmanaged.iter().any(|u| u == "feature alerts"),
        "{kept}"
    );
    let fifth = plan(&client, &pruned, true).await.unwrap();
    assert!(fifth.conflicts.is_empty(), "{fifth}");
    let changes = codes(&fifth);
    let at = |change: &str| {
        changes
            .iter()
            .position(|c| c == change)
            .unwrap_or_else(|| panic!("{change} in {changes:?}"))
    };
    assert_eq!(
        at("+ create feature rate"),
        at("- archive feature rate") + 1
    );
    assert_eq!(at("+ create feature mfa"), at("- archive feature mfa") + 1);
    assert!(at("- archive feature alerts") > at("+ create feature rate"));
    assert!(
        changes.iter().all(|c| c != "- archive product intel"
            && c != "- archive product platform_fee"
            && c != "- archive resource type tenant"),
        "{changes:?}"
    );
    assert!(
        fifth.unmanaged.iter().any(|u| u == "product platform_fee"),
        "{fifth}"
    );
    apply(&client, &fifth).await.unwrap();

    let alerts = f.get("/api/v2/features/alerts").await;
    assert_eq!(alerts.body["status"], "archived", "{:#}", alerts.body);
    let rate = f.get("/api/v2/features/rate").await;
    assert_eq!(rate.body["status"], "active", "{:#}", rate.body);
    assert_eq!(rate.body["type"]["type"], "limit", "{:#}", rate.body);
    let mfa = f.get("/api/v2/features/mfa").await;
    assert_eq!(mfa.body["status"], "active", "{:#}", mfa.body);
    assert_eq!(mfa.body["applies_per"]["code"], "tenant", "{:#}", mfa.body);
    let sixth = plan(&client, &pruned, true).await.unwrap();
    assert!(sixth.is_empty(), "{sixth}");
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

[metrics.assistant_calls]
name = "Assistant calls"
event_code = "assistant_call"
aggregation = "count"
filters = [{ property = "status", op = "not_in", values = ["500", "503"] }]

[features.workflow_steps]
name = "Workflow steps"
type = "limit"
counted_by = "events"
metric = "workflow_steps"
applies_per = "tenant"
defaults = [{ limit = 100 }]

[features.assistant_calls]
name = "Assistant calls"
type = "limit"
counted_by = "events"
metric = "assistant_calls"
defaults = [{ limit = 1000 }]
"#;

// A fresh tenant: one apply creates the resource type, then the metric attributed to it, then the
// per-tenant limit counting it.
#[tokio::test]
async fn test_catalog_sync_creates_the_metrics_its_features_count() {
    let f = fixture().await;
    let client = Client::new(&f.url(""), &f.api_key);

    let catalog = Catalog::parse(METRICS).unwrap();
    let first = plan(&client, &catalog, false).await.unwrap();
    assert!(first.conflicts.is_empty(), "{first}");
    assert_eq!(
        codes(&first),
        [
            "+ create resource type tenant",
            "+ create metric assistant_calls",
            "+ create metric workflow_steps",
            "+ create feature assistant_calls",
            "+ create feature workflow_steps",
        ]
    );
    apply(&client, &first).await.unwrap();
    let second = plan(&client, &catalog, false).await.unwrap();
    assert!(second.is_empty(), "{second}");

    let steps = f.get("/api/v2/metrics/workflow_steps").await;
    assert_eq!(
        steps.body["event_code"], "workflow_steps",
        "{:#}",
        steps.body
    );
    assert_eq!(steps.body["aggregation"], "sum");
    assert_eq!(steps.body["aggregation_key"], "steps");
    assert_eq!(
        steps.body["attributed_to"],
        serde_json::json!({"type": "resource_type", "resource_type": "tenant"})
    );
    let feature = f.get("/api/v2/features/workflow_steps").await;
    assert_eq!(
        feature.body["type"]["metric"], "workflow_steps",
        "{:#}",
        feature.body
    );
    assert_eq!(
        feature.body["applies_per"]["code"], "tenant",
        "{:#}",
        feature.body
    );
    let calls = f.get("/api/v2/metrics/assistant_calls").await;
    assert_eq!(
        calls.body["event_code"], "assistant_call",
        "{:#}",
        calls.body
    );
    assert_eq!(
        calls.body["attributed_to"],
        serde_json::json!({"type": "customer"})
    );

    // A new attribution moves which subscriptions bill the events: the plan says from where to where.
    let moved = Catalog::parse(&METRICS.replace(
        "event_code = \"assistant_call\"\naggregation = \"count\"",
        "event_code = \"assistant_call\"\naggregation = \"count\"\nattributed_to = \"tenant\"",
    ))
    .unwrap();
    let third = plan(&client, &moved, false).await.unwrap();
    assert!(third.conflicts.is_empty(), "{third}");
    assert_eq!(
        codes(&third),
        ["~ update metric assistant_calls: attributed_to (customer → tenant)"]
    );
    apply(&client, &third).await.unwrap();
    let calls = f.get("/api/v2/metrics/assistant_calls").await;
    assert_eq!(
        calls.body["attributed_to"],
        serde_json::json!({"type": "resource_type", "resource_type": "tenant"}),
        "{:#}",
        calls.body
    );
    let fourth = plan(&client, &moved, false).await.unwrap();
    assert!(fourth.is_empty(), "{fourth}");

    // What an update can't change is a conflict. The seeded metrics, which the file doesn't name,
    // are neither reported nor archived: plans price them.
    assert!(
        fourth.unmanaged.iter().all(|u| !u.starts_with("metric")),
        "{fourth}"
    );
    let edited =
        Catalog::parse(&METRICS.replace("aggregation = \"sum\"", "aggregation = \"max\"")).unwrap();
    let fifth = plan(&client, &edited, true).await.unwrap();
    assert_eq!(
        fifth.conflicts,
        [
            r#"metric workflow_steps: aggregation is "sum", the file says "max"; it is fixed once created"#
        ]
    );
    assert!(
        fifth
            .changes
            .iter()
            .all(|c| !matches!(c, Change::Archive { kind: "metric", .. })),
        "{fifth}"
    );
}
