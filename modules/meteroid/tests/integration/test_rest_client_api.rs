//! Browser-facing client API (`/api/client/v1`): customer portal token auth, customer
//! isolation, the shapes of API v2 (the entitlement snapshot with its `ETag`, the `POST` check),
//! v2.3.3's `GET` check, the
//! resources and attributes a token claims, CORS and the published spec. Its public routes, read
//! with a publishable key, are `test_rest_client_public`.

use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};

use crate::data::ids::{CUST_SPOTIFY_ID, CUST_UBER_ID, PLAN_LEETCODE_ID, TENANT_ID};
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use common_domain::actor::Actor;
use common_domain::ids::{
    AliasOr, BaseId, CustomerId, EntitlementEntityId, InvoiceId, SavedViewId,
};
use meteroid_grpc::meteroid::api;
use meteroid_store::domain::entitlement_fold::GrantValue;
use meteroid_store::domain::entitlements::{EntitlementNew, EntitlementSpec};
use meteroid_store::jwt_claims::{PortalJwtClaims, PortalScope, ResourceAccess};
use meteroid_store::repositories::EntitlementsInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;

/// What the `POST` checks of the client and of the server answer alike; `as_of` is when each
/// answered.
const CHECK_FIELDS: [&str; 11] = [
    "feature",
    "allowed",
    "reason",
    "value",
    "used",
    "limit",
    "remaining",
    "near_limit",
    "in_overage",
    "levels",
    "usage_source",
];

struct Fixture {
    http: reqwest::Client,
    base: String,
    api_key: String,
    jwt_secret: SecretString,
}

impl Fixture {
    async fn server_get(&self, path: &str) -> Value {
        let res = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .unwrap();
        let status = res.status();
        let body = res.text().await.unwrap();
        assert!(status.is_success(), "{path} {status}: {body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn server_post(&self, path: &str, body: Value) -> Value {
        let res = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = res.status();
        let body = res.text().await.unwrap();
        assert!(status.is_success(), "{path} {status}: {body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn server_put(&self, path: &str, body: Value) -> Value {
        let res = self
            .http
            .put(format!("{}{path}", self.base))
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = res.status();
        let body = res.text().await.unwrap();
        assert!(status.is_success(), "{path} {status}: {body}");
        serde_json::from_str(&body).unwrap()
    }

    /// A client API request with the customer's token.
    fn client(&self, method: Method, path: &str, token: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}/api/client/v1{path}", self.base))
            .bearer_auth(token)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> (StatusCode, HeaderMap, Value) {
        let res = request.send().await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let body = res.text().await.unwrap();
        let body = serde_json::from_str(&body).unwrap_or(Value::String(body));
        (status, headers, body)
    }

    async fn client_post(
        &self,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, HeaderMap, Value) {
        self.send(self.client(Method::POST, path, token).json(&body))
            .await
    }

    async fn mint(&self, customer: CustomerId, body: Value) -> String {
        let minted = self
            .server_post(
                &format!("/api/v1/customers/{}/portal-token", customer.as_base62()),
                body,
            )
            .await;
        minted["token"].as_str().unwrap().to_string()
    }

    fn hand_mint(&self, claims: PortalJwtClaims) -> String {
        claims.encode(&self.jwt_secret).unwrap()
    }

    async fn client_get(&self, path: &str, token: Option<&str>) -> (StatusCode, Value) {
        let request = self.http.get(format!("{}/api/client/v1{path}", self.base));
        let request = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        let res = request.send().await.unwrap();
        let status = res.status();
        let body = res.text().await.unwrap();
        let body = serde_json::from_str(&body).unwrap_or(Value::String(body));
        (status, body)
    }

    async fn client_ok(&self, path: &str, token: &str) -> Value {
        let (status, body) = self.client_get(path, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    /// Refused on every customer route: as v2.3.3 answered on its routes, `{code, message}`,
    /// else as a problem carrying the request id.
    async fn assert_rejected(&self, token: Option<&str>, status: StatusCode, code: &str) {
        for path in [
            "/customer",
            "/entitlements",
            "/subscriptions",
            "/entitlements/sso/check",
        ] {
            let (actual, body) = self.client_get(path, token).await;
            assert_eq!(actual, status, "{path}: {body}");
            assert_eq!(body["code"], code.to_uppercase(), "{path}: {body}");
            assert!(body["message"].is_string(), "{path}: {body}");
            assert!(body.get("status").is_none(), "{path}: {body}");
        }
        let request = self
            .http
            .post(format!("{}/api/client/v1/entitlements/check", self.base))
            .json(&json!({ "feature": "sso" }));
        let request = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        let (actual, _, body) = self.send(request).await;
        assert_eq!(actual, status, "POST /entitlements/check: {body}");
        assert_eq!(body["code"], code, "POST /entitlements/check: {body}");
        assert_eq!(
            body["status"],
            status.as_u16(),
            "POST /entitlements/check: {body}"
        );
        assert!(
            body["request_id"].is_string(),
            "POST /entitlements/check: {body}"
        );
    }
}

fn customer_claims(
    customer: CustomerId,
    scopes: Option<Vec<PortalScope>>,
    expires_in: Option<chrono::Duration>,
) -> PortalJwtClaims {
    PortalJwtClaims::new(
        TENANT_ID,
        ResourceAccess::Customer(customer),
        scopes,
        expires_in,
    )
    .unwrap()
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[tokio::test]
async fn test_rest_client_api() {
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
    let api_key = clients
        .api_tokens
        .clone()
        .create_api_token(tonic::Request::new(
            api::apitokens::v1::CreateApiTokenRequest {
                name: "client-api-key".to_string(),
                ..Default::default()
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .api_key;

    let fx = Fixture {
        http: http_client_tracing::client(),
        base: setup.config.rest_api_external_url.clone(),
        api_key,
        jwt_secret: setup.config.jwt_secret.clone(),
    };

    // Uber gets SSO through its LeetCode subscription, the plan granting it; Spotify has neither.
    fx.server_post(
        "/api/v2/features",
        json!({ "code": "sso", "name": "SSO", "type": { "type": "boolean" } }),
    )
    .await;
    let sso = setup
        .store
        .get_feature_by_id_or_code(AliasOr::Alias("sso".to_owned()), TENANT_ID)
        .await
        .unwrap();
    setup
        .store
        .create_entitlement(
            &Actor::System,
            EntitlementNew {
                tenant_id: TENANT_ID,
                entity: EntitlementEntityId::Plan(PLAN_LEETCODE_ID),
                resource_id: None,
                spec: EntitlementSpec::new(sso.id, GrantValue::Boolean(true)),
            },
        )
        .await
        .unwrap();
    let subscription = fx
        .server_post(
            "/api/v1/subscriptions",
            json!({
                "plan_id": PLAN_LEETCODE_ID.as_base62(),
                "customer_id_or_alias": CUST_UBER_ID.as_base62(),
                "start_date": chrono::Utc::now().date_naive(),
                "activation_condition": "ON_START",
                "charge_automatically": false,
            }),
        )
        .await;
    let subscription_id = subscription["id"].as_str().unwrap();

    let uber_token = fx
        .mint(
            CUST_UBER_ID,
            json!({ "scopes": ["read"], "expires_in_seconds": 3600 }),
        )
        .await;
    let spotify_token = fx.mint(CUST_SPOTIFY_ID, json!({})).await;

    // Customer: who it is, as API v2 reads the customer, nothing the merchant keeps to itself.
    let customer = fx.client_ok("/customer", &uber_token).await;
    let server_customer = fx
        .server_get(&format!("/api/v2/customers/{}", CUST_UBER_ID.as_base62()))
        .await;
    // v2.3.3's fields, kept deprecated: `billing_email` beside `email`, `alias` beside
    // `external_id`.
    assert_eq!(customer["billing_email"], server_customer["email"]);
    assert_eq!(customer["alias"], server_customer["external_id"]);
    for field in keys(&customer) {
        if field == "billing_email" || field == "alias" {
            continue;
        }
        assert!(
            [
                "external_id",
                "currency",
                "email",
                "first_name",
                "id",
                "last_name",
                "name",
                "type"
            ]
            .contains(&field),
            "{field}"
        );
        assert_eq!(customer[field], server_customer[field], "{field}");
    }
    assert_eq!(customer["id"], CUST_UBER_ID.as_base62());
    assert_eq!(customer["name"], "Uber");
    assert_eq!(customer["type"], "company");

    // Entitlements: the server API's snapshot of the customer, unchanged, with its etag, and
    // v2.3.3's list beside it.
    let uber = CUST_UBER_ID.as_base62();
    let (status, headers, entitlements) = fx
        .send(fx.client(Method::GET, "/entitlements", &uber_token))
        .await;
    assert_eq!(status, StatusCode::OK, "{entitlements}");
    let server_entitlements = fx
        .server_get(&format!("/api/v2/customers/{uber}/entitlements"))
        .await;
    let mut snapshot = entitlements.clone();
    let v2_3_3_list = snapshot
        .as_object_mut()
        .unwrap()
        .remove("data")
        .expect("v2.3.3's list");
    assert_eq!(snapshot, server_entitlements);
    assert!(
        v2_3_3_list
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["feature"]["code"] == "sso"),
        "{v2_3_3_list}"
    );
    let etag = entitlements["etag"].as_str().unwrap();
    assert_eq!(
        headers.get("etag").and_then(|v| v.to_str().ok()),
        Some(format!("\"{etag}\"").as_str())
    );
    let sso_entitlement = entitlements["entitlements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["feature"]["code"] == "sso")
        .expect("the subscribed plan grants sso");
    assert_eq!(sso_entitlement["value"], json!({ "type": "on" }));
    let (status, _, unchanged) = fx
        .send(
            fx.client(Method::GET, "/entitlements", &uber_token)
                .header("if-none-match", format!("\"{etag}\"")),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_MODIFIED, "{unchanged}");

    // The `GET` check is v2.3.3's: the token's customer, answered as the server API v1 answers
    // it, with its `{code, message}` errors.
    let server_v1_check = fx
        .server_get(&format!("/api/v1/customers/{uber}/entitlements/sso/check"))
        .await;
    let (status, headers, by_query) = fx
        .send(fx.client(Method::GET, "/entitlements/sso/check", &uber_token))
        .await;
    assert_eq!(status, StatusCode::OK, "{by_query}");
    assert!(headers.get("deprecation").is_none());
    assert_eq!(by_query["has_access"], true, "{by_query}");
    assert_eq!(by_query["allowed"], true, "{by_query}");
    assert_eq!(by_query["reason"], "WITHIN_LIMIT", "{by_query}");
    assert_eq!(by_query["limits"], json!([]), "{by_query}");
    assert!(by_query["as_of"].is_string(), "{by_query}");
    assert!(by_query["lag_ms"].is_i64(), "{by_query}");
    assert!(by_query["exact"].is_boolean(), "{by_query}");
    assert_eq!(by_query["feature"]["code"], "sso");
    let mut answered = by_query.clone();
    let mut expected = server_v1_check.clone();
    for answer in [&mut answered, &mut expected] {
        answer.as_object_mut().unwrap().remove("as_of");
    }
    assert_eq!(answered, expected);
    let (status, headers, scoped) = fx
        .send(fx.client(
            Method::GET,
            &format!("/entitlements/sso/check?subscription_id={subscription_id}&requested=2"),
            &uber_token,
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    assert_eq!(scoped["has_access"], true, "{scoped}");
    assert!(headers.get("deprecation").is_some());
    // `group` is refused, as the server API v1 refuses it: no limit is grouped since the upgrade.
    for path in [
        format!("/api/v1/customers/{uber}/entitlements/sso/check?group[site]=x"),
        "/api/client/v1/entitlements/sso/check?group[site]=x".to_owned(),
    ] {
        let request = fx.http.get(format!("{}{path}", fx.base));
        let token = if path.starts_with("/api/client/") {
            &uber_token
        } else {
            &fx.api_key
        };
        let (status, _, grouped) = fx.send(request.bearer_auth(token)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {grouped}");
        assert_eq!(grouped["code"], "BAD_REQUEST", "{path}: {grouped}");
        assert!(
            grouped["message"]
                .as_str()
                .is_some_and(|message| message.contains("group[site]")),
            "{path}: {grouped}"
        );
    }
    let (status, refused) = fx
        .client_get("/entitlements/no-such-feature/check", Some(&uber_token))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert_eq!(refused["code"], "NOT_FOUND", "{refused}");
    assert!(refused["message"].is_string(), "{refused}");
    assert!(refused.get("status").is_none(), "{refused}");
    let spotify_check = fx
        .client_ok("/entitlements/sso/check", &spotify_token)
        .await;
    assert_eq!(spotify_check["has_access"], false, "{spotify_check}");
    assert_eq!(spotify_check["reason"], "NO_ENTITLEMENT", "{spotify_check}");
    let spotify = CUST_SPOTIFY_ID.as_base62();
    let (status, refused) = fx
        .client_get(
            &format!("/entitlements/sso/check?subscription_id={subscription_id}"),
            Some(&spotify_token),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "another customer's subscription: {refused}"
    );
    assert_eq!(refused["code"], "BAD_REQUEST", "{refused}");
    let (status, refused) = fx
        .client_get(
            "/entitlements/sso/check?resources[site_id]=s1",
            Some(&uber_token),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["code"], "BAD_REQUEST", "{refused}");

    // The `POST` check is API v2's: the token's customer, answered as the server API v2 answers.
    let server_check = fx
        .server_get(&format!("/api/v2/customers/{uber}/entitlements/sso/check"))
        .await;
    assert_eq!(server_check["allowed"], true, "{server_check}");
    let (status, headers, by_body) = fx
        .client_post(
            "/entitlements/check",
            &uber_token,
            json!({ "feature": "sso" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{by_body}");
    assert!(headers.get("deprecation").is_none());
    for key in CHECK_FIELDS {
        assert_eq!(by_body[key], server_check[key], "POST {key}");
    }
    assert_eq!(by_body["value"], json!({ "type": "on" }));
    assert!(by_body.get("reason").is_none(), "{by_body}");
    assert!(by_body.get("has_access").is_none(), "{by_body}");
    let (status, _, refused) = fx
        .client_post(
            "/entitlements/check",
            &uber_token,
            json!({ "feature": "no-such-feature" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert_eq!(refused["code"], "not_found", "{refused}");
    let spotify_check = fx
        .server_get(&format!(
            "/api/v2/customers/{spotify}/entitlements/sso/check"
        ))
        .await;
    assert_eq!(spotify_check["reason"], "not_entitled", "{spotify_check}");

    // `explain` and `current_count` take a secret key.
    for path in [
        "/entitlements/sso/check?explain=true",
        "/entitlements/sso/check?current_count=1",
    ] {
        let (status, body) = fx.client_get(path, Some(&uber_token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert_eq!(body["code"], "FORBIDDEN", "{path}: {body}");
    }
    for body in [
        json!({ "feature": "sso", "explain": true }),
        json!({ "feature": "sso", "current_count": "1" }),
    ] {
        let (status, _, refused) = fx
            .client_post("/entitlements/check", &uber_token, body.clone())
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}: {refused}");
        assert_eq!(refused["code"], "forbidden", "{body}: {refused}");
    }

    // The `POST` takes API v2's inputs: v1's, and the inputs no check takes any more, are
    // refused.
    let (status, body) = fx
        .client_get("/entitlements?resources[site_id]=s1", Some(&uber_token))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "BAD_REQUEST", "{body}");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|message| message.contains("resource=res_")),
        "{body}"
    );
    for body in [
        json!({ "feature": "sso", "subscription_id": subscription_id }),
        json!({ "feature": "sso", "resources": { "site_id": "s1" } }),
    ] {
        let (status, _, refused) = fx
            .client_post("/entitlements/check", &uber_token, body.clone())
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {refused}");
    }
    let (status, _, unknown) = fx
        .client_post(
            "/entitlements/check",
            &uber_token,
            json!({ "feature": "sso", "group": { "region": "eu" } }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{unknown}");

    // A token names only what it claims: its resource and attributes, run whole when the request
    // names none; without claims, the customer only.
    fx.server_post(
        "/api/v2/resource-types",
        json!({
            "code": "site",
            "name": "Site",
            "plural_name": "Sites",
            "keys": ["site_id"],
            "attributes": { "environment": ["production", "staging"] },
        }),
    )
    .await;
    let s1 = fx
        .server_put(
            &format!("/api/v2/customers/{uber}/resources/site/s1"),
            json!({}),
        )
        .await;
    let claimed = fx
        .server_post(
            &format!("/api/v2/customers/{uber}/portal-token"),
            json!({
                "resource": { "type": "site", "key": "s1" },
                "attributes": { "site.environment": "staging" },
            }),
        )
        .await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let on_s1 = fx.client_ok("/entitlements", &claimed).await;
    assert_eq!(
        on_s1["resource"],
        json!({ "type": "site", "key": "s1", "id": s1["id"] }),
        "{on_s1}"
    );
    let named = fx
        .client_ok(
            "/entitlements?resource[type]=site&resource[key]=s1",
            &claimed,
        )
        .await;
    assert_eq!(named["resource"], on_s1["resource"], "{named}");
    let s1_id = s1["id"].as_str().unwrap();
    let by_id = fx
        .client_ok(&format!("/entitlements?resource={s1_id}"), &claimed)
        .await;
    assert_eq!(by_id["resource"], on_s1["resource"], "{by_id}");
    fx.client_ok(
        "/entitlements/sso/check?resource[type]=site&resource[key]=s1",
        &claimed,
    )
    .await;
    let (status, _, body) = fx
        .client_post(
            "/entitlements/check",
            &claimed,
            json!({ "feature": "sso", "resource": { "type": "site", "key": "s1" } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (path, code) in [
        (
            "/entitlements?resource[type]=site&resource[key]=s2",
            "FORBIDDEN",
        ),
        (
            "/entitlements?attributes[site.environment]=production",
            "FORBIDDEN",
        ),
        (
            "/entitlements/sso/check?resource[type]=site&resource[key]=s2",
            "FORBIDDEN",
        ),
    ] {
        let (status, body) = fx.client_get(path, Some(&claimed)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        assert_eq!(body["code"], code, "{path}: {body}");
    }
    for path in [
        "/entitlements?resource[type]=site&resource[key]=s1",
        "/entitlements/sso/check?resource[type]=site&resource[key]=s1",
    ] {
        let (status, body) = fx.client_get(path, Some(&uber_token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }
    let (status, _, body) = fx
        .client_post(
            "/entitlements/check",
            &uber_token,
            json!({ "feature": "sso", "resource": { "type": "site", "key": "s1" } }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // Subscriptions: as v2.3.3 listed them, unpaged, each with API v2's summary less what only
    // the merchant reads.
    let subscriptions = fx.client_ok("/subscriptions", &uber_token).await;
    assert_eq!(keys(&subscriptions), ["data"], "{subscriptions}");
    let listed = subscriptions["data"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{subscriptions}");
    let listed = &listed[0];
    // v2.3.3's flat fields, kept deprecated beside the nested ones.
    const V2_3_3_FIELDS: [&str; 8] = [
        "plan_id",
        "plan_name",
        "plan_version",
        "billing_period",
        "start_date",
        "end_date",
        "current_period_start",
        "current_period_end",
    ];
    let mut listed_keys = keys(listed);
    listed_keys.retain(|key| *key != "trial" && !V2_3_3_FIELDS.contains(key));
    assert_eq!(
        listed_keys,
        [
            "cadence",
            "currency",
            "current_period",
            "dates",
            "id",
            "plan",
            "status",
        ]
    );
    let summary = fx
        .server_get(&format!("/api/v2/subscriptions/{subscription_id}/summary"))
        .await;
    for field in keys(listed) {
        if ["plan", "status"].contains(&field) || V2_3_3_FIELDS.contains(&field) {
            continue;
        }
        assert_eq!(listed[field], summary[field], "{field}");
    }
    assert_eq!(
        listed["status"],
        summary["status"].as_str().unwrap().to_uppercase(),
        "v2.3.3's status"
    );
    assert_eq!(listed["plan_name"], "LeetCode");
    assert_eq!(listed["plan_version"], listed["plan"]["version"]);
    assert_eq!(listed["billing_period"], "MONTHLY");
    assert_eq!(listed["start_date"], listed["dates"]["start_date"]);
    assert_eq!(listed["end_date"], listed["dates"]["end_date"]);
    assert_eq!(
        listed["current_period_start"],
        listed["current_period"]["start"]
    );
    assert!(listed["plan_id"].as_str().is_some_and(|id| !id.is_empty()));
    for field in ["code", "version", "option"] {
        assert_eq!(
            listed["plan"][field], summary["plan"][field],
            "plan.{field}"
        );
    }
    assert_eq!(listed["id"], subscription_id);
    assert_eq!(listed["plan"]["name"], "LeetCode");
    assert_eq!(listed["cadence"], "monthly");
    for internal in [
        "mrr",
        "invoicing",
        "custom_properties",
        "resource_id",
        "resource",
        "customer",
    ] {
        assert!(listed.get(internal).is_none(), "{internal}: {listed}");
    }

    // Another customer's token only ever sees that customer, whatever the query says.
    let spotify = fx
        .client_ok(
            &format!("/customer?customer_id={}", CUST_UBER_ID.as_base62()),
            &spotify_token,
        )
        .await;
    assert_eq!(spotify["id"], CUST_SPOTIFY_ID.as_base62());
    let spotify_subscriptions = fx.client_ok("/subscriptions", &spotify_token).await;
    assert_eq!(spotify_subscriptions, json!({ "data": [] }));
    let spotify_entitlements = fx.client_ok("/entitlements", &spotify_token).await;
    assert!(
        spotify_entitlements["entitlements"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["feature"]["code"] == "sso")
            .all(|e| e.get("value").is_none()),
        "{spotify_entitlements}"
    );

    // `manage` implies `read`, and legacy tokens (no scopes, no aud) keep full access.
    let manage_only = fx.hand_mint(customer_claims(
        CUST_UBER_ID,
        Some(vec![PortalScope::Manage]),
        Some(chrono::Duration::hours(1)),
    ));
    fx.client_ok("/customer", &manage_only).await;
    let mut legacy = customer_claims(CUST_UBER_ID, None, Some(chrono::Duration::hours(1)));
    legacy.scopes = None;
    legacy.aud = None;
    let legacy = fx.hand_mint(legacy);
    assert_eq!(fx.client_ok("/customer", &legacy).await, customer);

    // Expired: TOKEN_EXPIRED only when the signature is valid.
    let expired_claims = customer_claims(
        CUST_UBER_ID,
        Some(vec![PortalScope::Read]),
        Some(chrono::Duration::minutes(-1)),
    );
    let expired = fx.hand_mint(expired_claims.clone());
    fx.assert_rejected(Some(&expired), StatusCode::UNAUTHORIZED, "token_expired")
        .await;
    let forged_expired = expired_claims
        .encode(&SecretString::new("not-the-secret".into()))
        .unwrap();
    fx.assert_rejected(
        Some(&forged_expired),
        StatusCode::UNAUTHORIZED,
        "unauthorized",
    )
    .await;

    // Stored tokens: expired, for another resource, or unknown.
    let stored_expired = setup
        .store
        .customer_portal_token(
            TENANT_ID,
            CUST_UBER_ID,
            chrono::Duration::minutes(-1),
            Some(vec![PortalScope::Read]),
            false,
            Default::default(),
        )
        .await
        .unwrap()
        .token;
    fx.assert_rejected(
        Some(&stored_expired),
        StatusCode::UNAUTHORIZED,
        "token_expired",
    )
    .await;
    let dashboard_token = setup
        .store
        .dashboard_portal_token(TENANT_ID, SavedViewId::new())
        .await
        .unwrap();
    fx.assert_rejected(Some(&dashboard_token), StatusCode::FORBIDDEN, "forbidden")
        .await;
    fx.assert_rejected(
        Some(&"A".repeat(32)),
        StatusCode::UNAUTHORIZED,
        "unauthorized",
    )
    .await;

    // Tokens without `exp` are refused, whatever their resource.
    let never_expires = fx.hand_mint(customer_claims(CUST_UBER_ID, None, None));
    fx.assert_rejected(
        Some(&never_expires),
        StatusCode::UNAUTHORIZED,
        "unauthorized",
    )
    .await;
    let invoice_token = fx.hand_mint(
        PortalJwtClaims::new(
            TENANT_ID,
            ResourceAccess::Invoice(InvoiceId::new()),
            None,
            None,
        )
        .unwrap(),
    );
    fx.assert_rejected(
        Some(&invoice_token),
        StatusCode::UNAUTHORIZED,
        "unauthorized",
    )
    .await;

    // A valid token for another resource, or without a read scope, is forbidden.
    let expiring_invoice_token = fx.hand_mint(
        PortalJwtClaims::new(
            TENANT_ID,
            ResourceAccess::Invoice(InvoiceId::new()),
            None,
            Some(chrono::Duration::hours(1)),
        )
        .unwrap(),
    );
    fx.assert_rejected(
        Some(&expiring_invoice_token),
        StatusCode::FORBIDDEN,
        "forbidden",
    )
    .await;
    let no_scopes = fx.hand_mint(customer_claims(
        CUST_UBER_ID,
        Some(vec![]),
        Some(chrono::Duration::hours(1)),
    ));
    fx.assert_rejected(Some(&no_scopes), StatusCode::FORBIDDEN, "forbidden")
        .await;

    // Tenant API keys, dashboard sessions and garbage never reach the client API.
    fx.assert_rejected(Some(&fx.api_key), StatusCode::UNAUTHORIZED, "unauthorized")
        .await;
    fx.assert_rejected(Some(&auth.token), StatusCode::UNAUTHORIZED, "unauthorized")
        .await;
    fx.assert_rejected(Some("not-a-jwt"), StatusCode::UNAUTHORIZED, "unauthorized")
        .await;
    fx.assert_rejected(None, StatusCode::UNAUTHORIZED, "unauthorized")
        .await;

    // A portal token is not an API key on the server API.
    let res = fx
        .http
        .get(format!(
            "{}/api/v1/customers/{}",
            fx.base,
            CUST_UBER_ID.as_base62()
        ))
        .bearer_auth(&uber_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // CORS: the SDK's version header is allowed and rate-limit headers are readable.
    let preflight = fx
        .http
        .request(
            reqwest::Method::OPTIONS,
            format!("{}/api/client/v1/entitlements", fx.base),
        )
        .header("origin", "https://app.acme.example")
        .header("access-control-request-method", "GET")
        .header(
            "access-control-request-headers",
            "authorization,meteroid-version",
        )
        .send()
        .await
        .unwrap();
    assert!(preflight.status().is_success(), "{}", preflight.status());
    let allowed = preflight
        .headers()
        .get("access-control-allow-headers")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(allowed.contains("meteroid-version"), "{allowed}");

    let res = fx
        .http
        .get(format!("{}/api/client/v1/entitlements", fx.base))
        .bearer_auth(&uber_token)
        .header("origin", "https://app.acme.example")
        .send()
        .await
        .unwrap();
    assert_eq!(
        res.headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("https://app.acme.example")
    );
    let exposed = res
        .headers()
        .get("access-control-expose-headers")
        .unwrap()
        .to_str()
        .unwrap();
    for header in [
        "retry-after",
        "ratelimit-limit",
        "ratelimit-remaining",
        "ratelimit-reset",
        "request-id",
        "meteroid-version",
    ] {
        assert!(exposed.contains(header), "{header} not in {exposed}");
    }

    // Spec: the client API is published on its own, and only there. Its entitlement check is core's
    // (ADR 0011 §3.14).
    let client_spec = fx.server_get("/api-docs/client/openapi.json").await;
    let mut client_paths = keys(&client_spec["paths"]);
    client_paths.sort_unstable();
    assert_eq!(
        client_paths,
        [
            "/api/client/v1/customer",
            "/api/client/v1/entitlements",
            "/api/client/v1/entitlements/check",
            "/api/client/v1/entitlements/{feature}/check",
            "/api/client/v1/pricing-pages/{family_code}",
            "/api/client/v1/subscriptions",
        ]
    );
    assert!(client_spec["components"]["securitySchemes"]["customer_token"].is_object());
    assert!(client_spec["components"]["securitySchemes"]["publishable_key"].is_object());
    assert!(client_spec["components"]["schemas"]["Problem"].is_object());
    let get_check = &client_spec["paths"]["/api/client/v1/entitlements/{feature}/check"]["get"];
    let answered = get_check["responses"]["200"]["content"]["application/json"]["schema"]["$ref"]
        .as_str()
        .unwrap();
    let v1_check =
        &client_spec["components"]["schemas"][answered.trim_start_matches("#/components/schemas/")];
    for field in ["has_access", "reason", "limits", "as_of", "lag_ms", "exact"] {
        assert!(
            v1_check["required"]
                .as_array()
                .is_some_and(|required| required.contains(&json!(field))),
            "{field}: {v1_check}"
        );
    }
    let server_spec = fx.server_get("/api-docs/openapi.json").await;
    assert!(
        keys(&server_spec["paths"])
            .iter()
            .all(|path| !path.starts_with("/api/client/"))
    );
}
