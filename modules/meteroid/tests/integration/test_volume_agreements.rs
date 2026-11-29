//! Volume agreements (ADR-0021): members' tiers counted on the volume of all of them.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{NaiveDate, NaiveTime, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, CustomerId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
    VolumeAgreementId, VolumeAgreementMemberId,
};
use diesel_async::RunQueryDsl;
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use diesel_models::volume_agreements::{
    VolumeAgreementBasisRow, VolumeAgreementInvoiceBasisRow, VolumeAgreementMemberRow,
    VolumeAgreementMetricRow, VolumeAgreementRow,
};
use meteroid_store::clients::usage::{
    GroupedUsageData, MockUsageClient, MockUsageDataParams, MutableMockUsageClient, UsageData,
};
use meteroid_store::domain::enums::InvoiceStatusEnum;
use meteroid_store::domain::price_components::{TierRow, UsagePricingModel};
use meteroid_store::domain::{InvoiceType, UsagePeriod};
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use uuid::Uuid;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{TestEnv, subscription, test_env_with_seed_and_usage};
use crate::meteroid_it::container::SeedLevel;

fn jan(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, day).unwrap()
}

fn feb(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 2, day).unwrap()
}

fn january_window() -> (chrono::NaiveDateTime, chrono::NaiveDateTime) {
    (
        jan(1).and_time(NaiveTime::MIN),
        feb(1).and_time(NaiveTime::MIN),
    )
}

fn sms(units: Decimal) -> UsageData {
    let (start, end) = january_window();
    UsageData {
        data: vec![GroupedUsageData {
            value: units,
            dimensions: HashMap::new(),
        }],
        period: UsagePeriod { start, end },
    }
}

/// `units` SMS in January for every customer, changed by the test as late events arrive.
fn set_january(usage: &MutableMockUsageClient, units: Decimal) {
    let (start, end) = january_window();
    usage.set_usage(
        MockUsageDataParams {
            metric_id: METRIC_BANDWIDTH,
            period_start: start,
            period_end: end,
        },
        sms(units),
    );
}

async fn env_reading(usage: &MutableMockUsageClient) -> TestEnv {
    let env = test_env_with_seed_and_usage(SeedLevel::PLANS, Arc::new(usage.clone())).await;
    env.set_now(jan(1).and_hms_opt(1, 0, 0).unwrap().and_utc());
    env
}

/// After the close of January: its end plus the entity's 12 hours of grace.
fn after_the_close() -> chrono::DateTime<Utc> {
    feb(1).and_hms_opt(13, 0, 0).unwrap().and_utc()
}

async fn february_invoice(
    env: &TestEnv,
    subscription_id: SubscriptionId,
) -> meteroid_store::domain::Invoice {
    env.get_invoices(subscription_id)
        .await
        .into_iter()
        .find(|i| i.invoice_date == feb(1) && i.invoice_type == InvoiceType::Recurring)
        .expect("the February invoice")
}

async fn finalize_february(
    env: &TestEnv,
    subscription_id: SubscriptionId,
) -> meteroid_store::StoreResult<()> {
    let draft = february_invoice(env, subscription_id).await;
    env.services()
        .finalize_invoice(Actor::System, draft.id, TENANT_ID)
        .await
        .map(drop)
}

async fn january_bases(env: &TestEnv, agreement_id: VolumeAgreementId) -> Vec<Decimal> {
    VolumeAgreementBasisRow::of_window(&mut env.conn().await, agreement_id, jan(1))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.quantity)
        .collect()
}

/// A plan of a 10.00 monthly fee and no SMS.
async fn fee_plan(env: &TestEnv) -> PlanVersionId {
    let version_id = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Platform", version_id)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform Fee",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            dec!(10),
        )])
        .seed(&mut env.conn().await)
        .await
        .unwrap();
    version_id
}

/// `units` SMS in January for every customer: the mock reads usage per metric and window.
async fn env_with_january_usage(units: Decimal) -> TestEnv {
    let (start, end) = (
        jan(1).and_time(NaiveTime::MIN),
        feb(1).and_time(NaiveTime::MIN),
    );
    let data = HashMap::from([(
        MockUsageDataParams {
            metric_id: METRIC_BANDWIDTH,
            period_start: start,
            period_end: end,
        },
        UsageData {
            data: vec![GroupedUsageData {
                value: units,
                dimensions: HashMap::new(),
            }],
            period: UsagePeriod { start, end },
        },
    )]);
    let env =
        test_env_with_seed_and_usage(SeedLevel::PLANS, Arc::new(MockUsageClient { data })).await;
    env.set_now(jan(1).and_hms_opt(1, 0, 0).unwrap().and_utc());
    env
}

/// SMS at 0.07 up to 500,000, 0.06 from it, the whole volume at its bracket.
async fn sms_plan(env: &TestEnv) -> PlanVersionId {
    let version_id = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "SMS", version_id)
        .components(vec![SeedComp::usage(
            PriceComponentId::new(),
            "SMS",
            PRODUCT_BANDWIDTH_ID,
            METRIC_BANDWIDTH,
            PriceId::new(),
            DieselBillingPeriodEnum::Monthly,
            UsagePricingModel::Volume {
                tiers: vec![
                    TierRow {
                        first_unit: 0,
                        rate: dec!(0.07),
                        flat_fee: None,
                        flat_cap: None,
                    },
                    TierRow {
                        first_unit: 500_000,
                        rate: dec!(0.06),
                        flat_fee: None,
                        flat_cap: None,
                    },
                ],
                block_size: None,
            },
        )])
        .seed(&mut env.conn().await)
        .await
        .unwrap();
    version_id
}

async fn subscribe(env: &TestEnv, customer: CustomerId, plan: PlanVersionId) -> SubscriptionId {
    subscription()
        .customer(customer)
        .plan_version(plan)
        .start_date(jan(1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await
}

async fn agreement(env: &TestEnv, members: &[SubscriptionId]) -> VolumeAgreementId {
    let mut conn = env.conn().await;
    let id = VolumeAgreementId::new();
    diesel::insert_into(diesel_models::schema::volume_agreement::table)
        .values(&VolumeAgreementRow {
            id,
            tenant_id: TENANT_ID,
            name: "Group deal".to_string(),
            currency: "EUR".to_string(),
            cadence: DieselBillingPeriodEnum::Monthly,
            billing_day_anchor: 1,
            start_date: jan(1),
            end_date: None,
            owner_customer_id: None,
            archived_at: None,
            created_at: Utc::now(),
            created_by: Uuid::nil(),
            updated_at: None,
        })
        .execute(&mut conn)
        .await
        .unwrap();
    diesel::insert_into(diesel_models::schema::volume_agreement_metric::table)
        .values(&VolumeAgreementMetricRow {
            agreement_id: id,
            tenant_id: TENANT_ID,
            billable_metric_id: METRIC_BANDWIDTH,
        })
        .execute(&mut conn)
        .await
        .unwrap();
    let rows: Vec<VolumeAgreementMemberRow> = members
        .iter()
        .map(|subscription_id| VolumeAgreementMemberRow {
            id: VolumeAgreementMemberId::new(),
            tenant_id: TENANT_ID,
            agreement_id: id,
            subscription_id: *subscription_id,
            from_date: jan(1),
            until_date: None,
            created_at: Utc::now(),
        })
        .collect();
    diesel::insert_into(diesel_models::schema::volume_agreement_member::table)
        .values(&rows)
        .execute(&mut conn)
        .await
        .unwrap();
    id
}

/// What the subscription's invoice closing January bills for its SMS, and its status.
async fn january_sms(env: &TestEnv, subscription_id: SubscriptionId) -> (i64, InvoiceStatusEnum) {
    let invoices = env.get_invoices(subscription_id).await;
    let invoice = invoices
        .iter()
        .find(|i| {
            i.invoice_type == InvoiceType::Recurring
                && i.line_items
                    .iter()
                    .any(|l| l.metric_id == Some(METRIC_BANDWIDTH))
        })
        .unwrap_or_else(|| {
            panic!(
                "no February invoice: {:?}",
                invoices
                    .iter()
                    .map(|i| (i.invoice_date, i.invoice_type.clone(), i.status))
                    .collect::<Vec<_>>()
            )
        });
    let line = invoice
        .line_items
        .iter()
        .find(|l| l.metric_id == Some(METRIC_BANDWIDTH))
        .expect("the SMS line");
    (line.amount_subtotal, invoice.status)
}

/// Two accounts of 400,000 SMS under one agreement are each billed at the 800,000 bracket:
/// 24,000.00 each, not 28,000.00 as the account alone is. The first finalization closes the window.
/// Rules: R-180
#[tokio::test]
async fn members_are_priced_at_the_bracket_of_their_combined_volume() {
    let env = env_with_january_usage(dec!(400000)).await;
    let plan = sms_plan(&env).await;
    let mut members = Vec::new();
    for customer in [CUST_SPOTIFY_ID, CUST_UBER_ID] {
        members.push(subscribe(&env, customer, plan).await);
    }
    let alone = subscribe(&env, CUST_COMODO_ID, plan).await;
    let agreement_id = agreement(&env, &members).await;

    env.run_until(feb(3)).await;

    for member in &members {
        assert_eq!(
            january_sms(&env, *member).await,
            (2_400_000, InvoiceStatusEnum::Finalized)
        );
    }
    assert_eq!(january_sms(&env, alone).await.0, 2_800_000);

    let bases = VolumeAgreementBasisRow::of_window(&mut env.conn().await, agreement_id, jan(1))
        .await
        .unwrap();
    assert_eq!(bases.len(), 1);
    assert_eq!(bases[0].quantity, dec!(800000));
    assert_eq!(bases[0].period_end, feb(1));
}

/// A member's invoice waits for the window's close: its end plus the longest grace of the members'
/// entities, refused by hand before it.
#[tokio::test]
async fn a_member_invoice_is_finalized_once_its_window_closes() {
    let env = env_with_january_usage(dec!(400000)).await;
    let plan = sms_plan(&env).await;
    let a = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let b = subscribe(&env, CUST_UBER_ID, plan).await;
    agreement(&env, &[a, b]).await;

    env.run_until(feb(1)).await;
    let (amount, status) = january_sms(&env, a).await;
    assert_eq!(amount, 2_400_000, "priced live at the 800,000 bracket");
    assert_eq!(status, InvoiceStatusEnum::Draft);

    let draft = env
        .get_invoices(a)
        .await
        .into_iter()
        .find(|i| i.invoice_date == feb(1))
        .unwrap();
    let refused = env
        .services()
        .finalize_invoice(Actor::System, draft.id, TENANT_ID)
        .await
        .expect_err("finalized before the close");
    assert!(
        format!("{refused:?}").contains("waits for its volume agreement"),
        "{refused:?}"
    );
}

/// A late January event counts in its member's own quantity only: the second member is finalized
/// at the closed 800,000, 400,001 × 0.06 = 24,000.06, and the basis stays as written.
/// Rules: R-180
#[tokio::test]
async fn usage_arriving_after_the_close_counts_only_in_its_members_quantity() {
    let usage = MutableMockUsageClient::new();
    set_january(&usage, dec!(400000));
    let env = env_reading(&usage).await;
    let plan = sms_plan(&env).await;
    let a = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let b = subscribe(&env, CUST_UBER_ID, plan).await;
    let agreement_id = agreement(&env, &[a, b]).await;
    env.run_until(feb(1)).await;
    env.set_now(after_the_close());

    finalize_february(&env, a)
        .await
        .expect("the first member closes January");
    set_january(&usage, dec!(400001));
    finalize_february(&env, b)
        .await
        .expect("a later member reads the closed basis");

    assert_eq!(
        january_sms(&env, a).await,
        (2_400_000, InvoiceStatusEnum::Finalized)
    );
    assert_eq!(
        january_sms(&env, b).await,
        (2_400_006, InvoiceStatusEnum::Finalized)
    );
    assert_eq!(january_bases(&env, agreement_id).await, vec![dec!(800000)]);
}

/// Two members finalized at the same moment: the window closes once, and both price at it.
/// Rules: R-180
#[tokio::test]
async fn two_members_finalizing_at_once_close_the_window_once() {
    let usage = MutableMockUsageClient::new();
    set_january(&usage, dec!(400000));
    let env = env_reading(&usage).await;
    let plan = sms_plan(&env).await;
    let a = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let b = subscribe(&env, CUST_UBER_ID, plan).await;
    let agreement_id = agreement(&env, &[a, b]).await;
    env.run_until(feb(1)).await;
    env.set_now(after_the_close());

    let (first, second) = tokio::join!(finalize_february(&env, a), finalize_february(&env, b));
    first.expect("finalized");
    second.expect("finalized");

    for member in [a, b] {
        assert_eq!(
            january_sms(&env, member).await,
            (2_400_000, InvoiceStatusEnum::Finalized)
        );
    }
    assert_eq!(january_bases(&env, agreement_id).await, vec![dec!(800000)]);
}

/// Members whose customers consolidate close their window before being merged: the basis is
/// written, each member bills the 800,000 bracket and records it, a sibling its own 400,000.
/// Rules: R-180
#[tokio::test]
async fn members_consolidated_with_their_siblings_close_the_window() {
    let env = env_with_january_usage(dec!(400000)).await;
    env.set_consolidate_recurring_invoices(true).await;
    let plan = sms_plan(&env).await;
    let members = [
        subscribe(&env, CUST_SPOTIFY_ID, plan).await,
        subscribe(&env, CUST_UBER_ID, plan).await,
    ];
    let siblings = [
        subscribe(&env, CUST_SPOTIFY_ID, plan).await,
        subscribe(&env, CUST_UBER_ID, plan).await,
    ];
    let agreement_id = agreement(&env, &members).await;

    env.run_until(feb(3)).await;

    for member in members {
        assert_eq!(january_sms(&env, member).await.0, 2_400_000);
        let merged = february_invoice(&env, member).await;
        assert!(
            merged.consolidated_into_invoice_id.is_some(),
            "merged with its sibling"
        );
        let recorded =
            VolumeAgreementInvoiceBasisRow::of_invoice(&mut env.conn().await, TENANT_ID, merged.id)
                .await
                .unwrap();
        assert_eq!(
            recorded
                .iter()
                .map(|row| (row.agreement_id, row.period_start, row.quantity))
                .collect::<Vec<_>>(),
            vec![(agreement_id, jan(1), dec!(800000))]
        );
    }
    for sibling in siblings {
        assert_eq!(january_sms(&env, sibling).await.0, 2_800_000);
    }
    assert_eq!(january_bases(&env, agreement_id).await, vec![dec!(800000)]);
}

/// A non-member sibling whose grace ends first waits with its customer's member for the window to
/// close, 72 hours after January from the other member's entity: the customer gets one invoice.
/// Rules: R-180
#[tokio::test]
async fn a_sibling_waits_for_its_members_window_and_merges_with_it() {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::schema::customer::dsl as c;
    use meteroid_store::domain::InvoicingEntityNew;
    use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;

    let env = env_with_january_usage(dec!(400000)).await;
    env.set_consolidate_recurring_invoices(true).await;
    let slower = env
        .store()
        .create_invoicing_entity(
            InvoicingEntityNew {
                legal_name: Some("Slower Entity".to_string()),
                grace_period_hours: Some(72),
                ..Default::default()
            },
            TENANT_ID,
            ORGANIZATION_ID,
        )
        .await
        .expect("a second entity")
        .id;
    diesel::update(c::customer.filter(c::id.eq(CUST_UBER_ID)))
        .set(c::invoicing_entity_id.eq(slower))
        .execute(&mut env.conn().await)
        .await
        .expect("Uber billed by the slower entity");
    let plan = sms_plan(&env).await;
    let member = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let sibling = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let other = subscribe(&env, CUST_UBER_ID, plan).await;
    agreement(&env, &[member, other]).await;

    env.run_until(feb(2)).await;
    let waiting = february_invoice(&env, sibling).await;
    assert_eq!(
        (waiting.status, waiting.consolidated_into_invoice_id),
        (InvoiceStatusEnum::Draft, None),
        "the sibling waits for the window"
    );

    env.run_until(feb(5)).await;
    let merged = february_invoice(&env, member)
        .await
        .consolidated_into_invoice_id
        .expect("the member merged");
    assert_eq!(
        february_invoice(&env, sibling)
            .await
            .consolidated_into_invoice_id,
        Some(merged),
        "one invoice for the customer"
    );
    assert_eq!(january_sms(&env, member).await.0, 2_400_000);
    assert_eq!(january_sms(&env, sibling).await.0, 2_800_000);
}

/// A subscription whose January invoice was merged into its customer's consolidated invoice was
/// billed for January: joining from January is refused, as for an invoice issued alone, unless
/// the consolidated invoice was voided.
/// Rules: R-180
#[tokio::test]
async fn a_join_backdated_over_a_consolidated_invoice_is_refused() {
    let env = env_with_january_usage(dec!(400000)).await;
    env.set_consolidate_recurring_invoices(true).await;
    let plan = sms_plan(&env).await;
    let joiner = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let member = subscribe(&env, CUST_UBER_ID, plan).await;
    env.run_until(feb(3)).await;
    let agreement_id = agreement(&env, &[member]).await;

    let merged = february_invoice(&env, joiner).await;
    assert_eq!(
        merged.status,
        InvoiceStatusEnum::Draft,
        "a merged draft stays one"
    );
    let parent = merged
        .consolidated_into_invoice_id
        .expect("merged with its sibling");
    let mut conn = env.conn().await;
    let agreement = VolumeAgreementRow::find(&mut conn, TENANT_ID, agreement_id)
        .await
        .unwrap();

    let refused = join_from_january(&mut conn, &agreement, joiner)
        .await
        .expect_err("January was billed");
    assert!(
        format!("{refused:?}").contains("join from the next period"),
        "{refused:?}"
    );

    diesel::sql_query("UPDATE invoice SET status = 'VOID' WHERE id = $1")
        .bind::<diesel::sql_types::Uuid, _>(parent)
        .execute(&mut conn)
        .await
        .unwrap();
    join_from_january(&mut conn, &agreement, joiner)
        .await
        .expect("a voided consolidated invoice billed nothing");
}

async fn join_from_january(
    conn: &mut diesel_models::PgConn,
    agreement: &VolumeAgreementRow,
    subscription_id: SubscriptionId,
) -> meteroid_store::StoreResult<()> {
    meteroid_store::services::volume_agreements::check_member(
        conn,
        TENANT_ID,
        agreement,
        &[METRIC_BANDWIDTH],
        subscription_id,
        jan(1),
        None,
    )
    .await
}

/// A member leaving mid-window is billed at once at the live volume of that instant, recorded
/// with the invoice closing its period: 400,000 of an 800,000 pool, 24,000.00. That period had no
/// invoice yet, so it is the period's own, not a final one (R-016).
/// Rules: R-180
#[tokio::test]
async fn a_leavers_final_invoice_records_the_live_basis_it_was_priced_at() {
    let usage = MutableMockUsageClient::new();
    usage.set_usage_for_any_nonempty_window(METRIC_BANDWIDTH, sms(dec!(400000)));
    let env = env_reading(&usage).await;
    let plan = sms_plan(&env).await;
    let leaver = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let stayer = subscribe(&env, CUST_UBER_ID, plan).await;
    let agreement_id = agreement(&env, &[leaver, stayer]).await;
    env.set_now(jan(10).and_hms_opt(14, 0, 0).unwrap().and_utc());

    env.services()
        .cancel_subscription(
            Actor::System,
            leaver,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Immediate,
        )
        .await
        .expect("cancelled");
    env.run_until(jan(12)).await;

    let invoices = env.get_invoices(leaver).await;
    let final_invoice = invoices
        .iter()
        .find(|i| i.invoice_type == InvoiceType::Recurring)
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "the invoice closing the leaver's period: {:?}",
                invoices
                    .iter()
                    .map(|i| (i.invoice_date, i.invoice_type.clone(), i.status))
                    .collect::<Vec<_>>()
            )
        });
    assert_eq!(final_invoice.status, InvoiceStatusEnum::Finalized);
    let sms_line = final_invoice
        .line_items
        .iter()
        .find(|l| l.metric_id == Some(METRIC_BANDWIDTH))
        .expect("the SMS line");
    assert_eq!(sms_line.amount_subtotal, 2_400_000);
    let recorded = VolumeAgreementInvoiceBasisRow::of_invoice(
        &mut env.conn().await,
        TENANT_ID,
        final_invoice.id,
    )
    .await
    .unwrap();
    assert_eq!(
        recorded
            .iter()
            .map(|row| (
                row.agreement_id,
                row.period_start,
                row.period_end,
                row.quantity
            ))
            .collect::<Vec<_>>(),
        vec![(agreement_id, jan(1), feb(1), dec!(800000))]
    );
}

/// A plan change giving a member a second fee on the customer's SMS, which another member of
/// that customer already pools, would count the customer twice: refused naming the agreement.
/// Rules: R-180
#[tokio::test]
async fn a_plan_change_counting_a_customer_twice_is_refused() {
    let env = env_with_january_usage(dec!(400000)).await;
    let plan = sms_plan(&env).await;
    let platform = fee_plan(&env).await;
    let pooled = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let other = subscribe(&env, CUST_SPOTIFY_ID, platform).await;
    agreement(&env, &[pooled, other]).await;

    let refused = env
        .services()
        .schedule_plan_change(Actor::System, other, TENANT_ID, plan, vec![])
        .await
        .expect_err("the customer would count twice");
    let message = format!("{refused:?}");
    assert!(
        message.contains("reads the same customer's usage")
            && message.contains("Group deal")
            && message.contains("leave the agreement first"),
        "{message}"
    );
}

/// A member's running total prices its usage at the pool, as its invoice does: 400,000 of an
/// 800,000 pool is 24,000.00 so far, as invoiced; a subscription alone shows 28,000.00.
/// Rules: R-180
#[tokio::test]
async fn a_members_running_total_prices_at_the_pool_as_its_invoice() {
    let usage = MutableMockUsageClient::new();
    usage.set_usage_for_any_nonempty_window(METRIC_BANDWIDTH, sms(dec!(400000)));
    let env = env_reading(&usage).await;
    let plan = sms_plan(&env).await;
    let a = subscribe(&env, CUST_SPOTIFY_ID, plan).await;
    let b = subscribe(&env, CUST_UBER_ID, plan).await;
    let alone = subscribe(&env, CUST_COMODO_ID, plan).await;
    agreement(&env, &[a, b]).await;
    env.set_now(jan(20).and_hms_opt(1, 0, 0).unwrap().and_utc());

    let so_far = |subscription_id| {
        let env = &env;
        async move {
            let details = env
                .store()
                .get_subscription_details(TENANT_ID, subscription_id)
                .await
                .unwrap();
            let running = env
                .services()
                .subscription_running_total(&details)
                .await
                .unwrap();
            running
                .metrics
                .into_iter()
                .find(|metric| metric.metric.id == METRIC_BANDWIDTH)
                .expect("the SMS metric")
                .costs
                .into_iter()
                .map(|cost| cost.amount)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(so_far(a).await, vec![dec!(24000)]);
    assert_eq!(so_far(alone).await, vec![dec!(28000)]);

    env.run_until(feb(3)).await;
    assert_eq!(january_sms(&env, a).await.0, 2_400_000);
}
