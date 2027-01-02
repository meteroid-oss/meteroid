//! A customer's timezone (ADR-0029): its default, its changes, SQL agreeing with Rust, and
//! renewals, cancellations, usage and trials counted in the customer's days.

use std::str::FromStr;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerId, PlanId, PlanVersionId, PriceComponentId, PriceId};
use common_domain::timezone::Timezone;
use common_domain::timezone_history::{TimezoneHistory, TimezoneSwitch};
use diesel::sql_types::{Array, Date, Text, Timestamptz};
use diesel_models::enums::{BillingPeriodEnum, SubscriptionStatusEnum};
use diesel_models::run::RunQueryDsl;
use meteroid_domain::credit::GrantClassification;
use meteroid_domain::enums::{CustomerType, InvoiceStatusEnum};
use meteroid_domain::errors::StoreError;
use meteroid_domain::{
    CustomerNew, CustomerPatch, CustomerTaxStatus, Invoice, InvoicingEntityPatch,
    TimezoneChangeRequest,
};
use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
use meteroid_store::repositories::credit::customer_credit::DEFAULT_PRIORITY;
use meteroid_store::repositories::credit::customer_credit_wallets::FundCustomerCreditWallet;
use meteroid_store::repositories::customers::CustomersInterface;
use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use reqwest::StatusCode;
use rstest::rstest;
use rust_decimal::Decimal;
use serde_json::json;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp};
use crate::harness::{
    SubscriptionAssertExt, TestEnv, subscription, test_env, test_env_with_seed_and_usage,
};
use crate::helpers::credit_recompute::{Events, plain};
use crate::helpers::rest_v2;
use crate::meteroid_it::container::SeedLevel;

pub(crate) fn zone(name: &str) -> Timezone {
    name.parse().unwrap()
}

fn customer_new(alias: &str, timezone: Option<Timezone>) -> CustomerNew {
    CustomerNew {
        timezone,
        name: alias.to_string(),
        alias: Some(alias.to_string()),
        billing_email: None,
        invoicing_emails: vec![],
        phone: None,
        currency: Some("EUR".to_string()),
        billing_address: None,
        shipping_address: None,
        invoicing_entity_id: None,
        force_created_date: None,
        vat_number: None,
        legal_number: None,
        buyer_reference: None,
        electronic_address: None,
        custom_taxes: vec![],
        tax_status: CustomerTaxStatus::Taxable,
        exemption_reason: None,
        connected_account_id: None,
        custom_properties: serde_json::json!({}),
        preferred_locales: vec![],
        customer_type: CustomerType::Company,
        first_name: None,
        last_name: None,
    }
}

pub(crate) fn moving(id: CustomerId, change: Option<TimezoneChangeRequest>) -> CustomerPatch {
    CustomerPatch {
        scheduled_timezone_change: Some(change),
        id,
        name: None,
        alias: None,
        billing_email: None,
        invoicing_emails: None,
        phone: None,
        currency: None,
        billing_address: None,
        shipping_address: None,
        invoicing_entity_id: None,
        vat_number: None,
        legal_number: None,
        buyer_reference: None,
        electronic_address: None,
        custom_taxes: None,
        current_payment_method_id: None,
        tax_status: None,
        exemption_reason: None,
        connected_account_id: None,
        custom_properties: None,
        preferred_locales: None,
        customer_type: None,
        first_name: None,
        last_name: None,
    }
}

#[rstest]
#[tokio::test]
async fn a_new_customer_takes_its_entitys_timezone_unless_given_one(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let insert = |alias: &'static str, zone: Option<Timezone>| {
        let store = env.store().clone();
        async move {
            store
                .insert_customer(Actor::System, customer_new(alias, zone), TENANT_ID)
                .await
                .expect("a customer")
                .timezone_history
        }
    };

    assert_eq!(insert("before", None).await, TimezoneHistory::UTC);

    env.store()
        .patch_invoicing_entity(
            Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                timezone: Some(zone("Europe/Istanbul")),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .expect("the entity's default");

    assert_eq!(
        insert("istanbul", None).await,
        TimezoneHistory::from(zone("Europe/Istanbul"))
    );
    assert_eq!(
        insert("new-york", Some(zone("America/New_York"))).await,
        TimezoneHistory::from(zone("America/New_York"))
    );
    let earlier = env
        .store()
        .find_customer_by_alias("before".to_string(), TENANT_ID)
        .await
        .expect("the customer created first");
    assert_eq!(
        earlier.timezone_history,
        TimezoneHistory::UTC,
        "a change of the entity's default reaches new customers only"
    );
}

#[rstest]
#[tokio::test]
async fn a_customer_moves_at_once_until_it_is_billed_then_from_a_later_day(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let patch = |change: Option<TimezoneChangeRequest>| {
        let store = env.store().clone();
        async move {
            store
                .patch_customer(Actor::System, TENANT_ID, moving(CUST_UBER_ID, change))
                .await
        }
    };
    let to = |name: &str, effective_on: Option<NaiveDate>| {
        Some(TimezoneChangeRequest {
            timezone: zone(name),
            effective_on,
        })
    };

    let moved = patch(to("Asia/Kathmandu", None))
        .await
        .expect("not billed yet")
        .expect("patched");
    assert_eq!(
        moved.timezone_history,
        TimezoneHistory::from(zone("Asia/Kathmandu")),
        "a customer nothing has counted a day of yet moves at once"
    );

    subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap())
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let now = common_clock::now();
    let kathmandu = TimezoneHistory::from(zone("Asia/Kathmandu"));
    let earliest = kathmandu.earliest_switch_day(now, zone("America/St_Johns"));
    let today = kathmandu.day_of(now);

    let refused = patch(to("America/St_Johns", Some(today)))
        .await
        .expect_err("today has started in Kathmandu");
    assert!(
        matches!(refused.current_context(), StoreError::InvalidArgument(message)
            if message.contains(&earliest.to_string())),
        "{refused:?}"
    );

    let scheduled = patch(to("America/St_Johns", None))
        .await
        .expect("scheduled for the earliest day")
        .expect("patched");
    assert_eq!(scheduled.timezone_at(now), zone("Asia/Kathmandu"));
    assert_eq!(
        scheduled.scheduled_timezone_change(now),
        Some(TimezoneSwitch {
            timezone: zone("America/St_Johns"),
            effective_on: earliest,
        })
    );

    let cancelled = patch(None).await.expect("cancelled").expect("patched");
    assert_eq!(cancelled.timezone_history, kathmandu);
    assert_eq!(cancelled.scheduled_timezone_change(now), None);
}

#[derive(diesel::QueryableByName)]
struct Day {
    #[diesel(sql_type = Date)]
    day: NaiveDate,
}

/// A zone the server cannot read is refused when saved, never met by a sweep over every tenant.
#[rstest]
#[tokio::test]
async fn postgres_refuses_a_customer_in_a_zone_it_cannot_read(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let mut conn = env.conn().await;
    let set = |sql: &'static str| {
        diesel::sql_query(sql).bind::<diesel::sql_types::Uuid, _>(CUST_UBER_ID.as_uuid())
    };
    let refused = set("UPDATE customer SET timezone = 'Mars/Olympus' WHERE id = $1")
        .execute(&mut conn)
        .await;
    assert!(refused.is_err(), "the latest zone is checked");
    let refused = set(
        "UPDATE customer SET timezone = 'Asia/Tokyo', \
         timezone_history = '[{\"timezone\": \"Mars/Olympus\", \"valid_until\": \"2030-01-01T00:00:00Z\"}]' \
         WHERE id = $1",
    )
    .execute(&mut conn)
    .await;
    assert!(refused.is_err(), "an earlier zone is checked");
    set("UPDATE customer SET timezone = 'Asia/Tokyo' WHERE id = $1")
        .execute(&mut conn)
        .await
        .expect("a zone the server reads is kept");
}

/// Postgres and Rust carry separate copies of the timezone database: they must agree on every
/// zone's days, around every change of offset from 2000 to 2040 and on a sample of other days.
#[rstest]
#[tokio::test]
async fn postgres_counts_every_zones_days_as_rust_does(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let mut conn = env.conn().await;
    for timezone in Timezone::all() {
        let instants = instants_to_check(timezone);
        let days: Vec<Day> = diesel::sql_query(
            "SELECT billing_day($1, at) AS day FROM unnest($2::timestamptz[]) WITH ORDINALITY AS t(at, n) ORDER BY n",
        )
        .bind::<Text, _>(timezone.name())
        .bind::<Array<Timestamptz>, _>(&instants)
        .load(&mut conn)
        .await
        .unwrap_or_else(|error| panic!("{timezone}: {error}"));
        for (at, Day { day }) in instants.iter().zip(days) {
            assert_eq!(day, timezone.day_of(*at), "{timezone} at {at}");
        }
    }
}

fn instants_to_check(timezone: Timezone) -> Vec<DateTime<Utc>> {
    let mut instants = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
    let mut n = 0;
    while d < NaiveDate::from_ymd_opt(2040, 1, 1).unwrap() {
        let start = timezone.start_of(d);
        let next = d.succ_opt().unwrap();
        let length = timezone.start_of(next) - start;
        if length != TimeDelta::days(1) || n % 37 == 0 {
            instants.extend([
                start - TimeDelta::seconds(1),
                start,
                start + TimeDelta::hours(12),
            ]);
        }
        d = next;
        n += 1;
    }
    instants
}

fn utc(at: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(at)
        .expect("an RFC 3339 instant")
        .with_timezone(&Utc)
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

async fn lives_in(env: &TestEnv, customer: CustomerId, name: &str) {
    let change = TimezoneChangeRequest {
        timezone: zone(name),
        effective_on: None,
    };
    env.store()
        .patch_customer(Actor::System, TENANT_ID, moving(customer, Some(change)))
        .await
        .expect("not billed yet");
}

/// Lives at `at` as the workers would: due cycles, deadlines and their outbox work run until
/// nothing is left.
async fn live_at(env: &TestEnv, at: DateTime<Utc>) {
    env.set_now(at);
    for _ in 0..50 {
        let customers = env.run_billing_controller().await;
        env.run_outbox_and_orchestration().await;
        if customers == 0 {
            return;
        }
    }
    panic!("billing at {at} never settled");
}

const MONTHLY_FEE_CENTS: i64 = 2_000;

async fn monthly_plan(env: &TestEnv) -> PlanVersionId {
    let version_id = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Monthly", version_id)
        .components(vec![SeedComp::rate(
            PriceComponentId::new(),
            "Platform Fee",
            PRODUCT_PLATFORM_FEE_ID,
            PriceId::new(),
            BillingPeriodEnum::Monthly,
            Decimal::new(MONTHLY_FEE_CENTS, 2),
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("seeding the plan");
    version_id
}

/// Usage Alpha's API calls each invoice bills, by the first day of the usage they bill.
fn calls_billed(invoices: &[Invoice]) -> Vec<(NaiveDate, NaiveDate, Decimal)> {
    let mut calls: Vec<_> = invoices
        .iter()
        .filter(|invoice| invoice.status != InvoiceStatusEnum::Void)
        .flat_map(|invoice| &invoice.line_items)
        .filter(|line| line.metric_id == Some(METRIC_BANDWIDTH))
        .map(|line| {
            (
                line.start_date,
                line.end_date,
                line.quantity.unwrap_or_default(),
            )
        })
        .collect();
    calls.sort();
    calls
}

/// Istanbul is UTC+3: started on Jan 31, the subscription renews on Feb 28 at local midnight,
/// 21:00 UTC on Feb 27, and each invoice is dated the local day it is issued.
#[tokio::test]
async fn an_istanbul_customer_renews_at_its_local_midnight() {
    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "Europe/Istanbul").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-01-20T09:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2027, 1, 31))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    env.run_until(day(2027, 2, 27)).await;
    live_at(&env, utc("2027-02-27T20:59:00Z")).await;
    let waiting = env.get_subscription(id).await;
    assert_eq!(
        (waiting.current_period_start, waiting.current_period_end),
        (day(2027, 1, 31), Some(day(2027, 2, 28))),
        "Feb 27, 23:59 in Istanbul"
    );
    let opening = env.get_invoices(id).await;
    assert_eq!(
        opening
            .iter()
            .map(|i| (i.billing_period_start, i.invoice_date, i.status))
            .collect::<Vec<_>>(),
        vec![(
            day(2027, 1, 31),
            day(2027, 1, 31),
            InvoiceStatusEnum::Finalized
        )],
        "issued at 01:00 on Jan 31 in Istanbul, still Jan 30 in UTC"
    );

    live_at(&env, utc("2027-02-27T21:01:00Z")).await;
    let renewed = env.get_subscription(id).await;
    assert_eq!(
        (renewed.current_period_start, renewed.current_period_end),
        (day(2027, 2, 28), Some(day(2027, 3, 31)))
    );
    let mut invoices = env.get_invoices(id).await;
    invoices.sort_by_key(|i| i.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|i| (i.billing_period_start, i.invoice_date, i.total, i.status))
            .collect::<Vec<_>>(),
        vec![
            (
                day(2027, 1, 31),
                day(2027, 1, 31),
                MONTHLY_FEE_CENTS,
                InvoiceStatusEnum::Finalized
            ),
            (
                day(2027, 2, 28),
                day(2027, 2, 28),
                MONTHLY_FEE_CENTS,
                InvoiceStatusEnum::Finalized
            ),
        ],
        "renewed and issued at 00:01 on Feb 28 in Istanbul, still Feb 27 in UTC"
    );
    let renewal = &invoices[1];
    assert!(
        renewal
            .line_items
            .iter()
            .all(|line| (line.start_date, line.end_date) == (day(2027, 2, 28), day(2027, 3, 31))),
        "{:?}",
        renewal.line_items
    );
}

/// New York is UTC-5 in winter and UTC-4 from Mar 14 to Nov 7, 2027: a monthly subscription from
/// Mar 1 renews on Apr 1 at 04:00 UTC and on Dec 1 at 05:00 UTC, each at local midnight, and
/// every period runs from the 1st to the 1st.
#[tokio::test]
async fn a_new_york_customer_renews_at_its_local_midnight_across_daylight_saving() {
    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    live_at(&env, utc("2027-04-01T03:59:00Z")).await;
    let waiting = env.get_subscription(id).await;
    assert_eq!(
        (waiting.current_period_start, waiting.current_period_end),
        (day(2027, 3, 1), Some(day(2027, 4, 1))),
        "Mar 31, 23:59 in New York summer time"
    );
    live_at(&env, utc("2027-04-01T04:01:00Z")).await;
    let renewed = env.get_subscription(id).await;
    assert_eq!(
        (renewed.current_period_start, renewed.current_period_end),
        (day(2027, 4, 1), Some(day(2027, 5, 1))),
        "Apr 1, 00:01 in New York summer time, still Mar 31 by its winter offset"
    );

    // Nothing falls due between renewals, so the clock jumps from one to the next.
    for month in 5..=11 {
        live_at(&env, utc(&format!("2027-{month:02}-01T04:01:00Z"))).await;
    }
    live_at(&env, utc("2027-12-01T04:59:00Z")).await;
    let waiting = env.get_subscription(id).await;
    assert_eq!(
        (waiting.current_period_start, waiting.current_period_end),
        (day(2027, 11, 1), Some(day(2027, 12, 1))),
        "Nov 30, 23:59 in New York winter time, already Dec 1 by its summer offset"
    );
    live_at(&env, utc("2027-12-01T05:01:00Z")).await;
    let renewed = env.get_subscription(id).await;
    assert_eq!(
        (renewed.current_period_start, renewed.current_period_end),
        (day(2027, 12, 1), Some(day(2028, 1, 1))),
        "Dec 1, 00:01 in New York winter time"
    );

    let mut invoices = env.get_invoices(id).await;
    invoices.sort_by_key(|i| i.billing_period_start);
    let firsts: Vec<NaiveDate> = (3..=12).map(|month| day(2027, month, 1)).collect();
    assert_eq!(
        invoices
            .iter()
            .map(|i| (i.billing_period_start, i.invoice_date))
            .collect::<Vec<_>>(),
        firsts
            .iter()
            .map(|&first| (first, first))
            .collect::<Vec<_>>(),
        "one invoice a month, issued on the 1st in New York"
    );
    for invoice in &invoices {
        let start = invoice.billing_period_start;
        let end = start.checked_add_months(chrono::Months::new(1)).unwrap();
        assert!(
            invoice
                .line_items
                .iter()
                .all(|line| (line.start_date, line.end_date) == (start, end)),
            "{start}: {:?}",
            invoice.line_items
        );
    }
}

/// Cancelled at the end of its period, 21:00 UTC on Feb 27, an Istanbul subscription still bills
/// its last in-arrears fee on Feb 28 in the home outlook.
#[tokio::test]
async fn the_outlook_bills_an_istanbul_cancellations_last_arrears_fee() {
    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "Europe/Istanbul").await;
    let version_id = PlanVersionId::new();
    PlanSeed::new(PlanId::new(), "Arrears", version_id)
        .components(vec![SeedComp::extra_recurring(
            PriceComponentId::new(),
            "Support",
            PRODUCT_RECURRING_ARREARS_ID,
            PriceId::new(),
            BillingPeriodEnum::Monthly,
            Decimal::new(MONTHLY_FEE_CENTS, 2),
            1,
            meteroid_domain::enums::BillingType::Arrears,
        )])
        .seed(&mut env.conn().await)
        .await
        .expect("seeding the plan");
    env.set_now(utc("2027-01-20T09:00:00Z"));
    let id = subscription()
        .plan_version(version_id)
        .start_date(day(2027, 1, 31))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.run_until(day(2027, 2, 10)).await;
    live_at(&env, utc("2027-02-10T09:00:00Z")).await;
    env.services()
        .cancel_subscription(
            Actor::System,
            id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::EndOfBillingPeriod,
        )
        .await
        .expect("cancelled at the period's end");

    let outlook = env
        .services()
        .home_outlook(
            TENANT_ID,
            &meteroid_domain::home_rows::HomeRows::all(),
            false,
        )
        .await
        .expect("the outlook");
    let billed: Vec<(NaiveDate, i64)> = outlook
        .invoicing
        .expect("its invoicing")
        .days
        .iter()
        .filter(|d| d.amount != 0)
        .map(|d| (d.date, d.amount))
        .collect();
    assert_eq!(billed, vec![(day(2027, 2, 28), MONTHLY_FEE_CENTS)]);
}

/// At 03:00 UTC on Mar 11 it is 22:00 on Mar 10 in New York: a cancellation then ends the
/// subscription on Mar 10, and its last invoice bills the calls made up to the cancellation,
/// dated Mar 10.
#[tokio::test]
async fn a_new_york_cancellation_at_night_ends_on_the_local_day() {
    let events = Events::default();
    let env = test_env_with_seed_and_usage(SeedLevel::PLANS, events.usage_client()).await;
    // A negative grace settles a termination inline.
    env.set_consolidate_and_grace(false, -1).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-10T20:00:00Z").naive_utc(),
        plain(5),
    );
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-11T02:00:00Z").naive_utc(),
        plain(7),
    );
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-11T04:00:00Z").naive_utc(),
        plain(300),
    );

    env.run_until(day(2027, 3, 10)).await;
    live_at(&env, utc("2027-03-11T03:00:00Z")).await;
    env.services()
        .cancel_subscription(
            Actor::System,
            id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Immediate,
        )
        .await
        .expect("cancelled");
    live_at(&env, utc("2027-03-11T03:00:00Z")).await;

    let ended = env.get_subscription(id).await;
    assert_eq!(
        (
            ended.status,
            ended.current_period_start,
            ended.current_period_end
        ),
        (SubscriptionStatusEnum::Cancelled, day(2027, 3, 10), None),
        "its last period is Mar 10, the day of the cancellation in New York"
    );
    let invoices = env.get_invoices(id).await;
    let terminal = invoices
        .iter()
        .find(|i| i.billing_period_start != day(2027, 3, 1))
        .unwrap_or_else(|| panic!("an invoice for the cancellation's day: {invoices:#?}"));
    assert_eq!(
        (
            terminal.billing_period_start,
            terminal.invoice_date,
            terminal.status
        ),
        (
            day(2027, 3, 10),
            day(2027, 3, 10),
            InvoiceStatusEnum::Finalized
        )
    );
    assert_eq!(
        calls_billed(&invoices),
        vec![(day(2027, 3, 1), day(2027, 3, 10), Decimal::from(12))],
        "the calls up to 22:00 on Mar 10 in New York, the one after the cancellation left out"
    );
}

/// Istanbul is UTC+3: a call at 20:30 UTC on Jan 31 is made at 23:30 on Jan 31 there and billed
/// with January; one at 22:30 UTC is made at 01:30 on Feb 1 and billed with February.
#[tokio::test]
async fn usage_late_in_the_utc_day_bills_in_the_customers_next_period() {
    let events = Events::default();
    let env = test_env_with_seed_and_usage(SeedLevel::PLANS, events.usage_client()).await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "Europe/Istanbul").await;
    env.set_now(utc("2027-01-01T09:00:00Z"));
    let id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(day(2027, 1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-01-31T20:30:00Z").naive_utc(),
        plain(7),
    );
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-01-31T22:30:00Z").naive_utc(),
        plain(300),
    );

    env.run_until(day(2027, 3, 1)).await;

    let invoices = env.get_invoices(id).await;
    assert_eq!(
        calls_billed(&invoices),
        vec![
            (day(2027, 1, 1), day(2027, 2, 1), Decimal::from(7)),
            (day(2027, 2, 1), day(2027, 3, 1), Decimal::from(300)),
        ],
        "{invoices:#?}"
    );
}

/// St. John's is UTC-3:30 in winter: a 14-day trial from Jan 4 ends at local midnight on Jan 18,
/// 03:30 UTC, when the first invoice is issued, dated Jan 18.
/// At 12:00 UTC on Jan 10 it is Jan 11 in Auckland: a trial ending on Jan 18 is within the
/// home page's 7 days of the customer's today, though 8 days from the UTC one.
#[tokio::test]
async fn the_home_page_counts_a_trial_ending_within_the_customers_week() {
    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "Pacific/Auckland").await;
    env.set_now(utc("2027-01-03T15:00:00Z"));
    subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(day(2027, 1, 4))
        .on_start()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;
    let now = utc("2027-01-10T12:00:00Z");
    live_at(&env, now).await;

    let home =
        meteroid_store::repositories::home_attention::HomeAttentionInterface::home_attention(
            env.store(),
            TENANT_ID,
            now,
            &meteroid_domain::home_rows::HomeRows::all(),
        )
        .await
        .expect("the home page");
    assert_eq!(home.trials_ending.map(|t| t.subscriptions), Some(1));
}

#[tokio::test]
async fn a_trial_ends_at_the_customers_local_midnight() {
    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/St_Johns").await;
    assert_eq!(
        zone("America/St_Johns").start_of(day(2027, 1, 18)),
        utc("2027-01-18T03:30:00Z")
    );
    env.set_now(utc("2027-01-04T15:00:00Z"));
    let id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(day(2027, 1, 4))
        .on_start()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;

    live_at(&env, utc("2027-01-18T03:29:00Z")).await;
    env.get_subscription(id)
        .await
        .assert()
        .with_context("23:59 on Jan 17 in St. John's")
        .is_trial_active();
    assert!(env.get_invoices(id).await.is_empty());

    live_at(&env, utc("2027-01-18T03:31:00Z")).await;
    env.get_subscription(id).await.assert().is_active();
    let invoices = env.get_invoices(id).await;
    assert_eq!(
        invoices
            .iter()
            .map(|i| (i.billing_period_start, i.invoice_date, i.status))
            .collect::<Vec<_>>(),
        vec![(
            day(2027, 1, 18),
            day(2027, 1, 18),
            InvoiceStatusEnum::Finalized
        )]
    );
}

/// Through the REST API v1, which has no scheduled change of its own: a new timezone schedules
/// the move, and sending back the one in effect today cancels it.
#[tokio::test]
async fn the_rest_api_v1_cancels_a_move_with_the_timezone_in_effect() {
    let f = rest_v2::fixture().await;
    let created = f
        .post(
            "/api/v2/customers",
            json!({"external_id": "tz-v1", "name": "Tz", "currency": "EUR"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let customer = CustomerId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    subscription()
        .customer(customer)
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .create(&f.setup.services)
        .await;
    let v1 = |timezone: &'static str| {
        f.client
            .patch(f.url("/api/v1/customers/tz-v1"))
            .bearer_auth(&f.api_key)
            .json(&json!({"timezone": timezone}))
            .send()
    };

    assert_eq!(v1("Asia/Tokyo").await.unwrap().status(), StatusCode::OK);
    let scheduled = f.get("/api/v2/customers/tz-v1").await;
    assert_eq!(scheduled.body["timezone"], "UTC");
    assert_eq!(
        scheduled.body["scheduled_timezone_change"]["timezone"],
        "Asia/Tokyo"
    );

    assert_eq!(v1("UTC").await.unwrap().status(), StatusCode::OK);
    let cancelled = f.get("/api/v2/customers/tz-v1").await;
    assert_eq!(cancelled.body["timezone"], "UTC");
    assert!(
        cancelled.body.get("scheduled_timezone_change").is_none(),
        "{:#}",
        cancelled.body
    );
}

/// An invoicing entity shows on REST v2 the timezone its new customers get.
#[tokio::test]
async fn the_rest_api_shows_an_entitys_timezone() {
    let f = rest_v2::fixture().await;
    f.setup
        .store
        .patch_invoicing_entity(
            Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                timezone: Some(zone("Europe/Istanbul")),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .expect("the entity's default");

    let entity = f
        .get(&format!("/api/v2/invoicing-entities/{INVOICING_ENTITY_ID}"))
        .await;
    assert_eq!(entity.status, StatusCode::OK, "{:#}", entity.body);
    assert_eq!(entity.body["timezone"], "Europe/Istanbul");
}

/// A REST v1 `customer.*` webhook carries the timezone in effect when it happened; one recorded
/// before customers had a timezone reads as UTC.
#[rstest]
#[tokio::test]
async fn a_v1_customer_webhook_carries_its_timezone(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let customer = env
        .store()
        .insert_customer(
            Actor::System,
            customer_new("tokyo", Some(zone("Asia/Tokyo"))),
            TENANT_ID,
        )
        .await
        .expect("a customer");
    let event = meteroid_domain::outbox_event::CustomerEvent::from(customer);

    let webhook = serde_json::to_value(
        meteroid_rest::webhooks::out_model::WebhookOutCustomerEventData::from(event.clone()),
    )
    .unwrap();
    assert_eq!(webhook["timezone"], "Asia/Tokyo");

    let mut recorded = serde_json::to_value(&event).unwrap();
    recorded.as_object_mut().unwrap().remove("timezone");
    let recorded: meteroid_domain::outbox_event::CustomerEvent =
        serde_json::from_value(recorded).unwrap();
    assert_eq!(recorded.timezone, Timezone::UTC);
}

/// Through the REST API v2: a customer not billed yet moves to another timezone, never to a fixed
/// offset, and UTC's other names read as UTC; once it has a subscription, a move is refused with
/// the reason and the zone it keeps.
#[tokio::test]
async fn the_rest_api_schedules_a_customers_timezone_change() {
    let f = rest_v2::fixture().await;
    let created = f
        .post(
            "/api/v2/customers",
            json!({"external_id": "tz-v2", "name": "Tz", "currency": "EUR"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    assert_eq!(created.body["timezone"], "UTC");
    let schedule = |change: serde_json::Value| {
        f.patch(
            "/api/v2/customers/tz-v2",
            json!({"scheduled_timezone_change": change}),
        )
    };

    let direct = f
        .patch(
            "/api/v2/customers/tz-v2",
            json!({"timezone": "Asia/Kathmandu"}),
        )
        .await;
    assert!(direct.status.is_client_error(), "{:#}", direct.body);

    let unknown = schedule(json!({"timezone": "Mars/Olympus"})).await;
    rest_v2::refused(&unknown, "/scheduled_timezone_change/timezone", "invalid");
    let fixed = schedule(json!({"timezone": "Etc/GMT+3"})).await;
    rest_v2::refused(&fixed, "/scheduled_timezone_change/timezone", "invalid");
    let reason = fixed.body["detail"].as_str().unwrap_or_default();
    assert!(reason.contains("daylight saving"), "{:#}", fixed.body);

    let moved = schedule(json!({"timezone": "Asia/Kathmandu"})).await;
    assert_eq!(moved.status, StatusCode::OK, "{:#}", moved.body);
    assert_eq!(
        moved.body["timezone"], "Asia/Kathmandu",
        "never billed: at once"
    );
    assert!(
        moved.body.get("scheduled_timezone_change").is_none(),
        "{:#}",
        moved.body
    );

    let customer = CustomerId::from_str(created.body["id"].as_str().unwrap()).unwrap();
    subscription()
        .customer(customer)
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(day(2024, 1, 1))
        .on_start()
        .no_trial()
        .create(&f.setup.services)
        .await;

    let now = common_clock::now();
    let kathmandu = TimezoneHistory::from(zone("Asia/Kathmandu"));
    let earliest = kathmandu.earliest_switch_day(now, zone("America/St_Johns"));
    let too_early = schedule(json!({
        "timezone": "America/St_Johns",
        "effective_on": kathmandu.day_of(now).to_string(),
    }))
    .await;
    assert_eq!(
        too_early.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        too_early.body
    );
    let reason = too_early.body["detail"].as_str().unwrap_or_default();
    assert!(
        reason.contains(&earliest.to_string()),
        "{:#}",
        too_early.body
    );

    let same = schedule(json!({"timezone": "Asia/Kathmandu"})).await;
    assert_eq!(same.status, StatusCode::OK, "{:#}", same.body);
    assert!(
        same.body.get("scheduled_timezone_change").is_none(),
        "the zone it is in keeps it: {:#}",
        same.body
    );

    let scheduled = schedule(json!({"timezone": "America/St_Johns"})).await;
    assert_eq!(scheduled.status, StatusCode::OK, "{:#}", scheduled.body);
    assert_eq!(scheduled.body["timezone"], "Asia/Kathmandu");
    assert_eq!(
        scheduled.body["scheduled_timezone_change"],
        json!({"timezone": "America/St_Johns", "effective_on": earliest.to_string()})
    );

    let cancelled = schedule(serde_json::Value::Null).await;
    assert_eq!(cancelled.status, StatusCode::OK, "{:#}", cancelled.body);
    assert_eq!(cancelled.body["timezone"], "Asia/Kathmandu");
    assert!(
        cancelled.body.get("scheduled_timezone_change").is_none(),
        "{:#}",
        cancelled.body
    );
}

/// New York is UTC-5 in winter: a milestone due Mar 1 waits until Mar 1 starts there, 05:00 UTC,
/// and is billed then, dated Mar 1.
#[tokio::test]
async fn a_milestone_is_billed_once_its_day_starts_in_new_york() {
    use diesel_models::contract_milestones::SubscriptionMilestoneRow;
    use meteroid_domain::subscription_phases::MilestoneState;

    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-02-01T15:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2027, 2, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let milestone = SubscriptionMilestoneRow {
        id: uuid::Uuid::now_v7(),
        tenant_id: TENANT_ID,
        subscription_id: id,
        quote_milestone_id: None,
        position: 0,
        label: "Training".to_string(),
        amount_subunit: 30_000,
        due: "DATE".to_string(),
        due_date: Some(day(2027, 3, 1)),
        component_id: None,
        on_ending: false,
        billed_at: None,
        waived_at: None,
        waived_reason: None,
        created_at: env.now().naive_utc(),
    };
    SubscriptionMilestoneRow::insert_batch(&mut env.conn().await, &[milestone])
        .await
        .expect("a milestone due Mar 1");

    env.set_now(utc("2027-03-01T03:00:00Z"));
    assert_eq!(
        env.services().bill_due_milestones().await.expect("sweep"),
        0,
        "22:00 on Feb 28 in New York"
    );

    env.set_now(utc("2027-03-01T05:01:00Z"));
    assert_eq!(
        env.services().bill_due_milestones().await.expect("sweep"),
        1
    );
    let milestones = env
        .services()
        .list_subscription_milestones(TENANT_ID, id)
        .await
        .expect("milestones");
    assert!(matches!(
        milestones[0].state,
        MilestoneState::Billed {
            on_ending: false,
            ..
        }
    ));
    live_at(&env, utc("2027-03-01T05:01:00Z")).await;
    let training: Vec<_> = env
        .get_invoices(id)
        .await
        .into_iter()
        .filter(|invoice| invoice.status != InvoiceStatusEnum::Void)
        .flat_map(|invoice| invoice.line_items)
        .filter(|line| line.name.starts_with("Training"))
        .map(|line| (line.start_date, line.amount_subtotal))
        .collect();
    assert_eq!(training, vec![(day(2027, 3, 1), 30_000)]);
}

struct NoRetention;

#[async_trait::async_trait]
impl meteroid_store::services::renewals::RetentionGate for NoRetention {
    async fn open(
        &self,
        _: common_domain::ids::TenantId,
        _: common_domain::ids::OrganizationId,
    ) -> bool {
        false
    }
}

/// A New York subscription from Jan 1, 2027 whose term renews on Apr 1, without notice.
async fn new_york_term_renewing_apr_1(env: &TestEnv) -> common_domain::ids::SubscriptionId {
    use meteroid_testkit::schedules::ScheduleFixtures;

    lives_in(env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(env).await;
    env.set_now(utc("2027-01-01T15:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2027, 1, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.services()
        .set_subscription_term(
            Actor::System,
            TENANT_ID,
            id,
            meteroid_domain::subscription_phases::SubscriptionTermInput {
                term_end: day(2027, 4, 1),
                auto_renew: true,
                renewal_months: 2,
                uplift_percent: None,
                notice_days: 0,
                cancellation: None,
            },
        )
        .await
        .expect("a term renewing on Apr 1");
    id
}

/// At 03:00 UTC on Mar 2 it is 22:00 on Mar 1 in New York: 31 days are left to the Apr 1
/// renewal, so the 60-day checkpoint is noticed; the 30-day one once Mar 2 starts there.
#[tokio::test]
async fn renewal_checkpoints_count_the_new_york_days_left() {
    use meteroid_store::services::renewals;

    let env = test_env().await;
    let id = new_york_term_renewing_apr_1(&env).await;
    let checkpoints_noticed = || async {
        let (_, notices) =
            renewals::subscription_renewal(env.store(), TENANT_ID, id, day(2027, 3, 2))
                .await
                .expect("renewal");
        let mut days: Vec<u32> = notices.iter().map(|n| n.days_before).collect();
        days.sort_unstable();
        days
    };

    renewals::sweep(env.store(), &NoRetention, utc("2027-03-02T03:00:00Z"))
        .await
        .expect("sweep");
    assert_eq!(checkpoints_noticed().await, vec![60]);

    renewals::sweep(env.store(), &NoRetention, utc("2027-03-02T05:01:00Z"))
        .await
        .expect("sweep");
    assert_eq!(checkpoints_noticed().await, vec![30, 60]);
}

/// The renewals within 30 days count from the customer's day: the Apr 1 renewal joins the list
/// once Mar 2 starts in New York, its days left counted from there.
#[tokio::test]
async fn upcoming_renewals_count_from_the_new_york_day() {
    use meteroid_store::services::renewals;

    let env = test_env().await;
    let id = new_york_term_renewing_apr_1(&env).await;

    let late_on_mar_1 = renewals::list_upcoming(
        env.store(),
        TENANT_ID,
        30,
        utc("2027-03-02T03:00:00Z"),
        false,
    )
    .await
    .expect("upcoming");
    assert!(late_on_mar_1.is_empty(), "{late_on_mar_1:?}");

    let mar_2 = renewals::list_upcoming(
        env.store(),
        TENANT_ID,
        30,
        utc("2027-03-02T05:01:00Z"),
        false,
    )
    .await
    .expect("upcoming");
    assert_eq!(
        mar_2
            .iter()
            .map(|r| (r.subscription_id, r.date, r.as_of))
            .collect::<Vec<_>>(),
        vec![(id, day(2027, 4, 1), day(2027, 3, 2))]
    );
}

/// New York is UTC-4 from Mar 14: March's calls are read up to 04:00 UTC on Apr 1. A draft edit
/// that keeps the line's end keeps that instant; one moving it to Mar 31 reads up to 04:00 UTC
/// on Mar 31, never to UTC midnight.
#[tokio::test]
async fn an_edited_usage_line_ends_at_the_new_york_midnight() {
    use meteroid_domain::{UpdateInvoiceParams, UpdateLineItemParams};

    let events = Events::default();
    let env = test_env_with_seed_and_usage(SeedLevel::PLANS, events.usage_client()).await;
    env.set_consolidate_and_grace(false, 48).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-10T20:00:00Z").naive_utc(),
        plain(5),
    );
    env.run_until(day(2027, 3, 31)).await;
    live_at(&env, utc("2027-04-01T05:00:00Z")).await;

    let new_york = zone("America/New_York");
    let draft = env
        .get_invoices(id)
        .await
        .into_iter()
        .find(|invoice| {
            invoice.status == InvoiceStatusEnum::Draft
                && invoice
                    .line_items
                    .iter()
                    .any(|line| line.metric_id == Some(METRIC_BANDWIDTH))
        })
        .expect("a draft billing March's calls");
    let calls = |invoice: &Invoice| {
        invoice
            .line_items
            .iter()
            .find(|line| line.metric_id == Some(METRIC_BANDWIDTH))
            .cloned()
            .expect("the calls line")
    };
    assert_eq!(
        calls(&draft).usage_dated_before(),
        new_york.start_of(day(2027, 4, 1))
    );

    let edit = |end_date: NaiveDate, description: &str| UpdateInvoiceParams {
        memo: None,
        reference: None,
        purchase_order: None,
        due_date: None,
        line_items: Some(
            draft
                .line_items
                .iter()
                .map(|line| {
                    let usage = line.metric_id == Some(METRIC_BANDWIDTH);
                    UpdateLineItemParams {
                        id: Some(line.local_id.clone()),
                        name: line.name.clone(),
                        start_date: line.start_date,
                        end_date: if usage { end_date } else { line.end_date },
                        quantity: line.quantity,
                        unit_price: line.unit_price,
                        tax_rate: line.tax_rate,
                        description: if usage {
                            Some(description.to_string())
                        } else {
                            line.description.clone()
                        },
                        sub_lines: line.sub_lines.clone(),
                    }
                })
                .collect(),
        ),
        discount: None,
        customer_details: None,
        invoicing_entity_id: None,
        annexes: None,
        custom_properties: None,
    };

    let described = env
        .services()
        .update_draft_invoice(draft.id, TENANT_ID, edit(day(2027, 4, 1), "March"))
        .await
        .expect("described")
        .invoice;
    assert_eq!(
        calls(&described).usage_dated_before(),
        new_york.start_of(day(2027, 4, 1)),
        "the end kept"
    );

    let shortened = env
        .services()
        .update_draft_invoice(draft.id, TENANT_ID, edit(day(2027, 3, 31), "To Mar 30"))
        .await
        .expect("shortened")
        .invoice;
    assert_eq!(
        calls(&shortened).usage_dated_before(),
        utc("2027-03-31T04:00:00Z"),
        "the end moved"
    );
}

/// The card expires on Dec 31, 2030; noticed at 03:00 UTC on Dec 6, 22:00 on Dec 5 in New York,
/// its link lives through that day and a week after: 26 + 7 days on the customer's timezone.
#[tokio::test]
async fn a_new_york_card_link_counts_the_customers_days() {
    use crate::test_customer_emails::{enable_emails, set_recipients};
    use meteroid_domain::customer_emails::EmailKind;
    use meteroid_store::repositories::portal_tokens::PortalTokensInterface;

    let env = test_env().await;
    enable_emails(&env).await;
    env.store()
        .patch_invoicing_entity(
            Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                customer_extra_locales: Some(vec!["en-US".to_string()]),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .expect("customer extra locales");
    set_recipients(&env, CUST_UBER_ID, &["billing@uber.example"], &["en-US"]).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    env.seed_payments().await;
    env.set_now(utc("2030-11-01T15:00:00Z"));
    subscription()
        .start_date(day(2030, 11, 1))
        .on_start()
        .no_trial()
        .auto_charge()
        .create(env.services())
        .await;
    env.set_email_kind(INVOICING_ENTITY_ID, EmailKind::PaymentMethodExpiring, true)
        .await;
    env.drain_email_queue().await;

    let noticed = utc("2030-12-06T03:00:00Z");
    env.set_now(noticed);
    let sent = env
        .services()
        .run_card_expiry_sweep(noticed.naive_utc())
        .await
        .expect("card expiry sweep");
    assert!(sent >= 1, "the card is noticed");

    let emails = env.drain_email_queue().await;
    let token = emails
        .iter()
        .find_map(|email| {
            email
                .body_html
                .split("/portal/customer?token=")
                .nth(1)
                .and_then(|rest| rest.split('&').next())
        })
        .expect("a portal link");
    let expires_at = env
        .store()
        .resolve_portal_token(token)
        .await
        .expect("resolve")
        .expect("a stored token")
        .expires_at
        .expect("an expiry");
    let lifetime = expires_at - Utc::now();
    assert!(
        lifetime > TimeDelta::days(33) - TimeDelta::hours(1) && lifetime <= TimeDelta::days(33),
        "{lifetime:?}"
    );
}

/// An invoice due Dec 10 stores that day at UTC midnight, 19:00 on Dec 9 in New York; it is due
/// through Dec 10 there all the same: not past due at 23:00 on Dec 10 in New York (04:00 UTC on
/// Dec 11), past due one day at 00:30 on Dec 11.
#[tokio::test]
async fn a_new_york_invoice_is_past_due_only_after_its_due_day() {
    use meteroid_domain::payment_terms::PaymentTerms;
    use meteroid_store::repositories::InvoiceInterface;
    use meteroid_store::repositories::invoices::InvoiceListFlags;

    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2026-11-10T15:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2026, 11, 10))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let invoice = env.get_invoices(id).await[0].id;
    diesel::sql_query("UPDATE invoice SET due_at = $1 WHERE id = $2")
        .bind::<diesel::sql_types::Timestamp, _>(
            PaymentTerms::following(day(2026, 12, 10), 0).due_at(),
        )
        .bind::<diesel::sql_types::Uuid, _>(invoice.as_uuid())
        .execute(&mut env.conn().await)
        .await
        .expect("due Dec 10");

    let env = &env;
    let one_day_overdue = || async {
        env.store()
            .list_invoices_flagged(
                TENANT_ID,
                None,
                Some(id),
                None,
                None,
                None,
                InvoiceListFlags {
                    overdue: true,
                    overdue_min_days: Some(1),
                    overdue_max_days: Some(1),
                    ..Default::default()
                },
                None,
                vec![],
                None,
                meteroid_domain::PaginationRequest {
                    page: 0,
                    per_page: None,
                    exact_total: false,
                },
            )
            .await
            .expect("overdue invoices")
            .items
            .len()
    };
    let standing = |at: DateTime<Utc>| async move {
        let receivables = env
            .services()
            .subscription_receivables(TENANT_ID, id, at.naive_utc())
            .await
            .expect("receivables");
        let past_due = env
            .services()
            .past_due_subscriptions(TENANT_ID, &[id], at)
            .await
            .expect("past due");
        (receivables.overdue_count, past_due.len())
    };

    let late_on_dec_10 = utc("2026-12-11T04:00:00Z");
    env.set_now(late_on_dec_10);
    assert_eq!(standing(late_on_dec_10).await, (0, 0), "23:00 on Dec 10");
    assert_eq!(one_day_overdue().await, 0);

    let dec_11 = utc("2026-12-11T05:30:00Z");
    env.set_now(dec_11);
    assert_eq!(standing(dec_11).await, (1, 1), "00:30 on Dec 11");
    assert_eq!(one_day_overdue().await, 1);
}

/// A quote offered until Dec 31 for an Istanbul customer closes at Istanbul's midnight, 21:00 UTC
/// on Dec 30, and still reads Dec 31 as its last day.
#[rstest]
#[tokio::test]
async fn a_quote_expires_on_the_customers_day(#[future] test_env: TestEnv) {
    let env = test_env.await;
    lives_in(&env, CUST_SPOTIFY_ID, "Europe/Istanbul").await;
    let mut payload = crate::test_quote::test_quote_payload(5, None);
    payload.expires_at = Some("2030-12-31".to_owned());
    let created = crate::harness::customer_emails::clients(&env)
        .await
        .quotes
        .create_quote(
            meteroid_grpc::meteroid::api::quotes::v1::CreateQuoteRequest {
                quote: Some(payload),
            },
        )
        .await
        .unwrap()
        .into_inner()
        .quote
        .unwrap()
        .quote
        .unwrap();
    let closes = DateTime::parse_from_rfc3339(created.expires_at.as_deref().unwrap()).unwrap();
    assert_eq!(closes.to_rfc3339(), "2030-12-31T00:00:00+03:00");
    assert_eq!(closes.to_utc(), utc("2030-12-30T21:00:00Z"));
}

/// A Tokyo customer's quote offered until Mar 10, as the gRPC API returns it.
async fn quote_until_mar_10(env: &TestEnv) -> meteroid_grpc::meteroid::api::quotes::v1::Quote {
    let mut payload = crate::test_quote::test_quote_payload(5, None);
    payload.expires_at = Some("2030-03-10".to_owned());
    crate::harness::customer_emails::clients(env)
        .await
        .quotes
        .create_quote(
            meteroid_grpc::meteroid::api::quotes::v1::CreateQuoteRequest {
                quote: Some(payload),
            },
        )
        .await
        .expect("created")
        .into_inner()
        .quote
        .and_then(|detailed| detailed.quote)
        .expect("a quote")
}

async fn quote_expiry(env: &TestEnv, id: &str) -> String {
    crate::harness::customer_emails::clients(env)
        .await
        .quotes
        .get_quote(meteroid_grpc::meteroid::api::quotes::v1::GetQuoteRequest { id: id.to_owned() })
        .await
        .expect("read")
        .into_inner()
        .quote
        .and_then(|detailed| detailed.quote)
        .and_then(|quote| quote.expires_at)
        .expect("an expiry")
}

/// A sent quote keeps the expiry its signer was shown: a move to Paris that would read Tokyo's
/// Mar 10 midnight as 16:00 on Mar 9 waits until the quote closes, from Paris's Mar 10.
#[tokio::test]
async fn a_sent_quote_holds_a_timezone_move_until_it_expires() {
    let env = test_env().await;
    lives_in(&env, CUST_SPOTIFY_ID, "Asia/Tokyo").await;
    let quote = quote_until_mar_10(&env).await;
    crate::harness::customer_emails::clients(&env)
        .await
        .quotes
        .publish_quote(
            meteroid_grpc::meteroid::api::quotes::v1::PublishQuoteRequest {
                id: quote.id.clone(),
            },
        )
        .await
        .expect("sent");

    let earliest = env
        .store()
        .earliest_timezone_change_day(TENANT_ID, CUST_SPOTIFY_ID, zone("Europe/Paris"))
        .await
        .expect("the earliest day");
    assert_eq!(
        earliest,
        day(2030, 3, 10),
        "Paris's day after the quote closes"
    );

    let schedule = |effective_on: NaiveDate| {
        env.store().patch_customer(
            Actor::System,
            TENANT_ID,
            moving(
                CUST_SPOTIFY_ID,
                Some(TimezoneChangeRequest {
                    timezone: zone("Europe/Paris"),
                    effective_on: Some(effective_on),
                }),
            ),
        )
    };
    let refused = schedule(day(2030, 3, 9))
        .await
        .expect_err("the quote is out for signature until Mar 10");
    assert!(
        matches!(refused.current_context(), StoreError::InvalidArgument(message)
            if message.contains(&quote.quote_number) && message.contains("2030-03-10")),
        "{refused:?}"
    );

    schedule(earliest).await.expect("scheduled once it closes");
    assert_eq!(
        quote_expiry(&env, &quote.id).await,
        "2030-03-10T00:00:00+09:00",
        "still Tokyo's midnight"
    );
}

/// A draft's expiry is a day of the customer's calendar: moving to Paris moves it to Paris's
/// Mar 10 midnight.
#[tokio::test]
async fn a_draft_quote_keeps_its_expiry_day_through_a_move() {
    let env = test_env().await;
    lives_in(&env, CUST_SPOTIFY_ID, "Asia/Tokyo").await;
    let quote = quote_until_mar_10(&env).await;

    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            moving(
                CUST_SPOTIFY_ID,
                Some(TimezoneChangeRequest {
                    timezone: zone("Europe/Paris"),
                    effective_on: Some(day(2030, 3, 1)),
                }),
            ),
        )
        .await
        .expect("a draft holds no move");
    assert_eq!(
        quote_expiry(&env, &quote.id).await,
        "2030-03-10T00:00:00+01:00"
    );
}

/// A New York customer cancels for Mar 20, then moves to Tokyo from Mar 10: the cancellation
/// keeps its day and now starts at Tokyo's midnight. Cancelling the move puts it back at New
/// York's.
#[tokio::test]
async fn a_scheduled_move_keeps_a_dated_cancellation_on_its_day() {
    #[derive(diesel::QueryableByName)]
    struct Ending {
        #[diesel(sql_type = diesel::sql_types::Timestamp)]
        at: chrono::NaiveDateTime,
    }
    async fn cancellation_at(
        env: &TestEnv,
        id: common_domain::ids::SubscriptionId,
    ) -> DateTime<Utc> {
        diesel::sql_query(
            "SELECT at FROM subscription_ending WHERE subscription_id = $1 AND kind = 'CANCEL'",
        )
        .bind::<diesel::sql_types::Uuid, _>(id.as_uuid())
        .get_result::<Ending>(&mut env.conn().await)
        .await
        .expect("a cancellation")
        .at
        .and_utc()
    }

    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.set_now(utc("2027-03-05T15:00:00Z"));
    env.services()
        .cancel_subscription(
            Actor::System,
            id,
            TENANT_ID,
            None,
            CancellationEffectiveAt::Date(day(2027, 3, 20)),
        )
        .await
        .expect("cancelled for Mar 20");
    assert_eq!(
        cancellation_at(&env, id).await,
        utc("2027-03-20T04:00:00Z"),
        "midnight in New York"
    );

    let schedule = |change: Option<TimezoneChangeRequest>| {
        env.store()
            .patch_customer(Actor::System, TENANT_ID, moving(CUST_UBER_ID, change))
    };
    schedule(Some(TimezoneChangeRequest {
        timezone: zone("Asia/Tokyo"),
        effective_on: Some(day(2027, 3, 10)),
    }))
    .await
    .expect("scheduled");
    assert_eq!(
        cancellation_at(&env, id).await,
        utc("2027-03-19T15:00:00Z"),
        "midnight in Tokyo"
    );

    schedule(None).await.expect("cancelled the move");
    assert_eq!(
        cancellation_at(&env, id).await,
        utc("2027-03-20T04:00:00Z"),
        "back at midnight in New York"
    );
}

#[tokio::test]
async fn a_subscription_is_refused_when_its_customer_moved_while_it_was_created() {
    use diesel_async::SimpleAsyncConnection;

    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-03-01T15:00:00Z"));

    // Another writer moving the customer to Tokyo, its lock held until it commits.
    let mut writer = env.conn().await;
    writer
        .batch_execute(&format!(
            "BEGIN;
             SELECT 1 FROM customer WHERE id = '{id}' FOR NO KEY UPDATE;
             UPDATE customer SET timezone = 'Asia/Tokyo' WHERE id = '{id}';",
            id = CUST_UBER_ID.as_uuid()
        ))
        .await
        .expect("the move is under way");

    let services = env.services().clone();
    let request = subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .request();
    let insert = tokio::spawn(async move {
        services
            .insert_subscription(Actor::User { id: USER_ID }, request, TENANT_ID)
            .await
    });
    // It read New York's days and waits for the customer's lock.
    wait_for_a_lock_waiter(&env).await;
    writer.batch_execute("COMMIT").await.expect("moved");

    let refused = insert
        .await
        .expect("the insert ran")
        .expect_err("days read in New York are not written for a Tokyo customer");
    assert!(
        matches!(refused.current_context(), StoreError::Conflict(_)),
        "{refused:?}"
    );
}

async fn wait_for_a_lock_waiter(env: &TestEnv) {
    #[derive(diesel::QueryableByName)]
    struct Waiting {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        n: i64,
    }
    let mut conn = env.conn().await;
    for _ in 0..1_000 {
        let waiting = diesel::sql_query(
            "SELECT count(*) AS n FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .get_result::<Waiting>(&mut conn)
        .await
        .expect("activity")
        .n;
        if waiting > 0 {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("nothing waited for the customer's lock");
}

#[tokio::test]
async fn the_earliest_change_day_is_today_until_billed_then_tomorrow_in_both_zones() {
    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    // 10:00 on Mar 1 in New York, already Mar 2 in Tokyo.
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let earliest = async |name: &str| {
        env.store()
            .earliest_timezone_change_day(TENANT_ID, CUST_UBER_ID, zone(name))
            .await
            .expect("earliest day")
    };
    assert_eq!(
        earliest("Asia/Tokyo").await,
        day(2027, 3, 1),
        "not billed: today, in its own zone"
    );

    subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    assert_eq!(
        earliest("Asia/Tokyo").await,
        day(2027, 3, 3),
        "billed: the day after Tokyo's today"
    );
    assert_eq!(
        earliest("America/Los_Angeles").await,
        day(2027, 3, 2),
        "billed: the day after New York's today"
    );
}

#[tokio::test]
async fn a_renewal_after_a_scheduled_move_starts_at_the_new_zones_midnight() {
    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.set_now(utc("2027-03-05T15:00:00Z"));
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            moving(
                CUST_UBER_ID,
                Some(TimezoneChangeRequest {
                    timezone: zone("Asia/Tokyo"),
                    effective_on: Some(day(2027, 3, 10)),
                }),
            ),
        )
        .await
        .expect("move to Tokyo scheduled");

    env.run_until(day(2027, 3, 30)).await;
    live_at(&env, utc("2027-03-31T14:59:00Z")).await;
    let waiting = env.get_subscription(id).await;
    assert_eq!(
        (waiting.current_period_start, waiting.current_period_end),
        (day(2027, 3, 1), Some(day(2027, 4, 1))),
        "Mar 31, 23:59 in Tokyo"
    );

    live_at(&env, utc("2027-03-31T15:01:00Z")).await;
    let renewed = env.get_subscription(id).await;
    assert_eq!(
        (renewed.current_period_start, renewed.current_period_end),
        (day(2027, 4, 1), Some(day(2027, 5, 1))),
        "Apr 1, 00:01 in Tokyo, still Mar 31 in New York"
    );
    let mut invoices = env.get_invoices(id).await;
    invoices.sort_by_key(|i| i.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|i| (i.billing_period_start, i.invoice_date, i.total))
            .collect::<Vec<_>>(),
        vec![
            (day(2027, 3, 1), day(2027, 3, 1), MONTHLY_FEE_CENTS),
            (day(2027, 4, 1), day(2027, 4, 1), MONTHLY_FEE_CENTS),
        ]
    );
}

#[tokio::test]
async fn a_billed_customers_move_is_refused_too_early_or_a_day_apart() {
    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;

    let refused = async |customer: CustomerId, name: &str, on: NaiveDate| {
        env.store()
            .patch_customer(
                Actor::System,
                TENANT_ID,
                moving(
                    customer,
                    Some(TimezoneChangeRequest {
                        timezone: zone(name),
                        effective_on: Some(on),
                    }),
                ),
            )
            .await
            .expect_err("refused")
    };
    for (name, on, why) in [
        ("Asia/Tokyo", day(2027, 3, 2), "already Mar 2 in Tokyo"),
        ("America/Chicago", day(2027, 3, 1), "today in New York"),
    ] {
        let error = refused(CUST_UBER_ID, name, on).await;
        assert!(
            matches!(error.current_context(), StoreError::InvalidArgument(_)),
            "{why}: {error:?}"
        );
    }

    // The zone it is in, asked for again, cancels the pending move.
    let ask = async |name: &str, on: NaiveDate| {
        env.store()
            .patch_customer(
                Actor::System,
                TENANT_ID,
                moving(
                    CUST_UBER_ID,
                    Some(TimezoneChangeRequest {
                        timezone: zone(name),
                        effective_on: Some(on),
                    }),
                ),
            )
            .await
            .expect("kept");
        meteroid_store::repositories::customers::CustomersInterfaceAuto::find_customer_by_id(
            env.store(),
            CUST_UBER_ID,
            TENANT_ID,
        )
        .await
        .expect("the customer")
        .timezone_history
        .scheduled_switch(utc("2027-03-01T15:00:00Z"))
    };
    assert!(ask("America/Chicago", day(2027, 3, 10)).await.is_some());
    assert_eq!(ask("America/New_York", day(2027, 3, 20)).await, None);

    lives_in(&env, CUST_SPOTIFY_ID, "Pacific/Pago_Pago").await;
    subscription()
        .customer(CUST_SPOTIFY_ID)
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let error = refused(CUST_SPOTIFY_ID, "Pacific/Kiritimati", day(2027, 3, 10)).await;
    assert!(
        matches!(error.current_context(), StoreError::InvalidArgument(_)),
        "UTC-11 to UTC+14 is a day and an hour apart: {error:?}"
    );
}

#[tokio::test]
async fn usage_around_a_scheduled_move_bills_by_the_days_of_each_zone() {
    let events = Events::default();
    let env = test_env_with_seed_and_usage(SeedLevel::PLANS, events.usage_client()).await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(PLAN_VERSION_USAGE_ALPHA_ID)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    env.set_now(utc("2027-03-05T15:00:00Z"));
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            moving(
                CUST_UBER_ID,
                Some(TimezoneChangeRequest {
                    timezone: zone("Asia/Tokyo"),
                    effective_on: Some(day(2027, 3, 20)),
                }),
            ),
        )
        .await
        .expect("move to Tokyo scheduled");
    // Mar 10 in New York, before the move.
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-10T12:00:00Z").naive_utc(),
        plain(5),
    );
    // Mar 31, 23:30 in Tokyo.
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-31T14:30:00Z").naive_utc(),
        plain(7),
    );
    // Apr 1, 00:30 in Tokyo, still Mar 31 in New York.
    events.add(
        METRIC_BANDWIDTH,
        utc("2027-03-31T15:30:00Z").naive_utc(),
        plain(300),
    );

    env.run_until(day(2027, 5, 1)).await;

    let invoices = env.get_invoices(id).await;
    assert_eq!(
        calls_billed(&invoices),
        vec![
            (day(2027, 3, 1), day(2027, 4, 1), Decimal::from(12)),
            (day(2027, 4, 1), day(2027, 5, 1), Decimal::from(300)),
        ],
        "{invoices:#?}"
    );
}

#[tokio::test]
async fn a_trial_ending_after_a_scheduled_move_ends_at_the_new_zones_midnight() {
    let env = test_env().await;
    env.set_consolidate_and_grace(false, 0).await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    let id = subscription()
        .plan_version(PLAN_VERSION_PAID_FREE_TRIAL_ID)
        .start_date(day(2027, 3, 1))
        .on_start()
        .trial_days(14)
        .no_auto_charge()
        .create(env.services())
        .await;
    env.set_now(utc("2027-03-05T15:00:00Z"));
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            moving(
                CUST_UBER_ID,
                Some(TimezoneChangeRequest {
                    timezone: zone("Asia/Tokyo"),
                    effective_on: Some(day(2027, 3, 10)),
                }),
            ),
        )
        .await
        .expect("move to Tokyo scheduled");

    live_at(&env, utc("2027-03-14T14:59:00Z")).await;
    env.get_subscription(id)
        .await
        .assert()
        .with_context("23:59 on Mar 14 in Tokyo")
        .is_trial_active();
    assert!(env.get_invoices(id).await.is_empty());

    live_at(&env, utc("2027-03-14T15:01:00Z")).await;
    env.get_subscription(id)
        .await
        .assert()
        .with_context("00:01 on Mar 15 in Tokyo, still Mar 14 in New York")
        .is_active();
    let invoices = env.get_invoices(id).await;
    assert_eq!(
        invoices
            .iter()
            .map(|i| (i.billing_period_start, i.invoice_date))
            .collect::<Vec<_>>(),
        vec![(day(2027, 3, 15), day(2027, 3, 15))]
    );
}

#[tokio::test]
async fn a_credit_expiring_at_one_of_the_customers_midnights_follows_a_scheduled_move() {
    let env = test_env().await;
    lives_in(&env, CUST_UBER_ID, "America/New_York").await;
    let version = monthly_plan(&env).await;
    env.set_now(utc("2027-03-01T15:00:00Z"));
    subscription()
        .plan_version(version)
        .start_date(day(2027, 3, 1))
        .on_start()
        .no_trial()
        .create(env.services())
        .await;
    let wallet = env
        .store()
        .create_customer_credit_wallet(TENANT_ID, CUST_UBER_ID, "EUR")
        .await
        .expect("wallet")
        .id;
    let new_york = zone("America/New_York");
    let fund = async |expires_at: DateTime<Utc>| {
        env.store()
            .fund_customer_credit_wallet_at(
                FundCustomerCreditWallet {
                    tenant_id: TENANT_ID,
                    customer_id: CUST_UBER_ID,
                    wallet_id: wallet,
                    amount_minor: 1_000,
                    classification: GrantClassification::Paid,
                    priority: DEFAULT_PRIORITY,
                    expires_at: Some(expires_at),
                    idempotency_key: uuid::Uuid::now_v7(),
                    reason: "Timezone test credit".to_owned(),
                    reference: None,
                    actor_id: None,
                    cost: None,
                },
                utc("2027-03-01T15:00:00Z"),
            )
            .await
            .expect("funded")
            .grant_id
    };
    let at_midnight = fund(new_york.start_of(day(2027, 4, 1))).await;
    let before_the_move = fund(new_york.start_of(day(2027, 3, 8))).await;
    let mid_day = fund(utc("2027-04-01T15:30:00Z")).await;

    env.set_now(utc("2027-03-05T15:00:00Z"));
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            moving(
                CUST_UBER_ID,
                Some(TimezoneChangeRequest {
                    timezone: zone("Asia/Tokyo"),
                    effective_on: Some(day(2027, 3, 10)),
                }),
            ),
        )
        .await
        .expect("move to Tokyo scheduled");

    let (grants, _) = env
        .store()
        .customer_credit_grants(TENANT_ID, CUST_UBER_ID, None, None, None, 10, 0)
        .await
        .expect("grants");
    let expiry = |id| {
        grants
            .iter()
            .find(|g| g.grant.id == id)
            .and_then(|g| g.grant.expires_at)
            .expect("grant expires")
    };
    assert_eq!(
        expiry(at_midnight),
        zone("Asia/Tokyo").start_of(day(2027, 4, 1)),
        "the start of Apr 1, now in Tokyo"
    );
    assert_eq!(
        expiry(before_the_move),
        new_york.start_of(day(2027, 3, 8)),
        "Mar 8 is still a New York day"
    );
    assert_eq!(
        expiry(mid_day),
        utc("2027-04-01T15:30:00Z"),
        "not the start of a day"
    );
}
