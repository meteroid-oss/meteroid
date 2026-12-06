//! API v2 and a subscription's contract term: an early cancellation previewed with the fee it
//! bills, the fee read as a contract charge once cancelled, a lock-in ended early with a reason,
//! the plan charge ids a subscription reads, and a plan draft's phase template and default term.
use crate::helpers::rest_v2::{Answer, Fixture, fixture, open_fixture, seed, version};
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

/// A lock-in refuses an early cancellation and its preview (`409`) until it is ended early with
/// a reason; a blank reason is refused at its field, and a term the date does not break needs
/// none.
/// Rules: R-195
#[tokio::test]
async fn test_rest_v2_lock_in_ended_early_with_a_reason() {
    let f = open_fixture().await;
    seed(&f).await;
    let locked = under_term(&f, "lock-term", json!({"type": "at_term_end"})).await;
    let immediate = json!({"when": {"type": "immediate"}});

    let preview = f
        .post(
            &format!("/api/v2/subscriptions/{locked}/cancel/preview"),
            immediate.clone(),
        )
        .await;
    assert_eq!(preview.status, StatusCode::CONFLICT, "{:#}", preview.body);
    let refused = f
        .post_once(
            &format!("/api/v2/subscriptions/{locked}/cancel"),
            "lock-refused",
            immediate.clone(),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{:#}", refused.body);
    assert!(
        refused.body["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("end it early")),
        "{:#}",
        refused.body
    );

    let blank = f
        .post(
            &format!("/api/v2/subscriptions/{locked}/cancel/preview"),
            json!({"when": {"type": "immediate"}, "end_term_early": {"reason": " "}}),
        )
        .await;
    assert_eq!(
        blank.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        blank.body
    );
    assert_eq!(blank.body["errors"][0]["path"], "/end_term_early/reason");

    let early = json!({
        "when": {"type": "immediate"},
        "end_term_early": {"reason": "The customer was acquired"}
    });
    let preview = f
        .post(
            &format!("/api/v2/subscriptions/{locked}/cancel/preview"),
            early.clone(),
        )
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{:#}", preview.body);
    assert_eq!(
        preview.body["early_termination"]["cancellation"]["type"],
        "at_term_end"
    );
    assert!(preview.body["early_termination"].get("fee").is_none());
    assert_eq!(preview.body["early_termination"]["milestones"]["amount"], 0);
    let ended = f
        .post_once(
            &format!("/api/v2/subscriptions/{locked}/cancel"),
            "lock-ended",
            early.clone(),
        )
        .await;
    assert_eq!(ended.status, StatusCode::OK, "{:#}", ended.body);

    let anytime = under_term(&f, "anytime-term", json!({"type": "anytime"})).await;
    let unneeded = f
        .post_once(
            &format!("/api/v2/subscriptions/{anytime}/cancel"),
            "anytime-early",
            early,
        )
        .await;
    assert_eq!(
        unneeded.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        unneeded.body
    );
}

/// A draft's default term and phase template are written beside it, read on its version, kept
/// when the draft is written again and published with it; a notice as long as the term is
/// refused naming the bound, and core has no contract terms.
/// Rules: ADR-0022 §2, R-154
#[tokio::test]
async fn test_rest_v2_plan_draft_phases_and_term() {
    let f = open_fixture().await;
    seed(&f).await;
    let draft = f
        .put("/api/v2/plans/studio/draft", version("59", "10"))
        .await;
    assert_eq!(draft.status, StatusCode::OK, "{:#}", draft.body);

    let long_notice = f
        .put(
            "/api/v2/plans/studio/draft/term",
            json!({"term_months": 12, "notice_days": 400}),
        )
        .await;
    assert_eq!(
        long_notice.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        long_notice.body
    );
    assert!(
        long_notice.body["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("fewer than 336 days")),
        "{:#}",
        long_notice.body
    );

    let term = f
        .put(
            "/api/v2/plans/studio/draft/term",
            json!({"term_months": 12, "notice_days": 30, "cancellation": {"type": "at_term_end"}}),
        )
        .await;
    assert_eq!(term.status, StatusCode::OK, "{:#}", term.body);
    assert_eq!(term.body["version"]["term"]["term_months"], 12);
    assert_eq!(
        term.body["version"]["term"]["cancellation"]["type"],
        "at_term_end"
    );

    // The platform fee is 59 a month in one option and 1990 a year in the other: one amount
    // would bill 39 a month in one and 39 a year in the other.
    let one_figure = f
        .put(
            "/api/v2/plans/studio/draft/phases",
            json!({"phases": [
                {"offset_months": 0, "label": "Launch",
                 "charges": [{"plan_charge": "platform", "price": "39"}]},
                {"offset_months": 12, "label": "List price"}
            ]}),
        )
        .await;
    assert_eq!(
        one_figure.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        one_figure.body
    );

    let phases = f
        .put(
            "/api/v2/plans/studio/draft/phases",
            json!({"phases": [
                {"offset_months": 0, "label": "Launch",
                 "charges": [{"plan_charge": "seat", "price": "8"}]},
                {"offset_months": 12, "label": "List price"}
            ]}),
        )
        .await;
    assert_eq!(phases.status, StatusCode::OK, "{:#}", phases.body);
    let read = &phases.body["version"]["phases"];
    assert_eq!(read.as_array().map(Vec::len), Some(2), "{:#}", phases.body);
    assert_eq!(read[0]["label"], "Launch");
    assert_eq!(read[0]["charges"][0]["plan_charge"], "seat");

    // Written again without them, the draft keeps both.
    let rewritten = f
        .put("/api/v2/plans/studio/draft", version("59", "11"))
        .await;
    assert_eq!(rewritten.status, StatusCode::OK, "{:#}", rewritten.body);
    assert_eq!(rewritten.body["version"]["term"]["term_months"], 12);
    assert_eq!(
        rewritten.body["version"]["phases"][0]["charges"][0]["plan_charge"], "seat",
        "{:#}",
        rewritten.body
    );

    let published = f
        .post("/api/v2/plans/studio/draft/publish", json!({}))
        .await;
    assert_eq!(published.status, StatusCode::OK, "{:#}", published.body);
    let active = f.get("/api/v2/plans/studio").await;
    assert_eq!(
        active.body["version"]["status"], "active",
        "{:#}",
        active.body
    );
    assert_eq!(active.body["version"]["term"]["notice_days"], 30);
    assert_eq!(active.body["version"]["phases"][1]["offset_months"], 12);

    let core = fixture().await;
    seed(&core).await;
    let draft = core
        .put("/api/v2/plans/studio/draft", version("59", "10"))
        .await;
    assert_eq!(draft.status, StatusCode::OK, "{:#}", draft.body);
    let refused = core
        .put(
            "/api/v2/plans/studio/draft/term",
            json!({"term_months": 12}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:#}", refused.body);
    assert_eq!(refused.body["code"], "feature_not_available");
    let no_draft = f
        .put("/api/v2/plans/scale/draft/term", json!({"term_months": 12}))
        .await;
    assert_eq!(no_draft.status, StatusCode::CONFLICT, "{:#}", no_draft.body);
    assert_eq!(no_draft.body["code"], "no_draft");
}

/// A plan's phase prices a charge sold at several prices in each option and currency (`prices`,
/// as the plan's charges list theirs: options by alias, any model): read back so, kept when the
/// draft is written again and published; one option left out is refused.
/// Rules: R-154
#[tokio::test]
async fn test_rest_v2_plan_draft_phases_priced_by_option() {
    let f = open_fixture().await;
    seed(&f).await;
    let draft = f
        .put("/api/v2/plans/studio/draft", version("59", "10"))
        .await;
    assert_eq!(draft.status, StatusCode::OK, "{:#}", draft.body);

    let monthly_only = f
        .put(
            "/api/v2/plans/studio/draft/phases",
            json!({"phases": [
                {"offset_months": 0, "label": "Launch",
                 "charges": [{"plan_charge": "platform", "prices": [
                     {"option": "monthly", "currency": "EUR", "cadence": "monthly",
                      "model": {"type": "flat", "price": "29"}}
                 ]}]},
                {"offset_months": 12, "label": "List price"}
            ]}),
        )
        .await;
    assert_eq!(
        monthly_only.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        monthly_only.body
    );

    let phases = f
        .put(
            "/api/v2/plans/studio/draft/phases",
            json!({"phases": [
                {"offset_months": 0, "label": "Launch",
                 "charges": [{"plan_charge": "platform", "prices": [
                     {"option": "monthly", "currency": "eur", "cadence": "monthly",
                      "model": {"type": "flat", "price": "29"}},
                     {"option": "annual", "currency": "EUR", "cadence": "annual",
                      "model": {"type": "flat", "price": "990"}}
                 ]}]},
                {"offset_months": 12, "label": "List price"}
            ]}),
        )
        .await;
    assert_eq!(phases.status, StatusCode::OK, "{:#}", phases.body);
    let prices = &phases.body["version"]["phases"][0]["charges"][0]["prices"];
    assert_eq!(
        prices.as_array().map(Vec::len),
        Some(2),
        "{:#}",
        phases.body
    );
    assert!(
        prices
            .as_array()
            .is_some_and(|all| all.iter().any(|p| p["option"] == "annual"
                && p["currency"] == "EUR"
                && p["cadence"] == "annual"
                && p["model"]["price"].to_string().trim_matches('"') == "990")),
        "{:#}",
        phases.body
    );

    // Written again, the draft's new options keep their prices by alias.
    let rewritten = f
        .put("/api/v2/plans/studio/draft", version("59", "11"))
        .await;
    assert_eq!(rewritten.status, StatusCode::OK, "{:#}", rewritten.body);
    assert_eq!(
        rewritten.body["version"]["phases"][0]["charges"][0]["prices"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{:#}",
        rewritten.body
    );

    let published = f
        .post("/api/v2/plans/studio/draft/publish", json!({}))
        .await;
    assert_eq!(published.status, StatusCode::OK, "{:#}", published.body);
}
