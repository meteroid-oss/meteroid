//! The REST v2 tests' fixture: a tenant with its API key, its catalog and its subscriptions.

use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::{MeteroidSetup, SeedLevel};
use meteroid_grpc::meteroid::api;
use reqwest::StatusCode;
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

pub struct Fixture {
    pub setup: MeteroidSetup,
    pub client: reqwest::Client,
    pub api_key: String,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }
}

impl Fixture {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.setup.config.rest_api_external_url)
    }

    /// Sends `request`, its answer checked against the v2 spec (`contract`).
    pub async fn send(&self, request: reqwest::RequestBuilder) -> Answer {
        let (method, url, answer) = self.read(request).await;
        let content_type = answer
            .headers
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok());
        crate::helpers::contract::check(
            &method,
            &url,
            answer.status.as_u16(),
            content_type,
            &answer.body,
        );
        answer
    }

    /// A read of what a test stored as a stand-in, not as the API writes it: not checked
    /// against the spec.
    pub async fn get_unchecked(&self, path: &str) -> Answer {
        let request = self.client.get(self.url(path)).bearer_auth(&self.api_key);
        self.read(request).await.2
    }

    async fn read(&self, request: reqwest::RequestBuilder) -> (String, String, Answer) {
        let request = request.build().unwrap();
        let (method, url) = (request.method().to_string(), request.url().to_string());
        let response = self.client.execute(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let text = response.text().await.unwrap();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        let answer = Answer {
            status,
            headers,
            body,
        };
        (method, url, answer)
    }

    pub async fn get(&self, path: &str) -> Answer {
        self.send(self.client.get(self.url(path)).bearer_auth(&self.api_key))
            .await
    }

    pub async fn post(&self, path: &str, body: Value) -> Answer {
        self.send(
            self.client
                .post(self.url(path))
                .bearer_auth(&self.api_key)
                .json(&body),
        )
        .await
    }

    pub async fn post_once(&self, path: &str, key: &str, body: Value) -> Answer {
        self.send(
            self.client
                .post(self.url(path))
                .bearer_auth(&self.api_key)
                .header("Idempotency-Key", key)
                .json(&body),
        )
        .await
    }

    pub async fn put(&self, path: &str, body: Value) -> Answer {
        self.send(
            self.client
                .put(self.url(path))
                .bearer_auth(&self.api_key)
                .json(&body),
        )
        .await
    }

    pub async fn delete(&self, path: &str) -> Answer {
        self.send(
            self.client
                .delete(self.url(path))
                .bearer_auth(&self.api_key),
        )
        .await
    }

    /// A JSON merge patch.
    pub async fn patch(&self, path: &str, body: Value) -> Answer {
        self.send(
            self.client
                .patch(self.url(path))
                .bearer_auth(&self.api_key)
                .header("content-type", "application/merge-patch+json")
                .body(body.to_string()),
        )
        .await
    }
}

/// The moment `seconds` after the RFC 3339 moment a response reads (before, when negative), as a
/// query parameter takes it.
pub fn moment_from(at: &Value, seconds: i64) -> String {
    let at = chrono::DateTime::parse_from_rfc3339(at.as_str().expect("a moment"))
        .expect("an RFC 3339 moment")
        .with_timezone(&chrono::Utc);
    (at + chrono::Duration::seconds(seconds)).to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

pub async fn fixture() -> Fixture {
    crate::helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::PLANS).await;
    fixture_over(setup).await
}

/// `fixture` on the edition and modules of `modules`.
pub async fn fixture_with(modules: meteroid::module::Modules) -> Fixture {
    crate::helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::PLANS,
        instance,
        modules,
    )
    .await;
    fixture_over(setup).await
}

/// `fixture` on the edition `modules`, metering answered by `usage`.
pub async fn fixture_with_usage(
    usage: std::sync::Arc<dyn meteroid_store::clients::usage::UsageClient>,
    modules: meteroid::module::Modules,
) -> Fixture {
    crate::helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup = meteroid_it::container::start_meteroid_with_clients_and_modules(
        database,
        SeedLevel::PLANS,
        usage,
        std::sync::Arc::new(crate::mailer::MockMailerService::new()),
        modules,
    )
    .await;
    fixture_over(setup).await
}

/// `fixture` with every gate open, Enterprise's included.
pub async fn open_fixture() -> Fixture {
    fixture_with(meteroid::module::Modules {
        edition: std::sync::Arc::new(crate::editions::OpenEdition),
        ..crate::editions::core_test_modules()
    })
    .await
}

/// `fixture`, the edition claiming the usage controls: a credit limit may deny access at zero.
pub async fn credit_controls_fixture() -> Fixture {
    crate::helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let modules = crate::editions::core_test_modules_claiming_credit_controls();
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::PLANS,
        instance,
        modules,
    )
    .await;
    fixture_over(setup).await
}

async fn fixture_over(setup: MeteroidSetup) -> Fixture {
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
            name: "api-v2".to_owned(),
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

/// The draft of "studio": a platform fee per option, seats of a managed quantity in every option,
/// and metered usage.
pub fn pro_version(platform_monthly: &str) -> Value {
    json!({
        "currency": "EUR",
        "options": [
            {"alias": "monthly", "name": "Monthly"},
            {"alias": "annual", "name": "Annual"}
        ],
        "charges": [
            {
                "product": "platform",
                "preset": "flat_fee",
                "prices": [
                    {"option": "monthly", "currency": "EUR", "cadence": "monthly",
                     "model": {"type": "flat", "price": platform_monthly}},
                    {"option": "annual", "currency": "EUR", "cadence": "annual",
                     "model": {"type": "flat", "price": "490.00"}}
                ]
            },
            {
                "product": "seat",
                "preset": "seats",
                "quantity": {"type": "managed", "quantity": "users", "min": 1},
                "prices": [
                    {"currency": "EUR", "model": {"type": "per_unit", "unit_price": "10"}}
                ]
            },
            {
                "product": "api",
                "quantity": {"type": "metered", "metric": "bandwidth"},
                "prices": [
                    {"currency": "EUR", "model": {"type": "per_unit", "unit_price": "0.002"}}
                ]
            }
        ]
    })
}

pub async fn seed_catalog(f: &Fixture) {
    for (code, name) in [("platform", "Platform"), ("seat", "Seats"), ("api", "API")] {
        let created = f
            .post("/api/v2/products", json!({"code": code, "name": name}))
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.body);
        assert_eq!(created.body["code"], code);
        assert!(
            created.body.get("fee_type").is_none(),
            "a product has no fee type"
        );
    }
    let quantity = f
        .post(
            "/api/v2/managed-quantities",
            json!({"code": "users", "name": "Users"}),
        )
        .await;
    assert_eq!(quantity.status, StatusCode::CREATED, "{:?}", quantity.body);
}

pub fn charge<'a>(version: &'a Value, product: &str) -> &'a Value {
    version["charges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|charge| charge["product"] == product)
        .unwrap_or_else(|| panic!("no charge of {product}: {version:#}"))
}

/// The data of a page, as a list.
pub fn listed(answer: &Answer) -> &Vec<Value> {
    answer.body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("not a page: {:#}", answer.body))
}

/// What each row of an owner's list grants, without its identity (ids, owner, dates).
pub fn granted(rows: &Value) -> Vec<Value> {
    rows.as_array()
        .unwrap_or_else(|| panic!("not a list of rows: {rows:#}"))
        .iter()
        .map(|row| {
            let mut grant = json!({
                "feature": row["feature"],
                "value": row["value"],
                "effect": row["effect"],
                "level": row["level"],
            });
            for optional in ["resource_type", "condition", "valid_from", "valid_until"] {
                if let Some(value) = row.get(optional) {
                    grant[optional] = value.clone();
                }
            }
            grant
        })
        .collect()
}

/// The row's id, a lineage's.
pub fn row_id(row: &Value) -> String {
    row["id"]
        .as_str()
        .unwrap_or_else(|| panic!("a row has an id: {row:#}"))
        .to_owned()
}

/// A 422 whose first refusal is `code` at `path`.
pub fn refused(answer: &Answer, path: &str, code: &str) {
    assert_eq!(
        answer.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{path}: {:#}",
        answer.body
    );
    assert_eq!(answer.body["errors"][0]["path"], path, "{:#}", answer.body);
    assert_eq!(answer.body["errors"][0]["code"], code, "{:#}", answer.body);
}

/// A key of a second tenant of the same organization.
pub async fn second_tenant_key(f: &Fixture) -> String {
    let auth = meteroid_it::svc_auth::login(f.setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let tenant = clients
        .tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "other".to_owned(),
            environment: api::tenants::v1::TenantEnvironmentEnum::Development as i32,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        })
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap();
    let other = AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        tenant.slug.as_str(),
    );
    other
        .api_tokens
        .clone()
        .create_api_token(api::apitokens::v1::CreateApiTokenRequest {
            name: "other".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .api_key
}

/// The key's claim as a process that died before any of its transactions committed leaves it.
pub async fn forget_write_mark(f: &Fixture, key: &str) -> usize {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query(
        "DELETE FROM api_idempotency_key WHERE operation = 'v2.write' AND idempotency_key = $1",
    )
    .bind::<diesel::sql_types::Text, _>(key)
    .execute(&mut f.setup.store.get_conn().await.unwrap())
    .await
    .unwrap()
}

/// The key's claim as a process that died leaves it: no response, claimed `minutes` ago.
pub async fn left_unanswered(f: &Fixture, key: &str, minutes: i32) -> usize {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query(
        "UPDATE api_idempotency_key SET response_status = NULL, response_body = NULL, \
         response_content_type = NULL, created_at = now() - make_interval(mins => $1) \
         WHERE operation = 'v2' AND idempotency_key = $2",
    )
    .bind::<diesel::sql_types::Integer, _>(minutes)
    .bind::<diesel::sql_types::Text, _>(key)
    .execute(&mut f.setup.store.get_conn().await.unwrap())
    .await
    .unwrap()
}

/// A plan of a platform fee per option, seats of `users` in every option and API usage sold in
/// two levels, offering the `support` add-on.
pub fn version(platform_monthly: &str, seat: &str) -> Value {
    json!({
        "currency": "EUR",
        "options": [
            {"alias": "monthly", "name": "Monthly"},
            {"alias": "annual", "name": "Annual"}
        ],
        "charges": [
            {
                "product": "platform",
                "preset": "flat_fee",
                "prices": [
                    {"option": "monthly", "currency": "EUR", "cadence": "monthly",
                     "model": {"type": "flat", "price": platform_monthly}},
                    {"option": "annual", "currency": "EUR", "cadence": "annual",
                     "model": {"type": "flat", "price": "1990"}}
                ]
            },
            {
                "product": "seat",
                "preset": "seats",
                "quantity": {"type": "managed", "quantity": "users", "min": 1},
                "prices": [
                    {"currency": "EUR", "model": {"type": "per_unit", "unit_price": seat}}
                ]
            },
            {
                "product": "api",
                "preset": "usage_levels",
                "quantity": {"type": "metered", "metric": "bandwidth"},
                "prices": [
                    {"currency": "EUR", "model": {"type": "levels", "levels": [
                        {"included": 1000, "price": "19", "overage_unit_price": "0.02"},
                        {"included": 10000, "price": "99", "overage_unit_price": "0.01"}
                    ]}}
                ]
            }
        ],
        "add_ons": [{"add_on": "support"}]
    })
}

pub async fn publish(f: &Fixture, code: &str, name: &str, draft: Value) {
    let created = f
        .post(
            "/api/v2/plans",
            json!({"code": code, "name": name, "draft": draft}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let published = f
        .post(&format!("/api/v2/plans/{code}/draft/publish"), json!({}))
        .await;
    assert_eq!(published.status, StatusCode::OK, "{:#}", published.body);
}

/// The catalog of the v2 tests, an add-on, a coupon, and the plans `studio` and `scale` (the
/// dearer one).
pub async fn seed(f: &Fixture) {
    seed_catalog(f).await;
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "support", "name": "Support"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let add_on = f
        .post(
            "/api/v2/add-ons",
            json!({
                "code": "support",
                "name": "Support",
                "charge": {
                    "product": "support",
                    "preset": "flat_fee",
                    "prices": [{"currency": "EUR", "model": {"type": "flat", "price": "29"}}]
                }
            }),
        )
        .await;
    assert_eq!(add_on.status, StatusCode::CREATED, "{:#}", add_on.body);
    let licences = f
        .post(
            "/api/v2/managed-quantities",
            json!({"code": "licences", "name": "Licences"}),
        )
        .await;
    assert_eq!(licences.status, StatusCode::CREATED, "{:#}", licences.body);

    publish(f, "studio", "Studio", version("49", "10")).await;
    publish(f, "scale", "Scale", version("199", "12")).await;

    let auth = meteroid_it::svc_auth::login(f.setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    clients
        .coupons
        .clone()
        .create_coupon(api::coupons::v1::CreateCouponRequest {
            code: "LAUNCH10".into(),
            description: "Launch".into(),
            terms: Some(api::coupons::v1::create_coupon_request::Terms::Discount(
                api::coupons::v1::CouponDiscount {
                    discount_type: Some(
                        api::coupons::v1::coupon_discount::DiscountType::Percentage(
                            api::coupons::v1::coupon_discount::PercentageDiscount {
                                percentage: "10".into(),
                            },
                        ),
                    ),
                },
            )),
            reusable: true,
            ..Default::default()
        })
        .await
        .unwrap();
}

/// `licences`, an add-on of seats counting the managed quantity `licences` at 5.00 each.
pub async fn seed_seat_add_on(f: &Fixture) {
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "licence", "name": "Licence"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let add_on = f
        .post(
            "/api/v2/add-ons",
            json!({
                "code": "licences",
                "name": "Licences",
                "charge": {
                    "product": "licence",
                    "preset": "seats",
                    "quantity": {"type": "managed", "quantity": "licences"},
                    "prices": [{"currency": "EUR", "model": {"type": "per_unit", "unit_price": "5"}}]
                }
            }),
        )
        .await;
    assert_eq!(add_on.status, StatusCode::CREATED, "{:#}", add_on.body);
}

/// The `site` resource type, keyed by `site_id`.
pub async fn seed_sites(f: &Fixture) {
    let created = f
        .post(
            "/api/v2/resource-types",
            json!({"code": "site", "name": "Site", "plural_name": "Sites", "keys": ["site_id"]}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
}

/// A stored site of `customer` (its id or external id), by its id.
pub async fn site(f: &Fixture, customer: &str, key: &str) -> String {
    let stored = f
        .put(
            &format!("/api/v2/customers/{customer}/resources/site/{key}"),
            json!({}),
        )
        .await;
    assert_eq!(stored.status, StatusCode::CREATED, "{:#}", stored.body);
    let id = stored.body["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("res_"), "{id}");
    id
}
