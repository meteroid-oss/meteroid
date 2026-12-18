//! A payment method set up from the merchant's own page, on API v2 and the client API: the options
//! name the types the invoicing entity offers, a set-up of one is a link (here the portal's form,
//! the mock provider mounting its own), and a type not offered, a bad return URL or a read token
//! are refused.

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::data::ids::CUST_UBER_ID;
use crate::data::payment::run_mock_payment_provider_seed;
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use common_domain::ids::BaseId;
use meteroid_grpc::meteroid::api::apitokens::v1::CreateApiTokenRequest;

struct Fixture {
    http: reqwest::Client,
    base: String,
}

impl Fixture {
    async fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let res = request.send().await.unwrap();
        let status = res.status();
        let text = res.text().await.unwrap();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }
}

#[tokio::test]
async fn test_rest_payment_method_setups() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    run_mock_payment_provider_seed(&setup.store.pool, false).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let secret_key = clients
        .api_tokens
        .clone()
        .create_api_token(tonic::Request::new(CreateApiTokenRequest {
            name: "server".to_string(),
            ..Default::default()
        }))
        .await
        .unwrap()
        .into_inner()
        .api_key;
    let fx = Fixture {
        http: http_client_tracing::client(),
        base: setup.config.rest_api_external_url.clone(),
    };
    let customer = format!("/api/v2/customers/{}", CUST_UBER_ID.as_base62());
    let return_url = "https://console.example.com/billing?org=1";

    // The mock provider takes cards only.
    let (status, options) = fx
        .send(
            Method::GET,
            &format!("{customer}/payment-method-options"),
            &secret_key,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(
        options,
        json!({ "data": [{ "type": "card", "available": true }] })
    );

    // Its form mounts in a page: the link opens the portal's form for a card, on a token that
    // only changes payment methods and goes back to the merchant's page.
    let (status, created) = fx
        .send(
            Method::POST,
            &format!("{customer}/payment-method-setups"),
            &secret_key,
            Some(json!({ "type": "card", "return_url": return_url })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["type"], "card");
    let url = url::Url::parse(created["url"].as_str().unwrap()).unwrap();
    assert_eq!(url.path(), "/portal/customer", "{url}");
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    assert_eq!(param("page").as_deref(), Some("settings"));
    assert_eq!(param("action").as_deref(), Some("payment-method"));
    assert_eq!(param("rail").as_deref(), Some("card"));
    let form_token = param("token").expect("a token");
    let (status, body) = fx
        .send(Method::GET, "/api/client/v2/customer", &form_token, None)
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the form's token only changes payment methods: {body}"
    );

    for (body, path) in [
        (
            json!({ "type": "direct_debit", "return_url": return_url }),
            "/type",
        ),
        (
            json!({ "type": "card", "return_url": "javascript:alert(1)" }),
            "/return_url",
        ),
    ] {
        let (status, problem) = fx
            .send(
                Method::POST,
                &format!("{customer}/payment-method-setups"),
                &secret_key,
                Some(body),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{problem}");
        assert_eq!(problem["errors"][0]["path"], path, "{problem}");
    }

    // The client API: the customer's own token starts one; a read token cannot.
    let mint = |scopes: Value| {
        let fx = &fx;
        let secret_key = &secret_key;
        let customer = &customer;
        async move {
            let (status, minted) = fx
                .send(
                    Method::POST,
                    &format!("{customer}/portal-token"),
                    secret_key,
                    Some(json!({ "scopes": scopes })),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{minted}");
            minted["token"].as_str().unwrap().to_string()
        }
    };
    let manage = mint(json!(["manage"])).await;
    let read = mint(json!(["read"])).await;

    let (status, client_options) = fx
        .send(
            Method::GET,
            "/api/client/v2/payment-method-options",
            &read,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{client_options}");
    assert_eq!(client_options, options);

    let setup_body = json!({ "type": "card", "return_url": return_url });
    let (status, created) = fx
        .send(
            Method::POST,
            "/api/client/v2/payment-method-setups",
            &manage,
            Some(setup_body.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert!(
        created["url"].as_str().unwrap().contains("rail=card"),
        "{created}"
    );

    let (status, problem) = fx
        .send(
            Method::POST,
            "/api/client/v2/payment-method-setups",
            &read,
            Some(setup_body),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{problem}");
}
