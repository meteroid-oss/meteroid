//! The client API v2 (`/api/client/v2`): a customer token minted on API v2 reads the customer's
//! own resources in API v2's conventions (prefixed ids, problems, cursor pages), another
//! customer's are not found, a read token cannot act, and the pricing page answers a publishable
//! key anonymously and a customer token with its place on the ladder.

use reqwest::header::{CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::data::ids::{
    CUST_SPOTIFY_ID, CUST_UBER_ID, PLAN_LEETCODE_ID, PLAN_NOTION_ID, PRODUCT_FAMILY_ID,
};
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use common_domain::ids::{BaseId, CustomerId};
use meteroid_grpc::meteroid::api::apitokens::v1::{
    CreateApiTokenRequest, CreatePublishableKeyRequest,
};

struct Fixture {
    http: reqwest::Client,
    base: String,
    secret_key: String,
}

impl Fixture {
    async fn send(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, reqwest::header::HeaderMap, Value) {
        let mut request = self.http.request(method, format!("{}{path}", self.base));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let res = request.send().await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let text = res.text().await.unwrap();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        (status, headers, body)
    }

    async fn server(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let (status, _, body) = self.send(method, path, Some(&self.secret_key), body).await;
        assert!(status.is_success(), "{path} {status}: {body}");
        body
    }

    async fn mint(&self, customer: CustomerId, body: Value) -> Value {
        self.server(
            Method::POST,
            &format!("/api/v2/customers/{}/portal-token", customer.as_base62()),
            Some(body),
        )
        .await
    }

    async fn get(
        &self,
        path: &str,
        token: &str,
    ) -> (StatusCode, reqwest::header::HeaderMap, Value) {
        self.send(
            Method::GET,
            &format!("/api/client/v2{path}"),
            Some(token),
            None,
        )
        .await
    }

    async fn ok(&self, path: &str, token: &str) -> Value {
        let (status, _, body) = self.get(path, token).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    async fn post(&self, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        let (status, _, body) = self
            .send(
                Method::POST,
                &format!("/api/client/v2{path}"),
                Some(token),
                Some(body),
            )
            .await;
        (status, body)
    }
}

fn assert_problem(
    headers: &reqwest::header::HeaderMap,
    body: &Value,
    status: StatusCode,
    code: &str,
) {
    assert_eq!(
        headers.get(CONTENT_TYPE).unwrap().to_str().unwrap(),
        "application/problem+json",
        "{body}"
    );
    assert_eq!(body["status"], status.as_u16(), "{body}");
    assert_eq!(body["code"], code, "{body}");
}

#[tokio::test]
async fn test_rest_client_api_v2() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let mut api_tokens = clients.api_tokens.clone();
    let secret_key = api_tokens
        .create_api_token(tonic::Request::new(CreateApiTokenRequest {
            name: "server".to_string(),
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner()
        .api_key;
    let publishable_key = api_tokens
        .create_publishable_key(tonic::Request::new(CreatePublishableKeyRequest {
            name: "pricing page".to_string(),
            allowed_origins: vec![],
        }))
        .await
        .unwrap()
        .into_inner()
        .details
        .unwrap()
        .publishable_key
        .unwrap();
    let fx = Fixture {
        http: http_client_tracing::client(),
        base: setup.config.rest_api_external_url.clone(),
        secret_key,
    };

    let subscription = fx
        .server(
            Method::POST,
            "/api/v1/subscriptions",
            Some(json!({
                "plan_id": PLAN_LEETCODE_ID.as_base62(),
                "customer_id_or_alias": CUST_UBER_ID.as_base62(),
                "start_date": chrono::Utc::now().date_naive(),
                "activation_condition": "ON_START",
                "charge_automatically": false,
            })),
        )
        .await;
    let server_subscription = fx
        .server(
            Method::GET,
            &format!(
                "/api/v2/subscriptions/{}",
                subscription["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    let subscription_id = server_subscription["id"].as_str().unwrap().to_string();

    let minted = fx
        .mint(
            CUST_UBER_ID,
            json!({ "scopes": ["read"], "expires_in": 3600 }),
        )
        .await;
    assert_eq!(minted["api_url"], fx.base);
    let uber_read = minted["token"].as_str().unwrap().to_string();
    let uber = fx.mint(CUST_UBER_ID, json!({})).await["token"]
        .as_str()
        .unwrap()
        .to_string();
    let spotify = fx.mint(CUST_SPOTIFY_ID, json!({})).await["token"]
        .as_str()
        .unwrap()
        .to_string();

    // The customer, as API v2 names it.
    let customer = fx.ok("/customer", &uber_read).await;
    let server_customer = fx
        .server(
            Method::GET,
            &format!("/api/v2/customers/{}", CUST_UBER_ID.as_base62()),
            None,
        )
        .await;
    assert_eq!(customer["id"], server_customer["id"]);
    assert!(
        customer["id"].as_str().unwrap().starts_with("cus_"),
        "{customer}"
    );
    assert_eq!(customer["name"], "Uber");
    assert!(
        customer.get("billing_email").is_none(),
        "no v2.3.3 alias: {customer}"
    );
    assert!(
        customer.get("alias").is_none(),
        "no v2.3.3 alias: {customer}"
    );

    // Subscriptions: a cursor page of the customer's own, then one whole.
    let page = fx.ok("/subscriptions", &uber_read).await;
    let listed = page["data"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{page}");
    assert_eq!(listed[0]["id"], subscription_id);
    assert!(page.get("next_cursor").is_some(), "{page}");
    assert!(
        fx.ok("/subscriptions", &spotify).await["data"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let whole = fx
        .ok(&format!("/subscriptions/{subscription_id}"), &uber_read)
        .await;
    assert_eq!(whole["id"], subscription_id);
    assert_eq!(whole["plan"]["id"], server_subscription["plan"]["id"]);
    assert!(whole["actions"].is_object(), "{whole}");

    let (status, headers, body) = fx
        .get(&format!("/subscriptions/{subscription_id}"), &spotify)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_problem(&headers, &body, status, "not_found");

    // Invoices, payment methods and wallets: pages, empty for this customer.
    for path in ["/invoices", "/payment-methods"] {
        let page = fx.ok(path, &uber_read).await;
        assert!(page["data"].is_array(), "{path}: {page}");
        assert!(page.get("next_cursor").is_some(), "{path}: {page}");
    }
    assert!(fx.ok("/wallets", &uber_read).await["data"].is_array());

    // Entitlements: the snapshot revalidates by its ETag; the GET check answers a feature.
    let (status, headers, _) = fx.get("/entitlements", &uber_read).await;
    assert_eq!(status, StatusCode::OK);
    let etag = headers.get(ETAG).unwrap().to_str().unwrap().to_string();
    let res = fx
        .http
        .get(format!("{}/api/client/v2/entitlements", fx.base))
        .bearer_auth(&uber_read)
        .header(IF_NONE_MATCH, &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_MODIFIED);
    let (status, _, body) = fx
        .get("/entitlements/no-such-feature/check", &uber_read)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // A read token checks, but does not act.
    let (status, body) = fx
        .post(
            "/entitlements/check",
            &uber_read,
            json!({ "feature": "no-such-feature" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a check is a read: {body}");
    let (status, body) = fx
        .post(
            "/feature-requests",
            &uber_read,
            json!({ "items": [{ "type": "plan", "plan": "business" }] }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "forbidden", "{body}");
    assert!(fx.ok("/feature-requests", &uber).await["data"].is_array());

    // Credentials: none, a secret key, or a publishable key on a customer route are refused.
    let (status, headers, body) = fx
        .send(Method::GET, "/api/client/v2/customer", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_problem(&headers, &body, status, "unauthorized");
    for key in [fx.secret_key.as_str(), publishable_key.as_str()] {
        let (status, _, body) = fx.get("/customer", key).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    }

    // The pricing page: the same for every visitor with a publishable key, with the customer's
    // place with its token. LeetCode, the customer's, below Notion on the ladder.
    for (plan, rank) in [(PLAN_LEETCODE_ID, 1), (PLAN_NOTION_ID, 2)] {
        fx.server(
            Method::PATCH,
            &format!("/api/v2/plans/{}", plan.as_base62()),
            Some(json!({ "listing": { "self_serve_rank": rank } })),
        )
        .await;
    }
    let notion = fx
        .server(
            Method::GET,
            &format!("/api/v2/plans/{}", PLAN_NOTION_ID.as_base62()),
            None,
        )
        .await;
    let server_page = fx
        .server(
            Method::GET,
            &format!("/api/v2/pricing-pages/{}", PRODUCT_FAMILY_ID.as_base62()),
            None,
        )
        .await;
    let family = server_page["family"]["code"].as_str().unwrap().to_string();
    let page_path = format!("/pricing-pages/{family}");
    let anonymous = fx.ok(&page_path, &publishable_key).await;
    assert_eq!(anonymous, server_page);
    assert!(anonymous.get("customer").is_none());

    let placed = fx.ok(&page_path, &uber_read).await;
    let leetcode = fx
        .server(
            Method::GET,
            &format!("/api/v2/plans/{}", PLAN_LEETCODE_ID.as_base62()),
            None,
        )
        .await;
    let code = leetcode["code"].as_str().unwrap();
    assert_eq!(
        placed["customer"]["subscription"]["id"], subscription_id,
        "{placed}"
    );
    let eligibility = placed["customer"]["eligibility"].as_object().unwrap();
    assert_eq!(eligibility[code], "current", "{placed}");
    assert_eq!(
        eligibility[notion["code"].as_str().unwrap()],
        "upgrade",
        "{placed}"
    );
    assert_eq!(
        eligibility.len(),
        server_page["cards"].as_array().unwrap().len()
    );

    // Without a family: the customer's subscription's, else the tenant's default.
    assert_eq!(fx.ok("/pricing-page", &publishable_key).await, anonymous);
    assert_eq!(fx.ok("/pricing-page", &uber_read).await, placed);
    let default_page = fx.ok("/pricing-page", &spotify).await;
    assert_eq!(
        default_page["family"]["code"],
        family.as_str(),
        "{default_page}"
    );

    let unplaced = fx.ok(&page_path, &spotify).await;
    assert!(
        unplaced["customer"].get("subscription").is_none(),
        "{unplaced}"
    );
    assert!(
        unplaced["customer"]["eligibility"]
            .as_object()
            .unwrap()
            .is_empty()
    );

    // Usage per metric over the current period, the customer's own subscription only.
    let usage = fx
        .ok(
            &format!("/subscriptions/{subscription_id}/usage"),
            &uber_read,
        )
        .await;
    assert!(usage["metrics"].is_array(), "{usage}");
    let (status, headers, body) = fx
        .get(&format!("/subscriptions/{subscription_id}/usage"), &spotify)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_problem(&headers, &body, status, "not_found");

    // A self-service plan change, LeetCode to Notion (seats instead of a flat fee: a downgrade,
    // at the period's end): previewed with a read token, confirmed with `manage` only, another
    // customer's subscription not found.
    let change_path = format!("/subscriptions/{subscription_id}/plan-change");
    let preview_path = format!("{change_path}/preview");
    let to_notion = json!({ "plan": notion["code"] });
    let (status, preview) = fx.post(&preview_path, &uber_read, to_notion.clone()).await;
    assert_eq!(status, StatusCode::OK, "a preview is a read: {preview}");
    assert_eq!(preview["direction"], "downgrade", "{preview}");
    assert_eq!(preview["applies_now"], false, "{preview}");
    assert_eq!(preview["plan"]["id"], notion["id"], "{preview}");
    assert_eq!(preview["plan"]["code"], notion["code"], "{preview}");
    assert!(preview["effective_date"].is_string(), "{preview}");
    let charges = preview["charges"].as_array().unwrap();
    assert!(!charges.is_empty(), "{preview}");
    assert!(
        charges
            .iter()
            .all(|c| ["added", "changed", "removed"].contains(&c["type"].as_str().unwrap())),
        "{preview}"
    );
    assert!(preview.get("proration").is_none(), "{preview}");
    let (status, body) = fx.post(&preview_path, &spotify, to_notion.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "not_found", "{body}");
    let (status, body) = fx
        .post(&preview_path, &uber_read, json!({ "plan": "no-such-plan" }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["errors"][0]["path"], "/plan", "{body}");

    let (status, body) = fx.post(&change_path, &uber_read, to_notion.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "forbidden", "{body}");
    let (status, body) = fx.post(&change_path, &spotify, to_notion.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, changed) = fx.post(&change_path, &uber, to_notion.clone()).await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["status"], "scheduled", "{changed}");
    assert_eq!(changed["direction"], "downgrade", "{changed}");
    assert_eq!(
        changed["effective_date"], preview["effective_date"],
        "{changed}"
    );
    assert!(
        changed["scheduled_change"]
            .as_str()
            .unwrap()
            .starts_with("sev_"),
        "{changed}"
    );
    assert!(changed.get("checkout_url").is_none(), "{changed}");
    // Another change waits for the scheduled one.
    let (status, body) = fx.post(&preview_path, &uber_read, to_notion).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "subscription_change_pending", "{body}");

    // The published document.
    let (status, _, spec) = fx
        .send(Method::GET, "/api-docs/client/v2/openapi.json", None, None)
        .await;
    assert_eq!(status, StatusCode::OK, "{spec}");
    assert!(spec["paths"]["/api/client/v2/subscriptions/{id}"]["get"].is_object());
    assert!(
        spec["paths"]["/api/client/v2/subscriptions/{id}/plan-change/preview"]["post"].is_object()
    );
    assert!(spec["paths"]["/api/client/v2/subscriptions/{id}/usage"]["get"].is_object());
    assert!(spec["paths"]["/api/client/v2/pricing-page"]["get"].is_object());
    assert!(spec["components"]["securitySchemes"]["publishable_key"].is_object());
}
