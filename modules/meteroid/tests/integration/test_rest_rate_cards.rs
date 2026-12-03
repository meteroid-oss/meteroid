//! The `/api/v2/rate-cards` REST surface: a money card per 1M tokens, its rates in two
//! currencies set in one dated batch, a key removed from a later day, read back by id or code.
//! (API v1 is frozen at v2.3.3, which had no rate card route.)
use crate::data::ids::METRIC_BANDWIDTH;
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::{MeteroidSetup, SeedLevel};
use meteroid_grpc::meteroid::api;
use reqwest::StatusCode;
use serde_json::{Value, json};

struct Fixture {
    setup: MeteroidSetup,
    client: reqwest::Client,
    api_key: String,
}

impl Fixture {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.setup.config.rest_api_external_url)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> (StatusCode, Value) {
        let response = request.bearer_auth(&self.api_key).send().await.unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        (
            status,
            serde_json::from_str(&body).unwrap_or(Value::String(body)),
        )
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.send(self.client.get(self.url(path))).await
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(self.client.post(self.url(path)).json(&body))
            .await
    }

    async fn patch(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(self.client.patch(self.url(path)).json(&body))
            .await
    }
}

async fn fixture() -> Fixture {
    crate::helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let api_key = clients
        .api_tokens
        .clone()
        .create_api_token(api::apitokens::v1::CreateApiTokenRequest {
            name: "rate-cards".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .api_key;
    Fixture {
        setup,
        client: http_client_tracing::client(),
        api_key,
    }
}

/// The `(key, currency, rate)` of each rate, sorted: v2 does not promise an order.
fn rates_of(card: &Value) -> Vec<(String, String, String)> {
    let mut rates: Vec<(String, String, String)> = card["rates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rate| {
            let key: Vec<&str> = rate["key"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap())
                .collect();
            (
                key.join(","),
                rate["currency"].as_str().unwrap().to_owned(),
                rate["rate"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    rates.sort();
    rates
}

/// Rules: R-131
#[tokio::test]
async fn test_rest_rate_cards_create_set_rates_and_read_back() {
    let f = fixture().await;

    let (status, card) = f
        .post(
            "/api/v2/rate-cards",
            json!({
                "code": "llm",
                "name": "LLM tokens",
                "metric": METRIC_BANDWIDTH.to_string(),
                "dimensions": ["model", "token_type"],
                "denomination": "money",
                "unit_size": "1000000"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{card:?}");
    assert_eq!(card["unit_size"], "1000000");
    assert_eq!(card["denomination"], "money");
    assert_eq!(card["on_unmatched"], "hold");
    let id = card["id"].as_str().unwrap().to_owned();

    let (status, body) = f
        .post(
            "/api/v2/rate-cards",
            json!({
                "code": "llm",
                "name": "Again",
                "metric": METRIC_BANDWIDTH.to_string(),
                "dimensions": ["model"],
                "denomination": "money"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "a code is unique: {body:?}");
    let (status, body) = f
        .post(
            "/api/v2/rate-cards",
            json!({
                "code": "credits",
                "name": "Credits",
                "metric": METRIC_BANDWIDTH.to_string(),
                "dimensions": ["model"],
                "denomination": "credit_unit"
            }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a credit card names its unit: {body:?}"
    );

    let batch = json!({
        "effective_from": "2026-01-01",
        "rates": [
            {"key": ["anthropic/*", "input"], "currency": "EUR", "rate": "3"},
            {"key": ["anthropic/*", "input"], "currency": "USD", "rate": "3.50"},
            {"key": ["*", "*"], "currency": "EUR", "rate": "10"}
        ]
    });
    let (status, body) = f.patch("/api/v2/rate-cards/llm/rates", batch.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body:?}");
    assert_eq!(
        (body["inserted"].as_u64(), body["unchanged"].as_u64()),
        (Some(3), Some(0))
    );
    let (_, body) = f
        .patch(&format!("/api/v2/rate-cards/{id}/rates"), batch)
        .await;
    assert_eq!(body["unchanged"], 3, "a repeated batch changes nothing");

    let (status, body) = f
        .patch(
            "/api/v2/rate-cards/llm/rates",
            json!({"rates": [{"key": ["x", "input"], "rate": "1"}]}),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a money card's rate has a currency: {body:?}"
    );

    let (status, body) = f
        .patch(
            "/api/v2/rate-cards/llm/rates",
            json!({
                "effective_from": "2099-01-01",
                "remove": [{"key": ["*", "*"], "currency": "EUR"}]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body:?}");
    assert_eq!(body["removed"], 1);

    let (status, card) = f.get("/api/v2/rate-cards/llm?at=2026-06-01").await;
    assert_eq!(status, StatusCode::OK, "{card:?}");
    assert_eq!(card["id"], id);
    assert_eq!(card["at"], "2026-06-01");
    assert_eq!(
        rates_of(&card),
        vec![
            ("*,*".to_owned(), "EUR".to_owned(), "10".to_owned()),
            (
                "anthropic/*,input".to_owned(),
                "EUR".to_owned(),
                "3".to_owned()
            ),
            (
                "anthropic/*,input".to_owned(),
                "USD".to_owned(),
                "3.5".to_owned()
            ),
        ]
    );
    let scheduled = card["scheduled"].as_array().unwrap();
    assert_eq!(scheduled.len(), 1);
    assert!(scheduled[0].get("rate").is_none(), "a removal: {card:?}");
    assert_eq!(scheduled[0]["effective_from"], "2099-01-01");

    let (_, card) = f
        .get(&format!("/api/v2/rate-cards/{id}?at=2099-01-02"))
        .await;
    assert_eq!(rates_of(&card).len(), 2, "`*, *` removed in EUR from 2099");

    let (status, list) = f.get("/api/v2/rate-cards").await;
    assert_eq!(status, StatusCode::OK, "{list:?}");
    assert!(
        list["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == id)
    );
    let (status, _) = f.get("/api/v2/rate-cards/unknown").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
