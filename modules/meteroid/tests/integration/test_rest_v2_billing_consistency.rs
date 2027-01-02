//! API v2: a subscription, its previews and its invoices agree — seat bounds held at creation,
//! seat counts kept on change and trial-end lines, charges in the plan's order, invoice periods
//! read from the days their lines bill.
use crate::helpers::rest_v2::{Fixture, fixture, publish, refused, seed, version};
use common_domain::timezone::UtcDayOf;
use reqwest::StatusCode;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::{Value, json};

fn subscription(customer: &str, plan: &str, external_id: &str, users: &str) -> Value {
    json!({
        "customer": customer,
        "plan": plan,
        "option": "monthly",
        "external_id": external_id,
        "quantities": {"users": users},
        "invoicing": {"charge_automatically": false}
    })
}

async fn created(f: &Fixture, key: &str, body: Value) -> Value {
    let created = f.post_once("/api/v2/subscriptions", key, body).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    created.body
}

fn lines(document: &Value) -> &Vec<Value> {
    document["lines"]
        .as_array()
        .unwrap_or_else(|| panic!("no lines: {document:#}"))
}

fn lines_of<'a>(document: &'a Value, product: &str) -> Vec<&'a Value> {
    lines(document)
        .iter()
        .filter(|line| line["product"]["code"] == product)
        .collect()
}

/// Every invoice of the subscription, read whole, oldest first.
async fn invoices(f: &Fixture, subscription_id: &str) -> Vec<Value> {
    let page = f
        .get(&format!("/api/v2/invoices?subscription={subscription_id}"))
        .await;
    assert_eq!(page.status, StatusCode::OK, "{:#}", page.body);
    let mut out = Vec::new();
    for item in page.body["data"].as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        let invoice = f.get(&format!("/api/v2/invoices/{id}")).await;
        assert_eq!(invoice.status, StatusCode::OK, "{:#}", invoice.body);
        out.push(invoice.body);
    }
    out.sort_by(|a, b| a["created_at"].as_str().cmp(&b["created_at"].as_str()));
    out
}

/// `period_start`/`period_end` are the earliest line start and the latest line end.
fn periods_follow_lines(document: &Value) {
    let lines = lines(document);
    let start = lines.iter().filter_map(|l| l["start_date"].as_str()).min();
    let end = lines.iter().filter_map(|l| l["end_date"].as_str()).max();
    assert_eq!(document["period_start"].as_str(), start, "{document:#}");
    assert_eq!(document["period_end"].as_str(), end, "{document:#}");
}

/// B1: a seat count outside the charge's `min`/`max` is refused at creation as on a change.
#[tokio::test]
async fn seat_bounds_hold_at_creation_and_on_plan_change() {
    let f = fixture().await;
    seed(&f).await;
    let mut bounded = version("49", "10");
    bounded["charges"][1]["quantity"] =
        json!({"type": "managed", "quantity": "users", "min": 3, "max": 10});
    publish(&f, "crm", "CRM", bounded).await;

    let below = f
        .post_once(
            "/api/v2/subscriptions",
            "crm-2",
            subscription("spotify", "crm", "crm-2", "2"),
        )
        .await;
    refused(&below, "/quantities/users", "invalid");
    let above = f
        .post_once(
            "/api/v2/subscriptions",
            "crm-11",
            subscription("spotify", "crm", "crm-11", "11"),
        )
        .await;
    refused(&above, "/quantities/users", "invalid");
    let within = created(&f, "crm-3", subscription("spotify", "crm", "crm-3", "3")).await;
    assert_eq!(within["quantities"]["users"]["held"], "3", "{within:#}");

    created(
        &f,
        "studio-2",
        subscription("uber", "studio", "studio-2", "2"),
    )
    .await;
    let moved_below = f
        .post(
            "/api/v2/subscriptions/studio-2/plan-change/preview",
            json!({"plan": "crm", "quantities": {"users": "2"}, "when": {"type": "immediate"}}),
        )
        .await;
    refused(&moved_below, "/quantities/users", "invalid");
}

/// B2, B4: a plan change the day the subscription starts holds the seats it asks for, and its
/// invoice bills them seat by seat.
#[tokio::test]
async fn a_plan_change_holds_and_bills_the_seats_it_asks_for() {
    let f = fixture().await;
    seed(&f).await;
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "member", "name": "Member"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let mut team = version("99", "20");
    team["charges"][1]["product"] = json!("member");
    publish(&f, "team", "Team", team).await;

    created(
        &f,
        "starter",
        subscription("comodo", "studio", "starter", "2"),
    )
    .await;
    let base = "/api/v2/subscriptions/starter";
    let change =
        json!({"plan": "team", "quantities": {"users": "3"}, "when": {"type": "immediate"}});
    let preview = f
        .post(&format!("{base}/plan-change/preview"), change.clone())
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{:#}", preview.body);
    let invoice = preview.body["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|document| document["type"] == "invoice")
        .unwrap_or_else(|| panic!("no invoice: {:#}", preview.body));
    let members = lines_of(invoice, "member");
    assert!(!members.is_empty(), "{invoice:#}");
    for line in members {
        assert_eq!(line["quantity"], "3", "{line:#}");
    }

    let applied = f
        .post_once(&format!("{base}/plan-change"), "to-team", change)
        .await;
    assert_eq!(applied.status, StatusCode::OK, "{:#}", applied.body);
    assert_eq!(
        applied.body["subscription"]["quantities"]["users"]["held"], "3",
        "{:#}",
        applied.body
    );
    let read = f.get(base).await;
    assert_eq!(
        read.body["quantities"]["users"]["held"], "3",
        "{:#}",
        read.body
    );
    assert_eq!(
        read.body["mrr"]["amount"], preview.body["subscription_after"]["mrr"]["amount"],
        "{:#}",
        read.body
    );
}

/// B3: a trial's estimates price the seats it holds, as ending it bills them.
#[tokio::test]
async fn trial_estimates_price_the_seats_held() {
    let f = fixture().await;
    seed(&f).await;
    let mut body = subscription("spotify", "studio", "trial-4", "4");
    body["offer"] = json!({"type": "none"});
    body["trial"] = json!({"type": "custom", "days": 10, "at_end": {"type": "convert"}});
    let sub = created(&f, "trial-4", body).await;
    let estimate = sub["trial"]["first_charge_estimate"]["amount"]
        .as_i64()
        .unwrap_or_else(|| panic!("no estimate: {sub:#}"));

    let base = "/api/v2/subscriptions/trial-4";
    let preview = f
        .post(&format!("{base}/trial/end/preview"), json!({}))
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{:#}", preview.body);
    let previewed = &preview.body["documents"][0];
    let after = &preview.body["subscription_after"];
    assert_eq!(after["trial"]["status"], "converted", "{after:#}");
    assert!(
        after["trial"].get("first_charge_estimate").is_none(),
        "{after:#}"
    );
    assert!(after["mrr"]["amount"].as_i64().unwrap() > 0, "{after:#}");

    let previewed_seats = lines_of(previewed, "seat");
    assert!(!previewed_seats.is_empty(), "{previewed:#}");
    for line in previewed_seats {
        assert_eq!(line["quantity"], "4", "{line:#}");
    }

    let ended = f
        .post_once(&format!("{base}/trial/end"), "end-trial-4", json!({}))
        .await;
    assert_eq!(ended.status, StatusCode::OK, "{:#}", ended.body);
    assert_eq!(
        ended.body["mrr"]["amount"], after["mrr"]["amount"],
        "{:#}",
        ended.body
    );

    // The opening invoice is written by the billing controller, not by the request.
    let services = &f.setup.services;
    services.sweep_billing_controller().await.unwrap();
    services
        .run_billing_controller_one_step(10_000)
        .await
        .unwrap();
    let issued = invoices(&f, sub["id"].as_str().unwrap()).await;
    let opening = issued
        .first()
        .unwrap_or_else(|| panic!("ending the trial issued no invoice: {:#}", ended.body));
    let seats = lines_of(opening, "seat");
    assert!(!seats.is_empty(), "{opening:#}");
    for line in seats {
        assert_eq!(line["quantity"], "4", "{line:#}");
    }
    assert_eq!(
        previewed["total"], opening["total"],
        "{previewed:#} {opening:#}"
    );
    assert_eq!(estimate, opening["total"].as_i64().unwrap(), "{opening:#}");
}

/// A prorated line keeps `unit_price` as what each unit bills (its amount over its quantity) and
/// states the whole period's price of a unit as `list_unit_price`, as does a note crediting all of
/// it; a line billed whole has both.
#[tokio::test]
async fn prorated_lines_state_the_whole_period_unit_price() {
    use chrono::Datelike;
    let f = fixture().await;
    seed(&f).await;
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "member", "name": "Member"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let mut team = version("99", "20");
    team["charges"][1]["product"] = json!("member");
    publish(&f, "team", "Team", team).await;

    let today = chrono::Utc::now().utc_day();
    let mut body = subscription("uber", "studio", "stub", "3");
    body["billing_day_anchor"] = json!(if today.day() == 15 { 1 } else { 15 });
    let sub = created(&f, "stub", body).await;
    let issued = invoices(&f, sub["id"].as_str().unwrap()).await;
    let opening = issued.first().expect("an opening invoice");
    let seats = lines_of(opening, "seat");
    assert!(
        seats.iter().any(|line| line["prorated"] == true),
        "{opening:#}"
    );
    for line in seats {
        let prorated = line["prorated"].as_bool().unwrap();
        let unit = dec(&line["unit_price"]);
        assert_eq!(line["quantity"], "3", "{line:#}");
        assert_eq!(line["list_unit_price"], "10", "{line:#}");
        if prorated {
            assert!(unit < dec!(10), "{line:#}");
        }
        assert_eq!(
            (unit * dec!(3) * dec!(100)).round(),
            Decimal::from(line["amount"].as_i64().unwrap()),
            "{line:#}"
        );
    }

    let invoice_id = opening["id"].as_str().unwrap();
    if opening["status"] == "draft" {
        let finalized = f
            .post(
                &format!("/api/v2/invoices/{invoice_id}/finalize"),
                json!({}),
            )
            .await;
        assert_eq!(finalized.status, StatusCode::OK, "{:#}", finalized.body);
    }
    let prorated_seat = lines_of(opening, "seat")
        .into_iter()
        .find(|line| line["prorated"] == true)
        .unwrap();
    let note = f
        .post_once(
            "/api/v2/credit-notes",
            "credit-stub-seats",
            json!({
                "invoice": invoice_id,
                "type": "debt_cancellation",
                "lines": [{"line": prorated_seat["id"], "quantity": "3"}],
                "reason": "Seats credited"
            }),
        )
        .await;
    assert_eq!(note.status, StatusCode::CREATED, "{:#}", note.body);
    let credited = &lines(&note.body)[0];
    assert_eq!(credited["list_unit_price"], "10", "{credited:#}");
    assert_eq!(
        credited["unit_price"], prorated_seat["unit_price"],
        "{credited:#}"
    );

    let preview = f
        .post(
            "/api/v2/subscriptions/stub/plan-change/preview",
            json!({"plan": "team", "quantities": {"users": "3"}, "when": {"type": "immediate"}}),
        )
        .await;
    assert_eq!(preview.status, StatusCode::OK, "{:#}", preview.body);
    let members: Vec<&Value> = preview.body["documents"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|document| lines_of(document, "member"))
        .filter(|line| line["prorated"] == true)
        .collect();
    assert!(!members.is_empty(), "{:#}", preview.body);
    for line in members {
        assert_eq!(line["quantity"], "3", "{line:#}");
        assert_eq!(line["list_unit_price"], "20", "{line:#}");
        assert!(dec(&line["unit_price"]) < dec!(20), "{line:#}");
    }
}

fn dec(value: &Value) -> Decimal {
    value
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("not a decimal: {value}"))
}

/// B5, B7, C10: charges and lines in the plan's order; an invoice's and the upcoming invoice's
/// period is the days their lines bill.
#[tokio::test]
async fn charges_in_plan_order_and_periods_from_lines() {
    let f = fixture().await;
    seed(&f).await;
    let sub = created(
        &f,
        "ordered",
        subscription("uber", "studio", "ordered", "2"),
    )
    .await;
    let products: Vec<&str> = sub["charges"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|charge| charge["product"].as_str())
        .collect();
    assert_eq!(products, ["platform", "seat", "api"], "{sub:#}");

    let issued = invoices(&f, sub["id"].as_str().unwrap()).await;
    let first = issued.first().expect("an opening invoice");
    let mut seen: Vec<&str> = Vec::new();
    for line in lines(first) {
        if let Some(code) = line["product"]["code"].as_str()
            && !seen.contains(&code)
        {
            seen.push(code);
        }
    }
    let in_plan_order: Vec<&str> = products
        .iter()
        .copied()
        .filter(|code| seen.contains(code))
        .collect();
    assert_eq!(seen, in_plan_order, "{first:#}");
    periods_follow_lines(first);

    let upcoming = f
        .get("/api/v2/subscriptions/ordered/upcoming-invoice")
        .await;
    assert_eq!(upcoming.status, StatusCode::OK, "{:#}", upcoming.body);
    periods_follow_lines(&upcoming.body);
}
