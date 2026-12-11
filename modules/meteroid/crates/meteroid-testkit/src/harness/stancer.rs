//! A stand-in Stancer API for the hosted flows, which call Stancer over HTTP with no webhook to
//! fake instead. One server serves every test of the binary, each test on its own intents.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use common_domain::ids::{BaseId, CustomerConnectionId};
use diesel_models::invoicing_entities::InvoicingEntityRowProvidersPatch;
use meteroid_domain::connectors::{PaymentProviderConfig, StancerSensitiveData};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use crate::data::ids;

use super::TestEnv;

/// The intents the stand-in holds, by id, as Stancer returns them.
static INTENTS: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();

fn intents() -> &'static Mutex<HashMap<String, Value>> {
    INTENTS.get_or_init(Default::default)
}

fn server() -> &'static MockServer {
    static SERVER: OnceLock<MockServer> = OnceLock::new();
    SERVER.get_or_init(|| {
        // Its own runtime: the server outlives every test's.
        std::thread::spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(async {
                    let server = MockServer::start().await;
                    mount(&server).await;
                    server
                })
        })
        .join()
        .expect("Stancer stand-in started")
    })
}

fn intent_id(request: &Request) -> String {
    request
        .url
        .path_segments()
        .and_then(|mut segments| segments.nth(2))
        .unwrap_or_default()
        .to_string()
}

fn stored(id: &str) -> ResponseTemplate {
    match intents().lock().unwrap().get(id) {
        Some(intent) => ResponseTemplate::new(200).set_body_json(intent),
        None => {
            ResponseTemplate::new(404).set_body_json(json!({"error": {"message": "Not Found"}}))
        }
    }
}

async fn mount(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v2/payment_intents/"))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).expect("json body");
            let id = format!("pi_{}", uuid::Uuid::now_v7().simple());
            let intent = json!({
                "id": id,
                "customer": body["customer"],
                "payment": null,
                "card": null,
                "amount": body["amount"],
                "currency": body["currency"],
                "status": "require_payment_method",
                "metadata": body["metadata"],
                "url": format!("https://payment.stancer.test/{id}"),
                "capture": body["capture"],
                "return_url": body["return_url"],
            });
            intents().lock().unwrap().insert(id, intent.clone());
            ResponseTemplate::new(200).set_body_json(intent)
        })
        .mount(server)
        .await;

    Mock::given(method("PATCH"))
        .and(path_regex(r"^/v2/payment_intents/[^/]+$"))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).expect("json body");
            let id = intent_id(request);
            if let Some(intent) = intents().lock().unwrap().get_mut(&id)
                && let Some(return_url) = body.get("return_url")
            {
                intent["return_url"] = return_url.clone();
            }
            stored(&id)
        })
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path_regex(r"^/v2/payment_intents/[^/]+$"))
        .respond_with(|request: &Request| stored(&intent_id(request)))
        .mount(server)
        .await;

    Mock::given(method("DELETE"))
        .and(path_regex(r"^/v2/payment_intents/[^/]+$"))
        .respond_with(|request: &Request| {
            let id = intent_id(request);
            if let Some(intent) = intents().lock().unwrap().get_mut(&id) {
                intent["status"] = json!("canceled");
            }
            stored(&id)
        })
        .mount(server)
        .await;

    Mock::given(method("GET"))
        .and(path_regex(r"^/v2/cards/[^/]+$"))
        .respond_with(|request: &Request| {
            let card = request.url.path_segments().and_then(|mut s| s.nth(2));
            ResponseTemplate::new(200).set_body_json(json!({
                "id": card,
                "customer": null,
                "brand": "visa",
                "country": "FR",
                "exp_month": 12,
                "exp_year": 2034,
                "last4": "4242",
                "deleted": false,
            }))
        })
        .mount(server)
        .await;
}

/// A Stancer intent as the stand-in holds it.
pub struct StancerIntent(pub Value);

impl StancerIntent {
    pub fn amount(&self) -> i64 {
        self.0["amount"].as_i64().expect("amount")
    }

    pub fn captures(&self) -> bool {
        self.0["capture"].as_bool().expect("capture")
    }

    pub fn metadata(&self, key: &str) -> Option<&str> {
        self.0["metadata"][key].as_str()
    }
}

impl TestEnv {
    /// Stancer becomes the card provider, on a key the stand-in API accepts, and Uber gets a
    /// connection to it. Returns that connection.
    pub async fn seed_stancer_api(&self) -> CustomerConnectionId {
        meteroid_store::adapters::payment::stancer::test_api::use_base(&format!(
            "{}/",
            server().uri()
        ));
        let connector = crate::data::payment::insert_test_payment_connector(
            self.store(),
            "stancer-stand-in",
            PaymentProviderConfig::Stancer(StancerSensitiveData {
                api_secret_key: "stest_stand_in".to_string().into(),
            }),
            meteroid_domain::enums::ConnectorStatusEnum::Active,
        )
        .await
        .expect("Stancer connector");
        InvoicingEntityRowProvidersPatch {
            id: ids::INVOICING_ENTITY_ID,
            card_provider_id: Some(Some(connector.id)),
            direct_debit_provider_id: None,
            bank_account_id: None,
        }
        .patch_invoicing_entity_providers(&mut self.conn().await, ids::TENANT_ID)
        .await
        .expect("Stancer as the card provider");
        crate::data::payment::get_or_create_customer_connection(
            self.pool(),
            ids::CUST_UBER_ID,
            CustomerConnectionId::new(),
            connector.id,
            &format!("cust_stancer_{}", uuid::Uuid::now_v7().simple()),
        )
        .await
    }

    pub fn stancer_intent(&self, intent_id: &str) -> StancerIntent {
        StancerIntent(
            intents()
                .lock()
                .unwrap()
                .get(intent_id)
                .cloned()
                .expect("an intent the stand-in created"),
        )
    }

    /// The customer completes the hosted page: the card is saved, and an intent that captures
    /// gets its payment.
    pub fn stancer_customer_completes(&self, intent_id: &str) -> String {
        let card = format!("card_{}", uuid::Uuid::now_v7().simple());
        let mut intents = intents().lock().unwrap();
        let intent = intents.get_mut(intent_id).expect("a stand-in intent");
        intent["card"] = json!(card);
        if intent["capture"].as_bool() == Some(true) {
            intent["payment"] = json!(format!("paym_{}", uuid::Uuid::now_v7().simple()));
            intent["status"] = json!("captured");
        } else {
            intent["status"] = json!("authorized");
        }
        card
    }
}
