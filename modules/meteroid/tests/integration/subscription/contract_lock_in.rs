//! A term's lock-in and early termination (ADR-0022 §3). Starter bills 29.00 and its seats each
//! month in advance from Jan 1, 2024.

use common_domain::actor::Actor;
use common_domain::ids::{BaseId, SubscriptionId};
use diesel::QueryableByName;
use diesel::sql_types::{BigInt, Text, Uuid as SqlUuid};
use diesel_models::run::RunQueryDsl;
use meteroid_domain::CreationTerm;
use meteroid_domain::enums::{CreditNoteStatus, InvoiceStatusEnum};
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscription_phases::{
    Cancellation, LockInOverride, QuoteTerm, SubscriptionTermInput, TerminationFee,
};
use meteroid_store::repositories::credit_notes::CreditNoteInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use rstest::rstest;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day};

async fn starter(env: &TestEnv) -> SubscriptionId {
    subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await
}

async fn locked(
    env: &TestEnv,
    sub_id: SubscriptionId,
    term_end: chrono::NaiveDate,
    cancellation: Cancellation,
) {
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            sub_id,
            SubscriptionTermInput {
                term_end,
                auto_renew: true,
                renewal_months: 2,
                uplift_percent: None,
                notice_days: 10,
                cancellation: Some(cancellation),
            },
        )
        .await
        .expect("a locked term");
}

async fn cancel(
    env: &TestEnv,
    sub_id: SubscriptionId,
    actor: Actor,
    at: CancellationEffectiveAt,
) -> meteroid_domain::StoreResult<()> {
    Box::pin(
        env.services()
            .cancel_subscription(actor, sub_id, TENANT_ID, None, at),
    )
    .await
    .map(drop)
}

#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    n: i64,
}

/// Locked until May 1 (10 days' notice, renewing every 2 months): a cancellation before is
/// refused naming May 1, one on May 1 is an opt-out taken until April 21, the customer never
/// ends it early nor at once, and an operator does with a reason, recorded on the activity.
/// Rules: R-195
#[rstest]
#[tokio::test]
async fn a_lock_in_refuses_an_early_cancellation(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let sub_id = starter(&env).await;
    locked(&env, sub_id, day(5, 1), Cancellation::AtTermEnd).await;

    let refused = cancel(
        &env,
        sub_id,
        Actor::System,
        CancellationEffectiveAt::Date(day(3, 1)),
    )
    .await
    .expect_err("locked until May 1");
    assert!(
        matches!(refused.current_context(), StoreError::Conflict(m) if m.contains("2024-05-01"))
    );
    let customer = env.get_subscription(sub_id).await.customer_id;
    let refused = cancel(
        &env,
        sub_id,
        Actor::Customer { id: customer },
        CancellationEffectiveAt::Date(day(3, 1)),
    )
    .await
    .expect_err("never by the customer");
    assert!(format!("{refused:?}").contains("Your contract runs until 2024-05-01"));
    let refused = cancel(
        &env,
        sub_id,
        Actor::Customer { id: customer },
        CancellationEffectiveAt::Immediate,
    )
    .await
    .expect_err("a customer never cancels at once");
    assert!(
        matches!(refused.current_context(), StoreError::InvalidArgument(m) if m.contains("never at once"))
    );

    cancel(
        &env,
        sub_id,
        Actor::System,
        CancellationEffectiveAt::Date(day(5, 1)),
    )
    .await
    .expect("an opt-out on the term's end");

    env.set_now(at(4, 25, 12));
    let refused = cancel(
        &env,
        sub_id,
        Actor::System,
        CancellationEffectiveAt::Date(day(5, 1)),
    )
    .await
    .expect_err("past the April 21 cutoff, the term renews to July 1");
    assert!(format!("{refused:?}").contains("2024-07-01"), "{refused:?}");

    env.services()
        .cancel_subscription_overriding_lock_in(
            Actor::System,
            sub_id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Date(day(5, 1)),
            LockInOverride {
                reason: "Acquired by a customer of ours".to_string(),
                refund_unused: false,
                waive_charges: false,
            },
        )
        .await
        .expect("ended early by the operator");
    let recorded = diesel::sql_query(
        "SELECT count(*) AS n FROM entity_activity
         WHERE entity_id = $1 AND metadata->'early_termination'->>'override_reason' = $2",
    )
    .bind::<SqlUuid, _>(sub_id.as_uuid())
    .bind::<Text, _>("Acquired by a customer of ours")
    .get_result::<Count>(&mut env.conn().await)
    .await
    .expect("activity");
    assert_eq!(recorded.n, 1);
}

/// Ended on Feb 10 with a 500.00 fee: February's advance is kept (no credit note), and the fee is
/// billed on the ending's invoice. The same ending of a term cancellable any day gives February's
/// unused days back.
/// Rules: R-196
#[test]
fn an_early_termination_bills_its_fee_and_keeps_the_period() {
    crate::model::harness::on_large_stacks(early_termination_with_a_fee);
}

async fn early_termination_with_a_fee() {
    let env = crate::harness::test_env().await;
    env.set_consolidate_and_grace(false, -1).await;
    env.set_now(at(1, 15, 12));
    let with_fee = starter(&env).await;
    let anytime = starter(&env).await;
    locked(
        &env,
        with_fee,
        day(7, 1),
        Cancellation::WithFee {
            fee: TerminationFee::Fixed {
                amount_subunit: 50_000,
            },
        },
    )
    .await;
    locked(&env, anytime, day(7, 1), Cancellation::Anytime).await;
    Box::pin(env.run_until(day(2, 10))).await;

    for sub_id in [with_fee, anytime] {
        cancel(
            &env,
            sub_id,
            Actor::System,
            CancellationEffectiveAt::Immediate,
        )
        .await
        .expect("cancelled");
    }
    Box::pin(env.process_due_events()).await;

    let credited = |sub_id: SubscriptionId| {
        let env = &env;
        async move {
            let mut total = 0;
            for invoice in env.get_invoices(sub_id).await {
                total += env
                    .store()
                    .list_credit_notes_by_invoice_id(TENANT_ID, invoice.id)
                    .await
                    .expect("notes")
                    .iter()
                    .filter(|note| note.status == CreditNoteStatus::Finalized)
                    .map(|note| note.total.abs())
                    .sum::<i64>();
            }
            total
        }
    };
    assert_eq!(credited(with_fee).await, 0, "February kept");
    assert!(credited(anytime).await > 0, "February's unused days back");

    let fees: Vec<i64> = env
        .get_invoices(with_fee)
        .await
        .iter()
        .filter(|invoice| invoice.status != InvoiceStatusEnum::Void)
        .flat_map(|invoice| &invoice.line_items)
        .filter(|line| line.name == "Early termination fee")
        .map(|line| line.amount_subtotal)
        .collect();
    assert_eq!(fees, vec![50_000]);
    let charges = meteroid_store::services::contract_milestones::contract_charges(
        env.store(),
        TENANT_ID,
        with_fee,
    )
    .await
    .expect("contract charges");
    let fee_line = env
        .get_invoices(with_fee)
        .await
        .into_iter()
        .flat_map(|invoice| invoice.line_items)
        .find(|line| line.name == "Early termination fee")
        .expect("the fee's line");
    assert_eq!(
        fee_line
            .sub_component_id
            .and_then(|id| charges.get(&id).copied()),
        Some(meteroid_store::services::contract_milestones::ContractCharge::TerminationFee),
        "the fee's line reads as the contract's"
    );
    assert!(
        env.get_invoices(anytime)
            .await
            .iter()
            .flat_map(|invoice| &invoice.line_items)
            .all(|line| line.name != "Early termination fee")
    );
}

/// 20% off, ended on Feb 10 with a 100.00 fee: February's 39.00 is billed 31.20, the fee its
/// signed 100.00 with no coupon, as previewed.
/// Rules: R-020, R-196
#[test]
fn no_coupon_discounts_the_termination_fee() {
    crate::model::harness::on_large_stacks(a_coupon_leaves_the_termination_fee_whole);
}

async fn a_coupon_leaves_the_termination_fee_whole() {
    let env = crate::harness::test_env().await;
    env.set_consolidate_and_grace(false, -1).await;
    env.set_now(at(1, 15, 12));
    let twenty = env.create_percentage_coupon("LOCKED20", 20).await;
    let sub_id = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .coupon(twenty)
        .create(env.services())
        .await;
    locked(
        &env,
        sub_id,
        day(7, 1),
        Cancellation::WithFee {
            fee: TerminationFee::Fixed {
                amount_subunit: 10_000,
            },
        },
    )
    .await;
    Box::pin(env.run_until(day(2, 10))).await;

    let is_fee = |line: &&meteroid_domain::LineItem| line.name == "Early termination fee";
    let previewed = env
        .services()
        .preview_cancellation(sub_id, TENANT_ID, CancellationEffectiveAt::Immediate, None)
        .await
        .expect("preview")
        .final_invoice
        .expect("a final invoice");
    let fee = previewed
        .invoice_lines
        .iter()
        .find(is_fee)
        .expect("the fee previewed");
    assert_eq!((fee.amount_subtotal, fee.taxable_amount), (10_000, 10_000));
    assert_eq!((previewed.subtotal, previewed.discount), (10_000, 0));
    assert!(previewed.applied_coupons.is_empty());

    cancel(
        &env,
        sub_id,
        Actor::System,
        CancellationEffectiveAt::Immediate,
    )
    .await
    .expect("cancelled");
    Box::pin(env.process_due_events()).await;

    let invoices: Vec<_> = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .filter(|invoice| invoice.status != InvoiceStatusEnum::Void)
        .collect();
    let february = invoices
        .iter()
        .find(|invoice| {
            invoice.billing_period_start == day(2, 1)
                && !invoice.line_items.iter().any(|line| is_fee(&line))
        })
        .expect("February's invoice");
    assert_eq!((february.subtotal, february.discount), (3_900, 780));
    let mut discounted: Vec<(&str, i64)> = february
        .line_items
        .iter()
        .map(|line| (line.name.as_str(), line.taxable_amount))
        .collect();
    discounted.sort();
    assert_eq!(discounted, vec![("Platform Fee", 2_320), ("Seats", 800)]);

    let ending: Vec<_> = invoices
        .iter()
        .filter(|invoice| invoice.line_items.iter().any(|line| is_fee(&line)))
        .collect();
    assert_eq!(ending.len(), 1, "one document bills the fee");
    let fee = ending[0]
        .line_items
        .iter()
        .find(is_fee)
        .expect("the fee's line");
    assert_eq!((fee.amount_subtotal, fee.taxable_amount), (10_000, 10_000));
    assert_eq!((ending[0].subtotal, ending[0].discount), (10_000, 0));
    assert!(ending[0].coupons.is_empty(), "no coupon on the fee");
}

/// 50% of the fees left: ending on April 1 a term running to July 1 leaves April, May and June,
/// three months of what January billed; previewed, nothing written.
/// Rules: R-196
#[rstest]
#[tokio::test]
async fn a_fee_on_the_fees_left_counts_the_months_to_the_term_end(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let sub_id = starter(&env).await;
    locked(
        &env,
        sub_id,
        day(7, 1),
        Cancellation::WithFee {
            fee: TerminationFee::Remaining { percent: dec!(50) },
        },
    )
    .await;
    let january = env
        .get_invoices(sub_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == day(1, 1))
        .expect("January's invoice")
        .subtotal;
    let early = env
        .services()
        .preview_early_termination(TENANT_ID, sub_id, CancellationEffectiveAt::Date(day(4, 1)))
        .await
        .expect("preview")
        .expect("early");
    assert_eq!(early.free_on, day(7, 1));
    assert_eq!(early.fee_subunit, Some(january * 3 / 2));
    assert!(
        env.services()
            .preview_early_termination(TENANT_ID, sub_id, CancellationEffectiveAt::Date(day(7, 1)))
            .await
            .expect("preview")
            .is_none(),
        "the term's end is free"
    );
}

/// A term reads in the lists: its current end and opt-out deadline, the "term ends" filter, and
/// the renewals within the window, without retention.
#[rstest]
#[tokio::test]
async fn a_term_reads_in_lists_and_renewals(#[future] test_env: TestEnv) {
    use meteroid_domain::PaginationRequest;
    use meteroid_domain::filters::{FieldRef, Filter, FilterOperator};
    use meteroid_store::repositories::SubscriptionInterface;
    use meteroid_store::services::renewals;

    let env = test_env.await;
    env.set_now(at(1, 15, 12));
    let termed = starter(&env).await;
    let open = starter(&env).await;
    locked(&env, termed, day(5, 1), Cancellation::AtTermEnd).await;
    let today = day(1, 15);

    let terms = renewals::list_contract_terms(env.store(), TENANT_ID, &[termed, open], today)
        .await
        .expect("terms");
    assert_eq!(terms.len(), 1);
    let term = &terms[&termed];
    assert_eq!(term.term_end, day(5, 1));
    assert_eq!(term.notice_cutoff, day(4, 21));
    assert_eq!(term.cancellation, Cancellation::AtTermEnd);

    let with_term = env
        .store()
        .list_subscriptions(
            TENANT_ID,
            None,
            None,
            None,
            None,
            vec![Filter {
                field: FieldRef::parse("term_end"),
                op: FilterOperator::IsSet,
                values: vec![],
            }],
            None,
            PaginationRequest {
                page: 0,
                per_page: Some(100),
            },
        )
        .await
        .expect("listed");
    let ids: Vec<SubscriptionId> = with_term.items.iter().map(|s| s.id).collect();
    assert!(ids.contains(&termed) && !ids.contains(&open), "{ids:?}");

    let upcoming = renewals::list_upcoming(env.store(), TENANT_ID, 120, today, false)
        .await
        .expect("renewals");
    assert!(
        upcoming
            .iter()
            .any(|r| r.subscription_id == termed && r.date == day(5, 1))
    );
    assert!(upcoming.iter().all(|r| r.subscription_id != open));
}

/// A 1-month term from January 1 renewing every 0 months, asked on June 1 for a subscription
/// starting January 1, is refused as invalid at its creation, answered without looping on a
/// renewal that would never move its end past today.
#[rstest]
#[tokio::test]
async fn a_term_renewing_every_zero_months_is_refused_at_creation(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(6, 1, 12));
    let mut request = subscription()
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    request.term = CreationTerm::Own(QuoteTerm {
        term_months: 1,
        auto_renew: true,
        renewal_months: 0,
        notice_days: 0,
        uplift_percent: None,
        cancellation: Default::default(),
    });

    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        Box::pin(
            env.services()
                .insert_subscription(Actor::System, request, TENANT_ID),
        ),
    )
    .await
    .expect("answered, not looping")
    .expect_err("a renewal of 0 months");
    assert!(
        matches!(
            refused.current_context(),
            StoreError::InvalidArgument(m) if m.contains("a term and its renewal last 1 to 120 months")
        ),
        "{refused:?}"
    );
}
