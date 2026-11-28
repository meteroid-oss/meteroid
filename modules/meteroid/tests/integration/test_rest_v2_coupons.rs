//! API v2 coupons (ADR-0013 §7, ADR 0019): a coupon reads what it gives, a creation takes a
//! discount or an offer, never both nor neither, and a code is checked with every check its
//! redemption takes, answering each refusal by its code and reason.
use crate::test_rest_v2::{Answer, Fixture, fixture};
use crate::test_rest_v2_subscriptions::seed;
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn coupon(f: &Fixture, body: Value) -> Value {
    let created = f.post("/api/v2/coupons", body).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    created.body
}

async fn check(f: &Fixture, code: &str, body: Value) -> Value {
    let checked = f.post(&format!("/api/v2/coupons/{code}/check"), body).await;
    assert_eq!(checked.status, StatusCode::OK, "{:#}", checked.body);
    checked.body
}

fn refused(checked: &Value) -> (&str, &str) {
    assert_eq!(checked["valid"], false, "{checked:#}");
    (
        checked["refusal"]["code"].as_str().unwrap_or_default(),
        checked["refusal"]["reason"].as_str().unwrap_or("null"),
    )
}

fn field_error(answer: &Answer) -> (&str, &str) {
    (
        answer.body["errors"][0]["path"]
            .as_str()
            .unwrap_or_default(),
        answer.body["errors"][0]["code"]
            .as_str()
            .unwrap_or_default(),
    )
}

fn percentage(code: &str, percentage: &str) -> Value {
    json!({"code": code, "discount": {"type": "percentage", "percentage": percentage}})
}

/// Every refusal a code can get without a running subscription, by its code and reason, the
/// coupon it named beside; a code that would be redeemed is valid; nothing is redeemed.
/// Rules: R-181
#[tokio::test]
async fn coupon_check_answers_each_refusal_code() {
    let f = fixture().await;
    seed(&f).await;

    // Valid: the coupon named, no offer; checked again, it still is (a check holds nothing).
    let ten = coupon(&f, percentage("TEN", "10")).await;
    for _ in 0..2 {
        let valid = check(&f, "ten", json!({"customer": "ext:uber", "plan": "studio"})).await;
        assert_eq!(valid["valid"], true, "{valid:#}");
        assert_eq!(valid["coupon"], json!({"id": ten["id"], "code": "TEN"}));
        assert_eq!(valid["offer"], Value::Null);
        assert_eq!(valid["refusal"], Value::Null);
    }
    let by_id = check(&f, ten["id"].as_str().unwrap(), json!({})).await;
    assert_eq!(by_id["valid"], true, "an id names the coupon: {by_id:#}");

    // Not found: no coupon named.
    let unknown = check(&f, "NOPE", json!({})).await;
    assert_eq!(refused(&unknown), ("not_found", "null"));
    assert_eq!(unknown["coupon"], Value::Null);

    // Ambiguous: two live codes equal ignoring case, neither exact.
    coupon(&f, percentage("Mixed", "5")).await;
    coupon(&f, percentage("MIXED", "6")).await;
    let ambiguous = check(&f, "mixed", json!({})).await;
    assert_eq!(refused(&ambiguous), ("ambiguous", "null"));

    // Not redeemable now: not yet valid, expired, disabled, archived, its limit reached.
    let mut later = percentage("LATER", "5");
    later["valid_from"] = json!("2099-01-01T00:00:00Z");
    coupon(&f, later).await;
    assert_eq!(
        refused(&check(&f, "LATER", json!({})).await),
        ("not_redeemable", "not_yet_valid")
    );
    let mut past = percentage("PAST", "5");
    past["expires_at"] = json!("2020-01-01T00:00:00Z");
    coupon(&f, past).await;
    assert_eq!(
        refused(&check(&f, "PAST", json!({})).await),
        ("not_redeemable", "expired")
    );
    coupon(&f, percentage("OFF", "5")).await;
    let disabled = f.post("/api/v2/coupons/OFF/disable", json!({})).await;
    assert_eq!(disabled.status, StatusCode::OK, "{:#}", disabled.body);
    let off = check(&f, "OFF", json!({})).await;
    assert_eq!(refused(&off), ("not_redeemable", "disabled"));
    assert_eq!(off["coupon"]["code"], "OFF", "the coupon named: {off:#}");
    let gone = coupon(&f, percentage("GONE", "5")).await;
    let archived = f.post("/api/v2/coupons/GONE/archive", json!({})).await;
    assert_eq!(archived.status, StatusCode::OK, "{:#}", archived.body);
    assert_eq!(
        refused(&check(&f, gone["id"].as_str().unwrap(), json!({})).await),
        ("not_redeemable", "archived")
    );

    let mut once = percentage("ONCE", "5");
    once["redemption_limit"] = json!(1);
    coupon(&f, once).await;
    coupon(&f, percentage("FIRST", "5")).await;
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            "coupon-check-redeemed",
            json!({"customer": "ext:uber", "plan": "studio", "quantities": {"users": "1"},
                   "coupons": ["ONCE", "FIRST"],
                   "invoicing": {"charge_automatically": false}}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    assert_eq!(
        refused(&check(&f, "ONCE", json!({})).await),
        ("not_redeemable", "limit_reached")
    );

    // Already redeemed by the customer (not reusable); another customer may.
    assert_eq!(
        refused(&check(&f, "FIRST", json!({"customer": "ext:uber"})).await),
        ("already_redeemed", "null")
    );
    let other = check(&f, "FIRST", json!({"customer": "ext:spotify"})).await;
    assert_eq!(other["valid"], true, "{other:#}");

    // Not eligible: the customer is outside the coupon's countries.
    let mut japan = percentage("JAPAN", "5");
    japan["eligibility"] = json!({"countries": ["JP"]});
    coupon(&f, japan).await;
    assert_eq!(
        refused(&check(&f, "JAPAN", json!({"customer": "ext:uber"})).await),
        ("not_eligible", "null")
    );

    // Not applicable: another plan, no amount in the currency, credit in another currency.
    let mut scale_only = percentage("SCALE", "5");
    scale_only["applies_to"] = json!({"plans": ["scale"]});
    coupon(&f, scale_only).await;
    assert_eq!(
        refused(&check(&f, "SCALE", json!({"plan": "studio"})).await),
        ("not_applicable", "plan")
    );
    coupon(
        &f,
        json!({"code": "FIVE", "discount": {"type": "fixed", "currency": "EUR", "amount": "5"}}),
    )
    .await;
    assert_eq!(
        refused(&check(&f, "FIVE", json!({"plan": "studio", "currency": "USD"})).await),
        ("not_applicable", "no_amount_in")
    );
    coupon(
        &f,
        json!({"code": "DOLLARS", "discount": {"type": "credit", "currency": "USD", "amount": "25"}}),
    )
    .await;
    assert_eq!(
        refused(
            &check(
                &f,
                "DOLLARS",
                json!({"customer": "ext:uber", "plan": "studio"})
            )
            .await
        ),
        ("not_applicable", "currency")
    );

    // Nothing was redeemed by the checks.
    let ten_read = f.get("/api/v2/coupons/TEN").await;
    assert_eq!(ten_read.body["redemption_count"], 0, "{:#}", ten_read.body);

    // A malformed check is refused at its field; a check never takes a key.
    let unknown_customer = f
        .post(
            "/api/v2/coupons/TEN/check",
            json!({"customer": "ext:nobody"}),
        )
        .await;
    assert_eq!(unknown_customer.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field_error(&unknown_customer), ("/customer", "not_found"));
    let unknown_plan = f
        .post("/api/v2/coupons/TEN/check", json!({"plan": "nothing"}))
        .await;
    assert_eq!(field_error(&unknown_plan), ("/plan", "not_found"));
    let version_alone = f
        .post("/api/v2/coupons/TEN/check", json!({"version": 1}))
        .await;
    assert_eq!(field_error(&version_alone), ("/version", "invalid"));
    let keyed = f
        .post_once("/api/v2/coupons/TEN/check", "check-once", json!({}))
        .await;
    assert!(keyed.header("Idempotent-Replayed").is_none());
    let again = f
        .post_once(
            "/api/v2/coupons/TEN/check",
            "check-once",
            json!({"plan": "studio"}),
        )
        .await;
    assert_eq!(
        again.status,
        StatusCode::OK,
        "a check keeps no key: {:#}",
        again.body
    );
}

/// A coupon gives a discount of its own or an offer: neither and both are refused, a discount
/// coupon reads no offer, promotional credit no duration, and a duration written takes forever or
/// months only.
/// Rules: R-182
#[tokio::test]
async fn a_coupon_reads_what_it_gives() {
    let f = fixture().await;

    let neither = f.post("/api/v2/coupons", json!({"code": "EMPTY"})).await;
    assert_eq!(
        neither.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        neither.body
    );
    assert_eq!(field_error(&neither), ("/discount", "required"));
    let both = f
        .post(
            "/api/v2/coupons",
            json!({"code": "BOTH", "discount": {"type": "percentage", "percentage": "5"},
                   "offer": "ofr_7n42DGM5Tflk9n8mt7Fhc7"}),
        )
        .await;
    assert_eq!(
        both.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        both.body
    );
    assert_eq!(field_error(&both), ("/offer", "invalid"));
    let days = f
        .post(
            "/api/v2/coupons",
            json!({"code": "DAYS", "discount": {"type": "percentage", "percentage": "5"},
                   "duration": {"type": "days", "days": 30}}),
        )
        .await;
    assert_eq!(
        days.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        days.body
    );
    assert_eq!(field_error(&days), ("/duration", "invalid"));

    let discount = coupon(
        &f,
        json!({"code": "WINTER20", "discount": {"type": "percentage", "percentage": "20"},
               "duration": {"type": "months", "months": 3}}),
    )
    .await;
    assert_eq!(discount["offer"], Value::Null, "{discount:#}");
    assert_eq!(discount["duration"], json!({"type": "months", "months": 3}));
    let credit = coupon(
        &f,
        json!({"code": "BONUS", "discount": {"type": "credit", "currency": "EUR", "amount": "25"}}),
    )
    .await;
    assert_eq!(credit["duration"], Value::Null, "{credit:#}");
    assert_eq!(credit["discount"]["scope"], "customer", "{credit:#}");

    // A discount coupon gives no offer.
    let patched = f
        .patch(
            "/api/v2/coupons/WINTER20",
            json!({"offer": "ofr_7n42DGM5Tflk9n8mt7Fhc7"}),
        )
        .await;
    assert_eq!(
        patched.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        patched.body
    );
    assert_eq!(field_error(&patched), ("/offer", "invalid"));
}
