//! Checkout sessions through the public REST API v2 (ADR-0013 §15): created by codes as a
//! subscription is (the customer by alias, the plan by code, its option, seats, add-ons and
//! coupons), replayed by their Idempotency-Key, read, listed by cursor, cancelled; snake_case
//! enums, prefixed ids, and the problems a refused request answers.
use crate::data::ids::TENANT_ID;
use crate::helpers::rest_v2::{Fixture, fixture};
use crate::helpers::rest_v2::{seed, seed_sites, site};
use common_domain::ids::{BaseId, SubscriptionId};
use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use common_domain::timezone::UtcDayOf;
use diesel_models::run::RunQueryDsl;
use meteroid_domain::outbox_event::{OutboxEvent, SubscriptionUpdateType};
use meteroid_domain::pgmq::PgmqQueue;
use meteroid_store::repositories::pgmq::PgmqInterface;
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::str::FromStr;

fn ids(page: &Value) -> Vec<String> {
    page["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Rules: ADR-0013 §15
#[tokio::test]
async fn test_rest_v2_checkout_sessions() {
    let f = fixture().await;
    seed(&f).await;

    // Created by codes, with its hosted page.
    let body = json!({
        "customer": "spotify",
        "plan": "studio",
        "option": "annual",
        "quantities": {"users": "4"},
        "add_ons": [{"add_on": "support"}],
        "coupons": ["launch10"],
        "trial": {"type": "custom", "days": 14},
        "invoicing": {"net_terms": 30, "memo": "Thanks"},
        "success_url": "https://acme.example/billing/done",
        "cancel_url": "https://acme.example/pricing",
        "metadata": {"crm": "42"}
    });
    let created = f
        .post_once("/api/v2/checkout-sessions", "checkout-studio", body.clone())
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let session = &created.body;
    let id = session["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("che_"), "{id}");
    assert_eq!(session["type"], "self_serve");
    assert_eq!(session["status"], "created");
    // What it names reads as references: an id and the human key.
    assert!(
        session["customer"]["id"]
            .as_str()
            .unwrap()
            .starts_with("cus_")
    );
    assert_eq!(session["customer"]["external_id"], "spotify");
    assert!(session["plan"]["id"].as_str().unwrap().starts_with("plan_"));
    assert_eq!(
        (
            &session["plan"]["code"],
            &session["plan"]["version"],
            &session["plan"]["option"]
        ),
        (&json!("studio"), &json!(1), &json!("annual"))
    );
    assert_eq!(session["add_ons"][0]["add_on"]["code"], "support");
    assert!(
        session["add_ons"][0]["add_on"]["id"]
            .as_str()
            .unwrap()
            .starts_with("add_")
    );
    assert_eq!(session["add_ons"][0]["quantity"], 1);
    assert_eq!(session["coupons"][0]["code"], "LAUNCH10");
    assert!(
        session["coupons"][0]["id"]
            .as_str()
            .unwrap()
            .starts_with("cou_")
    );
    assert_eq!(session["trial"], json!({"type": "custom", "days": 14}));
    // What it bills from the trial's end, per cadence: the annual platform fee each year, the
    // seats and the add-on each month.
    let after_trial = &session["after_trial"];
    assert_eq!(after_trial["currency"], "EUR", "{session:#}");
    assert_eq!(
        after_trial["start_date"],
        (chrono::Utc::now().utc_day() + chrono::Duration::days(14)).to_string()
    );
    let recurring = after_trial["recurring"].as_array().expect("per cadence");
    assert_eq!(recurring.len(), 2, "{after_trial}");
    let every = |interval: &str| {
        recurring
            .iter()
            .find(|entry| entry["cadence"] == interval)
            .unwrap_or_else(|| panic!("{interval}: {after_trial}"))["amount"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(every("annual"), 199_000, "{after_trial}");
    assert!(every("monthly") >= 4 * 1_000, "{after_trial}");
    assert_eq!(session["invoicing"]["net_terms"], 30);
    assert_eq!(session["invoicing"]["memo"], "Thanks");
    assert_eq!(session["invoicing"]["auto_finalize"], true);
    assert_eq!(session["success_url"], "https://acme.example/billing/done");
    assert_eq!(session["metadata"], json!({"crm": "42"}));
    assert!(
        session["url"]
            .as_str()
            .unwrap()
            .contains("/checkout?token="),
        "{session:#}"
    );
    assert!(session["expires_at"].is_string(), "an hour by default");
    assert!(session.get("checkout_type").is_none() && session.get("plan_version_id").is_none());

    // The same key and body replays it; another body under the key is refused.
    let replay = f
        .post_once("/api/v2/checkout-sessions", "checkout-studio", body)
        .await;
    assert_eq!(replay.status, StatusCode::CREATED);
    assert_eq!(replay.header("Idempotent-Replayed"), Some("true"));
    assert_eq!(replay.body["id"], id.as_str());
    let reused = f
        .post_once(
            "/api/v2/checkout-sessions",
            "checkout-studio",
            json!({"customer": "spotify", "plan": "scale"}),
        )
        .await;
    assert_eq!(reused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reused.body["code"], "idempotency_key_reused");

    // Read by id.
    let read = f.get(&format!("/api/v2/checkout-sessions/{id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(read.body["plan"]["option"], "annual");
    assert!(read.body["url"].is_string());

    // Refused at their JSON pointer.
    let refusals = [
        (json!({"customer": "nobody", "plan": "studio"}), "/customer"),
        (
            json!({"customer": "spotify", "plan": "no-such-plan"}),
            "/plan",
        ),
        (
            json!({"customer": "spotify", "plan": "studio", "option": "weekly"}),
            "/option",
        ),
        (
            json!({"customer": "spotify", "plan": "studio", "quantities": {"licences": "2"}}),
            "/quantities/licences",
        ),
        (
            json!({"customer": "spotify", "plan": "studio", "success_url": "javascript:alert(1)"}),
            "/success_url",
        ),
    ];
    for (body, path) in refusals {
        let refused = f.post("/api/v2/checkout-sessions", body).await;
        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path}: {:#}",
            refused.body
        );
        assert_eq!(
            refused.header("content-type"),
            Some("application/problem+json")
        );
        assert_eq!(
            refused.body["errors"][0]["path"], path,
            "{:#}",
            refused.body
        );
    }

    // Listed by cursor, newest first, without their page.
    let other = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "scale", "expires_in_hours": 0}),
        )
        .await;
    assert_eq!(other.status, StatusCode::CREATED, "{:#}", other.body);
    let other_id = other.body["id"].as_str().unwrap().to_owned();
    assert!(other.body.get("expires_at").is_none(), "never expires");
    let first = f
        .get("/api/v2/checkout-sessions?customer=spotify&limit=1")
        .await;
    assert_eq!(first.status, StatusCode::OK, "{:#}", first.body);
    assert_eq!(ids(&first.body), vec![other_id.clone()]);
    assert_eq!(first.body["has_more"], true);
    assert!(first.body["data"][0].get("url").is_none());
    let cursor = first.body["next_cursor"].as_str().unwrap().to_owned();
    let second = f
        .get(&format!(
            "/api/v2/checkout-sessions?customer=spotify&limit=1&after={cursor}"
        ))
        .await;
    assert_eq!(ids(&second.body), vec![id.clone()]);
    assert_eq!(second.body["has_more"], false);
    // A query value that does not read is refused at its parameter, as a bad limit is.
    let shouting = f.get("/api/v2/checkout-sessions?status=CREATED").await;
    assert_eq!(shouting.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(shouting.body["code"], "validation_failed");
    assert_eq!(shouting.body["errors"][0]["path"], "status");
    // A parameter the list does not take is refused, never read as no filter.
    let misnamed = f.get("/api/v2/checkout-sessions?customer_id=spotify").await;
    assert_eq!(misnamed.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(misnamed.body["errors"][0]["path"], "customer_id");
    assert_eq!(misnamed.body["errors"][0]["code"], "unknown");
    // A cursor keeps the order its page was read in.
    let reversed = f
        .get(&format!(
            "/api/v2/checkout-sessions?customer=spotify&limit=1&order=asc&after={cursor}"
        ))
        .await;
    assert_eq!(reversed.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reversed.body["errors"][0]["path"], "after");
    // Several statuses, the parameter repeated.
    let open = f
        .get("/api/v2/checkout-sessions?customer=spotify&status=created&status=awaiting_payment")
        .await;
    assert_eq!(open.status, StatusCode::OK, "{:#}", open.body);
    assert_eq!(ids(&open.body), vec![other_id.clone(), id.clone()]);
    let closed = f
        .get("/api/v2/checkout-sessions?customer=spotify&status=completed&status=expired")
        .await;
    assert_eq!(closed.status, StatusCode::OK, "{:#}", closed.body);
    assert!(ids(&closed.body).is_empty());

    // Cancelled once; a second time is a conflict.
    let cancelled = f
        .post(
            &format!("/api/v2/checkout-sessions/{other_id}/cancel"),
            json!({}),
        )
        .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:#}", cancelled.body);
    assert_eq!(cancelled.body["status"], "cancelled");
    assert!(cancelled.body.get("url").is_none());
    let again = f
        .post(
            &format!("/api/v2/checkout-sessions/{other_id}/cancel"),
            json!({}),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:#}", again.body);
    assert_eq!(again.body["code"], "conflict");
    let cancelled_only = f
        .get("/api/v2/checkout-sessions?customer=spotify&status=cancelled")
        .await;
    assert_eq!(ids(&cancelled_only.body), vec![other_id]);

    let missing = f.get("/api/v2/checkout-sessions/che_nonexistent").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.body["code"], "not_found");
}

fn refused_at(answer: &crate::helpers::rest_v2::Answer, path: &str) {
    assert_eq!(
        answer.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{path}: {:#}",
        answer.body
    );
    assert_eq!(answer.body["errors"][0]["path"], path, "{:#}", answer.body);
}

/// Rules: ADR-0013 §17, §25 (a session for a resource; the resource's refusals at `/resource`, the
/// offer's at `/plan`)
#[tokio::test]
async fn test_rest_v2_checkout_session_for_a_resource() {
    let f = fixture().await;
    seed(&f).await;
    seed_sites(&f).await;
    let s1 = site(&f, "spotify", "s1").await;
    site(&f, "spotify", "s2").await;
    site(&f, "spotify", "s3").await;
    let theirs = site(&f, "uber", "u1").await;

    let created = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "studio",
                   "resource": {"type": "site", "key": "s1"}}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let resource = json!({"id": s1, "type": "site", "key": "s1"});
    assert_eq!(created.body["resource"], resource);
    // Studio is sold for the customer and prices `bandwidth`, attributed to the customer only.
    assert_eq!(
        created.body["warnings"],
        json!(["plan_sold_for_mismatch", "metric_not_attributed"])
    );
    assert_eq!(created.body["metrics_not_attributed"], json!(["bandwidth"]));
    let id = created.body["id"].as_str().unwrap();
    let read = f.get(&format!("/api/v2/checkout-sessions/{id}")).await;
    assert_eq!(read.body["resource"], resource, "{:#}", read.body);
    assert!(read.body.get("warnings").is_none(), "told on creation only");
    let listed = f.get("/api/v2/checkout-sessions?customer=spotify").await;
    assert_eq!(
        listed.body["data"][0]["resource"], resource,
        "{:#}",
        listed.body
    );
    let customer_wide = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "studio"}),
        )
        .await;
    assert_eq!(customer_wide.status, StatusCode::CREATED);
    assert!(customer_wide.body.get("resource").is_none());
    assert!(
        customer_wide.body.get("warnings").is_none(),
        "{:#}",
        customer_wide.body
    );

    // The resource at fault: already sold to a live subscription, archived, another customer's.
    let sold = f
        .post_once(
            "/api/v2/subscriptions",
            "sell-s2",
            json!({"customer": "spotify", "plan": "studio", "quantities": {"users": "1"},
                   "resource": {"type": "site", "key": "s2"},
                   "invoicing": {"charge_automatically": false}}),
        )
        .await;
    assert_eq!(sold.status, StatusCode::CREATED, "{:#}", sold.body);
    let on_sold = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "studio",
                   "resource": {"type": "site", "key": "s2"}}),
        )
        .await;
    refused_at(&on_sold, "/resource");
    let archived = f
        .post(
            "/api/v2/customers/spotify/resources/site/s3/archive",
            json!({}),
        )
        .await;
    assert_eq!(archived.status, StatusCode::OK, "{:#}", archived.body);
    let on_archived = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "studio",
                   "resource": {"type": "site", "key": "s3"}}),
        )
        .await;
    refused_at(&on_archived, "/resource");
    let not_theirs = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "studio", "resource": {"id": theirs}}),
        )
        .await;
    refused_at(&not_theirs, "/resource");
    assert_eq!(not_theirs.body["errors"][0]["code"], "not_found");

    // The offer at fault: a plan whose rule leaves the customer out (Spotify has no address).
    diesel::sql_query(
        "UPDATE plan SET eligibility = '{\"countries\": [\"JP\"]}'::jsonb
         WHERE tenant_id = $1 AND code = 'scale'",
    )
    .bind::<diesel::sql_types::Uuid, _>(TENANT_ID.as_uuid())
    .execute(&mut f.setup.store.get_conn().await.unwrap())
    .await
    .unwrap();
    let ruled_out = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "scale"}),
        )
        .await;
    refused_at(&ruled_out, "/plan");
    let ruled_out_for_a_site = f
        .post(
            "/api/v2/checkout-sessions",
            json!({"customer": "spotify", "plan": "scale",
                   "resource": {"type": "site", "key": "s1"}}),
        )
        .await;
    refused_at(&ruled_out_for_a_site, "/plan");
}

/// The offer and trial a session is sent read back as sent: the plan's offer asked or none, no
/// trial, an end date with whose entitlements and what its end does, by days; left out, absent.
/// Rules: R-153, R-170
#[tokio::test]
async fn test_rest_v2_checkout_session_reads_back_its_trial() {
    let f = fixture().await;
    seed(&f).await;
    let end_date = (chrono::Utc::now().utc_day() + chrono::Duration::days(20)).to_string();
    let sent = [
        (Some(json!({"type": "plan"})), None),
        (Some(json!({"type": "none"})), Some(json!({"type": "none"}))),
        (
            None,
            Some(json!({
                "type": "custom",
                "end_date": end_date,
                "entitlements_from": "scale",
                "at_end": {"type": "cancel"},
                "missing_payment_method": {"type": "cancel"}
            })),
        ),
        (None, Some(json!({"type": "custom", "days": 9}))),
    ];
    for (n, (offer, trial)) in sent.into_iter().enumerate() {
        let mut body = json!({
            "customer": "spotify",
            "plan": "studio",
            "option": "monthly",
            "quantities": {"users": "1"}
        });
        if let Some(offer) = &offer {
            body["offer"] = offer.clone();
        }
        if let Some(trial) = &trial {
            body["trial"] = trial.clone();
        }
        let created = f
            .post_once(
                "/api/v2/checkout-sessions",
                &format!("checkout-trial-{n}"),
                body,
            )
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
        let id = created.body["id"].as_str().unwrap();
        let read = f.get(&format!("/api/v2/checkout-sessions/{id}")).await;
        assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
        for session in [&created.body, &read.body] {
            assert_eq!(session.get("offer"), offer.as_ref(), "{session:#}");
            assert_eq!(session.get("trial"), trial.as_ref(), "{session:#}");
        }
    }
}

/// An `on_checkout` subscription completed without a browser: its checkout paid on the test
/// gateway through the API, which starts it; a checkout is paid once.
#[tokio::test]
async fn test_rest_v2_checkout_completed_on_the_test_gateway() {
    let f = fixture().await;
    seed(&f).await;
    crate::data::payment::run_mock_payment_provider_seed(&f.setup.store.pool, false).await;
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            "create-on-checkout",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "quantities": {"users": "2"},
                "activation": "on_checkout"
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    assert_eq!(created.body["status"], "pending_activation");
    let subscription = created.body["id"].as_str().unwrap().to_owned();
    let session = created.body["checkout_session"]["id"]
        .as_str()
        .expect("its checkout")
        .to_owned();
    let activated = f
        .post_once(
            &format!("/api/v2/subscriptions/{subscription}/activate"),
            "activate-on-checkout",
            json!({}),
        )
        .await;
    assert_eq!(
        activated.status,
        StatusCode::CONFLICT,
        "{:#}",
        activated.body
    );

    let completed = f
        .post(
            &format!("/api/v2/checkout-sessions/{session}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(completed.status, StatusCode::OK, "{:#}", completed.body);
    assert_eq!(completed.body["status"], "completed");
    assert_eq!(completed.body["subscription"]["id"], subscription.as_str());
    assert!(completed.body["completed_at"].is_string());
    let read = f
        .get(&format!("/api/v2/subscriptions/{subscription}"))
        .await;
    assert_eq!(read.body["status"], "active", "{:#}", read.body);
    assert_eq!(activated_webhooks(&f, &subscription).await, 1);

    let again = f
        .post(
            &format!("/api/v2/checkout-sessions/{session}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:#}", again.body);
}

fn at(instant: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(instant)
        .unwrap()
        .to_utc()
}

/// The billing controller over the customers due, without the daily sweep that recomputes every
/// wake: what is due must have been woken by its writer.
async fn run_due_billing_controllers(f: &Fixture) {
    f.setup
        .services
        .run_billing_controller_one_step(10_000)
        .await
        .unwrap();
}

async fn run_billing_controller(f: &Fixture) {
    f.setup.services.sweep_billing_controller().await.unwrap();
    f.setup
        .services
        .run_billing_controller_one_step(10_000)
        .await
        .unwrap();
}

/// The subscription's `Activated` webhooks on the `webhook_out` queue.
async fn activated_webhooks(f: &Fixture, subscription: &str) -> usize {
    let subscription = SubscriptionId::from_str(subscription).unwrap();
    f.setup
        .store
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(500),
            MessageReadVtSec(0),
        )
        .await
        .unwrap()
        .into_iter()
        .filter_map(|message| message.message)
        .filter_map(|message| serde_json::from_value::<OutboxEvent>(message.0).ok())
        .filter(|event| match event {
            OutboxEvent::SubscriptionUpdated(updated) => {
                updated.subscription_id == subscription
                    && updated.change_type == Some(SubscriptionUpdateType::Activated)
            }
            _ => false,
        })
        .count()
}

/// A monthly checkout paid at 22:29 UTC on June 1 for a June 2 start; its subscription's id.
async fn paid_before_its_start_date(f: &Fixture, key: &str) -> String {
    seed(f).await;
    crate::data::payment::run_mock_payment_provider_seed(&f.setup.store.pool, false).await;
    common_clock::test::set(at("2027-06-01T22:29:00Z"));
    let created = f
        .post_once(
            "/api/v2/checkout-sessions",
            key,
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "start_date": "2027-06-02",
                "quantities": {"users": "2"},
                "trial": {"type": "none"}
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let session = created.body["id"].as_str().unwrap();
    let completed = f
        .post(
            &format!("/api/v2/checkout-sessions/{session}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(completed.status, StatusCode::OK, "{:#}", completed.body);
    completed.body["subscription"]["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A checkout paid before its start date leaves the subscription pending until that date, as the
/// billing controller reads it. The controller starts it on the date, without billing it again,
/// and sends its one `Activated` webhook then.
/// Rules: R-219
#[tokio::test]
async fn a_checkout_paid_before_its_start_date_starts_on_that_date() {
    let f = fixture().await;
    let subscription = paid_before_its_start_date(&f, "checkout-paid-before-start").await;
    let path = format!("/api/v2/subscriptions/{subscription}");

    let paid = f.get(&path).await;
    assert_eq!(paid.body["status"], "pending_activation", "{:#}", paid.body);
    assert_eq!(paid.body["current_period"]["start"], "2027-06-02");
    assert_eq!(paid.body["current_period"]["end"], "2027-07-02");
    run_due_billing_controllers(&f).await;
    let swept = f.get(&path).await;
    assert_eq!(
        swept.body["status"], "pending_activation",
        "{:#}",
        swept.body
    );
    assert_eq!(activated_webhooks(&f, &subscription).await, 0);

    common_clock::test::set(at("2027-06-02T00:00:01Z"));
    run_due_billing_controllers(&f).await;
    let started = f.get(&path).await;
    assert_eq!(started.body["status"], "active", "{:#}", started.body);
    assert_eq!(started.body["current_period"]["start"], "2027-06-02");
    assert_eq!(started.body["current_period"]["end"], "2027-07-02");
    assert_eq!(activated_webhooks(&f, &subscription).await, 1);

    run_due_billing_controllers(&f).await;
    assert_eq!(activated_webhooks(&f, &subscription).await, 1);
    let invoices = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    assert_eq!(
        invoices.body["data"].as_array().unwrap().len(),
        1,
        "{:#}",
        invoices.body
    );
}

/// A subscription awaiting its checkout, paid before its start date, starts on that date as one
/// created by a checkout does: pending until then, with one `Activated` webhook at its start.
/// Rules: R-219
#[tokio::test]
async fn a_subscription_checkout_paid_before_its_start_date_starts_on_that_date() {
    let f = fixture().await;
    seed(&f).await;
    crate::data::payment::run_mock_payment_provider_seed(&f.setup.store.pool, false).await;
    common_clock::test::set(at("2027-06-01T22:29:00Z"));
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            "create-on-checkout-later",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "start_date": "2027-06-02",
                "quantities": {"users": "2"},
                "activation": "on_checkout"
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let subscription = created.body["id"].as_str().unwrap().to_owned();
    let session = created.body["checkout_session"]["id"].as_str().unwrap();
    let completed = f
        .post(
            &format!("/api/v2/checkout-sessions/{session}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(completed.status, StatusCode::OK, "{:#}", completed.body);
    let path = format!("/api/v2/subscriptions/{subscription}");

    run_billing_controller(&f).await;
    let paid = f.get(&path).await;
    assert_eq!(paid.body["status"], "pending_activation", "{:#}", paid.body);
    assert_eq!(paid.body["current_period"]["end"], "2027-07-02");
    assert_eq!(activated_webhooks(&f, &subscription).await, 0);

    common_clock::test::set(at("2027-06-02T00:00:01Z"));
    run_billing_controller(&f).await;
    let started = f.get(&path).await;
    assert_eq!(started.body["status"], "active", "{:#}", started.body);
    assert_eq!(activated_webhooks(&f, &subscription).await, 1);
    let invoices = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    assert_eq!(
        invoices.body["data"].as_array().unwrap().len(),
        1,
        "{:#}",
        invoices.body
    );
}

/// A customer in Istanbul paying at 01:29 on June 2, still June 1 in UTC, starts on its own June 2:
/// active from the payment, through the billing controller, and renewing on July 2.
/// Rules: R-220
#[tokio::test]
async fn a_checkout_paid_after_local_midnight_starts_active_on_the_customers_day() {
    let f = fixture().await;
    seed(&f).await;
    crate::data::payment::run_mock_payment_provider_seed(&f.setup.store.pool, false).await;
    let moved = f
        .patch(
            "/api/v2/customers/spotify",
            json!({"scheduled_timezone_change": {"timezone": "Europe/Istanbul"}}),
        )
        .await;
    assert_eq!(moved.status, StatusCode::OK, "{:#}", moved.body);
    assert_eq!(
        moved.body["timezone"], "Europe/Istanbul",
        "never billed: at once"
    );

    common_clock::test::set(at("2027-06-01T22:29:00Z"));
    let created = f
        .post_once(
            "/api/v2/checkout-sessions",
            "checkout-local-day",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "quantities": {"users": "2"},
                "trial": {"type": "none"}
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let session = created.body["id"].as_str().unwrap();
    let completed = f
        .post(
            &format!("/api/v2/checkout-sessions/{session}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(completed.status, StatusCode::OK, "{:#}", completed.body);
    let subscription = completed.body["subscription"]["id"].as_str().unwrap();
    let path = format!("/api/v2/subscriptions/{subscription}");

    run_billing_controller(&f).await;
    let paid = f.get(&path).await;
    assert_eq!(paid.body["status"], "active", "{:#}", paid.body);
    assert_eq!(paid.body["current_period"]["start"], "2027-06-02");
    assert_eq!(paid.body["current_period"]["end"], "2027-07-02");
    assert_eq!(activated_webhooks(&f, subscription).await, 1);
}

/// A subscription paid for before its start date and cancelled before it gives the payment back:
/// it is cancelled with a credit note, not aborted.
/// Rules: R-219, R-013
#[tokio::test]
async fn a_checkout_paid_before_its_start_date_cancelled_before_it_gives_the_payment_back() {
    let f = fixture().await;
    let subscription = paid_before_its_start_date(&f, "checkout-cancelled-before-start").await;
    let base = format!("/api/v2/subscriptions/{subscription}");

    let preview = f
        .post(
            &format!("{base}/cancel/preview"),
            json!({"when": {"type": "immediate"}}),
        )
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{:#}", preview.body);
    let invoices = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    let paid = &invoices.body["data"][0];
    let credit_note = preview.body["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["type"] == "credit_note")
        .unwrap_or_else(|| panic!("no credit note: {:#}", preview.body));
    assert_eq!(
        credit_note["total"].as_i64().unwrap(),
        -paid["total"].as_i64().unwrap(),
        "{credit_note:#} {paid:#}"
    );
    let cancelled = f
        .post_once(
            &format!("{base}/cancel"),
            "cancel-before-start",
            json!({"when": {"type": "immediate"}}),
        )
        .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:#}", cancelled.body);
    assert_eq!(
        cancelled.body["subscription"]["status"], "cancelled",
        "{:#}",
        cancelled.body
    );

    // Counted from its payment, it leaves the active subscriptions on its cancellation, never
    // before it was counted.
    #[derive(diesel::QueryableByName, Debug, PartialEq)]
    struct Lifecycle {
        #[diesel(sql_type = diesel::sql_types::Text)]
        kind: String,
        #[diesel(sql_type = diesel::sql_types::Date)]
        applies_to: chrono::NaiveDate,
    }
    let events: Vec<Lifecycle> = diesel::sql_query(
        "SELECT event_type::text AS kind, applies_to FROM subscription_event
         WHERE subscription_id = $1 AND event_type IN ('ACTIVATED', 'CANCELLED')
         ORDER BY created_at",
    )
    .bind::<diesel::sql_types::Uuid, _>(SubscriptionId::from_str(&subscription).unwrap().as_uuid())
    .load(&mut f.setup.store.get_conn().await.unwrap())
    .await
    .unwrap();
    let paid_on = chrono::NaiveDate::from_ymd_opt(2027, 6, 1).unwrap();
    assert_eq!(
        events,
        vec![
            Lifecycle {
                kind: "ACTIVATED".to_owned(),
                applies_to: paid_on,
            },
            Lifecycle {
                kind: "CANCELLED".to_owned(),
                applies_to: paid_on,
            },
        ]
    );
}

/// A plan change sold at a checkout, paid on the test gateway through the API for the amount its
/// hosted page shows: the plan is changed and its invoice paid.
#[tokio::test]
async fn test_rest_v2_plan_change_checkout_completed_on_the_test_gateway() {
    let f = fixture().await;
    seed(&f).await;
    crate::data::payment::run_mock_payment_provider_seed(&f.setup.store.pool, false).await;
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            "plan-change-on-checkout",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "quantities": {"users": "2"},
                "activation": "on_checkout"
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let subscription = created.body["id"].as_str().unwrap().to_owned();
    let first = created.body["checkout_session"]["id"].as_str().unwrap();
    let started = f
        .post(
            &format!("/api/v2/checkout-sessions/{first}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(started.status, StatusCode::OK, "{:#}", started.body);

    let changed = f
        .post_once(
            &format!("/api/v2/subscriptions/{subscription}/plan-change"),
            "plan-change-checkout",
            json!({"plan": "scale", "when": {"type": "immediate"}, "checkout": {}}),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{:#}", changed.body);
    assert_eq!(
        changed.body["status"], "checkout_required",
        "{:#}",
        changed.body
    );
    let session = changed.body["checkout"]["id"].as_str().unwrap().to_owned();
    let still = f
        .get(&format!("/api/v2/subscriptions/{subscription}"))
        .await;
    assert_eq!(still.body["plan"]["code"], "studio");

    let completed = f
        .post(
            &format!("/api/v2/checkout-sessions/{session}/complete"),
            json!({}),
        )
        .await;
    assert_eq!(completed.status, StatusCode::OK, "{:#}", completed.body);
    assert_eq!(
        completed.body["status"], "completed",
        "{:#}",
        completed.body
    );

    let read = f
        .get(&format!("/api/v2/subscriptions/{subscription}"))
        .await;
    assert_eq!(read.body["plan"]["code"], "scale", "{:#}", read.body);
    let invoices = f
        .get(&format!(
            "/api/v2/invoices?subscription={subscription}&limit=100"
        ))
        .await;
    let data = invoices.body["data"].as_array().unwrap();
    assert!(data.len() >= 2, "{:#}", invoices.body);
    assert!(
        data.iter()
            .all(|invoice| invoice["payment_status"] == "paid"),
        "{:#}",
        invoices.body
    );
}
