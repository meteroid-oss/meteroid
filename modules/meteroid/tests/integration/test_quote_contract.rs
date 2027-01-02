//! A quote's stored payment schedule (R-197), no longer authored through the API until its
//! redesign: kept by the quote's updates, never carried by a duplicate, valued by the preview.

use meteroid_testkit::schedules::ScheduleFixtures;
use std::sync::Arc;

use chrono::NaiveDate;
use common_domain::ids::{BaseId, QuoteId};
use meteroid::module::Modules;
use meteroid_domain::subscription_phases::{MilestoneDue, QuoteMilestone};
use meteroid_grpc::meteroid::api;
use meteroid_store::repositories::QuotesInterface;
use meteroid_testkit::editions::{OpenEdition, core_test_modules};
use tonic::{Code, Status};

use crate::data::ids;
use crate::harness::{TestEnv, test_env_with_modules, test_env_with_seed};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::SeedLevel;
use common_domain::timezone::UtcDay;

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2025, month, day).unwrap()
}

/// Logged in first: the token is checked against the real clock, billing reads the moved one.
async fn on_june_10(env: TestEnv) -> (TestEnv, AllClients) {
    let auth = meteroid_it::svc_auth::login(env.setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        env.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    env.set_now(date(6, 10).utc_and_hms_opt(9, 0, 0).unwrap().and_utc());
    (env, clients)
}

async fn open_env() -> (TestEnv, AllClients) {
    let modules = Modules {
        edition: Arc::new(OpenEdition),
        ..core_test_modules()
    };
    on_june_10(test_env_with_modules(SeedLevel::PLANS, modules).await).await
}

async fn core_env() -> (TestEnv, AllClients) {
    on_june_10(test_env_with_seed(SeedLevel::PLANS).await).await
}

/// Kick-off on signature, go-live on its event, training on August 15th.
fn stored_schedule() -> Vec<QuoteMilestone> {
    vec![
        QuoteMilestone {
            label: "Kick-off".to_string(),
            amount_subunit: 100_000,
            due: MilestoneDue::Signature,
        },
        QuoteMilestone {
            label: "Go-live".to_string(),
            amount_subunit: 50_000,
            due: MilestoneDue::Event,
        },
        QuoteMilestone {
            label: "Training".to_string(),
            amount_subunit: 30_000,
            due: MilestoneDue::Date { date: date(8, 15) },
        },
    ]
}

/// The seats quote starting July 1st, with `net_terms`.
fn payload(net_terms: i32) -> api::quotes::v1::CreateQuote {
    api::quotes::v1::CreateQuote {
        start_date: Some(date(7, 1).to_string()),
        billing_day_anchor: Some(1),
        net_terms: Some(net_terms),
        ..crate::test_quote::test_quote_payload(5, None)
    }
}

async fn create(
    clients: &AllClients,
    quote: api::quotes::v1::CreateQuote,
) -> Result<QuoteId, Status> {
    let created = clients
        .quotes
        .clone()
        .create_quote(api::quotes::v1::CreateQuoteRequest { quote: Some(quote) })
        .await?
        .into_inner()
        .quote
        .expect("quote")
        .quote
        .expect("quote");
    Ok(QuoteId::from_proto(&created.id).unwrap())
}

async fn update(
    clients: &AllClients,
    quote_id: QuoteId,
    quote: api::quotes::v1::CreateQuote,
) -> Result<(), Status> {
    clients
        .quotes
        .clone()
        .update_quote(api::quotes::v1::UpdateQuoteRequest {
            id: quote_id.as_proto(),
            quote: Some(quote),
            expected_updated_at: None,
        })
        .await
        .map(drop)
}

/// A schedule stored before authoring closed.
async fn store_schedule(env: &TestEnv, quote_id: QuoteId) {
    env.services()
        .set_quote_milestones(ids::TENANT_ID, quote_id, stored_schedule())
        .await
        .expect("a stored schedule");
}

/// The stored milestones and net terms.
async fn stored(env: &TestEnv, quote_id: QuoteId) -> (Vec<QuoteMilestone>, i32) {
    let quote = env
        .store()
        .get_detailed_quote_by_id(ids::TENANT_ID, quote_id)
        .await
        .expect("the quote");
    (quote.milestones, quote.quote.net_terms)
}

async fn quote_count(env: &TestEnv) -> i64 {
    use diesel_models::run::RunQueryDsl;
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        n: i64,
    }
    diesel::sql_query("SELECT count(*) AS n FROM quote WHERE tenant_id = $1")
        .bind::<diesel::sql_types::Uuid, _>(ids::TENANT_ID.as_uuid())
        .get_result::<Count>(&mut env.conn().await)
        .await
        .unwrap()
        .n
}

/// Without `enforced_terms`, a draft's update keeps its stored schedule and takes the edit.
#[tokio::test]
async fn an_update_keeps_the_stored_payment_schedule() {
    let (env, clients) = core_env().await;
    let quote_id = create(&clients, payload(30)).await.expect("created");
    assert_eq!(
        stored(&env, quote_id).await,
        (vec![], 30),
        "created without one"
    );
    store_schedule(&env, quote_id).await;

    update(&clients, quote_id, payload(45))
        .await
        .expect("updated");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));
}

/// A sent quote's update keeps the schedule it was sent with.
#[tokio::test]
async fn a_sent_quote_keeps_its_payment_schedule() {
    let (env, clients) = open_env().await;
    let quote_id = create(&clients, payload(30)).await.expect("created");
    store_schedule(&env, quote_id).await;
    env.store()
        .publish_quote(
            common_domain::actor::Actor::System,
            quote_id,
            ids::TENANT_ID,
        )
        .await
        .expect("published");

    update(&clients, quote_id, payload(45))
        .await
        .expect("updated");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));
}

async fn duplicate(clients: &AllClients, quote_id: QuoteId) -> (QuoteId, Vec<String>) {
    let copied = clients
        .quotes
        .clone()
        .duplicate_quote(api::quotes::v1::DuplicateQuoteRequest {
            id: quote_id.as_proto(),
            new_customer_id: None,
        })
        .await
        .expect("duplicated")
        .into_inner();
    let copy = copied.quote.expect("quote").quote.expect("quote");
    (QuoteId::from_proto(&copy.id).unwrap(), copied.warnings)
}

/// The copy is made without the source's schedule and without a warning; the source keeps it.
async fn assert_the_duplicate_leaves_the_schedule_out(env: &TestEnv, clients: &AllClients) {
    let source = create(
        clients,
        api::quotes::v1::CreateQuote {
            start_date: Some(date(9, 1).to_string()),
            ..payload(30)
        },
    )
    .await
    .expect("created");
    store_schedule(env, source).await;

    let (copy, warnings) = duplicate(clients, source).await;
    assert_ne!(copy, source);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(stored(env, copy).await, (vec![], 30));
    assert_eq!(stored(env, source).await, (stored_schedule(), 30));
}

#[tokio::test]
async fn a_duplicate_leaves_the_payment_schedule_out() {
    let (env, clients) = open_env().await;
    assert_the_duplicate_leaves_the_schedule_out(&env, &clients).await;
}

#[tokio::test]
async fn a_duplicate_without_enforced_terms_leaves_the_payment_schedule_out() {
    let (env, clients) = core_env().await;
    assert_the_duplicate_leaves_the_schedule_out(&env, &clients).await;
}

async fn preview(
    clients: &AllClients,
    quote_id: Option<QuoteId>,
    quote: api::quotes::v1::CreateQuote,
) -> api::quotes::v1::QuoteTotals {
    clients
        .quotes
        .clone()
        .preview_quote_totals(api::quotes::v1::PreviewQuoteTotalsRequest {
            quote: Some(quote),
            quote_id: quote_id.map(|id| id.as_proto()),
        })
        .await
        .expect("previewed")
        .into_inner()
        .totals
        .expect("totals")
}

fn amount(value: &str) -> rust_decimal::Decimal {
    value.parse().expect("a decimal")
}

/// A saved quote's stored schedule is in the preview's contract value: 1,800.00 of milestones (all
/// in its first year of 12 months) on its total, committed total, annual value and first year, the
/// 1,000.00 kick-off on signature on its first invoice; its recurring totals unchanged.
#[tokio::test]
async fn the_totals_preview_values_the_stored_payment_schedule() {
    let (env, clients) = open_env().await;
    let without = preview(&clients, None, payload(30)).await;
    let saved = create(&clients, payload(30)).await.expect("created");
    store_schedule(&env, saved).await;
    let with = preview(&clients, Some(saved), payload(30)).await;

    assert_eq!(with.recurring, without.recurring);
    let (bare, scheduled) = (
        without.contract.clone().expect("valued without a schedule"),
        with.contract.clone().expect("valued with a schedule"),
    );
    assert_eq!((bare.months, scheduled.months), (12, 12));
    assert_eq!(bare.years.len(), 1);
    assert_eq!(scheduled.years.len(), 1);
    let milestones = rust_decimal::Decimal::new(180_000, 2);
    for (field, bare, scheduled) in [
        ("total", &bare.total, &scheduled.total),
        (
            "committed_total",
            &bare.committed_total,
            &scheduled.committed_total,
        ),
        ("annual", &bare.annual, &scheduled.annual),
        ("first year", &bare.years[0], &scheduled.years[0]),
    ] {
        assert_eq!(amount(scheduled) - amount(bare), milestones, "{field}");
    }
    let first_invoice = |totals: &api::quotes::v1::QuoteTotals| {
        totals
            .first_invoice_subtotal
            .as_deref()
            .map(amount)
            .unwrap_or_default()
    };
    assert_eq!(
        first_invoice(&with) - first_invoice(&without),
        rust_decimal::Decimal::new(100_000, 2)
    );
}

/// A EUR quote paid by bank transfer is refused while it is written when it names an account in
/// USD or no account of the tenant, as a subscription is: it could not convert with it. Nothing is
/// written; an account in EUR is taken.
#[tokio::test]
async fn a_quote_names_a_bank_account_it_can_convert_with() {
    use common_domain::country::CountryCode;
    use common_domain::ids::BankAccountId;
    use meteroid_domain::BankAccountNew;
    use meteroid_domain::enums::BankAccountFormat;
    use meteroid_store::repositories::bank_accounts::BankAccountsInterface;

    let (env, clients) = open_env().await;
    let account = |currency: &str, format: BankAccountFormat, numbers: &str| BankAccountNew {
        id: BankAccountId::new(),
        tenant_id: ids::TENANT_ID,
        currency: currency.to_string(),
        country: CountryCode::default(),
        bank_name: format!("{currency} Bank"),
        format,
        account_numbers: numbers.to_string(),
    };
    let euros = env
        .store()
        .insert_bank_account(
            common_domain::actor::Actor::System,
            account(
                "EUR",
                BankAccountFormat::IbanBicSwift,
                "DE89370400440532013000",
            ),
        )
        .await
        .expect("an account in EUR")
        .id;
    let dollars = env
        .store()
        .insert_bank_account(
            common_domain::actor::Actor::System,
            account(
                "USD",
                BankAccountFormat::AccountRouting,
                "000123456789 110000000",
            ),
        )
        .await
        .expect("an account in USD")
        .id;
    let paid_to = |account_id: String| api::quotes::v1::CreateQuote {
        payment_methods_config: Some(api::subscriptions::v1::PaymentMethodsConfig {
            config: Some(
                api::subscriptions::v1::payment_methods_config::Config::BankTransfer(
                    api::subscriptions::v1::BankTransfer {
                        bank_account_id: Some(account_id),
                    },
                ),
            ),
        }),
        charge_automatically: Some(false),
        ..payload(30)
    };
    let before = quote_count(&env).await;

    for refused_account in [dollars.as_proto(), BankAccountId::new().as_proto()] {
        let refused = create(&clients, paid_to(refused_account.clone()))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
        assert!(
            refused.message().contains("bank_account"),
            "{refused_account}: {refused:?}"
        );
    }
    assert_eq!(quote_count(&env).await, before, "no quote written");

    let quote_id = create(&clients, paid_to(euros.as_proto()))
        .await
        .expect("an account in the quote's currency");
    let stored = env
        .store()
        .get_quote_by_id(ids::TENANT_ID, quote_id)
        .await
        .expect("the quote");
    assert_eq!(
        stored.payment_methods_config,
        Some(
            meteroid_domain::subscriptions::PaymentMethodsConfig::BankTransfer {
                account_id: Some(euros),
            }
        )
    );
}
