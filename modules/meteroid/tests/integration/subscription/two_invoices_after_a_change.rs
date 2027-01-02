//! Each change, then the first and the second invoice after it, line by line: a change prorates
//! once, then each renewal bills its new terms whole.
//!
//! Starter is 29.00 + 10.00 a seat, Pro 99.00 + 25.00 a seat, monthly in advance from Jan 1 2024;
//! each change is made on Jan 16 (16 of January's 31 days left) and lived through to Apr 2.
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{PlanVersionId, SubscriptionId};
use diesel_models::enums::SubscriptionStatusEnum;
use meteroid_domain::SlotUpgradeBillingMode;
use meteroid_domain::subscription_add_ons::{
    CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
};
use meteroid_domain::subscription_amendment::{
    AddOnChanges, ComponentChanges, SubscriptionAmendment,
};
use meteroid_domain::subscription_changes::PlanChangeMode;
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;

use rstest::rstest;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env_with_seed};
use crate::meteroid_it::container::SeedLevel;
use common_domain::timezone::UtcDay;

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, m, d).unwrap()
}

fn at(m: u32, d: u32, h: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, m, d, h, 0, 0).unwrap()
}

#[derive(Debug, Clone, Copy)]
enum Change {
    UpgradeNow,
    DowngradeAtRenewal,
    SeatsUpThenDown,
    AddOnAddedThenRemoved,
    CancelAtPeriodEnd,
}

/// Every invoice line and credit note line, as `<type> <period start>: <line> <from>..<to> <amount>`.
async fn documents(env: &TestEnv, sub_id: SubscriptionId) -> Vec<String> {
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
            let mut lines: Vec<String> = note
                .line_items
                .iter()
                .map(|line| {
                    format!(
                        "note: {} {}..{} {}",
                        line.name, line.start_date, line.end_date, line.amount_subtotal
                    )
                })
                .collect();
            lines.sort();
            documents.extend(lines);
        }
    }
    documents
}

fn plan_of(change: Change) -> PlanVersionId {
    match change {
        Change::DowngradeAtRenewal => PLAN_VERSION_PRO_ID,
        _ => PLAN_VERSION_STARTER_ID,
    }
}

async fn make(env: &TestEnv, sub_id: SubscriptionId, change: Change) {
    match change {
        Change::UpgradeNow => {
            env.services()
                .apply_plan_change_immediate_at(
                    Actor::System,
                    sub_id,
                    TENANT_ID,
                    PLAN_VERSION_PRO_ID,
                    vec![],
                    day(1, 16),
                )
                .await
                .expect("upgrade");
        }
        Change::DowngradeAtRenewal => {
            env.services()
                .schedule_plan_change(
                    Actor::System,
                    sub_id,
                    TENANT_ID,
                    PLAN_VERSION_STARTER_ID,
                    vec![],
                )
                .await
                .expect("downgrade");
        }
        Change::SeatsUpThenDown => {
            seats(env, sub_id, 2, day(1, 16)).await;
        }
        Change::AddOnAddedThenRemoved => {
            let add_on_id = super::amendment::create_rate_addon(env, "Premium Support", 2000).await;
            amend(
                env,
                sub_id,
                AddOnChanges {
                    added: vec![CreateSubscriptionAddOn {
                        add_on_id,
                        customization: SubscriptionAddOnCustomization::None,
                        quantity: 1,
                    }],
                    edited: vec![],
                    removed: vec![],
                },
                day(1, 16),
            )
            .await;
        }
        Change::CancelAtPeriodEnd => {
            env.services()
                .cancel_subscription(
                    Actor::System,
                    sub_id,
                    TENANT_ID,
                    None,
                    CancellationEffectiveAt::EndOfBillingPeriod,
                )
                .await
                .expect("cancel");
        }
    }
}

/// The second half of a change made of two: on Feb 16, inside February's 29 days.
async fn undo(env: &TestEnv, sub_id: SubscriptionId, change: Change) {
    match change {
        Change::SeatsUpThenDown => seats(env, sub_id, -2, day(2, 16)).await,
        Change::AddOnAddedThenRemoved => {
            let held = diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_by_subscription_id_active(
                &mut env.conn().await,
                &TENANT_ID,
                &sub_id,
                None,
            )
            .await
            .expect("active add-ons");
            amend(
                env,
                sub_id,
                AddOnChanges {
                    added: vec![],
                    edited: vec![],
                    removed: vec![held[0].id],
                },
                day(2, 16),
            )
            .await;
        }
        _ => {}
    }
}

async fn seats(env: &TestEnv, sub_id: SubscriptionId, delta: i32, on: NaiveDate) {
    env.services()
        .update_subscription_slots_for_test(
            TENANT_ID,
            sub_id,
            COMP_STARTER_SEATS_ID,
            delta,
            SlotUpgradeBillingMode::Optimistic,
            Some(on.utc_and_time(NaiveTime::MIN)),
        )
        .await
        .expect("seats");
}

async fn amend(env: &TestEnv, sub_id: SubscriptionId, add_on_changes: AddOnChanges, on: NaiveDate) {
    env.services()
        .apply_amendment_immediate_at(
            Actor::System,
            sub_id,
            TENANT_ID,
            SubscriptionAmendment {
                apply_mode: PlanChangeMode::Immediate,
                component_changes: ComponentChanges::default(),
                add_on_changes,
            },
            on,
        )
        .await
        .expect("amendment");
}

async fn lived_through(change: Change) -> (TestEnv, SubscriptionId) {
    let env = test_env_with_seed(SeedLevel::PLANS).await;
    env.set_now(at(1, 1, 1));
    let sub_id = subscription()
        .plan_version(plan_of(change))
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.run_until(day(1, 16)).await;
    make(&env, sub_id, change).await;
    env.run_until(day(2, 16)).await;
    undo(&env, sub_id, change).await;
    env.run_until(day(4, 2)).await;
    (env, sub_id)
}

fn starter(m: u32) -> Vec<String> {
    let (from, to) = (day(m, 1), day(m + 1, 1));
    vec![
        format!("Recurring {from}: Platform Fee {from}..{to} 2900"),
        format!("Recurring {from}: Seats {from}..{to} 1000"),
    ]
}

fn pro(m: u32) -> Vec<String> {
    let (from, to) = (day(m, 1), day(m + 1, 1));
    vec![
        format!("Recurring {from}: Platform Fee {from}..{to} 9900"),
        format!("Recurring {from}: Seats {from}..{to} 2500"),
    ]
}

fn lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

/// What each change bills through March.
fn expected(change: Change) -> Vec<String> {
    match change {
        // 16/31 of each fee: 9900 → 5110, 2500 → 1290; Starter's given back, 1497 and 516.
        Change::UpgradeNow => [
            starter(1),
            lines(&[
                "note: Platform Fee 2024-01-01..2024-02-01 -1497",
                "note: Seats 2024-01-01..2024-02-01 -516",
                "Adjustment 2024-01-16: Platform Fee (prorated) 2024-01-16..2024-02-01 5110",
                "Adjustment 2024-01-16: Seats (prorated) 2024-01-16..2024-02-01 1290",
            ]),
            pro(2),
            pro(3),
        ]
        .concat(),
        Change::DowngradeAtRenewal => [pro(1), starter(2), starter(3)].concat(),
        // Two seats more on Jan 16, 2000 × 16/31 = 1032; two fewer on Feb 16 take effect at the
        // renewal: February bills three, March one.
        Change::SeatsUpThenDown => [
            starter(1),
            lines(&[
                "Adjustment 2024-01-16: 2 Seats upgrade 2024-01-16..2024-02-01 1032",
                "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 2900",
                "Recurring 2024-02-01: Seats 2024-02-01..2024-03-01 3000",
            ]),
            starter(3),
        ]
        .concat(),
        // 2000 × 16/31 = 1032 on Jan 16; February bills it whole and gives back 2000 × 14/29 =
        // 965.52 → 966 from Feb 16, its day included; March bills none.
        Change::AddOnAddedThenRemoved => [
            starter(1),
            lines(&[
                "Adjustment 2024-01-16: Premium Support (prorated) 2024-01-16..2024-02-01 1032",
                "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 2900",
                "Recurring 2024-02-01: Premium Support 2024-02-01..2024-03-01 2000",
                "Recurring 2024-02-01: Seats 2024-02-01..2024-03-01 1000",
                "note: Premium Support 2024-02-01..2024-03-01 -966",
            ]),
            starter(3),
        ]
        .concat(),
        Change::CancelAtPeriodEnd => starter(1),
    }
}

#[rstest]
#[case::upgrade_now(Change::UpgradeNow)]
#[case::downgrade_at_renewal(Change::DowngradeAtRenewal)]
#[case::seats_up_then_down(Change::SeatsUpThenDown)]
#[case::add_on_added_then_removed(Change::AddOnAddedThenRemoved)]
#[case::cancel_at_period_end(Change::CancelAtPeriodEnd)]
#[tokio::test]
async fn the_first_and_second_invoices_after_a_change(#[case] change: Change) {
    let (env, sub_id) = lived_through(change).await;
    let billed = documents(&env, sub_id).await;
    let through_march: Vec<String> = billed
        .iter()
        .filter(|line| !line.contains("2024-04-01:"))
        .cloned()
        .collect();
    assert_eq!(through_march, expected(change));
    let status = env.get_subscription(sub_id).await.status;
    if let Change::CancelAtPeriodEnd = change {
        assert_eq!(status, SubscriptionStatusEnum::Cancelled);
        assert_eq!(billed, expected(change), "nothing billed after its end");
    } else {
        assert_eq!(status, SubscriptionStatusEnum::Active);
    }
}
