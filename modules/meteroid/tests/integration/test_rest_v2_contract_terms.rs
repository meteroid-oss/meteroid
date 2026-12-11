//! API v2 and a subscription's contract term: an early cancellation previewed with the fee it
//! bills, the fee read as a contract charge once cancelled, and the plan charge ids a
//! subscription reads.
use crate::helpers::rest_v2::{Answer, Fixture, open_fixture, seed};
use reqwest::StatusCode;
use serde_json::{Value, json};

/// Studio for spotify from today, one user, under a 12-month term cancelled as `cancellation`.
async fn under_term(f: &Fixture, key: &str, cancellation: Value) -> String {
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            key,
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "quantities": {"users": "1"},
                "invoicing": {"charge_automatically": false},
                "term": {"term_months": 12, "cancellation": cancellation}
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    created.body["id"].as_str().expect("an id").to_owned()
}

fn lines_named<'a>(answer: &'a Answer, name: &str) -> Vec<&'a Value> {
    answer.body["documents"]
        .as_array()
        .expect("documents")
        .iter()
        .flat_map(|document| document["lines"].as_array().expect("lines"))
        .filter(|line| line["name"] == name)
        .collect()
}

/// A fixed 500.00 fee: the preview of an immediate cancellation states it and bills it on the
/// final invoice; once cancelled, the subscription reads it as a contract charge, never as one of
/// its charges. Its plan charges read their ids.
/// Rules: R-196
#[tokio::test]
async fn test_rest_v2_early_termination_fee_previewed_and_read_as_a_contract_charge() {
    let f = open_fixture().await;
    seed(&f).await;
    let id = under_term(
        &f,
        "fee-term",
        json!({"type": "with_fee", "fee": {"type": "fixed", "amount": 50000}}),
    )
    .await;

    let read = f.get(&format!("/api/v2/subscriptions/{id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    let platform = read.body["charges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|charge| charge["product"] == "platform")
        .expect("the platform charge");
    assert!(
        platform["plan_charge"]
            .as_str()
            .is_some_and(|id| id.starts_with("price_")),
        "{platform:#}"
    );
    assert!(
        platform["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("sub_price_")),
        "{platform:#}"
    );
    assert!(
        read.body.get("contract_charges").is_none(),
        "{:#}",
        read.body
    );

    let preview = f
        .post(
            &format!("/api/v2/subscriptions/{id}/cancel/preview"),
            json!({"when": {"type": "immediate"}}),
        )
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{:#}", preview.body);
    assert_eq!(
        preview.body["early_termination"]["fee"],
        json!({"amount": 50000, "currency": "EUR"}),
        "{:#}",
        preview.body
    );
    assert_eq!(
        preview.body["early_termination"]["cancellation"]["type"],
        "with_fee"
    );
    let fees: Vec<i64> = lines_named(&preview, "Early termination fee")
        .iter()
        .map(|line| line["amount"].as_i64().expect("an amount"))
        .collect();
    assert_eq!(fees, vec![50000], "{:#}", preview.body);

    let cancelled = f
        .post_once(
            &format!("/api/v2/subscriptions/{id}/cancel"),
            "fee-cancel",
            json!({"when": {"type": "immediate"}}),
        )
        .await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:#}", cancelled.body);

    let read = f.get(&format!("/api/v2/subscriptions/{id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    let contract = read.body["contract_charges"]
        .as_array()
        .expect("contract charges");
    assert_eq!(contract.len(), 1, "{:#}", read.body);
    assert_eq!(contract[0]["type"], "termination_fee");
    assert_eq!(contract[0]["name"], "Early termination fee");
    assert_eq!(
        contract[0]["amount"],
        json!({"amount": 50000, "currency": "EUR"})
    );
    assert!(
        read.body["charges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|charge| charge["name"] != "Early termination fee"),
        "{:#}",
        read.body
    );
}
