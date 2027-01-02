//! A finalized invoice keeps the reads its usage lines were priced from, with the reads'
//! parameters and the metric's definition hash: an event arriving late in a billed window is the
//! difference metering makes of it now. A line whose reads were not kept says why.
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, InvoiceId, SubscriptionId};
use diesel_async::SimpleAsyncConnection;
use diesel_models::invoice_usage_snapshots::{InvoiceUsageNotCapturedRow, InvoiceUsageSnapshotRow};
use meteroid_domain::enums::InvoiceStatusEnum;
use meteroid_domain::usage_snapshots::{InvoiceUsageDrift, LineUsageDrift, UsageNotCaptured};
use meteroid_domain::{BillableMetric, Invoice, UsagePeriod};
use meteroid_store::clients::usage::{GroupedUsageData, MutableMockUsageClient, UsageData};
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::invoices::InvoiceInterface;
use rust_decimal::Decimal;
use std::sync::Arc;

use crate::data::ids::{
    CUST_UBER_PAYMENT_METHOD_ID, METRIC_BANDWIDTH, PLAN_VERSION_USAGE_ALPHA_ID, TENANT_ID,
};
use crate::harness::TestEnv;
use common_domain::timezone::UtcDay;

fn metered_groups(usage: &MutableMockUsageClient, groups: Vec<(Vec<(&str, String)>, i64)>) {
    let at = NaiveDateTime::default();
    usage.set_usage_for_any_nonempty_window(
        METRIC_BANDWIDTH,
        UsageData {
            data: groups
                .into_iter()
                .map(|(dimensions, units)| GroupedUsageData {
                    value: Decimal::from(units),
                    dimensions: dimensions
                        .into_iter()
                        .map(|(k, v)| (k.to_owned(), v))
                        .collect(),
                })
                .collect(),
            period: UsagePeriod { start: at, end: at },
        },
    );
}

fn metered(usage: &MutableMockUsageClient, units: i64) {
    metered_groups(usage, vec![(vec![], units)]);
}

async fn sql(env: &TestEnv, statement: String) {
    env.conn()
        .await
        .batch_execute(&statement)
        .await
        .expect("the statement");
}

struct Alpha {
    auto_advance: bool,
    auto_charge: bool,
}

/// Usage Alpha (€10 a month, API calls at €0.10) from January 2024, metering 100 calls.
async fn alpha(options: Alpha) -> (TestEnv, MutableMockUsageClient, SubscriptionId) {
    let usage = MutableMockUsageClient::new();
    metered(&usage, 100);
    let env = crate::harness::test_env_with_usage(Arc::new(usage.clone())).await;
    let subscription_id = subscribe(&env, &options).await;
    (env, usage, subscription_id)
}

async fn subscribe(env: &TestEnv, options: &Alpha) -> SubscriptionId {
    let builder = crate::harness::subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial();
    let builder = if options.auto_advance {
        builder
    } else {
        builder.no_auto_advance()
    };
    let builder = if options.auto_charge {
        builder
    } else {
        builder.no_auto_charge()
    };
    builder.create(env.services()).await
}

const BY_HAND: Alpha = Alpha {
    auto_advance: false,
    auto_charge: true,
};

async fn invoice_of(env: &TestEnv, subscription_id: SubscriptionId, month: u32) -> Invoice {
    let start = NaiveDate::from_ymd_opt(2024, month, 1).unwrap();
    env.get_invoices(subscription_id)
        .await
        .into_iter()
        .find(|invoice| invoice.billing_period_start == start)
        .expect("the month's invoice")
}

async fn invoice(env: &TestEnv, invoice_id: InvoiceId) -> Invoice {
    env.store()
        .get_detailed_invoice_by_id(TENANT_ID, invoice_id)
        .await
        .expect("the invoice")
        .invoice
}

async fn snapshot(env: &TestEnv, invoice_id: InvoiceId) -> Vec<InvoiceUsageSnapshotRow> {
    InvoiceUsageSnapshotRow::list_by_invoice(&mut env.conn().await, TENANT_ID, invoice_id)
        .await
        .expect("the snapshot")
}

async fn not_captured(env: &TestEnv, invoice_id: InvoiceId) -> Vec<InvoiceUsageNotCapturedRow> {
    InvoiceUsageNotCapturedRow::list_by_invoice(&mut env.conn().await, TENANT_ID, invoice_id)
        .await
        .expect("the uncaptured lines")
}

async fn drift(env: &TestEnv, invoice_id: InvoiceId) -> InvoiceUsageDrift {
    env.services()
        .usage_snapshot_diff(TENANT_ID, invoice_id)
        .await
        .expect("the diff")
}

async fn finalize(env: &TestEnv, invoice_id: InvoiceId) -> Invoice {
    let finalized = env
        .services()
        .finalize_invoice(Actor::System, invoice_id, TENANT_ID)
        .await
        .expect("finalized")
        .invoice;
    assert_eq!(finalized.status, InvoiceStatusEnum::Finalized);
    finalized
}

async fn bandwidth(env: &TestEnv) -> BillableMetric {
    env.store()
        .find_billable_metric_by_id(METRIC_BANDWIDTH, TENANT_ID)
        .await
        .expect("the metric")
}

fn usage_lines(invoice: &Invoice) -> Vec<&meteroid_domain::LineItem> {
    invoice
        .line_items
        .iter()
        .filter(|line| line.metric_id == Some(METRIC_BANDWIDTH))
        .collect()
}

fn january() -> (NaiveDateTime, NaiveDateTime) {
    (
        NaiveDate::from_ymd_opt(2024, 1, 1)
            .unwrap()
            .utc_and_hms_opt(0, 0, 0)
            .unwrap(),
        NaiveDate::from_ymd_opt(2024, 2, 1)
            .unwrap()
            .utc_and_hms_opt(0, 0, 0)
            .unwrap(),
    )
}

/// February's invoice bills January's 100 calls, finalized by hand: its snapshot keeps the read
/// over January with the metric's hash, once however often the finalization is asked. Seven calls
/// of January metered after it are the difference read now, the definition unchanged.
#[tokio::test]
async fn a_late_event_is_the_difference_from_the_billed_usage() {
    let (env, usage, subscription_id) = alpha(BY_HAND).await;
    env.process_cycle_transitions().await;
    let january_invoice = invoice_of(&env, subscription_id, 1).await;
    finalize(&env, january_invoice.id).await;
    assert!(snapshot(&env, january_invoice.id).await.is_empty());
    assert!(drift(&env, january_invoice.id).await.lines.is_empty());

    let february = invoice_of(&env, subscription_id, 2).await;
    let finalized = finalize(&env, february.id).await;
    finalize(&env, february.id).await;
    let lines = usage_lines(&finalized);
    assert_eq!(lines.len(), 1);
    let line = lines[0];
    assert_eq!(line.quantity, Some(Decimal::from(100)));

    let rows = snapshot(&env, february.id).await;
    assert_eq!(rows.len(), 1, "kept once");
    assert!(not_captured(&env, february.id).await.is_empty());
    let row = &rows[0];
    assert_eq!(row.line_id, line.local_id);
    assert_eq!(row.metric_id, METRIC_BANDWIDTH);
    assert_eq!(row.aggregate, Decimal::from(100));
    assert_eq!((row.window_start, row.window_end), january());
    assert_eq!(row.group_key, serde_json::json!({}));
    assert_eq!(row.rated_dimensions, serde_json::json!([]));
    assert_eq!(row.definition_hash, bandwidth(&env).await.definition_hash());
    assert!(row.read_at <= finalized.finalized_at.unwrap().and_utc());

    metered(&usage, 107);
    let drift_now = drift(&env, february.id).await;
    assert_eq!(drift_now.invoice_status, InvoiceStatusEnum::Finalized);
    assert_eq!(drift_now.credited_total, 0);
    let [
        LineUsageDrift::Compared {
            line_id, groups, ..
        },
    ] = drift_now.lines.as_slice()
    else {
        panic!("one compared line: {drift_now:?}");
    };
    assert_eq!(line_id, &line.local_id);
    assert_eq!(groups.len(), 1);
    assert_eq!(
        (groups[0].stored, groups[0].current, groups[0].delta),
        (Decimal::from(100), Decimal::from(107), Decimal::from(7))
    );
    assert!(!groups[0].definition_changed);

    sql(
        &env,
        format!(
            "UPDATE billable_metric SET aggregation_key = 'bytes' WHERE id = '{}'",
            METRIC_BANDWIDTH.as_uuid()
        ),
    )
    .await;
    let redefined = drift(&env, february.id).await;
    let [LineUsageDrift::Compared { groups, .. }] = redefined.lines.as_slice() else {
        panic!("one compared line");
    };
    assert!(groups[0].definition_changed);
}

/// The grace period's scheduled finalization keeps February's snapshot too.
#[tokio::test]
async fn a_scheduled_finalization_keeps_the_billed_usage() {
    let (env, _usage, subscription_id) = alpha(Alpha {
        auto_advance: true,
        auto_charge: true,
    })
    .await;
    env.set_consolidate_and_grace(false, 24).await;
    env.process_cycle_transitions().await;
    env.services()
        .run_invoice_deadlines()
        .await
        .expect("the scheduled finalizations");

    let february = invoice_of(&env, subscription_id, 2).await;
    assert_eq!(february.status, InvoiceStatusEnum::Finalized);
    let rows = snapshot(&env, february.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].aggregate, Decimal::from(100));
    assert_eq!((rows[0].window_start, rows[0].window_end), january());
}

/// A subscription's opening invoice is issued at once (`Immediate`), from lines priced in the
/// same transaction: it bills no usage yet, so it keeps nothing and owes no reason.
#[tokio::test]
async fn an_immediate_opening_invoice_has_no_usage_to_keep() {
    let (env, _usage, subscription_id) = alpha(Alpha {
        auto_advance: true,
        auto_charge: true,
    })
    .await;
    let opening = invoice_of(&env, subscription_id, 1).await;
    assert_eq!(opening.status, InvoiceStatusEnum::Finalized);
    assert!(usage_lines(&opening).is_empty());
    assert!(snapshot(&env, opening.id).await.is_empty());
    assert!(not_captured(&env, opening.id).await.is_empty());
    assert!(drift(&env, opening.id).await.lines.is_empty());
}

/// February's draft paid before its grace ends is issued from its stored lines when the payment
/// settles: they were priced by an earlier refresh, whose reads drafts do not keep, so the line
/// says its usage was not captured rather than reading as no drift.
#[tokio::test]
async fn a_draft_paid_early_says_its_usage_was_not_captured() {
    let usage = MutableMockUsageClient::new();
    metered(&usage, 100);
    let env = crate::harness::test_env_with_usage(Arc::new(usage.clone())).await;
    env.seed_payments().await;
    let subscription_id = subscribe(
        &env,
        &Alpha {
            auto_advance: false,
            auto_charge: false,
        },
    )
    .await;
    env.process_cycle_transitions().await;
    let february = invoice_of(&env, subscription_id, 2).await;
    assert_eq!(february.status, InvoiceStatusEnum::Draft);

    env.services()
        .complete_invoice_payment(
            TENANT_ID,
            february.id,
            CUST_UBER_PAYMENT_METHOD_ID,
            false,
            None,
        )
        .await
        .expect("the charge");
    env.run_outbox_and_orchestration().await;

    let paid = invoice(&env, february.id).await;
    assert_eq!(paid.status, InvoiceStatusEnum::Finalized);
    let line = usage_lines(&paid)[0].local_id.clone();
    assert!(snapshot(&env, february.id).await.is_empty());
    let uncaptured = not_captured(&env, february.id).await;
    assert_eq!(uncaptured.len(), 1);
    assert_eq!(uncaptured[0].line_id, line);
    assert_eq!(uncaptured[0].reason, "priced_before_finalization");
    assert_eq!(
        drift(&env, february.id).await.lines,
        vec![LineUsageDrift::NotCaptured {
            line_id: line,
            metric_id: METRIC_BANDWIDTH,
            reason: UsageNotCaptured::PricedBeforeFinalization,
        }]
    );
}

/// Two subscriptions of one customer settle February in one consolidated invoice: it keeps each
/// member's read against the member's line it carries; the members, never issued, keep none.
#[tokio::test]
async fn a_consolidated_invoice_keeps_its_members_reads() {
    let options = Alpha {
        auto_advance: true,
        auto_charge: true,
    };
    let (env, _usage, first) = alpha(options).await;
    let second = subscribe(
        &env,
        &Alpha {
            auto_advance: true,
            auto_charge: true,
        },
    )
    .await;
    env.set_consolidate_and_grace(true, 24).await;
    env.process_cycle_transitions().await;
    env.services()
        .run_invoice_deadlines()
        .await
        .expect("the scheduled finalizations");

    let members = [
        invoice_of(&env, first, 2).await,
        invoice_of(&env, second, 2).await,
    ];
    let parent_id = members[0]
        .consolidated_into_invoice_id
        .expect("consolidated");
    assert_eq!(members[1].consolidated_into_invoice_id, Some(parent_id));
    for member in &members {
        assert!(snapshot(&env, member.id).await.is_empty());
        assert!(not_captured(&env, member.id).await.is_empty());
    }

    let parent = invoice(&env, parent_id).await;
    assert_eq!(parent.status, InvoiceStatusEnum::Finalized);
    let mut lines: Vec<String> = usage_lines(&parent)
        .iter()
        .map(|line| line.local_id.clone())
        .collect();
    lines.sort();
    let rows = snapshot(&env, parent_id).await;
    let mut kept: Vec<String> = rows.iter().map(|row| row.line_id.clone()).collect();
    kept.sort();
    assert_eq!(kept, lines);
    assert_eq!(lines.len(), 2);
    assert!(rows.iter().all(|row| row.aggregate == Decimal::from(100)
        && (row.window_start, row.window_end) == january()));
    assert!(not_captured(&env, parent_id).await.is_empty());
}

/// Calls grouped by region, 60 in eu and 40 in us, bill a line per region: the eu line keeps the
/// one group it billed.
#[tokio::test]
async fn a_line_keyed_by_region_keeps_only_its_group() {
    let usage = MutableMockUsageClient::new();
    metered_groups(
        &usage,
        vec![
            (vec![("region", "eu".to_owned())], 60),
            (vec![("region", "us".to_owned())], 40),
        ],
    );
    let env = crate::harness::test_env_with_usage(Arc::new(usage.clone())).await;
    sql(
        &env,
        format!(
            "UPDATE billable_metric SET usage_group_key = 'region' WHERE id = '{}'",
            METRIC_BANDWIDTH.as_uuid()
        ),
    )
    .await;
    let subscription_id = subscribe(&env, &BY_HAND).await;
    env.process_cycle_transitions().await;
    let february = invoice_of(&env, subscription_id, 2).await;
    let finalized = finalize(&env, february.id).await;

    let eu = usage_lines(&finalized)
        .into_iter()
        .find(|line| {
            line.group_by_dimensions
                .as_ref()
                .and_then(|dimensions| dimensions.get("region"))
                .is_some_and(|region| region == "eu")
        })
        .expect("the eu line")
        .local_id
        .clone();
    let rows = snapshot(&env, february.id).await;
    let of_eu: Vec<&InvoiceUsageSnapshotRow> =
        rows.iter().filter(|row| row.line_id == eu).collect();
    assert_eq!(of_eu.len(), 1);
    assert_eq!(of_eu[0].group_key, serde_json::json!({"region": "eu"}));
    assert_eq!(of_eu[0].aggregate, Decimal::from(60));
    assert_eq!(rows.len(), 2);
}

/// A read of 5,500 groups is kept whole, in INSERTs under Postgres' bind parameter limit.
#[tokio::test]
async fn a_read_of_many_groups_is_kept_in_chunks() {
    let usage = MutableMockUsageClient::new();
    metered_groups(
        &usage,
        (0..5_500)
            .map(|n| (vec![("project", format!("p{n}"))], 1))
            .collect(),
    );
    let env = crate::harness::test_env_with_usage(Arc::new(usage.clone())).await;
    let subscription_id = subscribe(&env, &BY_HAND).await;
    env.process_cycle_transitions().await;
    let february = invoice_of(&env, subscription_id, 2).await;
    finalize(&env, february.id).await;

    let rows = snapshot(&env, february.id).await;
    assert_eq!(rows.len(), 5_500);
    assert_eq!(
        rows.iter().map(|row| row.aggregate).sum::<Decimal>(),
        Decimal::from(5_500)
    );
}

/// The read keeps the dimensions its rate card grouped it by: the diff reads them again as
/// they were, so moving the card to another dimension afterwards is no drift.
#[tokio::test]
async fn a_rate_card_dimension_change_is_no_drift() {
    use crate::data::ids::PRODUCT_FAMILY_ID;
    use crate::data::plans::{PlanSeed, SeedComp};
    use common_domain::ids::{PlanId, PlanVersionId, PriceComponentId, PriceId};
    use diesel_models::enums::BillingPeriodEnum;
    use meteroid_domain::price_components::UsagePricingModel;
    use meteroid_domain::products::ProductNew;
    use meteroid_domain::rate_cards::{
        RateCardDenomination, RateCardNew, RateCardPurpose, RateCardRateInput, RateCardRatesSet,
        RateCardUnmatched,
    };
    use meteroid_store::repositories::RateCardsInterface;
    use meteroid_store::repositories::products::ProductInterface;

    let usage = MutableMockUsageClient::new();
    metered_groups(
        &usage,
        vec![
            (vec![("model", "a".to_owned())], 100),
            (vec![("model", "b".to_owned())], 10),
        ],
    );
    let env = crate::harness::test_env_with_usage(Arc::new(usage.clone())).await;
    let day = |m, d| NaiveDate::from_ymd_opt(2024, m, d).unwrap();
    let card = env
        .store()
        .create_rate_card(
            Actor::System,
            RateCardNew {
                tenant_id: TENANT_ID,
                code: "models".to_owned(),
                name: "Models".to_owned(),
                metric_id: METRIC_BANDWIDTH,
                dimensions: vec!["model".to_owned()],
                denomination: RateCardDenomination::Money,
                unit_size: Decimal::ONE,
                on_unmatched: RateCardUnmatched::Hold,
                purpose: RateCardPurpose::Price,
            },
        )
        .await
        .expect("a card")
        .id;
    let rate = |model: &str, rate: Decimal| RateCardRateInput {
        key: vec![model.to_owned()],
        currency: Some("EUR".to_owned()),
        rate,
        label: None,
    };
    env.store()
        .set_rate_card_rates(
            Actor::System,
            TENANT_ID,
            card,
            RateCardRatesSet {
                effective_from: Some(day(1, 1)),
                rates: vec![
                    rate("a", Decimal::new(10, 2)),
                    rate("b", Decimal::new(20, 2)),
                ],
                remove: Vec::new(),
            },
            day(1, 1),
        )
        .await
        .expect("the rates");
    let product = env
        .store()
        .create_product(
            Actor::System,
            ProductNew {
                name: "Model tokens".to_owned(),
                description: None,
                tenant_id: TENANT_ID,
                family_id: PRODUCT_FAMILY_ID,
                catalog: true,
                tax_category_id: None,
                icon: None,
                color: None,
            },
        )
        .await
        .expect("a product")
        .id;
    let version = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Rated", version)
        .currency("EUR")
        .components(vec![SeedComp::usage(
            PriceComponentId::new(),
            "Tokens",
            product,
            METRIC_BANDWIDTH,
            PriceId::new(),
            BillingPeriodEnum::Monthly,
            UsagePricingModel::RateCard {
                rate_card_id: card,
                multiplier: None,
                overrides: Vec::new(),
            },
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    let subscription_id = crate::harness::subscription()
        .plan_version(version)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .no_auto_advance()
        .create(env.services())
        .await;
    env.process_cycle_transitions().await;
    let february = invoice_of(&env, subscription_id, 2).await;
    finalize(&env, february.id).await;

    let rows = snapshot(&env, february.id).await;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.rated_dimensions == serde_json::json!(["model"]))
    );

    sql(
        &env,
        format!(
            "UPDATE rate_card SET dimensions = ARRAY['tier'] WHERE id = '{}'",
            card.as_uuid()
        ),
    )
    .await;
    let redefined = drift(&env, february.id).await;
    let [LineUsageDrift::Compared { groups, .. }] = redefined.lines.as_slice() else {
        panic!("one compared line");
    };
    assert_eq!(groups.len(), 2);
    assert!(
        groups
            .iter()
            .all(|group| group.delta.is_zero() && !group.definition_changed)
    );
}
