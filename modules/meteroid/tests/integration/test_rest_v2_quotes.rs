//! API v2 quotes: a draft with its price schedule and term read back whole, listed, sent with
//! each signer's link, replaced, cancelled once, duplicated, and its status event's v2 payload.
//! The schedule is Enterprise's: the open edition writes it, core refuses it.
use crate::data::ids::{CUST_SPOTIFY_ID, TENANT_ID};
use crate::helpers::rest_v2::seed;
use crate::helpers::rest_v2::{Fixture, fixture};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::SeedLevel;
use common_domain::ids::QuoteId;
use meteroid::module::Modules;
use meteroid_domain::outbox_event::{OutboxEvent, QuoteStatusEvent};
use meteroid_grpc::meteroid::api;
use meteroid_rest::v2::webhook_payloads::{Renderer, data};
use meteroid_testkit::editions::{OpenEdition, core_test_modules};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::str::FromStr;
use std::sync::Arc;

/// The v2 fixture on the open edition: every gate open, subscription phases included.
async fn open_fixture() -> Fixture {
    crate::helpers::init::logging();
    let modules = Modules {
        edition: Arc::new(OpenEdition),
        ..core_test_modules()
    };
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::PLANS,
        instance,
        modules,
    )
    .await;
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
            name: "api-v2-quotes".to_owned(),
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

/// Studio for Spotify, monthly with three users, its platform fee ramped from 29.00 to its list
/// 49.00 after six months, over a twelve-month term.
fn scheduled() -> Value {
    json!({
        "customer": "spotify",
        "plan": "studio",
        "option": "monthly",
        "quantities": {"users": "3"},
        "start_date": "2027-01-01",
        "expires_at": "2030-01-01T00:00:00.000Z",
        "signers": {"recipients": [{"name": "Ada Lovelace", "email": "ada@spotify.com"}]},
        "create_subscription_on_acceptance": true,
        "invoicing": {"net_terms": 30, "charge_automatically": false},
        "phases": [
            {"offset_months": 0, "label": "Ramp", "charges": [{"plan_charge": "platform", "price": "29"}]},
            {"offset_months": 6, "charges": [{"plan_charge": "platform", "price": "49"}]}
        ],
        "term": {"term_months": 12, "notice_days": 30},
        "overview": "Studio for Spotify",
        "sections": [{"title": "Support", "body": "Business hours."}]
    })
}

/// Studio for Spotify at its list prices, one user, nothing scheduled.
fn plain() -> Value {
    json!({
        "customer": "spotify",
        "plan": "studio",
        "quantities": {"users": "1"},
        "signers": {"recipients": [{"name": "Ada Lovelace", "email": "ada@spotify.com"}]},
        "invoicing": {"charge_automatically": false}
    })
}

fn products(quote: &Value) -> Vec<(String, String)> {
    let mut read: Vec<(String, String)> = quote["charges"]
        .as_array()
        .expect("charges")
        .iter()
        .map(|charge| {
            (
                charge["product"].as_str().unwrap().to_owned(),
                charge["origin"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    read.sort();
    read
}

fn phase_prices(quote: &Value) -> Vec<(u64, String)> {
    quote["phases"]
        .as_array()
        .expect("phases")
        .iter()
        .map(|phase| {
            (
                phase["offset_months"].as_u64().unwrap(),
                phase["charges"][0]["price"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Rules: ADR-0013 §3 (resources bare, problems), ADR-0022 §2 (the term on the quote)
#[tokio::test]
async fn test_rest_v2_quote_written_with_its_schedule_read_and_sent() {
    let f = open_fixture().await;
    seed(&f).await;

    let created = f.post("/api/v2/quotes", scheduled()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let quote = &created.body;
    let id = quote["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("quo_"), "{id}");
    assert_eq!(quote["status"], "draft");
    assert!(quote["number"].as_str().unwrap().starts_with("Q-"));
    assert_eq!(quote["customer"]["external_id"], "spotify");
    assert_eq!(quote["customer"]["name"], "Spotify");
    assert_eq!(quote["plan"]["code"], "studio");
    assert_eq!(quote["plan"]["version"], 1);
    assert_eq!(quote["plan"]["option"], "monthly");
    assert_eq!(quote["currency"], "EUR");
    assert_eq!(quote["start_date"], "2027-01-01");
    assert_eq!(quote["expires_at"], "2030-01-01T00:00:00.000Z");
    assert_eq!(quote["activation"], "on_start");
    assert_eq!(
        quote["term"],
        json!({
            "term_months": 12,
            "auto_renew": true,
            "renewal_months": 12,
            "notice_days": 30,
            "cancellation": {"type": "anytime"}
        })
    );
    assert_eq!(
        phase_prices(quote),
        vec![(0, "29".to_owned()), (6, "49".to_owned())]
    );
    assert_eq!(quote["phases"][0]["label"], "Ramp");
    assert!(quote["phases"][1].get("label").is_none());
    assert_eq!(
        products(quote),
        vec![
            ("api".to_owned(), "plan".to_owned()),
            ("platform".to_owned(), "plan".to_owned()),
            ("seat".to_owned(), "plan".to_owned()),
        ]
    );
    assert_eq!(
        quote["signers"],
        json!({
            "recipients": [{"name": "Ada Lovelace", "email": "ada@spotify.com"}],
            "countersigners": [],
            "level": "simple"
        })
    );
    assert_eq!(quote["signatures"], json!([]));
    assert_eq!(quote["create_subscription_on_acceptance"], true);
    assert_eq!(
        quote["invoicing"],
        json!({"net_terms": 30, "auto_finalize": true, "charge_automatically": false})
    );
    assert_eq!(
        quote["customer_actions"],
        json!({"questions": true, "change_requests": true, "decline": true})
    );
    assert_eq!(quote["overview"], "Studio for Spotify");
    assert_eq!(
        quote["sections"],
        json!([{"title": "Support", "body": "Business hours.", "placement": "before_pricing"}])
    );
    assert_eq!(quote["approval"], "not_required");
    assert_eq!(quote["custom_properties"], json!({}));
    assert!(quote.get("subscription").is_none());
    assert!(quote.get("conversion_error").is_none());
    // Over its term: the platform fee at 29.00 then 49.00 six months each, three seats at 10.00
    // and the lowest API level at 19.00 each month.
    let contract = &quote["totals"]["contract"];
    assert_eq!(contract["term_months"], 12, "{:#}", quote["totals"]);
    assert_eq!(contract["months"], 12);
    assert_eq!(contract["total"], 105_600);
    assert_eq!(quote["totals"]["first_invoice"], 7_800);
    assert_eq!(quote["totals"]["first_invoice_date"], "2027-01-01");

    // Read back as created; a list item carries the quote's own fields only.
    let read = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(read.body["phases"], quote["phases"]);
    assert_eq!(read.body["term"], quote["term"]);
    assert_eq!(read.body["charges"], quote["charges"]);
    let other = f.post("/api/v2/quotes", plain()).await;
    assert_eq!(other.status, StatusCode::CREATED, "{:#}", other.body);
    let first = f.get("/api/v2/quotes?limit=1").await;
    assert_eq!(first.status, StatusCode::OK, "{:#}", first.body);
    assert_eq!(first.body["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        first.body["data"][0]["id"], other.body["id"],
        "newest first"
    );
    assert!(first.body["data"][0].get("phases").is_none());
    assert!(first.body["data"][0].get("charges").is_none());
    assert_eq!(first.body["has_more"], true);
    let next = f
        .get(&format!(
            "/api/v2/quotes?limit=1&after={}",
            first.body["next_cursor"].as_str().unwrap()
        ))
        .await;
    assert_eq!(next.body["data"][0]["id"], id.as_str());
    assert_eq!(next.body["has_more"], false);
    let oldest = f.get("/api/v2/quotes?limit=1&order=asc").await;
    assert_eq!(oldest.body["data"][0]["id"], id.as_str());
    let reversed = f
        .get(&format!(
            "/api/v2/quotes?limit=1&order=asc&after={}",
            first.body["next_cursor"].as_str().unwrap()
        ))
        .await;
    assert_eq!(reversed.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reversed.body["errors"][0]["path"], "after");
    let drafts = f
        .get("/api/v2/quotes?customer=spotify&status=draft&status=pending")
        .await;
    assert_eq!(drafts.body["data"].as_array().unwrap().len(), 2);
    let accepted = f.get("/api/v2/quotes?status=accepted").await;
    assert_eq!(accepted.body["data"], json!([]));
    let unknown = f.get("/api/v2/quotes?status=signed").await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.body["errors"][0]["path"], "status");

    // Sent: published, each signer's own link answered.
    let sent = f
        .post(
            &format!("/api/v2/quotes/{id}/send"),
            json!({"message": "As discussed"}),
        )
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{:#}", sent.body);
    assert_eq!(sent.body["quote"]["status"], "pending");
    assert!(sent.body["quote"]["sent_at"].is_string());
    let links = sent.body["signing_links"].as_array().unwrap();
    assert_eq!(links.len(), 1, "{links:#?}");
    assert_eq!(links[0]["email"], "ada@spotify.com");
    assert_eq!(links[0]["name"], "Ada Lovelace");
    assert_eq!(links[0]["role"], "recipient");
    let prefix = format!(
        "{}/portal/quote?token=",
        f.setup.config.public_url.trim_end_matches('/')
    );
    let url = links[0]["url"].as_str().unwrap();
    assert!(
        url.starts_with(&prefix) && url.len() > prefix.len(),
        "{url}"
    );
    let stranger = f
        .post(
            &format!("/api/v2/quotes/{id}/send"),
            json!({"recipient": "eve@example.com"}),
        )
        .await;
    assert_eq!(stranger.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(stranger.body["errors"][0]["path"], "/recipient");

    // Replaced while pending: written whole again, its number kept.
    let mut replaced_body = scheduled();
    replaced_body["term"] = json!({"term_months": 24, "notice_days": 30});
    let replaced = f.put(&format!("/api/v2/quotes/{id}"), replaced_body).await;
    assert_eq!(replaced.status, StatusCode::OK, "{:#}", replaced.body);
    assert_eq!(replaced.body["number"], quote["number"]);
    assert_eq!(replaced.body["term"]["term_months"], 24);
    assert_eq!(replaced.body["term"]["renewal_months"], 24);
}

/// Rules: ADR-0022 §7 (phases with `multiple_phases`, a term with `contract_terms`)
#[tokio::test]
async fn test_rest_v2_quote_schedule_needs_subscription_phases() {
    let f = fixture().await;
    seed(&f).await;
    let refused = f.post("/api/v2/quotes", scheduled()).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:#}", refused.body);
    assert_eq!(refused.body["code"], "feature_not_available");
    assert_eq!(
        refused.body["detail"],
        "Quote phases are not available for your plan"
    );
    let unscheduled = f.post("/api/v2/quotes", plain()).await;
    assert_eq!(
        unscheduled.status,
        StatusCode::CREATED,
        "{:#}",
        unscheduled.body
    );
    assert_eq!(unscheduled.body["phases"], json!([]));
    assert!(unscheduled.body.get("term").is_none());
    // A quote is in its plan's currency.
    let mut in_usd = plain();
    in_usd["currency"] = json!("USD");
    let refused = f.post("/api/v2/quotes", in_usd).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["errors"][0]["path"], "/currency");
}

/// Rules: ADR-0013 §15 (a quote's event carries the quote)
#[tokio::test]
async fn test_rest_v2_quote_cancelled_duplicated_and_its_event() {
    let f = open_fixture().await;
    seed(&f).await;
    let created = f.post("/api/v2/quotes", scheduled()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let id = created.body["id"].as_str().unwrap().to_owned();

    // Duplicated for its customer: a new draft selling the same, signed by the same.
    let copy = f
        .post(&format!("/api/v2/quotes/{id}/duplicate"), json!({}))
        .await;
    assert_eq!(copy.status, StatusCode::CREATED, "{:#}", copy.body);
    assert_ne!(copy.body["id"], created.body["id"]);
    assert_ne!(copy.body["number"], created.body["number"]);
    assert_eq!(copy.body["status"], "draft");
    assert_eq!(copy.body["phases"], created.body["phases"]);
    assert_eq!(copy.body["term"], created.body["term"]);
    assert_eq!(copy.body["charges"], created.body["charges"]);
    assert_eq!(copy.body["signers"], created.body["signers"]);
    assert!(copy.body.get("expires_at").is_none());
    // For another customer, without its recipients.
    let theirs = f
        .post(
            &format!("/api/v2/quotes/{id}/duplicate"),
            json!({"customer": "uber"}),
        )
        .await;
    assert_eq!(theirs.status, StatusCode::CREATED, "{:#}", theirs.body);
    assert_eq!(theirs.body["customer"]["external_id"], "uber");
    assert_eq!(theirs.body["signers"]["recipients"], json!([]));

    // Cancelled once, with its reason; a second cancellation is refused.
    let cancelled = f
        .post(
            &format!("/api/v2/quotes/{id}/cancel"),
            json!({"reason": "Lost to a competitor"}),
        )
        .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:#}", cancelled.body);
    assert_eq!(cancelled.body["status"], "cancelled");
    let again = f
        .post(&format!("/api/v2/quotes/{id}/cancel"), json!({}))
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:#}", again.body);
    assert_eq!(again.body["code"], "conflict");
    assert_eq!(
        again.body["detail"],
        "Only a draft or a pending quote is cancelled: this one is cancelled"
    );
    let resent = f
        .post(&format!("/api/v2/quotes/{id}/send"), json!({}))
        .await;
    assert_eq!(resent.status, StatusCode::CONFLICT);

    // Its `quote.cancelled` payload: the quote's number, status, totals and properties beside
    // what the event observed.
    let renderer = Renderer {
        store: f.setup.store.clone(),
        services: f.setup.services.clone(),
    };
    let event = OutboxEvent::quote_cancelled(QuoteStatusEvent::new(
        QuoteId::from_str(&id).unwrap(),
        TENANT_ID,
        CUST_SPOTIFY_ID,
        Some("Lost to a competitor".to_owned()),
    ));
    let payload = data(&renderer, &event).await.unwrap();
    let read = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(
        payload,
        json!({
            "quote": id,
            "customer": created.body["customer"],
            "number": created.body["number"],
            "status": "cancelled",
            "totals": read.body["totals"],
            "custom_properties": {},
            "reason": "Lost to a competitor"
        })
    );
    assert_eq!(payload["totals"]["contract"]["total"], 105_600);
}

/// A quote signed outside the portal: recorded as accepted in its signer's name, then converted.
#[tokio::test]
async fn test_rest_v2_quote_accepted_for_the_customer_then_converted() {
    let f = fixture().await;
    seed(&f).await;
    let created = f.post("/api/v2/quotes", plain()).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let id = created.body["id"].as_str().unwrap().to_owned();
    let acceptance = json!({
        "name": "Ada Lovelace",
        "email": "ada@spotify.com",
        "title": "CTO",
        "note": "Signed order form, reference SO-2041"
    });

    // A draft is sent first.
    let draft = f
        .post(&format!("/api/v2/quotes/{id}/accept"), acceptance.clone())
        .await;
    assert_eq!(draft.status, StatusCode::CONFLICT, "{:#}", draft.body);
    assert_eq!(
        draft.body["detail"],
        "Only a pending quote is accepted: this one is draft"
    );
    let unconverted = f
        .post(&format!("/api/v2/quotes/{id}/convert"), json!({}))
        .await;
    assert_eq!(unconverted.status, StatusCode::CONFLICT);

    let sent = f
        .post(&format!("/api/v2/quotes/{id}/send"), json!({}))
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{:#}", sent.body);
    let refused = f
        .post(
            &format!("/api/v2/quotes/{id}/accept"),
            json!({"name": "Ada Lovelace", "email": "not an email"}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.body["errors"][0]["path"], "/email");

    let accepted = f
        .post(&format!("/api/v2/quotes/{id}/accept"), acceptance.clone())
        .await;
    assert_eq!(accepted.status, StatusCode::OK, "{:#}", accepted.body);
    assert_eq!(accepted.body["status"], "accepted");
    assert!(accepted.body["accepted_at"].is_string());
    let signature = &accepted.body["signatures"][0];
    assert_eq!(
        (&signature["name"], &signature["email"], &signature["title"]),
        (
            &json!("Ada Lovelace"),
            &json!("ada@spotify.com"),
            &json!("CTO")
        )
    );
    assert!(accepted.body.get("subscription").is_none());
    let again = f
        .post(&format!("/api/v2/quotes/{id}/accept"), acceptance)
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:#}", again.body);

    let converted = f
        .post(&format!("/api/v2/quotes/{id}/convert"), json!({}))
        .await;
    assert_eq!(converted.status, StatusCode::OK, "{:#}", converted.body);
    let subscription = converted.body["subscription"]["id"]
        .as_str()
        .expect("the quote names its subscription");
    let read = f
        .get(&format!("/api/v2/subscriptions/{subscription}"))
        .await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(read.body["customer"]["external_id"], "spotify");
    assert_eq!(read.body["plan"]["code"], "studio");
    let twice = f
        .post(&format!("/api/v2/quotes/{id}/convert"), json!({}))
        .await;
    assert_eq!(twice.status, StatusCode::CONFLICT, "{:#}", twice.body);
}
