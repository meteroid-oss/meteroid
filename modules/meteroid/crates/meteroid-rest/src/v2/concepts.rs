//! The published document's tags, by concept rather than by path (API v2 release review, §3.1):
//! what is under a customer's path but is not the customer itself — its entitlements, credit,
//! usage, resources and spend limits — is tagged with that concept, so a generated SDK's
//! `customers` namespace holds the customer, and the hottest call (the entitlement check) is under
//! `Entitlements`. Paths do not change. The tags are then grouped (`x-tagGroups`) for the
//! reference.
//!
//! A tag renames an SDK namespace: changing one after the release breaks SDK users.
use serde_json::{Map, Value, json};

/// A tag a path is moved to, the path's segments after `/api/v2/` (`*` any one segment, a
/// trailing `**` any rest).
const MOVES: &[(&str, &str)] = &[
    ("customers/*/entitlements/**", "Entitlements"),
    ("customers/*/entitlement-overrides/**", "Entitlements"),
    ("subscriptions/*/entitlements/**", "Entitlements"),
    ("customers/*/credit-grants/**", "Credits"),
    ("customers/*/credit-ledger/**", "Credits"),
    ("customers/*/top-ups/**", "Credits"),
    ("customers/*/wallets/**", "Credits"),
    ("customers/*/spend-limits/**", "Spend limits"),
    ("customers/*/usage/**", "Usage"),
    ("subscriptions/*/usage/**", "Usage"),
    ("customers/*/resources/**", "Resources"),
];

/// The descriptions of the tags only this pass gives.
const DEFINED_HERE: &[(&str, &str)] = &[
    (
        "Credits",
        "A customer's credit: grants and their ledger, wallets and their balance check, and \
         top-ups.",
    ),
    (
        "Spend limits",
        "Alerts on a customer's usage charges in one currency, at percentages of an amount.",
    ),
];

/// The groups of the reference, in order; a tag used and in none goes to the last, `More`.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "Catalog",
        &[
            "Products",
            "Product families",
            "Plans",
            "Add-ons",
            "Managed quantities",
            "Metrics",
            "Rate cards",
            "Credit units",
            "Coupons",
            "Offers",
            "Pricing pages",
            "Custom properties",
        ],
    ),
    (
        "Customers & billing",
        &[
            "Customers",
            "Subscriptions",
            "Quotes",
            "Checkout sessions",
            "Invoices",
            "Credit notes",
            "Invoicing entities",
            "Credits",
            "Spend limits",
        ],
    ),
    ("Metering & usage", &["Events", "Usage"]),
    ("Entitlements", &["Features", "Entitlements", "Resources"]),
    ("Webhooks", &["Webhooks", "Webhook events"]),
    ("Connect", &["OAuth apps", "Connected accounts", "OAuth"]),
    (
        "Enterprise modules",
        &["Rollouts", "Adoption", "Cancellation flow", "Licenses"],
    ),
];

const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

fn matches(pattern: &str, path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v2/") else {
        return false;
    };
    let mut segments = rest.split('/');
    for want in pattern.split('/') {
        if want == "**" {
            return true;
        }
        match segments.next() {
            Some(segment) if want == "*" || want == segment => {}
            _ => return false,
        }
    }
    segments.next().is_none()
}

/// The concept tag of `path`, when it moves.
pub fn concept_of(path: &str) -> Option<&'static str> {
    MOVES
        .iter()
        .find(|(pattern, _)| matches(pattern, path))
        .map(|(_, tag)| *tag)
}

/// Tags each operation by concept, defines the tags it added, and groups the tags.
pub fn tag_by_concept(root: &mut Map<String, Value>) {
    if let Some(paths) = root.get_mut("paths").and_then(Value::as_object_mut) {
        for (path, item) in paths.iter_mut() {
            let Some(tag) = concept_of(path) else {
                continue;
            };
            let Some(item) = item.as_object_mut() else {
                continue;
            };
            for method in METHODS {
                if let Some(operation) = item.get_mut(method).and_then(Value::as_object_mut) {
                    operation.insert("tags".to_owned(), json!([tag]));
                }
            }
        }
    }

    let used = used_tags(root);
    let tags = root
        .entry("tags")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("tags is an array");
    for (name, description) in DEFINED_HERE {
        if used.iter().any(|tag| tag == name) && !tags.iter().any(|tag| tag["name"] == *name) {
            tags.push(json!({"name": name, "description": description}));
        }
    }
    // A tag nothing uses any more (one this pass emptied) is not listed.
    tags.retain(|tag| {
        tag["name"]
            .as_str()
            .is_some_and(|name| used.iter().any(|used| used == name))
    });
    tags.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));

    let mut placed = Vec::new();
    let mut groups: Vec<Value> = GROUPS
        .iter()
        .filter_map(|(group, names)| {
            let held: Vec<&str> = names
                .iter()
                .copied()
                .filter(|name| used.iter().any(|used| used == name))
                .collect();
            placed.extend(held.iter().copied());
            (!held.is_empty()).then(|| json!({"name": group, "tags": held}))
        })
        .collect();
    let rest: Vec<&str> = used
        .iter()
        .map(String::as_str)
        .filter(|name| !placed.contains(name))
        .collect();
    if !rest.is_empty() {
        groups.push(json!({"name": "More", "tags": rest}));
    }
    root.insert("x-tagGroups".to_owned(), Value::Array(groups));
}

/// The tags the operations and webhooks use, sorted.
fn used_tags(root: &Map<String, Value>) -> Vec<String> {
    let mut used: Vec<String> = ["paths", "webhooks"]
        .iter()
        .filter_map(|key| root.get(*key).and_then(Value::as_object))
        .flat_map(|items| items.values())
        .filter_map(Value::as_object)
        .flat_map(|item| METHODS.iter().filter_map(|method| item.get(*method)))
        .filter_map(|operation| operation.get("tags").and_then(Value::as_array))
        .flatten()
        .filter_map(|tag| tag.as_str().map(str::to_owned))
        .collect();
    used.sort();
    used.dedup();
    used
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_under_a_customer_moves_to_its_concept() {
        let at = |path| concept_of(path);
        assert_eq!(
            at("/api/v2/customers/{id_or_external_id}/entitlements/{feature}/check"),
            Some("Entitlements")
        );
        assert_eq!(
            at("/api/v2/customers/{id_or_external_id}/entitlements"),
            Some("Entitlements")
        );
        assert_eq!(
            at("/api/v2/customers/{id_or_external_id}/wallets/check"),
            Some("Credits")
        );
        assert_eq!(
            at("/api/v2/customers/{id_or_external_id}/usage"),
            Some("Usage")
        );
        assert_eq!(
            at("/api/v2/subscriptions/{id_or_external_id}/usage/estimate"),
            Some("Usage")
        );
        assert_eq!(
            at("/api/v2/customers/{id_or_external_id}/resources/{type}/{key}"),
            Some("Resources")
        );
        assert_eq!(at("/api/v2/customers/{id_or_external_id}"), None);
        assert_eq!(
            at("/api/v2/customers/{id_or_external_id}/portal-token"),
            None
        );
        assert_eq!(at("/api/v2/usage/summary"), None);
    }

    #[test]
    fn every_tag_used_is_defined_and_grouped_once() {
        let mut root = json!({
            "paths": {
                "/api/v2/customers": {"get": {"tags": ["Customers"]}},
                "/api/v2/customers/{id}/wallets": {"get": {"tags": ["Customers"]}},
                "/api/v2/licenses": {"get": {"tags": ["Licenses"]}},
                "/api/v2/odd": {"get": {"tags": ["Odd"]}}
            },
            "tags": [{"name": "Customers"}, {"name": "Licenses"}, {"name": "Odd"}, {"name": "Gone"}]
        });
        let root = root.as_object_mut().unwrap();
        tag_by_concept(root);
        let names: Vec<_> = root["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tag| tag["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Credits", "Customers", "Licenses", "Odd"]);
        let mut grouped: Vec<&str> = root["x-tagGroups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["tags"].as_array().unwrap())
            .map(|tag| tag.as_str().unwrap())
            .collect();
        grouped.sort_unstable();
        assert_eq!(grouped, names);
        assert_eq!(
            root["x-tagGroups"].as_array().unwrap().last().unwrap()["name"],
            "More"
        );
    }
}
