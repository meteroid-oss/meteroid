//! API v2 quotes state what the dashboard's do: the trial's end, the term's cancellation policy,
//! the payment methods, an add-on at its own price, conversion on acceptance by default, and the
//! offer read explicitly with what it gives, frozen once sent; its payment schedule, volume
//! agreement and purchase order. A quote read and written back is unchanged, what v2 does not
//! write (set in the dashboard) kept.
use crate::data::ids::TENANT_ID;
use crate::helpers::rest_v2::{
    Fixture, fixture, fixture_with, open_fixture, seed, seed_seat_add_on,
};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, ProductId, QuoteId, VolumeAgreementId};
use meteroid_app::features::{FeatureGate, gates};
use meteroid_domain::SubscriptionFee;
use meteroid_domain::plan_minimums::CreateMinimumScope;
use meteroid_domain::quote_document::discount_fee;
use meteroid_domain::quotes::{
    DetailedQuote, QuoteDisplayOptions, QuotePriceComponentNew, QuoteTrialEnd,
};
use meteroid_domain::subscription_phases::{
    Cancellation, MilestoneDue, QuoteMilestone, TerminationFee,
};
use meteroid_domain::subscriptions::PaymentMethodsConfig;
use meteroid_store::repositories::QuotesInterface;
use meteroid_testkit::editions::core_test_modules_with;
use reqwest::StatusCode;
use rust_decimal_macros::dec;
use serde_json::{Value, json};
use std::str::FromStr;

static CONTRACT_TERMS: [FeatureGate; 1] = [FeatureGate::bundled(gates::CONTRACT_TERMS)];

/// Studio for Spotify: three users, the higher API level, the support add-on.
fn studio(extra: Value) -> Value {
    let mut body = json!({
        "customer": "spotify",
        "plan": "studio",
        "option": "monthly",
        "quantities": {"users": "3"},
        "levels": {"api": "10000"},
        "add_ons": [{"add_on": "support"}],
        "signers": {"recipients": [{"name": "Ada Lovelace", "email": "ada@spotify.com"}]},
        "invoicing": {"net_terms": 30, "charge_automatically": false}
    });
    for (field, value) in extra.as_object().expect("an object") {
        body[field] = value.clone();
    }
    body
}

async fn created(f: &Fixture, body: Value) -> (QuoteId, Value) {
    let created = f.post("/api/v2/quotes", body).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let id = QuoteId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    (id, created.body)
}

async fn stored(f: &Fixture, id: QuoteId) -> DetailedQuote {
    f.setup
        .store
        .get_detailed_quote_by_id(TENANT_ID, id)
        .await
        .expect("the quote")
}

fn charge<'a>(quote: &'a Value, product: &str) -> &'a Value {
    quote["charges"]
        .as_array()
        .expect("charges")
        .iter()
        .find(|charge| charge["product"] == product)
        .unwrap_or_else(|| panic!("no charge of {product}: {quote:#}"))
}

/// The write a quote read whole reads as: every field `PUT` takes, named as it takes them.
fn written_back(quote: &Value) -> Value {
    let mut body = json!({
        "customer": quote["customer"]["external_id"],
        "plan": quote["plan"]["code"],
        "version": quote["plan"]["version"],
        "option": quote["plan"]["option"],
        "add_ons": quote["add_ons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|add_on| {
                let mut bought =
                    json!({"add_on": add_on["add_on"]["code"], "quantity": add_on["quantity"]});
                if let Some(price) = add_on.get("override") {
                    bought["override"] = price.clone();
                }
                bought
            })
            .collect::<Vec<_>>(),
        "coupons": quote["coupons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|coupon| coupon["code"].clone())
            .collect::<Vec<_>>(),
    });
    if let Some(agreement) = quote.get("volume_agreement") {
        body["volume_agreement"] = agreement["id"].clone();
    }
    for field in [
        "currency",
        "number",
        "offer",
        "quantities",
        "levels",
        "minimum",
        "phases",
        "term",
        "trial",
        "start_date",
        "end_date",
        "billing_day_anchor",
        "activation",
        "expires_at",
        "signers",
        "create_subscription_on_acceptance",
        "invoicing",
        "payment_methods",
        "overview",
        "terms",
        "sections",
        "internal_notes",
        "customer_actions",
        "custom_properties",
    ] {
        if let Some(value) = quote.get(field) {
            body[field] = value.clone();
        }
    }
    body
}

/// An open monthly volume agreement in EUR, as its module writes it.
async fn volume_agreement(f: &Fixture) -> VolumeAgreementId {
    use diesel_models::run::RunQueryDsl;
    let id = VolumeAgreementId::new();
    let mut conn = f.setup.store.get_conn().await.expect("a connection");
    diesel::insert_into(diesel_models::schema::volume_agreement::table)
        .values(&diesel_models::volume_agreements::VolumeAgreementRow {
            id,
            tenant_id: TENANT_ID,
            name: "Group deal".to_string(),
            currency: "EUR".to_string(),
            cadence: diesel_models::enums::BillingPeriodEnum::Monthly,
            billing_day_anchor: 1,
            start_date: chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            end_date: None,
            owner_customer_id: None,
            archived_at: None,
            created_at: chrono::Utc::now(),
            created_by: uuid::Uuid::nil(),
            updated_at: None,
        })
        .execute(&mut conn)
        .await
        .expect("the agreement");
    id
}

fn without_moments(mut quote: Value) -> Value {
    let fields = quote.as_object_mut().unwrap();
    fields.remove("updated_at");
    fields.remove("warnings");
    quote
}

/// A quote's trial end, cancellation policy, payment methods and an add-on's own price are
/// written and read back; a replace writes them again, keeping the payment methods it leaves
/// out and clearing them on `null`. Accepted, a quote converts by default.
/// Rules: ADR-0022 §2, R-167
#[tokio::test]
async fn test_rest_v2_quote_states_its_trial_end_term_and_payment() {
    let f = open_fixture().await;
    seed(&f).await;
    let (id, quote) = created(
        &f,
        studio(json!({
            "add_ons": [{"add_on": "support", "override": {"price": {"type": "flat", "price": "19"}}}],
            "trial": {"days": 14, "at_end": {"type": "decide"}},
            "term": {"term_months": 12, "cancellation": {"type": "with_fee", "fee": {"type": "fixed", "amount": 120000}}},
            "payment_methods": {"type": "external"}
        })),
    )
    .await;
    assert_eq!(quote["create_subscription_on_acceptance"], true);
    assert_eq!(
        quote["trial"],
        json!({"days": 14, "at_end": {"type": "decide"}})
    );
    assert_eq!(
        quote["term"]["cancellation"],
        json!({"type": "with_fee", "fee": {"type": "fixed", "amount": 120000}})
    );
    assert_eq!(quote["payment_methods"], json!({"type": "external"}));
    assert_eq!(quote["quantities"], json!({"users": "3"}));
    assert_eq!(quote["levels"], json!({"api": "10000"}));
    let support = charge(&quote, "support");
    assert_eq!(support["origin"], "add_on");
    assert_eq!(
        support["prices"][0]["model"],
        json!({"type": "flat", "price": "19"})
    );
    let kept = stored(&f, id).await;
    assert_eq!(kept.quote.trial_end_action, QuoteTrialEnd::Manual);
    assert_eq!(
        kept.term.as_ref().unwrap().cancellation,
        Cancellation::WithFee {
            fee: TerminationFee::Fixed {
                amount_subunit: 120_000
            }
        }
    );
    assert!(matches!(
        kept.quote.payment_methods_config,
        Some(PaymentMethodsConfig::External)
    ));

    let replaced = f
        .put(
            &format!("/api/v2/quotes/{id}"),
            studio(json!({
                "trial": {"days": 14},
                "term": {"term_months": 12, "cancellation": {"type": "with_fee", "fee": {"type": "percent_of_remaining", "percent": "25"}}}
            })),
        )
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{:#}", replaced.body);
    assert_eq!(replaced.body["trial"]["at_end"], json!({"type": "convert"}));
    assert_eq!(
        replaced.body["term"]["cancellation"],
        json!({"type": "with_fee", "fee": {"type": "percent_of_remaining", "percent": "25"}})
    );
    assert_eq!(
        replaced.body["payment_methods"],
        json!({"type": "external"}),
        "kept when left out"
    );
    assert_eq!(
        charge(&replaced.body, "support")["prices"][0]["model"],
        json!({"type": "flat", "price": "29"}),
        "the catalog price when no override is sent"
    );
    let cleared = f
        .put(
            &format!("/api/v2/quotes/{id}"),
            studio(json!({"payment_methods": null})),
        )
        .await;
    assert_eq!(cleared.status, StatusCode::OK, "{:#}", cleared.body);
    assert!(
        cleared.body.get("payment_methods").is_none(),
        "{:#}",
        cleared.body
    );
    assert!(cleared.body.get("term").is_none());
    assert_eq!(
        stored(&f, id).await.quote.trial_end_action,
        QuoteTrialEnd::Convert
    );

    let declined = f
        .post(
            "/api/v2/quotes",
            studio(json!({"create_subscription_on_acceptance": false})),
        )
        .await;
    assert_eq!(declined.status, StatusCode::CREATED, "{:#}", declined.body);
    assert_eq!(declined.body["create_subscription_on_acceptance"], false);
}

/// A lock-in or an early-termination fee on a quote needs full contract terms; a term
/// cancellable anytime does not.
/// Rules: ADR-0022 §7
#[tokio::test]
async fn test_rest_v2_quote_lock_in_needs_full_contract_terms() {
    let f = fixture_with(core_test_modules_with(&CONTRACT_TERMS)).await;
    seed(&f).await;
    let anytime = f
        .post(
            "/api/v2/quotes",
            studio(json!({"term": {"term_months": 12}})),
        )
        .await;
    assert_eq!(anytime.status, StatusCode::CREATED, "{:#}", anytime.body);
    assert_eq!(
        anytime.body["term"]["cancellation"],
        json!({"type": "anytime"})
    );
    let refused = f
        .post(
            "/api/v2/quotes",
            studio(json!({"term": {"term_months": 12, "cancellation": {"type": "at_term_end"}}})),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:#}", refused.body);
    assert_eq!(
        refused.body["detail"],
        "Lock-ins and early-termination fees are not available for your plan"
    );
}

/// A quote read whole and written back is unchanged, and keeps what v2 does not write: the
/// dashboard's consent text, display options, validity, the trial's end,
/// and each line's description, order, discount and usage example.
/// Rules: ADR-0013 §3
#[tokio::test]
async fn test_rest_v2_quote_read_and_written_back_is_unchanged() {
    let f = open_fixture().await;
    seed(&f).await;
    seed_seat_add_on(&f).await;
    let agreement = volume_agreement(&f).await;
    let (id, quote) = created(
        &f,
        studio(json!({
            "quantities": {"users": "3", "licences": "4"},
            "add_ons": [
                {"add_on": "support"},
                {"add_on": "licences", "override": {"price": {"type": "per_unit", "unit_price": "3"}}}
            ],
            "coupons": ["LAUNCH10"],
            "minimum": {"amount": 5000},
            "phases": [{"offset_months": 0, "promotions": [{
                "type": "discount",
                "discount": {"type": "percentage", "percent": "10"},
                "add_ons": ["support"],
                "months": 3
            }]}],
            "trial": {"days": 14, "at_end": {"type": "decide"}},
            "term": {"term_months": 12, "notice_days": 30, "cancellation": {"type": "at_term_end"}},
            "volume_agreement": agreement.to_string(),
            "start_date": "2027-01-01",
            "expires_at": "2030-01-01T00:00:00.000Z",
            "invoicing": {"net_terms": 30, "charge_automatically": false, "purchase_order": "PO-42"},
            "payment_methods": {"type": "external"},
            "overview": "Studio for Spotify",
            "sections": [{"title": "Support", "body": "Business hours."}],
            "internal_notes": "Renewal of the pilot"
        })),
    )
    .await;
    assert_eq!(quote["quantities"], json!({"users": "3", "licences": "4"}));
    assert_eq!(quote["invoicing"]["purchase_order"], "PO-42");
    assert_eq!(quote["volume_agreement"]["id"], agreement.to_string());
    assert_eq!(quote["volume_agreement"]["name"], "Group deal");
    // A payment schedule v2 no longer writes nor reads: a replace keeps it.
    assert!(quote.get("payment_schedule").is_none(), "{quote:#}");
    f.setup
        .services
        .set_quote_milestones(
            TENANT_ID,
            id,
            vec![
                QuoteMilestone {
                    label: "Onboarding".to_owned(),
                    amount_subunit: 150000,
                    due: MilestoneDue::Signature,
                },
                QuoteMilestone {
                    label: "Go-live".to_owned(),
                    amount_subunit: 50000,
                    due: MilestoneDue::Event,
                },
            ],
        )
        .await
        .expect("set as the dashboard did");
    assert_eq!(
        quote["phases"][0]["promotions"][0]["add_ons"][0]["code"],
        "support"
    );
    let licences = quote["add_ons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|add_on| add_on["add_on"]["code"] == "licences")
        .expect("the seat add-on");
    assert_eq!(
        licences["override"]["price"],
        json!({"type": "per_unit", "unit_price": "3"}),
        "{licences:#}"
    );
    let support = quote["add_ons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|add_on| add_on["add_on"]["code"] == "support")
        .expect("support");
    assert!(support.get("override").is_none(), "at its catalog price");

    // What the dashboard sets alone, written in the store as its editor does.
    let platform = f.get("/api/v2/products/platform").await;
    assert_eq!(platform.status, StatusCode::OK, "{:#}", platform.body);
    let platform = ProductId::from_str(platform.body["id"].as_str().unwrap()).unwrap();
    let detailed = stored(&f, id).await;
    let mut copy = detailed.copy_as(id, None, None);
    copy.quote.quote_number = detailed.quote.quote_number.clone();
    copy.quote.hubspot_deal_id = detailed.quote.hubspot_deal_id.clone();
    copy.quote.consent_text = Some("I accept on behalf of Spotify".to_owned());
    copy.quote.display_options = QuoteDisplayOptions {
        hide_zero_lines: true,
        show_list_price: true,
    };
    let valid_until = chrono::NaiveDate::from_ymd_opt(2029, 6, 30)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    copy.quote.valid_until = Some(valid_until);
    for component in &mut copy.components {
        if component.product_id == Some(platform) {
            component.description = Some("Platform access".to_owned());
            component.sort_order = 2;
            let list = component.fee.clone();
            component.fee = discount_fee(&list, dec!(10), 2);
            component.list_fee = Some(list);
            component.discount_percent = Some(dec!(10));
            component.price_id = None;
            component.is_override = true;
        } else {
            component.example_usage_quantity = Some(dec!(25000));
        }
    }
    for add_on in &mut copy.add_ons {
        add_on.description = Some("Priority support".to_owned());
        add_on.sort_order = 1;
    }
    f.setup
        .store
        .replace_quote(
            copy.quote,
            copy.components,
            copy.add_ons,
            copy.coupons,
            vec![],
            copy.minimum,
            Some(copy.schedule),
            Actor::System,
            false,
            None,
        )
        .await
        .expect("the dashboard's edit");
    f.setup
        .services
        .after_quote_write(TENANT_ID, id)
        .await
        .expect("revalued, as the dashboard's edit is");

    let before = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(before.status, StatusCode::OK, "{:#}", before.body);
    let discounted = charge(&before.body, "platform");
    assert!(discounted["discount_percent"].is_string(), "{discounted:#}");
    assert_eq!(before.body["offer"], json!({"type": "plan"}));

    let replaced = f
        .put(&format!("/api/v2/quotes/{id}"), written_back(&before.body))
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{:#}", replaced.body);
    let after = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(
        without_moments(after.body.clone()),
        without_moments(before.body.clone())
    );

    let kept = stored(&f, id).await;
    assert_eq!(kept.quote.purchase_order.as_deref(), Some("PO-42"));
    assert_eq!(kept.milestones.len(), 2);
    assert_eq!(
        kept.volume_agreement.as_ref().map(|a| a.id),
        Some(agreement)
    );
    assert_eq!(
        kept.quote.consent_text.as_deref(),
        Some("I accept on behalf of Spotify")
    );
    assert_eq!(
        kept.quote.display_options,
        QuoteDisplayOptions {
            hide_zero_lines: true,
            show_list_price: true,
        }
    );
    assert_eq!(kept.quote.valid_until, Some(valid_until));
    assert_eq!(kept.quote.trial_end_action, QuoteTrialEnd::Manual);
    assert_eq!(
        kept.term.as_ref().unwrap().cancellation,
        Cancellation::AtTermEnd
    );
    let described: Vec<_> = kept
        .components
        .iter()
        .filter(|c| c.description.is_some())
        .map(|c| (c.description.clone(), c.sort_order, c.discount_percent))
        .collect();
    assert_eq!(
        described,
        vec![(Some("Platform access".to_owned()), 2, Some(dec!(10)))]
    );
    assert!(
        kept.components
            .iter()
            .filter(|c| c.description.is_none())
            .all(|c| c.example_usage_quantity == Some(dec!(25000))),
        "{:?}",
        kept.components
    );
    assert_eq!(
        kept.add_ons[0].description.as_deref(),
        Some("Priority support")
    );
    assert_eq!(kept.add_ons[0].sort_order, 1);
}

/// A minimum on a product the quote's conversion makes reads by that product's name, and is
/// written back as read: the line making it, which v2 does not name, stays.
/// Rules: R-176
#[tokio::test]
async fn test_rest_v2_quote_minimum_on_a_product_made_at_conversion_written_back() {
    let f = open_fixture().await;
    seed(&f).await;
    let (id, _) = created(
        &f,
        studio(json!({"minimum": {"amount": 5000, "products": ["platform"]}})),
    )
    .await;

    // A line whose product the conversion makes, as the dashboard writes one.
    let detailed = stored(&f, id).await;
    let mut copy = detailed.copy_as(id, None, None);
    copy.quote.quote_number = detailed.quote.quote_number.clone();
    let platform = copy.components[0].clone();
    copy.components.push(QuotePriceComponentNew {
        name: "Onboarding services".to_owned(),
        price_component_id: None,
        product_id: None,
        fee: SubscriptionFee::Rate { rate: dec!(100) },
        price_id: None,
        is_override: false,
        example_usage_quantity: None,
        description: None,
        sort_order: 0,
        discount_percent: None,
        list_fee: None,
        ..platform
    });
    let (amount, scope) = copy.minimum.clone().expect("the minimum");
    let CreateMinimumScope::Products { product_ids, .. } = scope else {
        panic!("scoped to products");
    };
    copy.minimum = Some((
        amount,
        CreateMinimumScope::Products {
            product_ids,
            extra_product_names: vec!["Onboarding services".to_owned()],
        },
    ));
    f.setup
        .store
        .replace_quote(
            copy.quote,
            copy.components,
            copy.add_ons,
            copy.coupons,
            vec![],
            copy.minimum,
            Some(copy.schedule),
            Actor::System,
            false,
            None,
        )
        .await
        .expect("the dashboard's edit");
    f.setup
        .services
        .after_quote_write(TENANT_ID, id)
        .await
        .expect("revalued, as the dashboard's edit is");

    let before = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(before.status, StatusCode::OK, "{:#}", before.body);
    assert_eq!(
        before.body["minimum"]["products"],
        json!(["platform", "Onboarding services"])
    );
    let replaced = f
        .put(&format!("/api/v2/quotes/{id}"), written_back(&before.body))
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{:#}", replaced.body);
    let after = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(
        without_moments(after.body.clone()),
        without_moments(before.body.clone())
    );
    let kept = stored(&f, id).await;
    assert!(
        kept.components
            .iter()
            .any(|line| line.name == "Onboarding services" && line.product_id.is_none()),
        "{:?}",
        kept.components
    );
    assert_eq!(
        kept.minimum
            .expect("the minimum")
            .pending_extra_product_names,
        vec!["Onboarding services".to_owned()]
    );
}

/// A discounted add-on at the quote's own price reads its own list price, and a quote read and
/// written back keeps it, discounted as before.
/// Rules: ADR-0013 §3
#[tokio::test]
async fn test_rest_v2_quote_discounted_add_on_at_its_own_price_written_back() {
    let f = open_fixture().await;
    seed(&f).await;
    let (id, _) = created(
        &f,
        studio(json!({
            "add_ons": [{"add_on": "support", "override": {"price": {"type": "flat", "price": "19"}}}]
        })),
    )
    .await;

    // A 10% line discount on it, as the dashboard writes one.
    let detailed = stored(&f, id).await;
    let mut copy = detailed.copy_as(id, None, None);
    copy.quote.quote_number = detailed.quote.quote_number.clone();
    for add_on in &mut copy.add_ons {
        let list = add_on.fee.clone();
        add_on.fee = discount_fee(&list, dec!(10), 2);
        add_on.list_fee = Some(list);
        add_on.discount_percent = Some(dec!(10));
        add_on.price_id = None;
    }
    f.setup
        .store
        .replace_quote(
            copy.quote,
            copy.components,
            copy.add_ons,
            copy.coupons,
            vec![],
            copy.minimum,
            Some(copy.schedule),
            Actor::System,
            false,
            None,
        )
        .await
        .expect("the dashboard's edit");
    f.setup
        .services
        .after_quote_write(TENANT_ID, id)
        .await
        .expect("revalued, as the dashboard's edit is");

    let before = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(before.status, StatusCode::OK, "{:#}", before.body);
    assert_eq!(
        before.body["add_ons"][0]["override"]["price"],
        json!({"type": "flat", "price": "19"}),
        "{:#}",
        before.body["add_ons"]
    );
    let discounted = charge(&before.body, "support")["prices"][0]["model"]["price"]
        .as_str()
        .unwrap()
        .parse::<rust_decimal::Decimal>()
        .unwrap();
    assert_eq!(discounted, dec!(17.10), "billed 10% off its own price");
    let replaced = f
        .put(&format!("/api/v2/quotes/{id}"), written_back(&before.body))
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{:#}", replaced.body);
    let after = f.get(&format!("/api/v2/quotes/{id}")).await;
    assert_eq!(
        without_moments(after.body.clone()),
        without_moments(before.body.clone())
    );
    let kept = stored(&f, id).await;
    assert_eq!(kept.add_ons[0].discount_percent, Some(dec!(10)));
    assert!(kept.add_ons[0].price_id.is_none(), "billed at its own fee");
}

/// A quote stating no offer reads `none`; one giving its plan's start offer reads its grants as
/// the offer stands, then as frozen when the quote is sent.
/// Rules: R-187
#[tokio::test]
async fn test_rest_v2_quote_offer_read_with_its_frozen_grants() {
    let f = fixture().await;
    seed(&f).await;
    let (none_id, none) = created(&f, studio(json!({"offer": {"type": "none"}}))).await;
    assert_eq!(none["offer"], json!({"type": "none"}));
    assert!(none.get("offer_grants").is_none(), "{none:#}");
    let read = f.get(&format!("/api/v2/quotes/{none_id}")).await;
    assert_eq!(read.body["offer"], json!({"type": "none"}));

    let set = f
        .patch(
            "/api/v2/plans/studio",
            json!({"offer": {"type": "own", "grants": [{
                "type": "discount",
                "window": {"from": "billing_start", "duration": {"type": "months", "months": 3}},
                "discount": {"type": "percentage", "percent": "20"}
            }]}}),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{:#}", set.body);
    let offer_id = set.body["offer"]["id"].clone();
    let grant_id = set.body["offer"]["grants"][0]["id"].clone();

    let (id, draft) = created(&f, studio(json!({}))).await;
    assert_eq!(draft["offer"], json!({"type": "plan"}));
    let given = &draft["offer_grants"];
    assert_eq!(given["offer"]["id"], offer_id, "{draft:#}");
    assert_eq!(given["grants"][0]["id"], grant_id);
    assert_eq!(given["grants"][0]["type"], "discount");
    assert!(given.get("frozen_at").is_none(), "{given:#}");

    let sent = f
        .post(&format!("/api/v2/quotes/{id}/send"), json!({}))
        .await;
    assert_eq!(sent.status, StatusCode::OK, "{:#}", sent.body);
    let read = f.get(&format!("/api/v2/quotes/{id}")).await;
    let frozen = &read.body["offer_grants"];
    assert!(frozen["frozen_at"].is_string(), "{frozen:#}");
    assert_eq!(frozen["grants"][0]["id"], grant_id);
    assert_eq!(frozen["offer"]["id"], offer_id);
}

/// The purchase order is written with the quote, in its transaction: created with it, a
/// replace stating it keeps it, one leaving it out clears it. A replace refused once the order is
/// written (a sent quote losing its only recipient) leaves the stored order as it was, and a
/// refused create leaves no quote.
/// Rules: ADR-0013 §3
#[tokio::test]
async fn test_rest_v2_quote_purchase_order_written_with_the_quote() {
    let f = open_fixture().await;
    seed(&f).await;
    let ordered = |order: Option<&str>| {
        let mut invoicing = json!({"net_terms": 30, "charge_automatically": false});
        if let Some(order) = order {
            invoicing["purchase_order"] = json!(order);
        }
        studio(json!({"invoicing": invoicing}))
    };

    let (id, quote) = created(&f, ordered(Some("PO-1"))).await;
    assert_eq!(quote["invoicing"]["purchase_order"], "PO-1");
    assert_eq!(
        stored(&f, id).await.quote.purchase_order.as_deref(),
        Some("PO-1")
    );

    let kept = f
        .put(&format!("/api/v2/quotes/{id}"), ordered(Some("PO-1")))
        .await;
    assert_eq!(kept.status, StatusCode::OK, "{:#}", kept.body);
    assert_eq!(
        stored(&f, id).await.quote.purchase_order.as_deref(),
        Some("PO-1")
    );

    let cleared = f.put(&format!("/api/v2/quotes/{id}"), ordered(None)).await;
    assert_eq!(cleared.status, StatusCode::OK, "{:#}", cleared.body);
    assert_eq!(stored(&f, id).await.quote.purchase_order, None);

    let set = f
        .put(&format!("/api/v2/quotes/{id}"), ordered(Some("PO-2")))
        .await;
    assert_eq!(set.status, StatusCode::OK, "{:#}", set.body);
    f.setup
        .store
        .publish_quote(Actor::System, id, TENANT_ID)
        .await
        .expect("sent");
    let mut unsigned = ordered(Some("PO-3"));
    unsigned["signers"] = json!({"recipients": []});
    let refused = f.put(&format!("/api/v2/quotes/{id}"), unsigned).await;
    assert!(refused.status.is_client_error(), "{:#}", refused.body);
    assert_eq!(
        stored(&f, id).await.quote.purchase_order.as_deref(),
        Some("PO-2")
    );

    let before = f.get("/api/v2/quotes").await;
    let mut refused_create = ordered(Some("PO-4"));
    refused_create["start_date"] = json!("not a date");
    let refused = f.post("/api/v2/quotes", refused_create).await;
    assert!(refused.status.is_client_error(), "{:#}", refused.body);
    let after = f.get("/api/v2/quotes").await;
    assert_eq!(after.body["data"], before.body["data"], "no quote written");
}
