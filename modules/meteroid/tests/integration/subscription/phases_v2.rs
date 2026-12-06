//! Phases v2 (ADR 0023): a phase adds, removes and prices charges and add-ons by any model, and
//! carries promotions. Starter is 29.00 + Seats 10.00 a month in advance, one seat, from Jan 1.

use common_domain::actor::Actor;
use common_domain::ids::{AddOnId, BaseId, SubscriptionId, SubscriptionPriceComponentId};
use meteroid_domain::coupons::CouponDiscount;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::offers::{GrantDefinition, GrantDiscount};
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_domain::price_components::{PriceEntry, PriceInput, RatingModel, TierRow};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::subscription_phases::{
    PhaseAddOn, PhaseComponent, PhasePlan, PhaseProduct, PhasePromotion, PhaseTerms,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day, documents, phase, set_phases, starter_from_jan_1};

fn lines_of(lines: Vec<String>, name: &str) -> Vec<String> {
    lines
        .into_iter()
        .filter(|line| line.contains(&format!(": {name} ")) && !line.ends_with(" 0"))
        .collect()
}

fn monthly(pricing: Pricing) -> PriceEntry {
    PriceEntry::New(PriceInput {
        cadence: BillingPeriodEnum::Monthly,
        currency: "EUR".to_string(),
        pricing,
        credit_unit: None,
    })
}

async fn seats_of(env: &TestEnv, sub_id: SubscriptionId) -> SubscriptionPriceComponentId {
    env.get_subscription_components(sub_id)
        .await
        .into_iter()
        .find(|row| row.name == "Seats")
        .expect("the seats")
        .id
}

fn support() -> PhaseComponent {
    PhaseComponent {
        product: Some(PhaseProduct {
            product_id: Some(PRODUCT_EXTRA_ADVANCE_ID),
            fee_structure: FeeStructure::Rate {},
            new_product_name: None,
        }),
        price_entry: Some(monthly(Pricing::Rate { rate: dec!(50.00) })),
        name: Some("Support".to_string()),
        ..PhaseComponent::default()
    }
}

/// A phase from February adds Support at 50.00; the phase from April leaves it out, so it ends.
/// Rules: R-190
#[rstest]
#[tokio::test]
async fn a_phase_adds_a_charge_and_the_next_one_ends_it(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    set_phases(
        &env,
        starter.sub_id,
        vec![
            phase(
                day(2, 1),
                "Supported",
                PhaseTerms {
                    components: vec![support()],
                    ..PhaseTerms::default()
                },
            ),
            phase(day(4, 1), "Standard", PhaseTerms::default()),
        ],
    )
    .await
    .expect("phases set");

    env.run_until(day(5, 2)).await;
    assert_eq!(
        lines_of(documents(&env, starter.sub_id).await, "Support"),
        vec![
            "Recurring 2024-02-01: Support 2024-02-01..2024-03-01 5000",
            "Recurring 2024-03-01: Support 2024-03-01..2024-04-01 5000",
        ]
    );
}

/// A phase from March removes the seats; the phase from May leaves them out, so they bill again
/// at their price.
/// Rules: R-190
#[rstest]
#[tokio::test]
async fn a_phase_removes_a_charge_and_the_next_one_bills_it_again(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let seats = seats_of(&env, starter.sub_id).await;
    set_phases(
        &env,
        starter.sub_id,
        vec![
            phase(
                day(3, 1),
                "Without seats",
                PhaseTerms {
                    components: vec![PhaseComponent {
                        lineage: Some(seats),
                        removed: true,
                        ..PhaseComponent::default()
                    }],
                    ..PhaseTerms::default()
                },
            ),
            phase(day(5, 1), "Standard", PhaseTerms::default()),
        ],
    )
    .await
    .expect("phases set");

    env.run_until(day(6, 2)).await;
    assert_eq!(
        lines_of(documents(&env, starter.sub_id).await, "Seats"),
        vec![
            "Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 1000",
            "Recurring 2024-02-01: Seats 2024-02-01..2024-03-01 1000",
            "Recurring 2024-05-01: Seats 2024-05-01..2024-06-01 1000",
            "Recurring 2024-06-01: Seats 2024-06-01..2024-07-01 1000",
        ]
    );
}

/// From March the seats are priced by tiers (8.00 each up to 10, then 6.00): the one seat bills
/// 8.00; from May they are back at 10.00. A price of another kind is refused.
/// Rules: R-191
#[rstest]
#[tokio::test]
async fn a_phase_prices_seats_by_tiers(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let seats = seats_of(&env, starter.sub_id).await;
    let tiered = |pricing: Pricing| PhaseComponent {
        lineage: Some(seats),
        price_entry: Some(monthly(pricing)),
        ..PhaseComponent::default()
    };
    let tiers = Pricing::Slot {
        model: RatingModel::Tiered {
            tiers: vec![
                TierRow {
                    first_unit: 0,
                    rate: dec!(8.00),
                    flat_fee: None,
                    flat_cap: None,
                },
                TierRow {
                    first_unit: 10,
                    rate: dec!(6.00),
                    flat_fee: None,
                    flat_cap: None,
                },
            ],
        },
        min_slots: None,
        max_slots: None,
    };
    let wrong_kind = set_phases(
        &env,
        starter.sub_id,
        vec![phase(
            day(3, 1),
            "Rate",
            PhaseTerms {
                components: vec![tiered(Pricing::Rate { rate: dec!(8.00) })],
                ..PhaseTerms::default()
            },
        )],
    )
    .await;
    assert!(wrong_kind.is_err(), "a seat charge is priced as seats");
    set_phases(
        &env,
        starter.sub_id,
        vec![
            phase(
                day(3, 1),
                "Volume",
                PhaseTerms {
                    components: vec![tiered(tiers)],
                    ..PhaseTerms::default()
                },
            ),
            phase(day(5, 1), "Standard", PhaseTerms::default()),
        ],
    )
    .await
    .expect("phases set");

    env.run_until(day(6, 2)).await;
    assert_eq!(
        lines_of(documents(&env, starter.sub_id).await, "Seats"),
        vec![
            "Recurring 2024-01-01: Seats 2024-01-01..2024-02-01 1000",
            "Recurring 2024-02-01: Seats 2024-02-01..2024-03-01 1000",
            "Recurring 2024-03-01: Seats 2024-03-01..2024-04-01 800",
            "Recurring 2024-04-01: Seats 2024-04-01..2024-05-01 800",
            "Recurring 2024-05-01: Seats 2024-05-01..2024-06-01 1000",
            "Recurring 2024-06-01: Seats 2024-06-01..2024-07-01 1000",
        ]
    );
}

fn sso(add_on_id: AddOnId, free: bool) -> PhaseAddOn {
    PhaseAddOn {
        add_on_id,
        quantity: 1,
        price: None,
        price_entry: None,
        fee: None,
        list_rate: None,
        free,
        removed: false,
        name: None,
    }
}

/// SSO is free in February and March, at its catalog price (15.00) in April, and gone from May.
/// Rules: R-190
#[rstest]
#[tokio::test]
async fn a_phase_adds_an_add_on_free_then_the_next_at_its_price(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let sso_id = super::amendment::create_rate_addon(&env, "SSO", 1500).await;
    set_phases(
        &env,
        starter.sub_id,
        vec![
            phase(
                day(2, 1),
                "Pilot",
                PhaseTerms {
                    add_ons: vec![sso(sso_id, true)],
                    ..PhaseTerms::default()
                },
            ),
            phase(
                day(4, 1),
                "Paid",
                PhaseTerms {
                    add_ons: vec![sso(sso_id, false)],
                    ..PhaseTerms::default()
                },
            ),
            phase(day(5, 1), "Without SSO", PhaseTerms::default()),
        ],
    )
    .await
    .expect("phases set");

    env.run_until(day(6, 2)).await;
    assert_eq!(
        lines_of(documents(&env, starter.sub_id).await, "SSO"),
        vec!["Recurring 2024-04-01: SSO 2024-04-01..2024-05-01 1500"]
    );
}

fn twenty_percent_off() -> PhasePromotion {
    PhasePromotion {
        definition: GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Percentage(dec!(20)),
            fixed_amounts: Default::default(),
            add_on_ids: Vec::new(),
        }),
        months: None,
    }
}

/// The phase from March gives 20 % off its invoices (39.00 → 7.80 off) until the phase from May.
/// Set again without it before March, it gives nothing.
/// Rules: R-192
#[rstest]
#[tokio::test]
async fn a_phase_promotion_discounts_its_window(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let ramp = |promotions: Vec<PhasePromotion>| {
        vec![
            phase(
                day(3, 1),
                "Launch",
                PhaseTerms {
                    promotions,
                    ..PhaseTerms::default()
                },
            ),
            phase(day(5, 1), "Standard", PhaseTerms::default()),
        ]
    };
    set_phases(&env, starter.sub_id, ramp(vec![twenty_percent_off()]))
        .await
        .expect("phases set");
    let other = starter_from_jan_1(&env).await;
    set_phases(&env, other.sub_id, ramp(vec![twenty_percent_off()]))
        .await
        .expect("phases set");
    set_phases(&env, other.sub_id, ramp(Vec::new()))
        .await
        .expect("set again without it");

    env.run_until(day(6, 2)).await;
    let mut invoices = env.get_invoices(starter.sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|invoice| (invoice.billing_period_start, invoice.discount))
            .collect::<Vec<_>>(),
        vec![
            (day(1, 1), 0),
            (day(2, 1), 0),
            (day(3, 1), 780),
            (day(4, 1), 780),
            (day(5, 1), 0),
            (day(6, 1), 0),
        ]
    );

    assert!(
        env.get_invoices(other.sub_id)
            .await
            .iter()
            .all(|invoice| invoice.discount == 0)
    );
}

/// A creation's own phases replace the plan's template: 25.00 for three months, then 29.00.
/// Rules: R-193
#[rstest]
#[tokio::test]
async fn a_creation_phases_replace_the_template(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let platform = |price: Decimal| PhaseComponent {
        plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
        price: Some(price),
        ..PhaseComponent::default()
    };
    let template = |intro: Decimal| {
        vec![
            PlanPhaseTemplate {
                offset_months: 0,
                label: Some("Intro".into()),
                terms: PhaseTerms {
                    components: vec![platform(intro)],
                    ..PhaseTerms::default()
                },
            },
            PlanPhaseTemplate {
                offset_months: 3,
                label: Some("List".into()),
                terms: PhaseTerms {
                    components: vec![platform(dec!(29.00))],
                    ..PhaseTerms::default()
                },
            },
        ]
    };
    env.services()
        .set_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID, template(dec!(19.00)))
        .await
        .expect("the plan's template");
    let mut request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    request.phases = Some(template(dec!(25.00)));
    let sub_id = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect("created")
        .id;

    env.run_until(day(4, 2)).await;
    assert_eq!(
        lines_of(documents(&env, sub_id).await, "Platform Fee"),
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2500",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 2500",
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 2500",
            "Recurring 2024-04-01: Platform Fee 2024-04-01..2024-05-01 2900",
        ]
    );
}

/// Starter created at 19.00 with at least 3 seats for three months, then 29.00 with one: its
/// timeline lists both phases as asked, the first from the billing start with its label, its price
/// and its floor, though its rows already bill them; January to March bill 1900 + 3 × 1000 and
/// April 2900 + 3 × 1000, as with the first phase held in the rows alone, and the opening invoice
/// is never credited.
/// Rules: R-193
#[rstest]
#[tokio::test]
async fn a_creation_s_first_phase_is_listed_whole(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let mut request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    request.phases = Some(launch_then_list());
    let sub_id = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect("created")
        .id;

    assert_launch_then_list(&env, sub_id, day(1, 1), day(4, 1)).await;
    env.run_until(day(4, 2)).await;
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|invoice| (invoice.billing_period_start, invoice.subtotal))
            .collect::<Vec<_>>(),
        vec![
            (day(1, 1), 4900),
            (day(2, 1), 4900),
            (day(3, 1), 4900),
            (day(4, 1), 5900),
        ]
    );
    assert!(
        !documents(&env, sub_id)
            .await
            .iter()
            .any(|line| line.starts_with("note:")),
        "the opening invoice stands"
    );
}

/// The same phases as Starter's template: a subscription created on it lists both.
/// Rules: R-154, R-193
#[rstest]
#[tokio::test]
async fn a_template_s_first_phase_is_listed_whole(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    env.services()
        .set_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID, launch_then_list())
        .await
        .expect("the plan's template");
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    assert_launch_then_list(&env, sub_id, day(1, 1), day(4, 1)).await;
}

/// The same template under a 14-day trial: "Launch" starts at the trial's end, the billing start.
/// Rules: R-193
#[rstest]
#[tokio::test]
async fn a_first_phase_starts_at_the_trial_s_end(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    env.services()
        .set_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID, launch_then_list())
        .await
        .expect("the plan's template");
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .trial_days(14)
        .create(env.services())
        .await;
    assert_launch_then_list(&env, sub_id, day(1, 15), day(4, 15)).await;
}

/// "Launch": the platform fee at 19.00 and at least 3 seats; "List" from month 3: 29.00, 1 seat.
fn launch_then_list() -> Vec<PlanPhaseTemplate> {
    use meteroid_domain::scheduled_events::PhaseSeats;
    let terms = |price: Decimal, slots: u32| PhaseTerms {
        components: vec![PhaseComponent {
            plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
            price: Some(price),
            ..PhaseComponent::default()
        }],
        min_seats: vec![PhaseSeats {
            quantity_id: QUANTITY_SEATS_ID,
            code: String::new(),
            slots,
        }],
        ..PhaseTerms::default()
    };
    vec![
        PlanPhaseTemplate {
            offset_months: 0,
            label: Some("Launch".into()),
            terms: terms(dec!(19.00), 3),
        },
        PlanPhaseTemplate {
            offset_months: 3,
            label: Some("List".into()),
            terms: terms(dec!(29.00), 1),
        },
    ]
}

async fn assert_launch_then_list(
    env: &TestEnv,
    sub_id: SubscriptionId,
    start: chrono::NaiveDate,
    list_from: chrono::NaiveDate,
) {
    let phases = env
        .services()
        .list_subscription_phases(TENANT_ID, sub_id)
        .await
        .expect("phases");
    assert_eq!(
        phases
            .iter()
            .map(|phase| (phase.label.clone(), phase.start_date, phase.end_date))
            .collect::<Vec<_>>(),
        vec![
            (Some("Launch".to_string()), start, Some(list_from)),
            (Some("List".to_string()), list_from, None),
        ]
    );
    let launch = &phases[0].terms;
    assert!(
        launch
            .components
            .iter()
            .any(|component| component.price == Some(dec!(19.00))),
        "{launch:?}"
    );
    assert_eq!(
        launch
            .min_seats
            .iter()
            .map(|floor| floor.slots)
            .collect::<Vec<_>>(),
        vec![3]
    );
}

/// A template at 19.00 for three months, then a phase leaving the platform fee as sold: that
/// phase bills it at its list price again, 29.00, and reads back as a share of 1 of it; the intro,
/// priced into the subscription's own rows, bills January in full.
/// Rules: R-154, R-193
#[rstest]
#[tokio::test]
async fn a_template_returns_to_the_list_price(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    env.services()
        .set_plan_version_phases(
            TENANT_ID,
            PLAN_VERSION_STARTER_ID,
            vec![
                PlanPhaseTemplate {
                    offset_months: 0,
                    label: Some("Intro".into()),
                    terms: PhaseTerms {
                        components: vec![PhaseComponent {
                            plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
                            price: Some(dec!(19.00)),
                            ..PhaseComponent::default()
                        }],
                        ..PhaseTerms::default()
                    },
                },
                PlanPhaseTemplate {
                    offset_months: 3,
                    label: Some("List price".into()),
                    terms: PhaseTerms::default(),
                },
            ],
        )
        .await
        .expect("a template returning to the list price");
    let stored = env
        .services()
        .list_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID)
        .await
        .expect("the template");
    assert_eq!(
        stored[1]
            .terms
            .components
            .iter()
            .map(|c| (c.plan_component, c.list_rate))
            .collect::<Vec<_>>(),
        vec![(Some(COMP_STARTER_PLATFORM_FEE_ID), Some(Decimal::ONE))]
    );
    let sub_id = env
        .services()
        .insert_subscription(
            Actor::System,
            subscription()
                .plan_version(PLAN_VERSION_STARTER_ID)
                .start_date(day(1, 1))
                .on_start()
                .no_trial()
                .request(),
            TENANT_ID,
        )
        .await
        .expect("created")
        .id;
    assert_eq!(
        env.services()
            .list_subscription_phases(TENANT_ID, sub_id)
            .await
            .expect("phases")
            .iter()
            .map(|phase| (phase.start_date, phase.label.clone()))
            .collect::<Vec<_>>(),
        vec![
            (day(1, 1), Some("Intro".to_owned())),
            (day(4, 1), Some("List price".to_owned()))
        ],
        "the intro prices the subscription's own rows and is listed from its start"
    );

    env.run_until(day(4, 2)).await;
    assert_eq!(
        lines_of(documents(&env, sub_id).await, "Platform Fee"),
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 1900",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 1900",
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 1900",
            "Recurring 2024-04-01: Platform Fee 2024-04-01..2024-05-01 2900",
        ]
    );
}

/// A template whose first phase adds SSO free starts the subscription with it; the phase at
/// three months restates it at its price.
/// Rules: R-193, R-190
#[rstest]
#[tokio::test]
async fn a_template_starts_with_an_add_on_its_next_phase_prices(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let sso_id = super::amendment::create_rate_addon(&env, "SSO", 1500).await;
    let request = |phases| {
        let mut request = subscription()
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(day(1, 1))
            .on_start()
            .no_trial()
            .request();
        request.phases = Some(phases);
        request
    };
    let sub_id = env
        .services()
        .insert_subscription(
            Actor::System,
            request(vec![
                PlanPhaseTemplate {
                    offset_months: 0,
                    label: Some("Pilot".into()),
                    terms: PhaseTerms {
                        add_ons: vec![sso(sso_id, true)],
                        ..PhaseTerms::default()
                    },
                },
                PlanPhaseTemplate {
                    offset_months: 3,
                    label: Some("Paid".into()),
                    terms: PhaseTerms {
                        add_ons: vec![sso(sso_id, false)],
                        ..PhaseTerms::default()
                    },
                },
            ]),
            TENANT_ID,
        )
        .await
        .expect("created")
        .id;

    env.run_until(day(5, 2)).await;
    assert_eq!(
        lines_of(documents(&env, sub_id).await, "SSO"),
        vec![
            "Recurring 2024-04-01: SSO 2024-04-01..2024-05-01 1500",
            "Recurring 2024-05-01: SSO 2024-05-01..2024-06-01 1500",
        ]
    );
}

/// A phase adds Premium support at 80.00 for a product it names: the product is made when the
/// phase is set, and its id is what the phase keeps.
/// Rules: R-190
#[rstest]
#[tokio::test]
async fn a_phase_adds_a_charge_for_a_product_it_names(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let premium = PhaseComponent {
        product: Some(PhaseProduct {
            product_id: None,
            fee_structure: FeeStructure::Rate {},
            new_product_name: Some("Premium support".to_string()),
        }),
        price_entry: Some(monthly(Pricing::Rate { rate: dec!(80.00) })),
        name: Some("Premium support".to_string()),
        ..PhaseComponent::default()
    };
    let phases = set_phases(
        &env,
        starter.sub_id,
        vec![
            phase(
                day(2, 1),
                "Premium",
                PhaseTerms {
                    components: vec![premium],
                    ..PhaseTerms::default()
                },
            ),
            phase(day(4, 1), "Standard", PhaseTerms::default()),
        ],
    )
    .await
    .expect("phases set");
    let product = phases[0].terms.components[0]
        .product
        .as_ref()
        .expect("the added charge");
    assert!(product.product_id.is_some());
    assert_eq!(product.new_product_name, None);

    env.run_until(day(5, 2)).await;
    assert_eq!(
        lines_of(documents(&env, starter.sub_id).await, "Premium support"),
        vec![
            "Recurring 2024-02-01: Premium support 2024-02-01..2024-03-01 8000",
            "Recurring 2024-03-01: Premium support 2024-03-01..2024-04-01 8000",
        ]
    );
}

/// Starter at 19.00 for three months, then 29.00, valued for six months from January 1 with
/// nothing stored: the intro bills 87.00 (3 × 29.00 with the seat), the whole 204.00.
/// Rules: R-193
#[rstest]
#[tokio::test]
async fn a_schedule_is_valued_phase_by_phase_without_storing_it(#[future] test_env: TestEnv) {
    use meteroid_store::services::schedule_value::ScheduleAsk;
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let platform = |price: Decimal| PhaseComponent {
        plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
        price: Some(price),
        ..PhaseComponent::default()
    };
    let template = |offset_months, price| PlanPhaseTemplate {
        offset_months,
        label: None,
        terms: PhaseTerms {
            components: vec![platform(price)],
            ..PhaseTerms::default()
        },
    };
    async fn stored(env: &TestEnv) -> (i64, i64) {
        use diesel::{ExpressionMethods, QueryDsl};
        use diesel_models::run::RunQueryDsl;
        use diesel_models::schema::{customer, subscription};
        let mut conn = env.conn().await;
        let subscriptions = subscription::table
            .filter(subscription::tenant_id.eq(TENANT_ID))
            .count()
            .get_result::<i64>(&mut conn)
            .await
            .expect("subscriptions");
        let customers = customer::table
            .filter(customer::tenant_id.eq(TENANT_ID))
            .count()
            .get_result::<i64>(&mut conn)
            .await
            .expect("customers");
        (subscriptions, customers)
    }
    let before = stored(&env).await;
    let valued = env
        .services()
        .value_schedule(
            TENANT_ID,
            ScheduleAsk {
                plan_version_id: PLAN_VERSION_STARTER_ID,
                phases: vec![template(0, dec!(19.00)), template(3, dec!(29.00))],
                currency: None,
                option: None,
                customer_id: None,
                start_date: Some(day(1, 1)),
                months: Some(6),
                billing_day_anchor: None,
                quote_id: None,
            },
        )
        .await
        .expect("a schedule valued");
    assert_eq!(valued.phase_starts, vec![day(1, 1), day(4, 1)]);
    assert_eq!(valued.value.phases, vec![Some(dec!(87.00)), None]);
    assert_eq!(valued.value.total, dec!(204.00));
    assert_eq!(stored(&env).await, before, "nothing is stored");
}

/// A phase's promotion reads as one of the subscription's grants, naming its phase; its offer's
/// code is the phase offer's own, never the phase's name, and `offer.applied` says it came from a
/// phase.
/// Rules: R-192
#[rstest]
#[tokio::test]
async fn a_phase_promotion_reads_as_a_grant_of_its_phase(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let phases = set_phases(
        &env,
        starter.sub_id,
        vec![phase(
            day(3, 1),
            "Launch",
            PhaseTerms {
                promotions: vec![twenty_percent_off()],
                ..PhaseTerms::default()
            },
        )],
    )
    .await
    .expect("phases set");
    let grants = env
        .services()
        .subscription_grants(TENANT_ID, starter.sub_id)
        .await
        .expect("grants");
    assert_eq!(
        grants
            .iter()
            .map(|grant| (grant.application.phase_id, grant.from))
            .collect::<Vec<_>>(),
        vec![(Some(phases[0].id), day(3, 1))]
    );
    let offer_id = grants[0].application.offer_id;
    let offer = env
        .services()
        .find_offer(TENANT_ID, offer_id)
        .await
        .expect("the phase's offer");
    assert_eq!(offer.code, format!("phase-{}", offer_id.as_uuid().simple()));
    let sources: Vec<String> = webhook_events(&env)
        .await
        .into_iter()
        .filter_map(|event| match event {
            OutboxEvent::OfferApplied(applied) if applied.subscription_id == starter.sub_id => {
                Some(applied.source)
            }
            _ => None,
        })
        .collect();
    assert_eq!(sources, vec!["PHASE".to_owned()]);
}

async fn webhook_events(env: &TestEnv) -> Vec<OutboxEvent> {
    use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
    use meteroid_domain::pgmq::PgmqQueue;
    use meteroid_store::repositories::pgmq::PgmqInterface;
    env.store()
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(1000),
            MessageReadVtSec(0),
        )
        .await
        .expect("webhook queue")
        .into_iter()
        .filter_map(|message| message.message)
        .filter_map(|message| serde_json::from_value(message.0).ok())
        .collect()
}

/// Seats priced by tiers from February (8.00 each), then a term renewing in March with 10 %
/// uplift: the renewal scales every amount of the tiered price, 8.80 a seat, and the platform fee
/// to 31.90.
/// Rules: R-152, R-191
#[rstest]
#[tokio::test]
async fn an_uplift_scales_a_tiered_price(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let seats = seats_of(&env, starter.sub_id).await;
    set_phases(
        &env,
        starter.sub_id,
        vec![phase(
            day(2, 1),
            "Tiered",
            PhaseTerms {
                components: vec![PhaseComponent {
                    lineage: Some(seats),
                    price_entry: Some(monthly(Pricing::Slot {
                        model: RatingModel::Tiered {
                            tiers: vec![TierRow {
                                first_unit: 0,
                                rate: dec!(8.00),
                                flat_fee: None,
                                flat_cap: None,
                            }],
                        },
                        min_slots: None,
                        max_slots: None,
                    })),
                    ..PhaseComponent::default()
                }],
                ..PhaseTerms::default()
            },
        )],
    )
    .await
    .expect("tiered seats from February");
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            starter.sub_id,
            meteroid_domain::subscription_phases::SubscriptionTermInput {
                term_end: day(3, 1),
                auto_renew: true,
                renewal_months: 2,
                uplift_percent: Some(dec!(10)),
                notice_days: 0,
                cancellation: None,
            },
        )
        .await
        .expect("renewing in March with uplift");

    env.run_until(day(4, 2)).await;
    let lines = documents(&env, starter.sub_id).await;
    assert_eq!(
        lines_of(lines.clone(), "Seats")[1..],
        [
            "Recurring 2024-02-01: Seats 2024-02-01..2024-03-01 800",
            "Recurring 2024-03-01: Seats 2024-03-01..2024-04-01 880",
            "Recurring 2024-04-01: Seats 2024-04-01..2024-05-01 880",
        ]
    );
    assert_eq!(
        lines_of(lines, "Platform Fee")[2..],
        [
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 3190",
            "Recurring 2024-04-01: Platform Fee 2024-04-01..2024-05-01 3190",
        ]
    );
}

/// Starter at 19.00 with its seat, 29.00 a month: valued for 84 months it bills 2,436.00, and
/// started five months ago for six months, 174.00, its past months included.
/// Rules: R-165, R-184
#[rstest]
#[tokio::test]
async fn a_schedule_is_valued_over_its_whole_window(#[future] test_env: TestEnv) {
    use meteroid_store::services::schedule_value::ScheduleAsk;
    let env = test_env.await;
    let ask = |start, months| ScheduleAsk {
        plan_version_id: PLAN_VERSION_STARTER_ID,
        phases: vec![PlanPhaseTemplate {
            offset_months: 0,
            label: None,
            terms: PhaseTerms {
                components: vec![PhaseComponent {
                    plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
                    price: Some(dec!(19.00)),
                    ..PhaseComponent::default()
                }],
                ..PhaseTerms::default()
            },
        }],
        currency: None,
        option: None,
        customer_id: None,
        start_date: Some(start),
        months: Some(months),
        billing_day_anchor: None,
        quote_id: None,
    };

    env.set_now(at(1, 1, 12));
    let long = env
        .services()
        .value_schedule(TENANT_ID, ask(day(1, 1), 84))
        .await
        .expect("84 months valued");
    assert_eq!(long.value.total, dec!(2436.00));
    assert_eq!(long.value.years.len(), 7);
    assert!(long.value.years.iter().all(|year| *year == dec!(348.00)));

    env.set_now(at(6, 1, 12));
    let past = env
        .services()
        .value_schedule(TENANT_ID, ask(day(1, 1), 6))
        .await
        .expect("a past start valued");
    assert_eq!(past.value.total, dec!(174.00));
    assert_eq!(
        past.invoices.first().map(|invoice| invoice.on),
        Some(day(1, 1))
    );
}

/// A phase switching plan bills the new plan's charges, at most repriced: leaving one out or adding
/// one is refused when a template or a creation's phases are set, as a subscription's phase is,
/// not once the subscription is created.
/// Rules: R-150, R-190
#[rstest]
#[tokio::test]
async fn a_switching_phase_neither_leaves_out_nor_adds_a_charge(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let switching = |component: PhaseComponent| {
        vec![PlanPhaseTemplate {
            offset_months: 1,
            label: None,
            terms: PhaseTerms {
                plan: Some(PhasePlan {
                    plan_version_id: PLAN_VERSION_PRO_ID,
                    option: None,
                    component_params: vec![],
                    name: None,
                }),
                components: vec![component],
                ..PhaseTerms::default()
            },
        }]
    };
    let left_out = PhaseComponent {
        plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
        removed: true,
        ..PhaseComponent::default()
    };
    let error = env
        .services()
        .set_plan_version_phases(TENANT_ID, PLAN_VERSION_STARTER_ID, switching(left_out))
        .await
        .expect_err("a switch leaving a charge out");
    assert!(format!("{error:?}").contains("switching plan"), "{error:?}");

    let mut request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    request.phases = Some(switching(support()));
    let error = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect_err("a switch adding a charge");
    assert!(format!("{error:?}").contains("switching plan"), "{error:?}");
}

/// A creation's phase naming a fee sold at the start that the creation does not sell is refused,
/// not dropped: the subscription would bill otherwise than asked.
/// Rules: R-190
#[rstest]
#[tokio::test]
async fn a_creation_phase_prices_only_a_fee_it_sells(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let mut request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    request.phases = Some(vec![PlanPhaseTemplate {
        offset_months: 1,
        label: None,
        terms: PhaseTerms {
            components: vec![PhaseComponent {
                start_fee: Some("Onboarding".to_string()),
                price: Some(dec!(10)),
                ..PhaseComponent::default()
            }],
            ..PhaseTerms::default()
        },
    }]);
    let error = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect_err("a fee the creation does not sell");
    assert!(format!("{error:?}").contains("Onboarding"), "{error:?}");
}
