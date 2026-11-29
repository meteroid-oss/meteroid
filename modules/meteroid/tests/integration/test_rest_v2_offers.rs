//! Offers in API v2 (ADR-0013 §5–6, §10, ADR 0019): a plan's start offer read and written, a
//! creation's refused offer or code at its field, a subscription's grants and the codes redeemed
//! on it, a grant or a code's redemption ended early; and API v1 never showing a coupon giving an
//! offer. Studio is 49.00 a month plus 10.00 a seat, in EUR.
use crate::data::ids::TENANT_ID;
use crate::test_rest_v2::{Answer, Fixture, fixture};
use crate::test_rest_v2_subscriptions::seed;
use common_domain::actor::Actor;
use common_domain::ids::{CouponId, OfferId};
use meteroid_store::domain::coupons::{CouponNew, CouponOptions, CouponTerms};
use meteroid_store::domain::offers::{
    GrantAnchor, GrantCredit, GrantDefinition, GrantDuration, GrantWindow, OfferGrantNew, OfferNew,
};
use meteroid_store::domain::trials::TrialEligibility;
use meteroid_store::repositories::coupons::{CouponInterface, CouponInterfaceAuto};
use reqwest::StatusCode;
use rust_decimal_macros::dec;
use serde_json::{Value, json};

/// A creation on studio for `customer`, with `extra` fields.
async fn create(f: &Fixture, key: &str, customer: &str, extra: Value) -> Answer {
    let mut body = json!({
        "customer": customer,
        "plan": "studio",
        "option": "monthly",
        "external_id": key,
        "quantities": {"users": "1"},
        "invoicing": {"charge_automatically": false}
    });
    for (field, value) in extra.as_object().expect("an object") {
        body[field] = value.clone();
    }
    f.post_once("/api/v2/subscriptions", key, body).await
}

async fn discount_coupon(f: &Fixture, code: &str, limit: Option<i32>) -> String {
    let mut body = json!({
        "code": code,
        "discount": {"type": "percentage", "percentage": "20"},
        "duration": {"type": "months", "months": 3}
    });
    if let Some(limit) = limit {
        body["redemption_limit"] = json!(limit);
    }
    let created = f.post("/api/v2/coupons", body).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    created.body["id"].as_str().unwrap().to_owned()
}

/// A catalog offer giving 25.00 of credit for 90 days, and a code giving it (Enterprise in the
/// API; written in the store here).
async fn offer_code(f: &Fixture, code: &str) -> (OfferId, CouponId) {
    let offer = f
        .setup
        .services
        .create_offer(
            TENANT_ID,
            OfferNew {
                name: "Launch credit".to_owned(),
                description: None,
                trial: None,
                grants: vec![OfferGrantNew {
                    window: GrantWindow {
                        anchor: GrantAnchor::Start,
                        duration: GrantDuration::Days(90),
                    },
                    definition: GrantDefinition::Credit(GrantCredit {
                        currency: "EUR".to_owned(),
                        amount: dec!(25),
                        scope: Default::default(),
                    }),
                }],
                eligibility: TrialEligibility::None,
            },
        )
        .await
        .expect("a catalog offer");
    let coupon = f
        .setup
        .store
        .create_coupon_with_terms(
            Actor::System,
            CouponNew {
                code: code.to_owned(),
                description: String::new(),
                tenant_id: TENANT_ID,
                terms: CouponTerms::Offer(offer.id),
                expires_at: None,
                redemption_limit: None,
                recurring_value: None,
                reusable: false,
                plan_ids: vec![],
            },
            CouponOptions::default(),
        )
        .await
        .expect("a code giving the offer");
    (offer.id, coupon.id)
}

fn grant<'a>(subscription: &'a Value, kind: &str) -> &'a Value {
    subscription["grants"]
        .as_array()
        .unwrap_or_else(|| panic!("grants: {subscription:#}"))
        .iter()
        .find(|grant| grant["type"] == kind)
        .unwrap_or_else(|| panic!("a {kind} grant: {subscription:#}"))
}

fn redeemed<'a>(subscription: &'a Value, code: &str) -> &'a Value {
    subscription["coupons"]
        .as_array()
        .unwrap_or_else(|| panic!("coupons: {subscription:#}"))
        .iter()
        .find(|coupon| coupon["coupon"]["code"] == code)
        .unwrap_or_else(|| panic!("{code} redeemed: {subscription:#}"))
}

/// A refused code answers its field error code at its index, a refused offer at `/offer`; a
/// coupon named by id or code, once.
/// Rules: R-181, R-173
#[tokio::test]
async fn creation_refusals_name_their_field_and_code() {
    let f = fixture().await;
    seed(&f).await;
    let id = discount_coupon(&f, "WINTER", Some(1)).await;

    let first = create(&f, "refusal-1", "ext:spotify", json!({"coupons": [id]})).await;
    assert_eq!(first.status, StatusCode::CREATED, "{:#}", first.body);
    assert_eq!(redeemed(&first.body, "WINTER")["status"], "active");

    let exhausted = create(&f, "refusal-2", "ext:uber", json!({"coupons": ["winter"]})).await;
    assert_eq!(
        exhausted.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        exhausted.body
    );
    assert_eq!(exhausted.body["code"], "validation_failed");
    assert_eq!(exhausted.body["errors"][0]["path"], "/coupons/0");
    assert_eq!(exhausted.body["errors"][0]["code"], "not_redeemable");

    let unknown = create(&f, "refusal-3", "ext:uber", json!({"coupons": ["NOPE"]})).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.body["errors"][0]["path"], "/coupons/0");
    assert_eq!(unknown.body["errors"][0]["code"], "not_found");

    let other = discount_coupon(&f, "SPRING", None).await;
    let twice = create(
        &f,
        "refusal-4",
        "ext:uber",
        json!({"coupons": ["SPRING", other]}),
    )
    .await;
    assert_eq!(twice.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(twice.body["errors"][0]["path"], "/coupons/1");
    assert_eq!(twice.body["errors"][0]["code"], "duplicate");

    let set = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "trial": {"days": 7}}}),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{:#}", set.body);
    let given = create(
        &f,
        "refusal-5",
        "ext:spotify",
        json!({"offer": {"type": "plan"}}),
    )
    .await;
    assert_eq!(given.status, StatusCode::CREATED, "{:#}", given.body);
    assert_eq!(given.body["trial"]["days"], 7, "{:#}", given.body);
    let asked = create(
        &f,
        "refusal-6",
        "ext:spotify",
        json!({"offer": {"type": "plan"}}),
    )
    .await;
    assert_eq!(
        asked.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        asked.body
    );
    assert_eq!(asked.body["errors"][0]["path"], "/offer");
    assert_eq!(asked.body["errors"][0]["code"], "already_redeemed");
    for code in [
        "offer_unavailable",
        "offer_already_given",
        "offer_already_applied",
    ] {
        assert_ne!(asked.body["code"], code);
    }
}

/// A plan's start offer is read on the plan and written through `offer`: what an `own` write
/// leaves out is kept (an eligibility alone keeps the grants and their ids), `trial: null`
/// removes the trial, nothing left removes the offer, `null` too; Enterprise parts refused.
/// Rules: R-188
#[tokio::test]
async fn plan_offer_reads_and_writes_trial_grants_and_eligibility() {
    let f = fixture().await;
    seed(&f).await;
    let discount = json!({
        "type": "discount",
        "window": {"from": "billing_start", "duration": {"type": "months", "months": 3}},
        "discount": {"type": "percentage", "percentage": "20"}
    });
    let set = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "trial": {"days": 14, "payment_method": "optional"}, "grants": [discount]}}),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{:#}", set.body);
    let offer = &set.body["offer"];
    assert!(
        offer["id"].as_str().unwrap().starts_with("ofr_"),
        "{offer:#}"
    );
    assert_eq!(offer["catalog"], false);
    assert_eq!(offer["trial"]["days"], 14);
    assert_eq!(offer["trial"]["payment_method"], "optional");
    assert_eq!(offer["trial"]["at_end"], json!({"type": "convert"}));
    assert_eq!(offer["eligibility"], json!({"once_per": "product_family"}));
    assert_eq!(offer["grants"][0]["type"], "discount");
    let grant_id = offer["grants"][0]["id"].as_str().unwrap().to_owned();
    assert!(grant_id.starts_with("ofg_"), "{grant_id}");
    assert_eq!(f.get("/api/v2/plans/studio").await.body["offer"], *offer);

    let kept = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "eligibility": {"once_per": "product_family"}}}),
        )
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{:#}", kept.body);
    assert_eq!(kept.body["offer"]["grants"][0]["id"], grant_id.as_str());
    assert_eq!(kept.body["offer"]["trial"]["days"], 14);

    let untrialed = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "trial": null}}),
        )
        .await;
    assert_eq!(untrialed.status, StatusCode::OK, "{:#}", untrialed.body);
    assert!(
        untrialed.body["offer"]["trial"].is_null(),
        "{:#}",
        untrialed.body
    );
    assert_eq!(
        untrialed.body["offer"]["grants"][0]["id"],
        grant_id.as_str()
    );

    let emptied = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "grants": []}}),
        )
        .await;
    assert_eq!(emptied.status, StatusCode::OK, "{:#}", emptied.body);
    assert!(emptied.body.get("offer").is_none(), "{:#}", emptied.body);

    let again = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "trial": {"days": 7}}}),
        )
        .await;
    assert_eq!(again.status, StatusCode::OK, "{:#}", again.body);
    let removed = f
        .patch("/api/v2/plans/studio", json!({"offer": null}))
        .await;
    assert_eq!(removed.status, StatusCode::OK, "{:#}", removed.body);
    assert!(removed.body.get("offer").is_none(), "{:#}", removed.body);

    // Enterprise: another eligibility, a catalog offer.
    for (body, what) in [
        (
            json!({"offer": {"type": "own", "trial": {"days": 7}, "eligibility": {"once_per": "unlimited"}}}),
            "eligibility",
        ),
        (
            json!({"offer": {"type": "catalog", "offer": "ofr_7n42DGM5Tflk9n8mt7Fhc7"}}),
            "catalog",
        ),
    ] {
        let refused = f.patch("/api/v2/plans/studio", body).await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{what}: {:#}",
            refused.body
        );
        assert_eq!(refused.body["code"], "feature_not_available");
    }
    assert!(
        f.get("/api/v2/plans/studio")
            .await
            .body
            .get("offer")
            .is_none()
    );
    // The plan's trial is its offer's: no `trial` to write.
    let legacy = f
        .patch(
            "/api/v2/plans/studio",
            json!({"trial": {"type": "terms", "days": 7}}),
        )
        .await;
    assert_eq!(legacy.status, StatusCode::BAD_REQUEST, "{:#}", legacy.body);
}

/// A subscription's grants are one schema per kind, each with its dates, where it came from and
/// the row it wrote.
/// Rules: R-174, R-176
#[tokio::test]
async fn subscription_grants_render_as_a_tagged_union_with_their_rows() {
    let f = fixture().await;
    seed(&f).await;
    let set = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "grants": [
                {"type": "discount",
                 "window": {"from": "billing_start", "duration": {"type": "months", "months": 3}},
                 "discount": {"type": "percentage", "percentage": "20"}},
                {"type": "credit",
                 "window": {"from": "start", "duration": {"type": "days", "days": 30}},
                 "amount": "25", "currency": "EUR"}
            ]}}),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{:#}", set.body);
    let offer_id = set.body["offer"]["id"].as_str().unwrap().to_owned();
    let created = create(&f, "grants-union", "ext:spotify", json!({})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let sub = &created.body;

    let discount = grant(sub, "discount");
    assert_eq!(
        discount["discount"],
        json!({"type": "percentage", "percentage": "20"})
    );
    assert!(
        discount["applied_coupon"]
            .as_str()
            .unwrap()
            .starts_with("sub_cou_"),
        "{discount:#}"
    );
    assert!(discount["dates"]["start_date"].is_string());
    let credit = grant(sub, "credit");
    assert_eq!(credit["amount"], "25");
    assert_eq!(credit["scope"], "customer");
    assert!(
        credit["credit_grant"].as_str().unwrap().starts_with("cgr_"),
        "funded at the start: {credit:#}"
    );
    for grant in [discount, credit] {
        assert_eq!(grant["source"]["type"], "plan", "{grant:#}");
        assert_eq!(grant["source"]["offer"]["id"], offer_id.as_str());
        assert!(grant["source"]["coupon"].is_null());
        assert!(grant["applied_at"].is_string());
        for gone in ["kind", "ref", "credit", "entitlement", "add_on"] {
            assert!(grant.get(gone).is_none(), "{gone}: {grant:#}");
        }
    }
    // A grant's own coupon row is never listed as a code redeemed.
    assert_eq!(sub["coupons"], json!([]), "{sub:#}");
    let listed = f.get("/api/v2/subscriptions?customer=ext:spotify").await;
    let item = &listed.body["data"][0];
    assert_eq!(item["grants"], sub["grants"], "{item:#}");
}

/// The codes redeemed on a subscription: one with its own discount as redeemed, one giving a
/// catalog offer by its offer, whose grants carry what it gives.
/// Rules: R-176, R-182, R-183
#[tokio::test]
async fn subscription_coupons_list_codes_redeemed_including_offer_coupons() {
    let f = fixture().await;
    seed(&f).await;
    discount_coupon(&f, "WINTER", None).await;
    let (offer_id, coupon_id) = offer_code(&f, "LAUNCH").await;
    let created = create(
        &f,
        "coupons-listed",
        "ext:spotify",
        json!({"coupons": ["WINTER", coupon_id.to_string()]}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let sub = &created.body;
    assert_eq!(sub["coupons"].as_array().unwrap().len(), 2, "{sub:#}");

    let own = redeemed(sub, "WINTER");
    assert!(
        own["id"].as_str().unwrap().starts_with("sub_cou_"),
        "{own:#}"
    );
    assert_eq!(own["duration"], json!({"type": "months", "months": 3}));
    assert_eq!(own["status"], "active");
    assert!(own["start_date"].is_string());
    assert!(own["end_date"].is_string());
    assert!(own["redeemed_at"].is_string());
    assert!(own.get("offer").is_none(), "{own:#}");

    let giving = redeemed(sub, "LAUNCH");
    assert_eq!(giving["coupon"]["id"], coupon_id.to_string());
    assert_eq!(
        giving["offer"],
        json!({"id": offer_id.to_string(), "code": "launch-credit", "name": "Launch credit"})
    );
    assert_eq!(giving["status"], "active");
    for absent in ["id", "duration", "start_date", "end_date", "applied_count"] {
        assert!(giving.get(absent).is_none(), "{absent}: {giving:#}");
    }
    let credit = grant(sub, "credit");
    assert_eq!(credit["source"]["type"], "coupon");
    assert_eq!(credit["source"]["coupon"]["code"], "LAUNCH");
    assert_eq!(credit["source"]["offer"]["id"], offer_id.to_string());
}

/// Ending a grant, or a code's redemption, answers the subscription with it ended; ending it
/// again changes nothing; what is not on the subscription is not found.
/// Rules: R-185
#[tokio::test]
async fn end_grant_and_end_coupon_endpoints_are_idempotent() {
    let f = fixture().await;
    seed(&f).await;
    let set = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "grants": [
                {"type": "credit",
                 "window": {"from": "start", "duration": {"type": "days", "days": 30}},
                 "amount": "25", "currency": "EUR"}
            ]}}),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{:#}", set.body);
    discount_coupon(&f, "WINTER", None).await;
    let created = create(&f, "ending", "ext:spotify", json!({"coupons": ["WINTER"]})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let credit_id = grant(&created.body, "credit")["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let path = format!("/api/v2/subscriptions/ending/grants/{credit_id}/end");
    let ended = f.post(&path, json!({})).await;
    assert_eq!(ended.status, StatusCode::OK, "{:#}", ended.body);
    assert_eq!(grant(&ended.body, "credit")["status"], "ended");
    let again = f.post(&path, json!({})).await;
    assert_eq!(again.status, StatusCode::OK, "{:#}", again.body);
    assert_eq!(grant(&again.body, "credit"), grant(&ended.body, "credit"));

    let path = "/api/v2/subscriptions/ending/coupons/winter/end";
    let ended = f.post(path, json!({})).await;
    assert_eq!(ended.status, StatusCode::OK, "{:#}", ended.body);
    assert_eq!(redeemed(&ended.body, "WINTER")["status"], "ended");
    let again = f.post(path, json!({})).await;
    assert_eq!(again.status, StatusCode::OK, "{:#}", again.body);
    assert_eq!(redeemed(&again.body, "WINTER")["status"], "ended");

    let unknown_grant = f
        .post(
            "/api/v2/subscriptions/ending/grants/ofg_3Kd8sWq0LmZx7RtYv2Bn4c/end",
            json!({}),
        )
        .await;
    assert_eq!(
        unknown_grant.status,
        StatusCode::NOT_FOUND,
        "{:#}",
        unknown_grant.body
    );
    let unknown_coupon = f
        .post("/api/v2/subscriptions/ending/coupons/SPRING/end", json!({}))
        .await;
    assert_eq!(
        unknown_coupon.status,
        StatusCode::NOT_FOUND,
        "{:#}",
        unknown_coupon.body
    );
}

/// API v1 has no coupon giving an offer: its list leaves it out, a read and every write of it
/// answer not found, writing nothing.
/// Rules: R-182
#[tokio::test]
async fn v1_coupon_list_and_get_omit_coupons_giving_an_offer() {
    let f = fixture().await;
    seed(&f).await;
    discount_coupon(&f, "WINTER", None).await;
    let (_, coupon_id) = offer_code(&f, "LAUNCH").await;

    let listed = f.get("/api/v1/coupons").await;
    assert_eq!(listed.status, StatusCode::OK, "{:#}", listed.body);
    let codes: Vec<&str> = listed.body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|coupon| coupon["code"].as_str())
        .collect();
    assert!(codes.contains(&"WINTER"), "{codes:?}");
    assert!(!codes.contains(&"LAUNCH"), "{codes:?}");

    let path = format!("/api/v1/coupons/{coupon_id}");
    assert_eq!(f.get(&path).await.status, StatusCode::NOT_FOUND);
    let patched = f
        .send(
            f.client
                .patch(f.url(&path))
                .bearer_auth(&f.api_key)
                .json(&json!({"description": "changed"})),
        )
        .await;
    assert_eq!(patched.status, StatusCode::NOT_FOUND, "{:#}", patched.body);
    for action in ["archive", "unarchive", "disable", "enable"] {
        let answered = f.post(&format!("{path}/{action}"), json!({})).await;
        assert_eq!(answered.status, StatusCode::NOT_FOUND, "{action}");
    }
    let stored = f
        .setup
        .store
        .get_coupon_by_id(TENANT_ID, coupon_id)
        .await
        .expect("still there");
    assert!(stored.archived_at.is_none());
    assert!(!stored.disabled);
    assert!(stored.description.is_empty());
}

/// A code redeemed through API v1 or v2 at a creation is recorded as an application of its
/// offer naming it, source `coupon`.
/// Rules: R-183
#[tokio::test]
async fn every_rest_redemption_path_writes_an_application_naming_the_code() {
    use common_domain::ids::{BaseId, SubscriptionId};
    use meteroid_store::domain::offers::OfferSource;
    use std::str::FromStr;
    let f = fixture().await;
    seed(&f).await;
    let v1_code = CouponId::from_str(&discount_coupon(&f, "VONE", None).await).unwrap();
    let v2_code = CouponId::from_str(&discount_coupon(&f, "VTWO", None).await).unwrap();

    let v1 = f
        .post(
            "/api/v1/subscriptions",
            json!({
                "plan_id": crate::data::ids::PLAN_LEETCODE_ID.as_base62(),
                "customer_id_or_alias": crate::data::ids::CUST_UBER_ID.as_base62(),
                "start_date": chrono::Utc::now().date_naive(),
                "activation_condition": "ON_START",
                "charge_automatically": false,
                "coupon_codes": ["vone"]
            }),
        )
        .await;
    assert!(v1.status.is_success(), "{:#}", v1.body);
    let v2 = create(&f, "path-v2", "ext:spotify", json!({"coupons": ["VTWO"]})).await;
    assert_eq!(v2.status, StatusCode::CREATED, "{:#}", v2.body);

    for (path, created, code) in [("v1", &v1.body, v1_code), ("v2", &v2.body, v2_code)] {
        let id = SubscriptionId::from_str(created["id"].as_str().unwrap()).unwrap();
        let applications = f
            .setup
            .services
            .subscriptions_coupon_applications(TENANT_ID, &[id])
            .await
            .unwrap()
            .remove(&id)
            .unwrap_or_default();
        assert!(
            applications
                .iter()
                .any(|a| a.coupon_id == Some(code) && a.source == OfferSource::Coupon),
            "{path}: {applications:?}"
        );
    }
}
