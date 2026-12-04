//! API v2 subscription creation states what the dashboard's does: a contract term's cancellation
//! policy (a lock-in or an early-termination fee, on full contract terms), its plan's minimum,
//! none or its own, an add-on at its own price (a seat add-on keeping its seats), the past
//! invoices of a backdated start skipped, no phases asked without the phases feature, and a bank
//! account refused at its field.
use crate::data::ids::TENANT_ID;
use crate::helpers::rest_v2::{
    Answer, Fixture, fixture, fixture_with, open_fixture, publish, seed, seed_seat_add_on, version,
};
use common_domain::ids::{BaseId, SubscriptionId};
use meteroid_app::features::{FeatureGate, gates};
use meteroid_domain::subscription_phases::{Cancellation, TerminationFee};
use meteroid_testkit::editions::core_test_modules_with;
use reqwest::StatusCode;
use rust_decimal_macros::dec;
use serde_json::{Value, json};
use std::str::FromStr;

static CONTRACT_TERMS: [FeatureGate; 1] = [FeatureGate::bundled(gates::CONTRACT_TERMS)];

/// A creation on studio for spotify, one user, with `extra` fields.
async fn create(f: &Fixture, key: &str, extra: Value) -> Answer {
    let mut body = json!({
        "customer": "spotify",
        "plan": "studio",
        "option": "monthly",
        "quantities": {"users": "1"},
        "invoicing": {"charge_automatically": false}
    });
    for (field, value) in extra.as_object().expect("an object") {
        body[field] = value.clone();
    }
    f.post_once("/api/v2/subscriptions", key, body).await
}

async fn cancellation_of(f: &Fixture, created: &Answer) -> Cancellation {
    let id = SubscriptionId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    f.setup
        .services
        .get_subscription_term(TENANT_ID, id)
        .await
        .expect("read term")
        .expect("a term")
        .cancellation
}

fn charge<'a>(subscription: &'a Value, product: &str) -> &'a Value {
    subscription["charges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|charge| charge["product"] == product)
        .unwrap_or_else(|| panic!("no charge of {product}: {subscription:#}"))
}

/// Each cancellation policy a term states is the subscription's; a policy out of range is
/// refused at its field.
/// Rules: ADR-0022 §2
#[tokio::test]
async fn test_rest_v2_subscription_term_states_its_cancellation() {
    let f = open_fixture().await;
    seed(&f).await;

    let defaulted = create(&f, "term-default", json!({"term": {"term_months": 12}})).await;
    assert_eq!(
        defaulted.status,
        StatusCode::CREATED,
        "{:#}",
        defaulted.body
    );
    assert_eq!(cancellation_of(&f, &defaulted).await, Cancellation::Anytime);

    let cases = [
        (
            "term-anytime",
            json!({"type": "anytime"}),
            Cancellation::Anytime,
        ),
        (
            "term-lock-in",
            json!({"type": "at_term_end"}),
            Cancellation::AtTermEnd,
        ),
        (
            "term-fixed-fee",
            json!({"type": "with_fee", "fee": {"type": "fixed", "amount": 50000}}),
            Cancellation::WithFee {
                fee: TerminationFee::Fixed {
                    amount_subunit: 50_000,
                },
            },
        ),
        (
            "term-remaining-fee",
            json!({"type": "with_fee", "fee": {"type": "percent_of_remaining", "percent": "50"}}),
            Cancellation::WithFee {
                fee: TerminationFee::Remaining { percent: dec!(50) },
            },
        ),
    ];
    for (key, cancellation, expected) in cases {
        let created = create(
            &f,
            key,
            json!({"term": {"term_months": 12, "cancellation": cancellation}}),
        )
        .await;
        assert_eq!(
            created.status,
            StatusCode::CREATED,
            "{key}: {:#}",
            created.body
        );
        assert_eq!(cancellation_of(&f, &created).await, expected, "{key}");
    }

    let refused = create(
        &f,
        "term-fee-over",
        json!({"term": {"term_months": 12, "cancellation": {"type": "with_fee", "fee": {"type": "percent_of_remaining", "percent": "150"}}}}),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        refused.body
    );
    assert_eq!(refused.body["errors"][0]["path"], "/term/cancellation/fee");
}

/// A lock-in or a fee needs full contract terms, resolved for the tenant; a term cancellable
/// anytime needs contract terms only.
/// Rules: ADR-0022 §7
#[tokio::test]
async fn test_rest_v2_subscription_lock_in_needs_full_contract_terms() {
    let f = fixture_with(core_test_modules_with(&CONTRACT_TERMS)).await;
    seed(&f).await;

    let anytime = create(
        &f,
        "gate-anytime",
        json!({"term": {"term_months": 12, "cancellation": {"type": "anytime"}}}),
    )
    .await;
    assert_eq!(anytime.status, StatusCode::CREATED, "{:#}", anytime.body);
    for (key, cancellation) in [
        ("gate-lock-in", json!({"type": "at_term_end"})),
        (
            "gate-fee",
            json!({"type": "with_fee", "fee": {"type": "fixed", "amount": 1000}}),
        ),
    ] {
        let refused = create(
            &f,
            key,
            json!({"term": {"term_months": 12, "cancellation": cancellation}}),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:#}", refused.body);
        assert_eq!(refused.body["code"], "feature_not_available");
        assert_eq!(
            refused.body["detail"],
            "Lock-ins and early-termination fees are not available for your plan"
        );
    }

    let core = fixture().await;
    seed(&core).await;
    let refused = create(&core, "core-term", json!({"term": {"term_months": 12}})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:#}", refused.body);
    assert_eq!(
        refused.body["detail"],
        "Contract terms are not available for your plan"
    );
}

/// A creation takes its plan's minimum, none, or its own on some products; its own is
/// Enterprise's, none is not.
/// Rules: R-176
#[tokio::test]
async fn test_rest_v2_subscription_minimum_of_the_plan_none_or_its_own() {
    let f = open_fixture().await;
    seed(&f).await;
    let mut floored = version("49", "10");
    floored["minimum"] = json!({"amount": 10000});
    publish(&f, "floor", "Floor", floored).await;
    let on_floor = |extra: Value| {
        let mut extra = extra;
        extra["plan"] = json!("floor");
        extra
    };

    let plan = create(&f, "minimum-plan", on_floor(json!({}))).await;
    assert_eq!(plan.status, StatusCode::CREATED, "{:#}", plan.body);
    assert_eq!(plan.body["minimum"]["amount"], 10000, "{:#}", plan.body);
    let asked = create(
        &f,
        "minimum-plan-asked",
        on_floor(json!({"minimum": {"type": "plan"}})),
    )
    .await;
    assert_eq!(asked.status, StatusCode::CREATED, "{:#}", asked.body);
    assert_eq!(asked.body["minimum"], plan.body["minimum"]);

    let none = create(
        &f,
        "minimum-none",
        on_floor(json!({"minimum": {"type": "none"}})),
    )
    .await;
    assert_eq!(none.status, StatusCode::CREATED, "{:#}", none.body);
    assert!(none.body.get("minimum").is_none(), "{:#}", none.body);

    let own = create(
        &f,
        "minimum-own",
        on_floor(json!({"minimum": {"type": "custom", "amount": 5000, "products": ["platform"]}})),
    )
    .await;
    assert_eq!(own.status, StatusCode::CREATED, "{:#}", own.body);
    assert_eq!(own.body["minimum"]["amount"], 5000);
    assert_eq!(own.body["minimum"]["products"], json!(["platform"]));

    let unknown = create(
        &f,
        "minimum-unknown",
        on_floor(json!({"minimum": {"type": "custom", "amount": 5000, "products": ["nope"]}})),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.body["errors"][0]["path"], "/minimum/products/0");

    let core = fixture().await;
    seed(&core).await;
    let refused = create(
        &core,
        "core-minimum-own",
        json!({"minimum": {"type": "custom", "amount": 5000}}),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{:#}", refused.body);
    assert_eq!(refused.body["code"], "feature_not_available");
    let none = create(
        &core,
        "core-minimum-none",
        json!({"minimum": {"type": "none"}}),
    )
    .await;
    assert_eq!(none.status, StatusCode::CREATED, "{:#}", none.body);
}

/// An add-on bought at its own price bills that price under its own name; a price billing it
/// differently is refused at its field.
/// Rules: ADR-0013 §10
#[tokio::test]
async fn test_rest_v2_subscription_add_on_at_its_own_price() {
    let f = fixture().await;
    seed(&f).await;
    let created = create(
        &f,
        "add-on-override",
        json!({"add_ons": [{"add_on": "support", "override": {
            "name": "Support (negotiated)",
            "price": {"type": "flat", "price": "19"}
        }}]}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let support = charge(&created.body, "support");
    assert_eq!(support["origin"], "add_on");
    assert_eq!(
        support["prices"][0]["model"],
        json!({"type": "flat", "price": "19"})
    );
    assert_eq!(created.body["add_ons"][0]["name"], "Support (negotiated)");

    let listed = create(
        &f,
        "add-on-list",
        json!({"add_ons": [{"add_on": "support"}]}),
    )
    .await;
    assert_eq!(listed.status, StatusCode::CREATED, "{:#}", listed.body);
    assert_eq!(
        charge(&listed.body, "support")["prices"][0]["model"],
        json!({"type": "flat", "price": "29"})
    );

    let refused = create(
        &f,
        "add-on-other-model",
        json!({"add_ons": [{"add_on": "support", "override": {
            "price": {"type": "per_unit", "unit_price": "2"}
        }}]}),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        refused.body
    );
    let path = refused.body["errors"][0]["path"].as_str().unwrap();
    assert!(path.starts_with("/add_ons/0/override/price"), "{path}");
}

/// A seat add-on at its own price bills the seats `quantities` sets at that price.
/// Rules: R-137
#[tokio::test]
async fn test_rest_v2_subscription_seat_add_on_at_its_own_price_keeps_its_seats() {
    let f = fixture().await;
    seed(&f).await;
    seed_seat_add_on(&f).await;
    let created = create(
        &f,
        "seat-add-on-override",
        json!({
            "quantities": {"users": "1", "licences": "4"},
            "add_ons": [{"add_on": "licences", "override": {
                "price": {"type": "per_unit", "unit_price": "3"}
            }}]
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    assert_eq!(created.body["quantities"]["licences"]["held"], "4");
    assert_eq!(
        charge(&created.body, "licence")["prices"][0]["model"],
        json!({"type": "per_unit", "unit_price": "3"})
    );
}

/// Through an amendment, a seat add-on added at its own price bills as at its catalog price, on
/// the users held; naming another count of users, which the plan's seats also bill, is refused.
/// One repriced keeps the seats it holds; one naming its seats bills those.
/// Rules: R-137
#[tokio::test]
async fn test_grpc_amendment_seat_add_on_at_its_own_price_keeps_its_seats() {
    use meteroid_grpc::meteroid::api::components::v1 as components;
    use meteroid_grpc::meteroid::api::subscriptions::v1 as api;
    use meteroid_store::repositories::add_ons::AddOnInterface;
    use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

    let f = fixture().await;
    seed(&f).await;
    seed_seat_add_on(&f).await;
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "user-seat", "name": "User seat"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let user_seats = f
        .post(
            "/api/v2/add-ons",
            json!({
                "code": "user-seats",
                "name": "User seats",
                "charge": {
                    "product": "user-seat",
                    "preset": "seats",
                    "quantity": {"type": "managed", "quantity": "users"},
                    "prices": [{"currency": "EUR", "model": {"type": "per_unit", "unit_price": "2"}}]
                }
            }),
        )
        .await;
    assert_eq!(
        user_seats.status,
        StatusCode::CREATED,
        "{:#}",
        user_seats.body
    );
    let created = create(
        &f,
        "amend-seats",
        json!({
            "quantities": {"users": "3", "licences": "4"},
            "add_ons": [{"add_on": "licences"}]
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let subscription_id = SubscriptionId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    let held = f
        .setup
        .store
        .get_subscription_details(TENANT_ID, subscription_id)
        .await
        .expect("the subscription")
        .add_ons
        .into_iter()
        .next()
        .expect("its seat add-on");
    let catalog_price = |id: &str| {
        let store = f.setup.store.clone();
        let id = common_domain::ids::AddOnId::from_str(id).unwrap();
        async move {
            store
                .get_add_on_by_id(TENANT_ID, id)
                .await
                .expect("the add-on")
                .price_id
        }
    };
    let user_seats_id = user_seats.body["id"].as_str().unwrap().to_owned();
    let user_seats_price = catalog_price(&user_seats_id).await;
    let licences_price = f
        .setup
        .store
        .get_add_on_by_id(TENANT_ID, held.add_on_id)
        .await
        .expect("licences")
        .price_id;
    let at_price =
        |price: common_domain::ids::PriceId,
         parameters: Option<api::create_subscription_add_on::AddOnParameterization>| {
            api::create_subscription_add_on::AddOnPriceOverride {
                name: None,
                price_entry: Some(components::PriceEntry {
                    entry: Some(components::price_entry::Entry::ExistingPriceId(
                        price.as_proto(),
                    )),
                }),
                parameters,
            }
        };
    let seats_of = |line: &api::PlanChangeAddedComponent| match line
        .fee
        .as_ref()
        .and_then(|fee| fee.fee.as_ref())
    {
        Some(api::subscription_fee::Fee::Slot(slot)) => slot.initial_slots,
        other => panic!("a seat fee, got {other:?}"),
    };

    let auth = crate::meteroid_it::svc_auth::login(f.setup.channel.clone()).await;
    let clients = crate::meteroid_it::clients::AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let preview = |added: Vec<api::CreateSubscriptionAddOn>,
                   edited: Vec<api::AmendmentEditAddOn>| {
        let mut subscriptions = clients.subscriptions.clone();
        async move {
            subscriptions
                .preview_amendment(api::PreviewAmendmentRequest {
                    subscription_id: subscription_id.as_proto(),
                    apply_mode: api::PlanChangeApplyMode::Immediate as i32,
                    component_changes: None,
                    add_on_changes: Some(api::AmendmentAddOnChanges {
                        added,
                        edited,
                        removed_add_on_ids: vec![],
                    }),
                })
                .await
                .expect("previewed")
                .into_inner()
        }
    };

    let user_seats_add_on = common_domain::ids::AddOnId::from_str(&user_seats_id)
        .unwrap()
        .as_proto();
    let adding = |customization: Option<api::create_subscription_add_on::Customization>| {
        vec![api::CreateSubscriptionAddOn {
            add_on_id: user_seats_add_on.clone(),
            quantity: 1,
            customization,
        }]
    };
    let catalog = preview(adding(None), vec![]).await;
    let own = preview(
        adding(Some(
            api::create_subscription_add_on::Customization::PriceOverride(at_price(
                user_seats_price,
                None,
            )),
        )),
        vec![],
    )
    .await;
    assert_eq!(
        seats_of(&own.added_add_ons[0]),
        seats_of(&catalog.added_add_ons[0]),
        "added at its own price, it bills the seats it would at its catalog price"
    );
    assert_eq!(seats_of(&catalog.added_add_ons[0]), 3, "the users held");
    let counted = clients
        .subscriptions
        .clone()
        .preview_amendment(api::PreviewAmendmentRequest {
            subscription_id: subscription_id.as_proto(),
            apply_mode: api::PlanChangeApplyMode::Immediate as i32,
            component_changes: None,
            add_on_changes: Some(api::AmendmentAddOnChanges {
                added: adding(Some(
                    api::create_subscription_add_on::Customization::PriceOverride(at_price(
                        user_seats_price,
                        Some(api::create_subscription_add_on::AddOnParameterization {
                            initial_slot_count: Some(5),
                            billing_period: None,
                            committed_capacity: None,
                        }),
                    )),
                )),
                edited: vec![],
                removed_add_on_ids: vec![],
            }),
        })
        .await
        .expect_err("5 users, a count the plan's seats also bill");
    assert!(
        counted.message().contains("change them with a seat change"),
        "{counted:?}"
    );

    let repriced = preview(
        vec![],
        vec![api::AmendmentEditAddOn {
            subscription_add_on_id: held.id.as_proto(),
            quantity: None,
            customization: Some(api::amendment_edit_add_on::Customization::PriceOverride(
                at_price(licences_price, None),
            )),
        }],
    )
    .await;
    assert_eq!(seats_of(&repriced.added_add_ons[0]), 4, "the licences held");

    let named = preview(
        vec![],
        vec![api::AmendmentEditAddOn {
            subscription_add_on_id: held.id.as_proto(),
            quantity: None,
            customization: Some(api::amendment_edit_add_on::Customization::PriceOverride(
                at_price(
                    licences_price,
                    Some(api::create_subscription_add_on::AddOnParameterization {
                        initial_slot_count: Some(6),
                        billing_period: None,
                        committed_capacity: None,
                    }),
                ),
            )),
        }],
    )
    .await;
    assert_eq!(seats_of(&named.added_add_ons[0]), 6, "the seats it names");
}

/// The `user-seats` add-on: seats counting `users`, at 2.00 each.
async fn seed_user_seats(f: &Fixture) -> common_domain::ids::AddOnId {
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "user-seat", "name": "User seat"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let add_on = f
        .post(
            "/api/v2/add-ons",
            json!({
                "code": "user-seats",
                "name": "User seats",
                "charge": {
                    "product": "user-seat",
                    "preset": "seats",
                    "quantity": {"type": "managed", "quantity": "users"},
                    "prices": [{"currency": "EUR", "model": {"type": "per_unit", "unit_price": "2"}}]
                }
            }),
        )
        .await;
    assert_eq!(add_on.status, StatusCode::CREATED, "{:#}", add_on.body);
    common_domain::ids::AddOnId::from_str(add_on.body["id"].as_str().unwrap()).unwrap()
}

/// A seat override at `unit_rate` per seat, monthly in EUR, naming `seats` when given.
fn seat_price_override(
    unit_rate: &str,
    seats: Option<u32>,
) -> meteroid_grpc::meteroid::api::subscriptions::v1::create_subscription_add_on::AddOnPriceOverride
{
    use meteroid_grpc::meteroid::api::components::v1 as components;
    use meteroid_grpc::meteroid::api::subscriptions::v1 as api;
    api::create_subscription_add_on::AddOnPriceOverride {
        name: None,
        price_entry: Some(components::PriceEntry {
            entry: Some(components::price_entry::Entry::NewPrice(
                components::PriceInput {
                    cadence: meteroid_grpc::meteroid::api::shared::v1::BillingPeriod::Monthly
                        as i32,
                    currency: "EUR".to_owned(),
                    pricing: Some(components::price_input::Pricing::SlotPricing(
                        meteroid_grpc::meteroid::api::prices::v1::SlotPricing {
                            unit_rate: unit_rate.to_owned(),
                            min_slots: None,
                            max_slots: None,
                            model: None,
                        },
                    )),
                    credit_unit: None,
                },
            )),
        }),
        parameters: seats.map(
            |seats| api::create_subscription_add_on::AddOnParameterization {
                initial_slot_count: Some(seats),
                billing_period: None,
                committed_capacity: None,
            },
        ),
    }
}

/// An amendment repricing a seat add-on credits and charges the seats its quantity holds, a seat
/// change since included; seats it names hold from its day on and the next invoice bills them.
/// Rules: R-108, R-137
#[tokio::test]
async fn test_grpc_amendment_seat_add_on_billed_on_the_seats_held_and_named() {
    use meteroid_grpc::meteroid::api::subscriptions::v1 as api;
    use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

    let f = fixture().await;
    seed(&f).await;
    seed_seat_add_on(&f).await;
    let created = create(
        &f,
        "amend-ledger",
        json!({"quantities": {"users": "1", "licences": "4"}, "add_ons": [{"add_on": "licences"}]}),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let id = created.body["id"].as_str().unwrap().to_owned();
    // The ledger moves to 10 seats; the add-on's row still states the 4 it was bought with.
    let seats = f
        .post_once(
            &format!("/api/v2/subscriptions/{id}/quantities/licences"),
            "amend-ledger-seats",
            json!({"set": "10"}),
        )
        .await;
    assert_eq!(seats.status, StatusCode::OK, "{:#}", seats.body);
    let subscription_id = SubscriptionId::from_str(&id).unwrap();
    let held = f
        .setup
        .store
        .get_subscription_details(TENANT_ID, subscription_id)
        .await
        .expect("the subscription")
        .add_ons
        .into_iter()
        .next()
        .expect("its seat add-on");

    let auth = crate::meteroid_it::svc_auth::login(f.setup.channel.clone()).await;
    let clients = crate::meteroid_it::clients::AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let repricing = |seats: Option<u32>| {
        Some(api::AmendmentAddOnChanges {
            added: vec![],
            edited: vec![api::AmendmentEditAddOn {
                subscription_add_on_id: held.id.as_proto(),
                quantity: None,
                customization: Some(api::amendment_edit_add_on::Customization::PriceOverride(
                    seat_price_override("8", seats),
                )),
            }],
            removed_add_on_ids: vec![],
        })
    };
    let seats_of = |fee: Option<&api::SubscriptionFee>| match fee.and_then(|fee| fee.fee.as_ref()) {
        Some(api::subscription_fee::Fee::Slot(slot)) => slot.initial_slots,
        other => panic!("a seat fee, got {other:?}"),
    };

    // Repriced 5.00 -> 8.00 a seat on its period's first day: 10 seats credited, 10 charged,
    // netted on the add-on's lineage, 3 × 10 = 30.00 (the 4 stored would make 60.00).
    let preview = clients
        .subscriptions
        .clone()
        .preview_amendment(api::PreviewAmendmentRequest {
            subscription_id: subscription_id.as_proto(),
            apply_mode: api::PlanChangeApplyMode::Immediate as i32,
            component_changes: None,
            add_on_changes: repricing(None),
        })
        .await
        .expect("previewed")
        .into_inner();
    assert_eq!(
        seats_of(preview.removed_add_ons[0].current_fee.as_ref()),
        10
    );
    assert_eq!(seats_of(preview.added_add_ons[0].fee.as_ref()), 10);
    let proration = preview.proration.expect("a proration");
    assert_eq!(
        proration.days_remaining, proration.days_in_period,
        "repriced on its period's first day"
    );
    assert_eq!(proration.net_amount_cents, 3_000, "{proration:?}");

    // Naming 6 seats: they are charged, and hold from the amendment on.
    clients
        .subscriptions
        .clone()
        .apply_amendment(api::ApplyAmendmentRequest {
            subscription_id: subscription_id.as_proto(),
            apply_mode: api::PlanChangeApplyMode::Immediate as i32,
            component_changes: None,
            add_on_changes: repricing(Some(6)),
        })
        .await
        .expect("applied");
    let read = f.get(&format!("/api/v2/subscriptions/{id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(
        read.body["quantities"]["licences"]["held"], "6",
        "{:#}",
        read.body
    );
    let upcoming = f
        .get(&format!("/api/v2/subscriptions/{id}/upcoming-invoice"))
        .await;
    assert_eq!(upcoming.status, StatusCode::OK, "{:#}", upcoming.body);
    let licences = upcoming.body["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["product"]["code"] == "licence")
        .unwrap_or_else(|| panic!("a licence line: {:#}", upcoming.body));
    assert_eq!(licences["quantity"], "6", "{licences:#}");
    assert_eq!(licences["amount"], 4_800, "{licences:#}");
}

/// A price override takes a seat count only: a cadence beside it is refused, through gRPC and
/// API v2 alike.
#[tokio::test]
async fn test_add_on_override_with_a_cadence_beside_it_refused() {
    use meteroid_grpc::meteroid::api::subscriptions::v1 as api;

    let f = fixture().await;
    seed(&f).await;
    seed_seat_add_on(&f).await;
    let refused = create(
        &f,
        "override-cadence",
        json!({
            "quantities": {"users": "1", "licences": "4"},
            "add_ons": [{"add_on": "licences", "override": {
                "price": {"type": "per_unit", "unit_price": "3"},
                "billing_period": "annual"
            }}]
        }),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::BAD_REQUEST,
        "{:#}",
        refused.body
    );
    assert_eq!(
        refused.body["errors"][0]["path"],
        "/add_ons/0/override/billing_period"
    );
    assert_eq!(refused.body["errors"][0]["code"], "unknown");

    let created = create(&f, "override-cadence-later", json!({})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let subscription_id = SubscriptionId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    let licences = common_domain::ids::AddOnId::from_str(
        f.get("/api/v2/add-ons/licences").await.body["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let auth = crate::meteroid_it::svc_auth::login(f.setup.channel.clone()).await;
    let clients = crate::meteroid_it::clients::AllClients::from_channel(
        f.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let mut asked = seat_price_override("3", Some(4));
    if let Some(parameters) = asked.parameters.as_mut() {
        parameters.billing_period =
            Some(meteroid_grpc::meteroid::api::shared::v1::BillingPeriod::Annual as i32);
    }
    let refused = clients
        .subscriptions
        .clone()
        .preview_amendment(api::PreviewAmendmentRequest {
            subscription_id: subscription_id.as_proto(),
            apply_mode: api::PlanChangeApplyMode::Immediate as i32,
            component_changes: None,
            add_on_changes: Some(api::AmendmentAddOnChanges {
                added: vec![api::CreateSubscriptionAddOn {
                    add_on_id: licences.as_proto(),
                    quantity: 1,
                    customization: Some(
                        api::create_subscription_add_on::Customization::PriceOverride(asked),
                    ),
                }],
                edited: vec![],
                removed_add_on_ids: vec![],
            }),
        })
        .await
        .expect_err("a cadence beside an override");
    assert_eq!(refused.code(), tonic::Code::InvalidArgument);
}

/// A phase adding a seat add-on at its own price bills the seats the subscription holds.
/// Rules: R-137, R-146
#[tokio::test]
async fn test_phase_seat_add_on_at_its_own_price_keeps_the_seats_held() {
    use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
    use meteroid_domain::subscription_phases::{PhaseAddOn, PhaseTerms, SubscriptionPhaseInput};

    let f = open_fixture().await;
    seed(&f).await;
    let user_seats = seed_user_seats(&f).await;
    let created = create(&f, "phase-seats", json!({"quantities": {"users": "3"}})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let subscription_id = SubscriptionId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    let next_period = chrono::NaiveDate::from_str(
        created.body["current_period"]["end"]
            .as_str()
            .expect("a period end"),
    )
    .unwrap();
    f.setup
        .services
        .set_subscription_phases(
            common_domain::actor::Actor::System,
            TENANT_ID,
            subscription_id,
            vec![SubscriptionPhaseInput {
                start_date: next_period,
                label: None,
                terms: PhaseTerms {
                    add_ons: vec![PhaseAddOn {
                        add_on_id: user_seats,
                        quantity: 1,
                        price: Some(dec!(1)),
                        price_entry: None,
                        fee: None,
                        list_rate: None,
                        free: false,
                        removed: false,
                        name: None,
                    }],
                    ..Default::default()
                },
            }],
        )
        .await
        .expect("the phase");
    let mut conn = f.setup.store.get_conn().await.expect("a connection");
    let rows = SubscriptionAddOnRow::list_fact_rows(&mut conn, subscription_id)
        .await
        .expect("its add-on rows");
    let row = rows
        .iter()
        .find(|row| row.add_on_id == user_seats)
        .unwrap_or_else(|| panic!("the phase's add-on: {rows:?}"));
    assert_eq!(row.effective_from, next_period);
    let fee = row.legacy_fee.clone().expect("its own fee");
    assert_eq!(seats_in(&fee), Some(3), "{fee:#}");
}

/// The `initial_slots` a stored fee states.
fn seats_in(fee: &Value) -> Option<u64> {
    match fee {
        Value::Object(fields) => fields
            .get("initial_slots")
            .and_then(Value::as_u64)
            .or_else(|| fields.values().find_map(seats_in)),
        Value::Array(items) => items.iter().find_map(seats_in),
        _ => None,
    }
}

/// A bank account not the tenant's is refused at `/payment_methods/bank_account`, on a creation,
/// a change and a quote alike.
/// Rules: ADR-0013 §3
#[tokio::test]
async fn test_rest_v2_unknown_bank_account_refused_at_its_field() {
    let f = fixture().await;
    seed(&f).await;
    let unknown = json!({
        "type": "bank_transfer",
        "bank_account": common_domain::ids::BankAccountId::new().to_string()
    });
    let refused = create(
        &f,
        "bank-unknown",
        json!({"payment_methods": unknown.clone()}),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        refused.body
    );
    assert_eq!(
        refused.body["errors"][0]["path"],
        "/payment_methods/bank_account"
    );
    assert_eq!(refused.body["errors"][0]["code"], "not_found");

    let created = create(&f, "bank-later", json!({})).await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let id = created.body["id"].as_str().unwrap();
    let patched = f
        .patch(
            &format!("/api/v2/subscriptions/{id}"),
            json!({"payment_methods": unknown.clone()}),
        )
        .await;
    assert_eq!(
        patched.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        patched.body
    );
    assert_eq!(
        patched.body["errors"][0]["path"],
        "/payment_methods/bank_account"
    );

    let quoted = f
        .post(
            "/api/v2/quotes",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "quantities": {"users": "1"},
                "payment_methods": unknown
            }),
        )
        .await;
    assert_eq!(
        quoted.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        quoted.body
    );
    assert_eq!(
        quoted.body["errors"][0]["path"],
        "/payment_methods/bank_account"
    );
}

/// A start further back than the tenant bills is refused unless its past invoices are skipped:
/// it then starts in its current period, invoiced from there.
/// Rules: R-084
#[tokio::test]
async fn test_rest_v2_subscription_skips_its_past_invoices() {
    let f = fixture().await;
    seed(&f).await;
    let start = common_clock::now().date_naive() - chrono::Days::new(500);

    let refused = create(&f, "past-billed", json!({"start_date": start})).await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        refused.body
    );
    assert_eq!(refused.body["errors"][0]["path"], "/start_date");

    let skipped = create(
        &f,
        "past-skipped",
        json!({"start_date": start, "skip_past_invoices": true}),
    )
    .await;
    assert_eq!(skipped.status, StatusCode::CREATED, "{:#}", skipped.body);
    let id = skipped.body["id"].as_str().unwrap();
    let period_start =
        chrono::NaiveDate::from_str(skipped.body["current_period"]["start"].as_str().unwrap())
            .unwrap();
    assert!(
        period_start > start + chrono::Days::new(400),
        "starts in its current period: {:#}",
        skipped.body
    );
    let invoices = f.get(&format!("/api/v2/invoices?subscription={id}")).await;
    assert_eq!(invoices.status, StatusCode::OK, "{:#}", invoices.body);
    for invoice in invoices.body["data"].as_array().unwrap() {
        let from = chrono::NaiveDate::from_str(invoice["period_start"].as_str().unwrap()).unwrap();
        assert!(from >= period_start, "a past period invoiced: {invoice:#}");
    }
}

/// `phases: []` asks no phases, which the phases feature does not gate; phases of its own are
/// refused without it.
/// Rules: R-193
#[tokio::test]
async fn test_rest_v2_subscription_without_phases_on_core() {
    let f = fixture().await;
    seed(&f).await;
    let none = create(&f, "no-phases", json!({"phases": []})).await;
    assert_eq!(none.status, StatusCode::CREATED, "{:#}", none.body);
    let own = create(
        &f,
        "own-phases",
        json!({"phases": [{"offset_months": 0, "charges": [{"plan_charge": "platform", "price": "29"}]}]}),
    )
    .await;
    assert_eq!(own.status, StatusCode::FORBIDDEN, "{:#}", own.body);
    assert_eq!(own.body["code"], "feature_not_available");
}
