//! `/api/v2/feature-requests`: created on a customer, listed, accepted with the overrides asked
//! (by feature code) or declined, each once; a plan, an add-on or a product asked for alongside.
use crate::helpers::rest_v2::{Fixture, fixture, listed, refused, seed};
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn feature(f: &Fixture, body: Value) {
    let created = f.post("/api/v2/features", body).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
}

async fn sso_and_seats(f: &Fixture) {
    feature(
        f,
        json!({"code": "sso", "name": "SSO", "type": {"type": "boolean"}}),
    )
    .await;
    feature(
        f,
        json!({
            "code": "seats",
            "name": "Seats",
            "type": {"type": "limit", "counted_by": "app"}
        }),
    )
    .await;
}

async fn create(f: &Fixture) -> Value {
    let created = f
        .post(
            "/api/v2/feature-requests",
            json!({
                "customer": "spotify",
                "items": [
                    {"type": "feature", "feature": "sso", "trial_days": 14},
                    {"type": "feature", "feature": "seats", "value": "50"}
                ],
                "message": "Rolling out to the whole team",
                "requested_by": "ops@spotify.test"
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    created.body
}

#[tokio::test]
async fn a_request_is_accepted_with_the_overrides_asked() {
    let f = fixture().await;
    sso_and_seats(&f).await;
    let request = create(&f).await;
    let id = request["id"].as_str().unwrap();
    assert!(id.starts_with("freq_"), "{request:#}");
    assert_eq!(request["status"], "open");
    assert_eq!(request["source"], "api");
    assert_eq!(request["customer"]["external_id"], "spotify");
    assert_eq!(request["items"][1]["type"], "feature");
    assert_eq!(request["items"][1]["feature"]["code"], "seats");
    assert_eq!(request["items"][1]["value"], "50");

    let open = f.get("/api/v2/feature-requests?status=open").await;
    assert_eq!(open.status, StatusCode::OK, "{:#}", open.body);
    assert_eq!(listed(&open).len(), 1);
    let by_feature = f
        .get("/api/v2/feature-requests?feature=sso&customer=spotify")
        .await;
    assert_eq!(listed(&by_feature).len(), 1, "{:#}", by_feature.body);

    let not_asked = f
        .post(
            &format!("/api/v2/feature-requests/{id}/accept"),
            json!({"grants": [{"feature": "nope"}]}),
        )
        .await;
    refused(&not_asked, "/grants/0/feature", "not_found");

    let accepted = f
        .post(
            &format!("/api/v2/feature-requests/{id}/accept"),
            json!({
                "grants": [{"feature": "seats", "value": "40"}],
                "note": "40 to start"
            }),
        )
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{:#}", accepted.body);
    assert_eq!(accepted.body["status"], "accepted");
    assert_eq!(accepted.body["resolution_note"], "40 to start");
    assert!(accepted.body["items"][0].get("entitlement_id").is_none());
    let granted = accepted.body["items"][1]["entitlement_id"]
        .as_str()
        .expect("the seats override");
    assert!(accepted.body.get("customer_message").is_none());

    let override_row = f
        .get(&format!(
            "/api/v2/customers/spotify/entitlement-overrides/{granted}"
        ))
        .await;
    assert_eq!(
        override_row.status,
        StatusCode::OK,
        "{:#}",
        override_row.body
    );
    assert_eq!(override_row.body["value"]["limit"], "40");

    let again = f
        .post(&format!("/api/v2/feature-requests/{id}/decline"), json!({}))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:#}", again.body);
}

#[tokio::test]
async fn a_request_is_declined_with_a_message_for_the_customer() {
    let f = fixture().await;
    sso_and_seats(&f).await;
    let id = create(&f).await["id"].as_str().unwrap().to_owned();

    let declined = f
        .post(
            &format!("/api/v2/feature-requests/{id}/decline"),
            json!({"notify_customer": {"message": "SSO comes with Enterprise."}}),
        )
        .await;
    assert_eq!(declined.status, StatusCode::OK, "{:#}", declined.body);
    assert_eq!(declined.body["status"], "declined");
    assert_eq!(
        declined.body["customer_message"],
        "SSO comes with Enterprise."
    );
    assert!(declined.body["customer_notified_at"].is_string());

    let fetched = f.get(&format!("/api/v2/feature-requests/{id}")).await;
    assert_eq!(fetched.body["status"], "declined");
    let missing = f.get("/api/v2/feature-requests/freq_nope").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_value_its_feature_does_not_take_is_refused() {
    let f = fixture().await;
    sso_and_seats(&f).await;
    let refused_value = f
        .post(
            "/api/v2/feature-requests",
            json!({
                "customer": "spotify",
                "items": [{"type": "feature", "feature": "seats", "value": "plenty"}]
            }),
        )
        .await;
    assert_eq!(
        refused_value.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        refused_value.body
    );
    let unknown = f
        .post(
            "/api/v2/feature-requests",
            json!({"customer": "spotify", "items": [{"type": "feature", "feature": "nope"}]}),
        )
        .await;
    refused(&unknown, "/items/0/feature", "not_found");
}

#[tokio::test]
async fn a_plan_an_add_on_and_a_product_are_asked_for_and_only_features_are_granted() {
    let f = fixture().await;
    seed(&f).await;
    feature(
        &f,
        json!({"code": "sso", "name": "SSO", "type": {"type": "boolean"}}),
    )
    .await;
    let created = f
        .post(
            "/api/v2/feature-requests",
            json!({
                "customer": "spotify",
                "items": [
                    {"type": "plan", "plan": "scale", "trial_days": 30},
                    {"type": "add_on", "add_on": "support"},
                    {"type": "product", "product": "support"},
                    {"type": "feature", "feature": "sso"}
                ],
                "message": "Evaluating the bigger plan"
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let items = &created.body["items"];
    assert_eq!(items[0]["type"], "plan");
    assert_eq!(items[0]["plan"]["code"], "scale");
    assert_eq!(items[0]["trial_days"], 30);
    assert_eq!(items[1]["type"], "add_on");
    assert_eq!(items[1]["add_on"]["code"], "support");
    assert_eq!(items[2]["type"], "product");
    assert_eq!(items[2]["product"]["code"], "support");
    let id = created.body["id"].as_str().unwrap();

    let by_plan = f.get("/api/v2/feature-requests?plan=scale").await;
    assert_eq!(listed(&by_plan).len(), 1, "{:#}", by_plan.body);
    let by_other_plan = f.get("/api/v2/feature-requests?plan=studio").await;
    assert_eq!(listed(&by_other_plan).len(), 0, "{:#}", by_other_plan.body);
    let two_filters = f
        .get("/api/v2/feature-requests?plan=scale&feature=sso")
        .await;
    assert_eq!(two_filters.status, StatusCode::UNPROCESSABLE_ENTITY);

    let valued_plan = f
        .post(
            "/api/v2/feature-requests",
            json!({
                "customer": "spotify",
                "items": [{"type": "plan", "plan": "scale", "value": "2"}]
            }),
        )
        .await;
    assert_eq!(
        valued_plan.status,
        StatusCode::BAD_REQUEST,
        "{:#}",
        valued_plan.body
    );
    let unknown_plan = f
        .post(
            "/api/v2/feature-requests",
            json!({"customer": "spotify", "items": [{"type": "plan", "plan": "nope"}]}),
        )
        .await;
    refused(&unknown_plan, "/items/0/plan", "not_found");

    let accepted = f
        .post(&format!("/api/v2/feature-requests/{id}/accept"), json!({}))
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{:#}", accepted.body);
    let items = &accepted.body["items"];
    assert!(items[0].get("entitlement_id").is_none());
    assert!(items[3]["entitlement_id"].is_string(), "{items:#}");
}
