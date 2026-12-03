//! REST v1 as integrations of 2.3 use it, on what the release converted: usage filters read and
//! written through resources (set up with API v2's resource routes: v1 is frozen at v2.3.3) (a create refused while a metric it prices would go unbilled),
//! products keeping their fee structure, plans keeping a billed trial, the customer entitlement
//! list leaving out what nothing grants now.

use serde_json::{Value, json};

use crate::data::ids::{
    CUST_UBER_ID, METRIC_BANDWIDTH, PLAN_LEETCODE_ID, PLAN_USAGE_ID, PRODUCT_FAMILY_ID, TENANT_ID,
};
use crate::harness::test_env;
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::{MeteroidSetup, SeedLevel};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, ProductId};
use meteroid_domain::enums::FeeTypeEnum;
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_domain::prices::FeeStructure;
use meteroid_domain::products::ProductNew;
use meteroid_grpc::meteroid::api;
use meteroid_store::repositories::products::{ProductInterface, ProductUpdate};
use reqwest::StatusCode;

struct Fixture {
    setup: MeteroidSetup,
    client: reqwest::Client,
    base: String,
    api_key: String,
}

impl Fixture {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> (StatusCode, Value) {
        let response = request.bearer_auth(&self.api_key).send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn ok(&self, request: reqwest::RequestBuilder, expected: StatusCode) -> Value {
        let (status, body) = self.send(request).await;
        assert_eq!(status, expected, "{body}");
        body
    }

    async fn get(&self, path: &str) -> Value {
        self.ok(self.client.get(self.url(path)), StatusCode::OK)
            .await
    }

    async fn sql(&self, statement: &str) {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query(statement)
            .execute(&mut self.setup.store.get_conn().await.unwrap())
            .await
            .unwrap_or_else(|e| panic!("{statement}: {e}"));
    }
}

async fn fixture(key_name: &str) -> Fixture {
    helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let api_key = clients
        .api_tokens
        .clone()
        .create_api_token(tonic::Request::new(
            api::apitokens::v1::CreateApiTokenRequest {
                name: key_name.to_string(),
                ..Default::default()
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .api_key;
    let base = setup.config.rest_api_external_url.clone();
    Fixture {
        setup,
        client: http_client_tracing::client(),
        base,
        api_key,
    }
}

fn message(body: &Value) -> &str {
    body["message"].as_str().unwrap_or_default()
}

/// A v1 usage filter on `site_id` is the customer's `site` resource keyed by it: created when
/// missing, read back as the filter, kept by a read sent back, changed only before activation.
#[tokio::test]
async fn v1_usage_filter_maps_to_the_customers_resource() {
    let f = fixture("v1-usage-filter").await;
    let uber = CUST_UBER_ID.as_base62();
    let today = chrono::Utc::now().date_naive();
    let create_body = |usage_filter: Option<Value>, activation: &str| {
        let mut body = json!({
            "plan_id": PLAN_LEETCODE_ID.as_base62(),
            "customer_id_or_alias": uber,
            "start_date": today,
            "activation_condition": activation,
            "auto_advance_invoices": false,
            "charge_automatically": false,
        });
        if let Some(filter) = usage_filter {
            body["usage_filter"] = filter;
        }
        body
    };
    let filter = |value: &str| json!({ "property": "site_id", "value": value });
    let subscriptions_of_uber = async || -> u64 {
        f.get(&format!("/api/v1/subscriptions?customer_id={uber}"))
            .await["pagination_meta"]["total_items"]
            .as_u64()
            .unwrap()
    };

    // No type is keyed by the property: refused, nothing created.
    let before = subscriptions_of_uber().await;
    let (status, refusal) = f
        .send(
            f.client
                .post(f.url("/api/v1/subscriptions"))
                .json(&create_body(
                    Some(json!({ "property": "api_key", "value": "key-A" })),
                    "ON_START",
                )),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");
    assert!(
        message(&refusal).contains("no resource type is keyed by `api_key`"),
        "{refusal}"
    );
    assert_eq!(subscriptions_of_uber().await, before);

    f.ok(
        f.client.post(f.url("/api/v2/resource-types")).json(
            &json!({ "code": "site", "name": "Site", "plural_name": "Sites", "keys": ["site_id"] }),
        ),
        StatusCode::CREATED,
    )
    .await;

    // Created with a filter: for the resource of that key value, made for it.
    let created = f
        .ok(
            f.client
                .post(f.url("/api/v1/subscriptions"))
                .json(&create_body(Some(filter("s-42")), "ON_START")),
            StatusCode::CREATED,
        )
        .await;
    let resource_id = created["resource_id"].as_str().expect("for a resource");
    assert_eq!(created["usage_filter"], filter("s-42"), "{created}");
    assert_eq!(
        created["usage_filter_effective_from"],
        format!("{today}T00:00:00.000Z")
    );
    let site = f
        .get(&format!("/api/v2/customers/{uber}/resources/site/s-42"))
        .await;
    assert_eq!(site["id"], resource_id, "{site}");
    assert_ne!(created["status"], "PENDING_ACTIVATION", "{created}");

    let id = created["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/subscriptions/{id}");
    for read in [
        f.get(&path).await,
        f.get(&format!("{path}/summary")).await,
        f.get(&format!("/api/v1/subscriptions?customer_id={uber}"))
            .await["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id.as_str())
            .cloned()
            .expect("listed"),
    ] {
        assert_eq!(read["usage_filter"], filter("s-42"), "{read}");
        assert_eq!(read["resource_id"], resource_id, "{read}");
    }

    // Sent back as read: kept. Another value, or none, on an active subscription: refused.
    let patched = f
        .ok(
            f.client
                .patch(f.url(&path))
                .json(&json!({ "usage_filter": filter("s-42"), "invoice_memo": "kept" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(patched["subscription"]["invoice_memo"], "kept");
    assert_eq!(patched["subscription"]["resource_id"], resource_id);
    for body in [
        json!({ "usage_filter": filter("s-43") }),
        json!({ "usage_filter": null }),
    ] {
        let (status, refusal) = f.send(f.client.patch(f.url(&path)).json(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {refusal}");
        assert!(
            message(&refusal).contains("fixed once it is active"),
            "{refusal}"
        );
    }
    assert_eq!(f.get(&path).await["usage_filter"], filter("s-42"));

    // A filter and another resource: refused.
    let other_site = f
        .ok(
            f.client
                .put(f.url(&format!("/api/v2/customers/{uber}/resources/site/s-99")))
                .json(&json!({})),
            StatusCode::CREATED,
        )
        .await;
    let mut both = create_body(Some(filter("s-42")), "MANUAL");
    both["resource_id"] = other_site["id"].clone();
    let (status, refusal) = f
        .send(f.client.post(f.url("/api/v1/subscriptions")).json(&both))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");

    // Before activation the filter changes, to a new resource, or to the whole customer.
    let pending = f
        .ok(
            f.client
                .post(f.url("/api/v1/subscriptions"))
                .json(&create_body(Some(filter("s-43")), "MANUAL")),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(pending["status"], "PENDING_ACTIVATION", "{pending}");
    let pending_path = format!("/api/v1/subscriptions/{}", pending["id"].as_str().unwrap());
    let moved = f
        .ok(
            f.client
                .patch(f.url(&pending_path))
                .json(&json!({ "usage_filter": filter("s-44") })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(moved["subscription"]["usage_filter"], filter("s-44"));
    assert_eq!(
        moved["subscription"]["resource_id"],
        f.get(&format!("/api/v2/customers/{uber}/resources/site/s-44"))
            .await["id"]
    );
    let whole = f
        .ok(
            f.client
                .patch(f.url(&pending_path))
                .json(&json!({ "usage_filter": null })),
            StatusCode::OK,
        )
        .await;
    assert!(
        whole["subscription"].get("resource_id").is_none(),
        "{whole}"
    );
    assert!(
        whole["subscription"].get("usage_filter").is_none(),
        "{whole}"
    );

    // A type with several keys matches a value under any of them: no filter reads or writes it.
    f.ok(
        f.client.post(f.url("/api/v2/resource-types")).json(&json!({
            "code": "workspace", "name": "Workspace", "plural_name": "Workspaces",
            "keys": ["workspace_id", "ws"],
        })),
        StatusCode::CREATED,
    )
    .await;
    let (status, refusal) = f
        .send(
            f.client
                .post(f.url("/api/v1/subscriptions"))
                .json(&create_body(
                    Some(json!({ "property": "ws", "value": "w1" })),
                    "MANUAL",
                )),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");
    assert!(message(&refusal).contains("`resource_id`"), "{refusal}");
    let workspace = f
        .ok(
            f.client
                .put(f.url(&format!("/api/v2/customers/{uber}/resources/workspace/w1")))
                .json(&json!({})),
            StatusCode::CREATED,
        )
        .await;
    let mut for_workspace = create_body(None, "MANUAL");
    for_workspace["resource_id"] = workspace["id"].clone();
    let for_workspace = f
        .ok(
            f.client
                .post(f.url("/api/v1/subscriptions"))
                .json(&for_workspace),
            StatusCode::CREATED,
        )
        .await;
    assert!(
        for_workspace.get("usage_filter").is_none(),
        "{for_workspace}"
    );
    // `null` sent back as read leaves its resource.
    let workspace_path = format!(
        "/api/v1/subscriptions/{}",
        for_workspace["id"].as_str().unwrap()
    );
    let kept = f
        .ok(
            f.client
                .patch(f.url(&workspace_path))
                .json(&json!({ "usage_filter": null })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(kept["subscription"]["resource_id"], workspace["id"]);
}

/// A v1 create with a filter is refused before anything is written while a usage metric its plan
/// prices is not attributed to the filter's type: the filter's resource would never bill it.
#[tokio::test]
async fn v1_usage_filter_create_refuses_a_metric_its_resource_never_bills() {
    let f = fixture("v1-usage-filter-metrics").await;
    let uber = CUST_UBER_ID.as_base62();
    let body = json!({
        "plan_id": PLAN_USAGE_ID.as_base62(),
        "customer_id_or_alias": uber,
        "start_date": chrono::Utc::now().date_naive(),
        "activation_condition": "ON_START",
        "auto_advance_invoices": false,
        "charge_automatically": false,
        "usage_filter": { "property": "site_id", "value": "s-7" },
    });
    let subscriptions_of_uber = async || -> u64 {
        f.get(&format!("/api/v1/subscriptions?customer_id={uber}"))
            .await["pagination_meta"]["total_items"]
            .as_u64()
            .unwrap()
    };
    f.ok(
        f.client.post(f.url("/api/v2/resource-types")).json(
            &json!({ "code": "site", "name": "Site", "plural_name": "Sites", "keys": ["site_id"] }),
        ),
        StatusCode::CREATED,
    )
    .await;

    let before = subscriptions_of_uber().await;
    let (status, refusal) = f
        .send(f.client.post(f.url("/api/v1/subscriptions")).json(&body))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");
    assert!(message(&refusal).contains("`bandwidth`"), "{refusal}");
    assert!(message(&refusal).contains("`site`"), "{refusal}");
    assert_eq!(subscriptions_of_uber().await, before);
    let (status, missing) = f
        .send(
            f.client
                .get(f.url(&format!("/api/v2/customers/{uber}/resources/site/s-7"))),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "no resource written: {missing}"
    );

    f.sql(&format!(
        "UPDATE billable_metric SET attributed_to_type_id = \
         (SELECT id FROM resource_type WHERE tenant_id = '{}' AND code = 'site') \
         WHERE id = '{}'",
        TENANT_ID.as_uuid(),
        METRIC_BANDWIDTH.as_uuid()
    ))
    .await;
    let created = f
        .ok(
            f.client.post(f.url("/api/v1/subscriptions")).json(&body),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(created["usage_filter"], body["usage_filter"], "{created}");
    assert!(
        created["metrics_not_attributed"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{created}"
    );
    assert_eq!(subscriptions_of_uber().await, before + 1);
}

/// A product keeps the fee structure v1 created it with, or had before the upgrade, and v1 shows
/// it while no charge bills the product one way.
#[tokio::test]
async fn v1_product_fee_structure_round_trips() {
    let f = fixture("v1-product-fee").await;
    let family = PRODUCT_FAMILY_ID.as_base62();

    let created = f
        .ok(
            f.client.post(f.url("/api/v1/products")).json(&json!({
                "name": "Onboarding",
                "product_family_id": family,
                "fee_structure": { "type": "ONE_TIME" },
            })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(created["fee_type"], "ONE_TIME", "{created}");
    assert_eq!(created["fee_structure"]["type"], "ONE_TIME", "{created}");
    let id = created["id"].as_str().unwrap().to_string();
    let read = f.get(&format!("/api/v1/products/{id}")).await;
    assert_eq!(read["fee_type"], "ONE_TIME", "{read}");
    let listed = f.get("/api/v1/products?search=Onboarding").await;
    assert_eq!(listed["data"][0]["fee_type"], "ONE_TIME", "{listed}");

    // As a product of 2.3, its structure on its row and no charge using it.
    let bare = f
        .ok(
            f.client.post(f.url("/api/v1/products")).json(&json!({
                "name": "Legacy support",
                "product_family_id": family,
            })),
            StatusCode::CREATED,
        )
        .await;
    assert!(bare.get("fee_type").is_none(), "{bare}");
    let bare_id = bare["id"].as_str().unwrap().to_string();
    let bare_uuid = ProductId::parse_base62(&bare_id).unwrap().as_uuid();
    f.sql(&format!(
        "UPDATE product SET fee_type = 'RATE', fee_structure = '{{\"type\": \"Rate\"}}' \
         WHERE id = '{bare_uuid}'"
    ))
    .await;
    let read = f.get(&format!("/api/v1/products/{bare_id}")).await;
    assert_eq!(read["fee_type"], "RATE", "{read}");
    assert_eq!(read["fee_structure"]["type"], "RATE", "{read}");
    let renamed = f
        .ok(
            f.client
                .patch(f.url(&format!("/api/v1/products/{bare_id}")))
                .json(&json!({ "name": "Legacy support desk" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(renamed["fee_type"], "RATE", "{renamed}");
}

/// `product.*` events carry the fee type v1 shows: the structure a product kept, without charges.
#[tokio::test]
async fn product_events_carry_the_kept_fee_type() {
    use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
    use meteroid_domain::pgmq::PgmqQueue;
    use meteroid_store::repositories::pgmq::PgmqInterface;

    let env = test_env().await;
    let store = env.store();
    let new = |name: &str| ProductNew {
        name: name.to_string(),
        description: None,
        tenant_id: TENANT_ID,
        family_id: PRODUCT_FAMILY_ID,
        catalog: true,
        tax_category_id: None,
        icon: None,
        color: None,
    };
    let kept = store
        .create_product_with_legacy_structure(
            Actor::System,
            new("Setup"),
            Some(FeeStructure::OneTime {}),
        )
        .await
        .expect("a product with its structure");
    assert!(matches!(
        kept.legacy_fee_structure,
        Some(FeeStructure::OneTime {})
    ));
    let bare = store
        .create_product(Actor::System, new("Hosting"))
        .await
        .expect("a product");
    {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query(
            "UPDATE product SET fee_type = 'RATE', fee_structure = '{\"type\": \"Rate\"}' \
             WHERE id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(bare.id.as_uuid())
        .execute(&mut env.conn().await)
        .await
        .expect("its structure as 2.3 stored it");
    }
    store
        .update_product(
            Actor::System,
            ProductUpdate {
                id: bare.id,
                tenant_id: TENANT_ID,
                name: Some("Managed hosting".to_string()),
                description: None,
                tax_category_id: None,
                icon: None,
                color: None,
            },
        )
        .await
        .expect("renamed");

    let events: Vec<OutboxEvent> = store
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(200),
            MessageReadVtSec(0),
        )
        .await
        .expect("read webhook_out queue")
        .into_iter()
        .filter_map(|m| m.message)
        .filter_map(|m| serde_json::from_value::<OutboxEvent>(m.0).ok())
        .collect();
    let fee_type_of = |product_id: ProductId, updated: bool| {
        events.iter().find_map(|e| match e {
            OutboxEvent::ProductCreated(p) if !updated && p.product_id == product_id => {
                Some(p.fee_type)
            }
            OutboxEvent::ProductUpdated(p) if updated && p.product_id == product_id => {
                Some(p.fee_type)
            }
            _ => None,
        })
    };
    assert_eq!(
        fee_type_of(kept.id, false),
        Some(Some(FeeTypeEnum::OneTime))
    );
    assert_eq!(fee_type_of(bare.id, false), Some(None), "none kept yet");
    assert_eq!(fee_type_of(bare.id, true), Some(Some(FeeTypeEnum::Rate)));
}

/// A plan whose billed trial the release migrated reads `is_free: false`: sent back unchanged,
/// a replace keeps it; a change to a billed trial is refused.
#[tokio::test]
async fn v1_plan_replace_keeps_a_billed_trial_sent_back() {
    let f = fixture("v1-billed-trial").await;
    let body = |name: &str, trial: Value| {
        json!({
            "name": name,
            "product_family_id": PRODUCT_FAMILY_ID.as_base62(),
            "plan_type": "FREE",
            "status": "ACTIVE",
            "currency": "EUR",
            "components": [],
            "trial": trial,
        })
    };
    let created = f
        .ok(
            f.client.post(f.url("/api/v1/plans")).json(&body(
                "Billed trial",
                json!({ "duration_days": 14, "is_free": true, "trialing_plan_id": null }),
            )),
            StatusCode::CREATED,
        )
        .await;
    let plan_id = created["id"].as_str().unwrap().to_string();
    let plan_uuid = common_domain::ids::PlanId::parse_base62(&plan_id)
        .unwrap()
        .as_uuid();
    f.sql(&format!(
        "UPDATE trial_offer SET free = false \
         WHERE id = (SELECT trial_offer_id FROM plan WHERE id = '{plan_uuid}')"
    ))
    .await;
    let path = format!("/api/v1/plans/{plan_id}");
    let read = f.get(&path).await;
    assert_eq!(read["trial"]["is_free"], false, "as migrated: {read}");
    let mut as_read = read["trial"].clone();
    as_read["trialing_plan_id"] = read["trial"]
        .get("trialing_plan_id")
        .cloned()
        .unwrap_or(Value::Null);

    let replaced = f
        .ok(
            f.client
                .put(f.url(&path))
                .json(&body("Billed trial, renamed", as_read.clone())),
            StatusCode::OK,
        )
        .await;
    assert_eq!(replaced["name"], "Billed trial, renamed");
    assert_eq!(replaced["trial"]["is_free"], false, "kept: {replaced}");
    assert_eq!(replaced["trial"]["duration_days"], 14);

    let mut longer = as_read.clone();
    longer["duration_days"] = json!(21);
    let (status, refusal) = f
        .send(
            f.client
                .put(f.url(&path))
                .json(&body("Billed trial", longer)),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refusal}");
    assert_eq!(refusal["message"], meteroid_domain::trials::TRIAL_IS_FREE);
    assert_eq!(f.get(&path).await["trial"]["duration_days"], 14);

    let mut free = as_read;
    free["is_free"] = json!(true);
    let made_free = f
        .ok(
            f.client.put(f.url(&path)).json(&body("Billed trial", free)),
            StatusCode::OK,
        )
        .await;
    assert_eq!(made_free["trial"]["is_free"], true, "{made_free}");
}

/// v2.3 listed a feature only while something granted it: one whose only row is past its
/// validity window, or not in it yet, is left out of the v1 list.
#[tokio::test]
async fn v1_customer_entitlements_leave_out_rows_out_of_their_window() {
    let f = fixture("v1-entitlements-window").await;
    let uber = CUST_UBER_ID.as_base62();
    let mut row_ids = Vec::new();
    for code in ["expired-flag", "upcoming-flag", "live-flag"] {
        let feature = f
            .ok(
                f.client.post(f.url("/api/v1/features")).json(&json!({
                    "name": code, "code": code, "kind": "BOOLEAN",
                })),
                StatusCode::CREATED,
            )
            .await;
        let row = f
            .ok(
                f.client
                    .post(f.url(&format!("/api/v2/customers/{uber}/entitlement-overrides")))
                    .json(&json!({
                        "feature": feature["id"],
                        "value": { "type": "on" },
                        "effect": "set",
                    })),
                StatusCode::CREATED,
            )
            .await;
        row_ids.push(
            common_domain::ids::EntitlementId::parse_base62(row["id"].as_str().unwrap())
                .unwrap()
                .as_uuid(),
        );
    }
    f.sql(&format!(
        "UPDATE entitlement SET valid_from = now() - interval '2 days', \
         valid_until = now() - interval '1 day' WHERE id = '{}'",
        row_ids[0]
    ))
    .await;
    f.sql(&format!(
        "UPDATE entitlement SET valid_from = now() + interval '1 day' WHERE id = '{}'",
        row_ids[1]
    ))
    .await;

    let listed = f
        .get(&format!("/api/v1/customers/{uber}/entitlements"))
        .await;
    let codes: Vec<&str> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["feature"]["code"].as_str())
        .collect();
    assert!(codes.contains(&"live-flag"), "{listed}");
    assert!(!codes.contains(&"expired-flag"), "{listed}");
    assert!(!codes.contains(&"upcoming-flag"), "{listed}");
}

async fn create_customer(f: &Fixture, name: &str, alias: &str, extra: Value) -> Value {
    let mut body = json!({ "name": name, "alias": alias, "currency": "EUR" });
    body.as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default());
    f.ok(
        f.client.post(f.url("/api/v1/customers")).json(&body),
        StatusCode::CREATED,
    )
    .await
}

/// A custom tax rate reads as the decimal string the spec declares, on the customer and on the
/// list page a typed SDK decodes whole; a JSON number is still read.
#[tokio::test]
async fn v1_custom_tax_rate_is_a_decimal_string() {
    let f = fixture("v1-tax-rate").await;
    let created = create_customer(
        &f,
        "Taxed",
        "taxed",
        json!({ "custom_taxes": [
            { "tax_code": "VAT_RED", "name": "Reduced", "rate": 0.055 },
            { "tax_code": "VAT_STD", "name": "Standard", "rate": "0.2" },
        ] }),
    )
    .await;
    let rates = |customer: &Value| -> Vec<Value> {
        customer["custom_taxes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tax| tax["rate"].clone())
            .collect()
    };
    assert_eq!(rates(&created), [json!("0.055"), json!("0.2")], "{created}");
    let listed = f.get("/api/v1/customers?search=Taxed").await;
    assert_eq!(rates(&listed["data"][0]), [json!("0.055"), json!("0.2")]);
}

/// The customer list reads `archived`, and a comma inside a value is part of it: only a list
/// parameter is split on commas. Without `per_page`, the page says the 25 it holds.
#[tokio::test]
async fn v1_customer_list_reads_archived_and_commas() {
    let f = fixture("v1-customer-query").await;
    let acme = create_customer(&f, "Acme, Inc", "acme-inc", json!({})).await;
    let gone = create_customer(&f, "Gone Ltd", "gone-ltd", json!({})).await;
    let gone_uuid = common_domain::ids::CustomerId::parse_base62(gone["id"].as_str().unwrap())
        .unwrap()
        .as_uuid();
    f.sql(&format!(
        "UPDATE customer SET archived_at = now() WHERE id = '{gone_uuid}'"
    ))
    .await;

    let ids = |page: &Value| -> Vec<String> {
        page["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let archived = f.get("/api/v1/customers?archived=true").await;
    assert_eq!(ids(&archived), [gone["id"].as_str().unwrap()], "{archived}");
    let live = f.get("/api/v1/customers?archived=false").await;
    assert!(!ids(&live).contains(&gone["id"].as_str().unwrap().to_owned()));
    assert_eq!(live["pagination_meta"]["per_page"], 25, "{live}");

    for query in [
        "search=Acme,%20Inc",
        "search=Acme%2C%20Inc",
        "search=Acme,%20Inc&archived=",
    ] {
        let found = f.get(&format!("/api/v1/customers?{query}")).await;
        assert_eq!(
            ids(&found),
            [acme["id"].as_str().unwrap()],
            "{query}: {found}"
        );
    }
}

/// A trial sent without `trialing_plan_id`, as the spec allows, is read as `null`.
#[tokio::test]
async fn v1_plan_trial_without_trialing_plan() {
    let f = fixture("v1-trial-plan").await;
    let created = f
        .ok(
            f.client.post(f.url("/api/v1/plans")).json(&json!({
                "name": "Trial without plan",
                "product_family_id": PRODUCT_FAMILY_ID.as_base62(),
                "plan_type": "FREE",
                "status": "ACTIVE",
                "currency": "EUR",
                "components": [],
                "trial": { "duration_days": 7, "is_free": true },
            })),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(created["trial"]["duration_days"], 7, "{created}");
    assert!(created["trial"]["trialing_plan_id"].is_null(), "{created}");
}

/// On a PATCH, a field sent `null` is cleared; one left out is kept.
#[tokio::test]
async fn v1_patch_null_clears_a_field() {
    let f = fixture("v1-patch-null").await;
    let product = f
        .ok(
            f.client.post(f.url("/api/v1/products")).json(&json!({
                "name": "Support",
                "product_family_id": PRODUCT_FAMILY_ID.as_base62(),
                "description": "Business hours",
            })),
            StatusCode::CREATED,
        )
        .await;
    let path = format!("/api/v1/products/{}", product["id"].as_str().unwrap());
    let renamed = f
        .ok(
            f.client
                .patch(f.url(&path))
                .json(&json!({ "name": "Support desk" })),
            StatusCode::OK,
        )
        .await;
    assert_eq!(renamed["description"], "Business hours", "{renamed}");
    f.ok(
        f.client
            .patch(f.url(&path))
            .json(&json!({ "description": null })),
        StatusCode::OK,
    )
    .await;
    let read = f.get(&path).await;
    assert!(read["description"].is_null(), "{read}");
    assert_eq!(read["name"], "Support desk", "{read}");

    let plan = f
        .ok(
            f.client.post(f.url("/api/v1/plans")).json(&json!({
                "name": "Described",
                "description": "To clear",
                "product_family_id": PRODUCT_FAMILY_ID.as_base62(),
                "plan_type": "FREE",
                "status": "ACTIVE",
                "currency": "EUR",
                "components": [],
                "self_service_rank": 3,
            })),
            StatusCode::CREATED,
        )
        .await;
    let path = format!("/api/v1/plans/{}", plan["id"].as_str().unwrap());
    f.ok(
        f.client
            .patch(f.url(&path))
            .json(&json!({ "description": null, "self_service_rank": null })),
        StatusCode::OK,
    )
    .await;
    let read = f.get(&path).await;
    assert!(read["description"].is_null(), "{read}");
    assert!(read["self_service_rank"].is_null(), "{read}");
}

/// The custom property definitions list pages as every v1 list does.
#[tokio::test]
async fn v1_custom_property_definitions_page() {
    let f = fixture("v1-property-pages").await;
    for key in ["region", "segment", "tier"] {
        f.sql(&format!(
            "INSERT INTO custom_property_definition \
             (id, tenant_id, entity_type, key, name, property_type) \
             VALUES (gen_random_uuid(), '{}', 'CUSTOMER', '{key}', '{key}', 'TEXT')",
            TENANT_ID.as_uuid()
        ))
        .await;
    }
    let path = "/api/v1/custom-property-definitions?entity_type=CUSTOMER&per_page=2";
    let first = f.get(path).await;
    assert_eq!(first["data"].as_array().unwrap().len(), 2, "{first}");
    assert_eq!(first["pagination_meta"]["total_items"], 3, "{first}");
    assert_eq!(first["pagination_meta"]["total_pages"], 2, "{first}");
    let second = f.get(&format!("{path}&page=1")).await;
    assert_eq!(second["data"].as_array().unwrap().len(), 1, "{second}");
    let all = f
        .get("/api/v1/custom-property-definitions?entity_type=CUSTOMER")
        .await;
    assert_eq!(all["data"].as_array().unwrap().len(), 3, "{all}");
    assert_eq!(all["pagination_meta"]["per_page"], 25, "{all}");
}

/// What a typed SDK generated from the served v1 spec relies on: every error has a body, the
/// statuses an operation doesn't list fall under `default`, each tagged variant is mapped, a line
/// with sub-lines may leave its quantities out, and a cursor-paged list says how it pages.
#[tokio::test]
async fn v1_spec_declares_what_typed_sdks_read() {
    let f = fixture("v1-spec").await;
    let spec = f.get("/api-docs/openapi.json").await;
    let schemas = &spec["components"]["schemas"];

    for (path, item) in spec["paths"].as_object().unwrap() {
        if !path.starts_with("/api/v1/") {
            continue;
        }
        for (method, operation) in item.as_object().unwrap() {
            let responses = operation["responses"].as_object().unwrap();
            assert_eq!(
                responses["default"]["content"]["application/json"]["schema"]["$ref"],
                "#/components/schemas/RestErrorResponse",
                "{method} {path}"
            );
            for (status, response) in responses {
                if status.starts_with('4') || status.starts_with('5') {
                    assert!(
                        response.get("content").is_some() || response.get("$ref").is_some(),
                        "{method} {path} {status} has no body"
                    );
                }
            }
        }
    }

    let codes = schemas["ErrorCode"]["enum"].as_array().unwrap();
    for code in [
        "RESOURCE_REQUIRED",
        "NOT_SUBSCRIBED",
        "IDEMPOTENCY_KEY_REUSED",
        "STALE_SET",
    ] {
        assert!(codes.contains(&json!(code)), "{code}");
    }

    let mapping = schemas["CreditExhaustedRule"]["discriminator"]["mapping"]
        .as_object()
        .unwrap();
    let mut tags: Vec<&str> = mapping.keys().map(String::as_str).collect();
    tags.sort();
    assert_eq!(tags, ["invoice", "invoice_up_to", "pause"]);
    for reference in mapping.values() {
        let name = reference.as_str().unwrap().rsplit('/').next().unwrap();
        assert!(schemas.get(name).is_some(), "{reference}");
    }

    let line = &schemas["InvoiceLineItem"];
    for field in ["quantity", "unit_price"] {
        assert!(
            !line["required"].as_array().unwrap().contains(&json!(field)),
            "{field}"
        );
    }
    assert_eq!(
        schemas["CustomTaxRate"]["properties"]["rate"]["type"],
        "string"
    );

    let events = &spec["paths"]["/api/v1/usage/customer/{customer_id}/events"]["get"];
    assert_eq!(
        events["x-pagination"]["next_cursor"], "next_cursor",
        "{events}"
    );
}
