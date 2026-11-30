//! Where each row a subscription bills comes from, and an amendment under a timeline: a phase
//! already running keeps its window until the amendment's day, a phase still to start keeps its
//! own price. Starter is 29.00 + Seats 10.00 a month in advance, renewing on the 1st.

use common_domain::actor::Actor;
use meteroid_store::domain::charge_sources::ChargeSourceKind;
use meteroid_store::domain::subscription_components::SubscriptionFee;
use meteroid_store::domain::subscription_phases::{PhaseMinimum, PhaseTerms};
use meteroid_store::errors::StoreError;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use super::phases::{
    Starter, at, day, documents, edit_price, phase, platform_at, set_phases, starter_from_jan_1,
};
use crate::data::ids::*;
use crate::harness::{TestEnv, test_env};

/// The platform fee's rows: from, until, rate and where each comes from.
async fn platform_history(
    env: &TestEnv,
    starter: &Starter,
) -> Vec<(
    chrono::NaiveDate,
    Option<chrono::NaiveDate>,
    Decimal,
    ChargeSourceKind,
    Option<String>,
)> {
    env.services()
        .charge_history(TENANT_ID, starter.sub_id)
        .await
        .expect("the history")
        .into_iter()
        .filter(|revision| revision.name == "Platform Fee")
        .map(|revision| {
            let SubscriptionFee::Rate { rate } = revision.fee else {
                panic!("the platform fee is a rate, got {:?}", revision.fee);
            };
            (
                revision.from,
                revision.until,
                rate,
                revision.source.kind,
                revision.source.phase_label,
            )
        })
        .collect()
}

fn recurring_platform(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .filter(|line| line.starts_with("Recurring") && line.contains(": Platform Fee "))
        .collect()
}

/// An amendment on March 10 under the phase running from March 1: the phase's row ends there and
/// the amended one bills on, each read with where it comes from.
/// Rules: R-146, R-206
#[rstest]
#[tokio::test]
async fn an_amendment_under_a_running_phase_reads_as_its_own_row(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    set_phases(
        &env,
        starter.sub_id,
        vec![phase(
            day(3, 1),
            "Standard",
            PhaseTerms {
                components: vec![platform_at(&starter, dec!(31.90))],
                ..PhaseTerms::default()
            },
        )],
    )
    .await
    .expect("Standard from March");
    env.run_until(day(3, 10)).await;
    env.set_now(at(3, 10, 12));
    let phased = env
        .get_subscription_components(starter.sub_id)
        .await
        .into_iter()
        .find(|row| row.name == "Platform Fee")
        .expect("the platform fee under Standard")
        .id;
    env.services()
        .apply_amendment_immediate_at(
            Actor::System,
            starter.sub_id,
            TENANT_ID,
            edit_price(phased, 3500, false),
            day(3, 10),
        )
        .await
        .expect("35.00 from March 10");

    assert_eq!(
        platform_history(&env, &starter).await,
        vec![
            (
                day(1, 1),
                Some(day(3, 1)),
                dec!(29.00),
                ChargeSourceKind::AsSold,
                None
            ),
            (
                day(3, 1),
                Some(day(3, 10)),
                dec!(31.90),
                ChargeSourceKind::Phase,
                Some("Standard".to_string())
            ),
            (
                day(3, 10),
                None,
                dec!(35.00),
                ChargeSourceKind::Amendment,
                None
            ),
        ]
    );
}

/// 29.00 → 32.00 on January 15, under Year 2 at 31.90 from March: the preview names Year 2 and
/// its price, which it keeps; February bills 32.00, March 31.90.
/// Rules: R-206
#[rstest]
#[tokio::test]
async fn a_later_phase_keeps_its_price_over_an_amendment(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    set_phases(
        &env,
        starter.sub_id,
        vec![phase(
            day(3, 1),
            "Year 2",
            PhaseTerms {
                components: vec![platform_at(&starter, dec!(31.90))],
                ..PhaseTerms::default()
            },
        )],
    )
    .await
    .expect("Year 2 from March");

    let amendment = edit_price(starter.platform, 3200, false);
    let preview = env
        .services()
        .preview_amendment(starter.sub_id, TENANT_ID, amendment.clone())
        .await
        .expect("previewed");
    assert_eq!(
        preview
            .later_phases
            .iter()
            .map(|charge| (charge.phase_label.clone(), charge.start_date, charge.price))
            .collect::<Vec<_>>(),
        vec![(Some("Year 2".to_string()), day(3, 1), Some(dec!(31.90)))]
    );
    env.services()
        .apply_amendment_immediate_at(
            Actor::System,
            starter.sub_id,
            TENANT_ID,
            amendment,
            day(1, 15),
        )
        .await
        .expect("32.00 from January 15");
    super::phases_rewrite::assert_timeline_replays(&env, starter.sub_id).await;

    env.run_until(day(3, 2)).await;
    assert_eq!(
        recurring_platform(documents(&env, starter.sub_id).await),
        vec![
            "Recurring 2024-01-01: Platform Fee 2024-01-01..2024-02-01 2900",
            "Recurring 2024-02-01: Platform Fee 2024-02-01..2024-03-01 3200",
            "Recurring 2024-03-01: Platform Fee 2024-03-01..2024-04-01 3190",
        ]
    );
}

/// Under a minimum commitment from March, a phase from March 15 lowering the platform fee is
/// refused, one raising it or restating it written; with no minimum, a lower price is written.
/// Rules: R-207, R-151
#[rstest]
#[tokio::test]
async fn a_phase_inside_a_period_under_a_minimum_only_raises(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let starter = starter_from_jan_1(&env).await;
    let committed = phase(
        day(3, 1),
        "Committed",
        PhaseTerms {
            minimum: PhaseMinimum::Amount {
                amount_subunit: 5000,
                products: vec![],
            },
            ..PhaseTerms::default()
        },
    );
    let inside = |price| {
        phase(
            day(3, 15),
            "Mid-March",
            PhaseTerms {
                components: vec![platform_at(&starter, price)],
                prorated: true,
                ..PhaseTerms::default()
            },
        )
    };

    let lowered = set_phases(
        &env,
        starter.sub_id,
        vec![committed.clone(), inside(dec!(25.00))],
    )
    .await
    .expect_err("lowered under the minimum");
    assert!(
        matches!(lowered.current_context(), StoreError::FailedPrecondition(message) if message.contains("only adds or raises")),
        "{lowered:?}"
    );
    set_phases(
        &env,
        starter.sub_id,
        vec![committed.clone(), inside(dec!(31.90))],
    )
    .await
    .expect("raised under the minimum");
    set_phases(&env, starter.sub_id, vec![committed, inside(dec!(29.00))])
        .await
        .expect("the price restated under the minimum: nothing lowered");
    set_phases(&env, starter.sub_id, vec![inside(dec!(25.00))])
        .await
        .expect("lowered without a minimum");
}
