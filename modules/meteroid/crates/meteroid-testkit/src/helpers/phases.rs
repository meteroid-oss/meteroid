//! Plan phases: dates in 2025, a starter subscription and the ramps the phase tests share.

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{SubscriptionId, SubscriptionPriceComponentId};
use meteroid_domain::scheduled_events::PhaseSeats;
use meteroid_domain::subscription_amendment::{
    AddOnChanges, ComponentChanges, SubscriptionAmendment,
};
use meteroid_domain::subscription_changes::PlanChangeMode;
use meteroid_domain::subscription_components::SubscriptionFee;
use meteroid_domain::subscription_phases::{PhaseComponent, PhaseTerms, SubscriptionPhaseInput};
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

pub fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, m, d).unwrap()
}

pub fn at(m: u32, d: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, m, d, h, 0, 0).unwrap()
}

/// Every invoice line of the subscription, in order.
pub async fn documents(env: &TestEnv, sub_id: SubscriptionId) -> Vec<String> {
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| (invoice.billing_period_start, invoice.created_at));
    let mut documents = Vec::new();
    for invoice in invoices {
        let mut lines: Vec<String> = invoice
            .line_items
            .iter()
            .map(|line| {
                format!(
                    "{:?} {}: {} {}..{} {}",
                    invoice.invoice_type,
                    invoice.billing_period_start,
                    line.name,
                    line.start_date,
                    line.end_date,
                    line.amount_subtotal
                )
            })
            .collect();
        lines.sort();
        documents.extend(lines);
        for note in env
            .store()
            .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
            .await
            .expect("credit notes")
        {
            documents.extend(note.line_items.iter().map(|line| {
                format!(
                    "note: {} {}..{} {}",
                    line.name, line.start_date, line.end_date, line.amount_subtotal
                )
            }));
        }
    }
    documents
}

pub struct Starter {
    pub sub_id: SubscriptionId,
    pub platform: SubscriptionPriceComponentId,
    pub seats_quantity: common_domain::ids::ManagedQuantityId,
}

pub async fn starter_from_jan_1(env: &TestEnv) -> Starter {
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let components = env.get_subscription_components(sub_id).await;
    let named = |name: &str| {
        components
            .iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("a component named {name}"))
    };
    let seats = named("Seats");
    let seats_quantity = seats_quantity_of(env, seats).await;
    Starter {
        sub_id,
        platform: named("Platform Fee").id,
        seats_quantity,
    }
}

pub fn platform_at(starter: &Starter, price: Decimal) -> PhaseComponent {
    PhaseComponent {
        lineage: Some(starter.platform),
        price: Some(price),
        ..Default::default()
    }
}

pub fn phase(start: NaiveDate, label: &str, terms: PhaseTerms) -> SubscriptionPhaseInput {
    SubscriptionPhaseInput {
        start_date: start,
        label: Some(label.to_owned()),
        terms,
    }
}

/// Year 2 (here March) +10 % on the platform fee; Year 3 (May) +10 % again and at least 3 seats.
pub fn ramp(starter: &Starter) -> Vec<SubscriptionPhaseInput> {
    vec![
        phase(
            day(3, 1),
            "Year 2",
            PhaseTerms {
                components: vec![platform_at(starter, dec!(31.90))],
                ..PhaseTerms::default()
            },
        ),
        phase(
            day(5, 1),
            "Year 3",
            PhaseTerms {
                components: vec![platform_at(starter, dec!(35.09))],
                min_seats: vec![PhaseSeats {
                    quantity_id: starter.seats_quantity,
                    code: String::new(),
                    slots: 3,
                }],
                ..PhaseTerms::default()
            },
        ),
    ]
}

pub async fn set_phases(
    env: &TestEnv,
    sub_id: SubscriptionId,
    phases: Vec<SubscriptionPhaseInput>,
) -> meteroid_domain::StoreResult<Vec<meteroid_domain::subscription_phases::SubscriptionPhase>> {
    meteroid_seeder::schedules::write_subscription_phases(
        env.services(),
        Actor::System,
        TENANT_ID,
        sub_id,
        phases,
    )
    .await
}

/// An annual plan seeded beside Starter: one Platform Fee of 290.00 a year on Starter's product.
pub async fn seed_annual_platform(
    env: &TestEnv,
) -> (
    common_domain::ids::PlanVersionId,
    common_domain::ids::PriceComponentId,
) {
    use common_domain::ids::{PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_async::AsyncConnection;
    use uuid::uuid;
    let plan_id = PlanId::from(uuid!("019500b0-0001-7000-8000-000000000001"));
    let version_id = PlanVersionId::from(uuid!("019500b0-0002-7000-8000-000000000001"));
    let component_id = PriceComponentId::from(uuid!("019500b0-0003-7000-8000-000000000001"));
    let price_id = PriceId::from(uuid!("019500b0-0004-7000-8000-000000000001"));
    let mut conn = env.conn().await;
    conn.transaction(async |tx| {
        use diesel_models::errors::DatabaseErrorContainer;
        use diesel_models::plan_versions::PlanVersionRowNew;
        use diesel_models::plans::{PlanRowNew, PlanRowPatch};
        PlanRowNew {
            id: plan_id,
            name: "Annual".to_string(),
            description: None,
            tenant_id: TENANT_ID,
            product_family_id: PRODUCT_FAMILY_ID,
            plan_type: diesel_models::enums::PlanTypeEnum::Standard,
            status: diesel_models::enums::PlanStatusEnum::Active,
        }
        .insert(tx)
        .await?;
        PlanVersionRowNew {
            id: version_id,
            is_draft_version: false,
            plan_id,
            version: 1,
            tenant_id: TENANT_ID,
            period_start_day: None,
            net_terms: 0,
            currency: "EUR".to_string(),
            billing_cycles: None,
            uses_product_pricing: true,
            tax_inclusive: false,
            credit_exhausted_rule: None,
            credit_exhausted_caps: serde_json::json!({}),
        }
        .insert(tx)
        .await?;
        PlanRowPatch {
            id: plan_id,
            tenant_id: TENANT_ID,
            name: None,
            description: None,
            active_version_id: Some(Some(version_id)),
            draft_version_id: None,
            self_service_rank: None,
            issues_license: None,
        }
        .update(tx)
        .await?;
        crate::data::plans::PlanSeed::seed_components(
            tx,
            version_id,
            &[crate::data::plans::SeedComp::rate(
                component_id,
                "Platform Fee",
                PRODUCT_PLATFORM_FEE_ID,
                price_id,
                diesel_models::enums::BillingPeriodEnum::Annual,
                Decimal::new(29000, 2),
            )],
            "EUR",
        )
        .await?;
        Ok::<(), DatabaseErrorContainer>(())
    })
    .await
    .expect("annual plan seeded");
    (version_id, component_id)
}

pub fn edit_price(
    component: SubscriptionPriceComponentId,
    cents: i64,
    slot: bool,
) -> SubscriptionAmendment {
    use meteroid_domain::enums::BillingPeriodEnum;
    use meteroid_domain::price_components::{PriceEntry, PriceInput};
    use meteroid_domain::prices::Pricing;
    use meteroid_domain::subscription_amendment::EditComponent;
    let rate = Decimal::new(cents, 2);
    SubscriptionAmendment {
        apply_mode: PlanChangeMode::Immediate,
        component_changes: ComponentChanges {
            edited: vec![EditComponent {
                subscription_component_id: component,
                name: None,
                price_entry: PriceEntry::New(PriceInput {
                    cadence: BillingPeriodEnum::Monthly,
                    currency: "EUR".to_string(),
                    pricing: if slot {
                        Pricing::Slot {
                            model: meteroid_domain::price_components::RatingModel::PerUnit { rate },
                            min_slots: None,
                            max_slots: None,
                        }
                    } else {
                        Pricing::Rate { rate }
                    },
                    credit_unit: None,
                }),
            }],
            added: vec![],
            removed: vec![],
        },
        add_on_changes: AddOnChanges::default(),
    }
}

pub fn switch_to(
    plan_version_id: common_domain::ids::PlanVersionId,
    prices: Vec<(common_domain::ids::PriceComponentId, Decimal)>,
) -> PhaseTerms {
    PhaseTerms {
        components: prices
            .into_iter()
            .map(|(plan_component, price)| PhaseComponent {
                lineage: None,
                plan_component: Some(plan_component),
                price: Some(price),
                name: None,
                ..Default::default()
            })
            .collect(),
        plan: Some(meteroid_domain::subscription_phases::PhasePlan {
            plan_version_id,
            option: None,
            component_params: vec![],
            name: None,
        }),
        ..PhaseTerms::default()
    }
}

/// The managed quantity a seat row counts: its fee's, else the one coded as its unit.
pub async fn seats_quantity_of(
    env: &TestEnv,
    seats: &diesel_models::subscription_components::SubscriptionComponentRow,
) -> common_domain::ids::ManagedQuantityId {
    let fee = env
        .store()
        .get_subscription_details(TENANT_ID, seats.subscription_id)
        .await
        .expect("details")
        .price_components
        .into_iter()
        .find(|component| component.id == seats.id)
        .expect("the seats in force")
        .fee;
    match fee {
        SubscriptionFee::Slot {
            quantity_id: Some(id),
            ..
        } => id,
        SubscriptionFee::Slot { unit, .. } => {
            diesel_models::managed_quantities::ManagedQuantityRow::find_by_code(
                &mut env.conn().await,
                TENANT_ID,
                &unit,
            )
            .await
            .expect("quantity")
            .expect("the seats' quantity")
            .id
        }
        other => panic!("seats are a slot fee, got {other:?}"),
    }
}
