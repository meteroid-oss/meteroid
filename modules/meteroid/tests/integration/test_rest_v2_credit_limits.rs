//! ADR-0013 §5, §23: limits counted from credits through REST v2 and the gRPC refusal codes the
//! dashboard reads, on the core edition (no usage controls).
use crate::data::ids::TENANT_ID;
use crate::helpers::rest_v2::{Answer, Fixture, fixture, refused};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use meteroid_grpc::meteroid::api::entitlements::v1 as grpc;
use meteroid_store::repositories::CreditUnitsInterface;
use reqwest::StatusCode;
use rust_decimal_macros::dec;
use serde_json::{Value, json};
use tonic::Code;

const UNIT: &str = "EMAILS";

fn ok(answer: Answer) -> Value {
    assert!(answer.status.is_success(), "{:#}", answer.body);
    answer.body
}

/// The unit, by id, valued in EUR when `valued`.
async fn unit(f: &Fixture, valued: bool) -> String {
    let unit = ok(f
        .post(
            "/api/v2/credit-units",
            json!({"code": UNIT, "name": "Email credit", "plural_name": "Email credits",
                   "precision": 0}),
        )
        .await);
    let unit_id = unit["id"].as_str().unwrap().to_owned();
    if valued {
        f.setup
            .store
            .set_credit_unit_price(TENANT_ID, unit_id.parse().unwrap(), "EUR", dec!(0.01))
            .await
            .expect("the unit's value");
    }
    unit_id
}

async fn product(f: &Fixture, code: &str) {
    ok(
        f.post("/api/v2/products", json!({"code": code, "name": code}))
            .await,
    );
}

fn credits_feature(code: &str, at_limit: Option<&str>) -> Value {
    let mut kind = json!({"type": "limit", "counted_by": "credits", "credit_unit": UNIT});
    if let Some(at_limit) = at_limit {
        kind["policy"] = json!({"resets": {"type": "never"}, "at_limit": at_limit});
    }
    json!({"code": code, "name": code, "type": kind})
}

fn included_credits(unit_id: &str) -> Value {
    json!({"product": "email-credits", "preset": "credit_pack", "prices": [
        {"currency": "EUR", "cadence": "monthly", "model": {"type": "flat", "price": "0"},
         "grant": {"amount_decimal": "1000", "credit_unit": unit_id,
                    "expires_after": {"unit": "billing_period"}}}
    ]})
}

/// Rules: ADR-0013 §5 (a draft reading as the active version publishes nothing; a row's
/// `credits` derive from the charges)
#[tokio::test]
async fn test_rest_v2_an_unchanged_draft_with_a_credit_limit_row_publishes_nothing() {
    let f = fixture().await;
    let unit_id = unit(&f, true).await;
    product(&f, "email-credits").await;
    ok(f.post(
        "/api/v2/features",
        credits_feature("emails", Some("allow_and_bill")),
    )
    .await);
    let draft = json!({"charges": [included_credits(&unit_id)],
                       "entitlements": [{"feature": "emails", "value": {"type": "on"}}]});
    ok(f.post(
        "/api/v2/plans",
        json!({"code": "mailer", "name": "Mailer", "draft": draft}),
    )
    .await);
    let published = ok(f
        .post("/api/v2/plans/mailer/draft/publish", json!({}))
        .await);
    assert_eq!(published["version"]["number"], 1, "{published:#}");
    assert!(
        published["version"]["entitlements"][0]["credits"].is_object(),
        "{published:#}"
    );

    // The active version read, written back as the draft: the same sheet.
    let active = ok(f.get("/api/v2/plans/mailer").await);
    ok(
        f.put("/api/v2/plans/mailer/draft", active["version"].clone())
            .await,
    );
    let noop = ok(f
        .post("/api/v2/plans/mailer/draft/publish", json!({}))
        .await);
    assert_eq!(noop["version"]["number"], 1, "{noop:#}");
    assert_eq!(noop["has_draft"], false, "{noop:#}");
    let versions = ok(f.get("/api/v2/plans/mailer/versions").await);
    let numbers: Vec<i64> = versions["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|version| version["number"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, vec![1]);
}

/// Rules: ADR-0013 §3 (problem codes), §23 (the refusals of a limit counted from credits, at
/// their pointer)
#[tokio::test]
async fn test_rest_v2_credit_limit_refusals_point_at_their_field() {
    let f = fixture().await;
    let unit_id = unit(&f, false).await;
    product(&f, "email-credits").await;
    product(&f, "calls").await;

    // Without the usage controls, deny access at zero is refused; allow overage is the default.
    let denied = f
        .post(
            "/api/v2/features",
            credits_feature("emails", Some("deny_new")),
        )
        .await;
    assert_eq!(
        denied.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        denied.body
    );
    assert_eq!(
        denied.body["code"], "credit_deny_needs_enterprise",
        "{:#}",
        denied.body
    );
    assert_eq!(denied.body["errors"][0]["path"], "/type/policy/at_limit");
    let created = ok(f
        .post("/api/v2/features", credits_feature("emails", None))
        .await);
    assert_eq!(
        created["type"]["policy"]["at_limit"], "allow_and_bill",
        "{created:#}"
    );

    // The code is the live feature's.
    let taken = f
        .post("/api/v2/features", credits_feature("emails", None))
        .await;
    assert_eq!(taken.status, StatusCode::CONFLICT, "{:#}", taken.body);
    assert_eq!(taken.body["code"], "code_taken");
    assert_eq!(taken.body["errors"][0]["path"], "/code");

    // A limit counted from credits applies to the whole customer.
    refused(
        &f.patch("/api/v2/features/emails", json!({"applies_per": "site"}))
            .await,
        "/applies_per",
        "invalid",
    );

    // Its rows take neither a policy nor another level.
    let row_with = |extra: Value| {
        let mut row = json!({"feature": "emails", "value": {"type": "on"}});
        for (key, value) in extra.as_object().unwrap() {
            row[key] = value.clone();
        }
        json!({"code": "rows", "name": "Rows",
               "draft": {"charges": [included_credits(&unit_id)], "entitlements": [row]}})
    };
    refused(
        &f.post(
            "/api/v2/plans",
            row_with(json!({"policy": {"resets": {"type": "never"},
                                       "at_limit": "allow_and_bill"}})),
        )
        .await,
        "/draft/entitlements/0/policy",
        "invalid",
    );
    refused(
        &f.post(
            "/api/v2/plans",
            row_with(json!({"level": "resource_type", "resource_type": "site"})),
        )
        .await,
        "/draft/entitlements/0/level",
        "invalid",
    );

    // Usage priced in the unit with no overage price, the unit having no value in EUR: allowed
    // overage would invoice it at no money, so the version is not published.
    ok(f.post(
        "/api/v2/plans",
        json!({"code": "mailer", "name": "Mailer", "draft": {"charges": [
            {"product": "calls", "quantity": {"type": "metered", "metric": "bandwidth"},
             "prices": [{"currency": "EUR", "model": {"type": "per_unit", "unit_price": "1"},
                         "credit_unit": {"unit": unit_id, "rate": "0"}}]}
        ]}}),
    )
    .await);
    let unpriced = f
        .post("/api/v2/plans/mailer/draft/publish", json!({}))
        .await;
    assert_eq!(
        unpriced.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        unpriced.body
    );
    assert_eq!(
        unpriced.body["code"], "credit_overage_unpriced",
        "{:#}",
        unpriced.body
    );

    // The dashboard reads the same refusals by their code.
    let auth = meteroid_it::svc_auth::login(f.setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let deny = clients
        .entitlements
        .clone()
        .create_feature(grpc::CreateFeatureRequest {
            name: "More emails".into(),
            code: "more-emails".into(),
            kind: grpc::FeatureKind::Limit.into(),
            limit: Some(grpc::FeatureLimitSpec {
                counted_by: grpc::LimitCountedBy::Credits.into(),
                metric_id: None,
                credit_unit_id: Some(unit_id),
            }),
            policy: Some(grpc::FeaturePolicy {
                resets: grpc::PolicyResets::Never.into(),
                at_limit: grpc::PolicyAtLimit::DenyNew.into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect_err("deny access needs the usage controls");
    assert_eq!(deny.code(), Code::FailedPrecondition);
    assert!(
        deny.message().contains("CREDIT_DENY_NEEDS_ENTERPRISE: "),
        "{}",
        deny.message()
    );
}

/// Rules: ADR-0013 §23 (`GET /features?counted_by=`)
#[tokio::test]
async fn test_rest_v2_features_list_by_what_counts_them() {
    let f = fixture().await;
    unit(&f, true).await;
    ok(f.post("/api/v2/features", credits_feature("emails", None))
        .await);
    ok(f.post(
        "/api/v2/features",
        json!({"code": "projects", "name": "Projects",
               "type": {"type": "limit", "counted_by": "app"}}),
    )
    .await);
    ok(f.post(
        "/api/v2/features",
        json!({"code": "transfer", "name": "Transfer",
               "type": {"type": "limit", "counted_by": "events", "metric": "bandwidth"}}),
    )
    .await);
    ok(f.post(
        "/api/v2/features",
        json!({"code": "sso", "name": "SSO", "type": {"type": "boolean"}}),
    )
    .await);

    let codes = |body: &Value, counted_by: &str| -> Vec<String> {
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|feature| {
                assert_eq!(feature["type"]["counted_by"], counted_by, "{feature:#}");
                feature["code"].as_str().unwrap().to_owned()
            })
            .collect()
    };
    let credits = ok(f.get("/api/v2/features?counted_by=credits").await);
    assert_eq!(codes(&credits, "credits"), vec!["emails"]);
    let app = ok(f.get("/api/v2/features?counted_by=app").await);
    assert!(codes(&app, "app").contains(&"projects".to_owned()));
    let events = ok(f.get("/api/v2/features?counted_by=events").await);
    assert!(codes(&events, "events").contains(&"transfer".to_owned()));

    // Paged by id like the whole list.
    let first = ok(f.get("/api/v2/features?counted_by=app&limit=1").await);
    assert_eq!(first["data"].as_array().unwrap().len(), 1, "{first:#}");
    if first["has_more"] == true {
        let cursor = first["next_cursor"].as_str().unwrap();
        let next = ok(f
            .get(&format!(
                "/api/v2/features?counted_by=app&limit=1&after={cursor}"
            ))
            .await);
        assert_ne!(next["data"][0]["id"], first["data"][0]["id"]);
    }

    refused(
        &f.get("/api/v2/features?counted_by=seats").await,
        "counted_by",
        "invalid",
    );
}
