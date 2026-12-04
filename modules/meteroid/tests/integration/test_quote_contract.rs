//! A quote's payment schedule written with the quote itself (R-197): kept, replaced or cleared by
//! its updates, refused whole with it, and changed only with `contract_terms_full`.

use std::sync::Arc;

use chrono::NaiveDate;
use common_domain::ids::{BaseId, QuoteId};
use meteroid::module::Modules;
use meteroid_domain::subscription_phases::{MilestoneDue, QuoteMilestone};
use meteroid_grpc::meteroid::api;
use meteroid_grpc::meteroid::api::subscriptionphases::v1::{Milestone, milestone};
use meteroid_store::repositories::QuotesInterface;
use meteroid_testkit::editions::{OpenEdition, core_test_modules};
use tonic::{Code, Status};

use crate::data::ids;
use crate::harness::{TestEnv, test_env_with_modules, test_env_with_seed};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::SeedLevel;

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
    env.set_now(date(6, 10).and_hms_opt(9, 0, 0).unwrap().and_utc());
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

fn due_on(due: milestone::Due) -> Option<milestone::Due> {
    Some(due)
}

/// Kick-off on signature, go-live on its event, training on August 15th.
fn schedule() -> Vec<Milestone> {
    vec![
        Milestone {
            label: "Kick-off".to_string(),
            amount_subunit: 100_000,
            due: due_on(milestone::Due::OnSignature(milestone::Signature {})),
        },
        Milestone {
            label: "Go-live".to_string(),
            amount_subunit: 50_000,
            due: due_on(milestone::Due::OnEvent(milestone::Event {})),
        },
        Milestone {
            label: "Training".to_string(),
            amount_subunit: 30_000,
            due: due_on(milestone::Due::OnDate(date(8, 15).to_string())),
        },
    ]
}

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

/// The seats quote starting July 1st, with `net_terms` and, when given, `milestones`.
fn payload(net_terms: i32, milestones: Option<Vec<Milestone>>) -> api::quotes::v1::CreateQuote {
    api::quotes::v1::CreateQuote {
        start_date: Some(date(7, 1).to_string()),
        billing_day_anchor: Some(1),
        net_terms: Some(net_terms),
        payment_schedule: milestones
            .map(|milestones| api::quotes::v1::QuotePaymentSchedule { milestones }),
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

/// Created with its payment schedule in one call, stored in order; an update without one keeps
/// it, an update with an empty one clears it.
#[tokio::test]
async fn a_payment_schedule_is_written_with_its_quote() {
    let (env, clients) = open_env().await;

    let quote_id = create(&clients, payload(30, Some(schedule())))
        .await
        .expect("create with a schedule");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 30));

    update(&clients, quote_id, payload(45, None))
        .await
        .expect("update without a schedule");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));

    update(&clients, quote_id, payload(45, Some(vec![])))
        .await
        .expect("update clearing the schedule");
    assert_eq!(stored(&env, quote_id).await, (vec![], 45));
}

/// A milestone dated today or with no label refuses the whole create, no quote written; on an
/// update it refuses the edit, the quote kept as stored.
#[tokio::test]
async fn a_refused_milestone_refuses_the_whole_quote_write() {
    let (env, clients) = open_env().await;
    let before = quote_count(&env).await;

    let dated_today = Milestone {
        label: "Kick-off".to_string(),
        amount_subunit: 100_000,
        due: due_on(milestone::Due::OnDate(date(6, 10).to_string())),
    };
    let refused = create(&clients, payload(30, Some(vec![dated_today.clone()])))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    assert!(
        refused.message().contains("a date after today"),
        "{refused:?}"
    );
    let unnamed = Milestone {
        label: "  ".to_string(),
        ..schedule().remove(0)
    };
    let refused = create(&clients, payload(30, Some(vec![unnamed])))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    assert_eq!(quote_count(&env).await, before, "no quote written");

    let quote_id = create(&clients, payload(30, Some(schedule())))
        .await
        .expect("create with a schedule");
    let refused = update(&clients, quote_id, payload(45, Some(vec![dated_today])))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    assert_eq!(
        stored(&env, quote_id).await,
        (stored_schedule(), 30),
        "neither the schedule nor the net terms changed"
    );
}

/// Without `contract_terms_full` a new schedule is refused, on create and on update; resending
/// the stored one, with another edit, and clearing it stay open.
#[tokio::test]
async fn changing_a_payment_schedule_needs_contract_terms_full() {
    let (env, clients) = core_env().await;
    let before = quote_count(&env).await;

    let refused = create(&clients, payload(30, Some(schedule())))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::PermissionDenied, "{refused:?}");
    assert_eq!(
        refused.message(),
        "Payment schedules are not available for your plan"
    );
    assert_eq!(quote_count(&env).await, before);

    let quote_id = create(&clients, payload(30, None))
        .await
        .expect("create without a schedule");
    env.services()
        .set_quote_milestones(ids::TENANT_ID, quote_id, stored_schedule())
        .await
        .expect("a schedule set before the plan changed");

    update(&clients, quote_id, payload(45, Some(schedule())))
        .await
        .expect("the stored schedule resent");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));

    let mut changed = schedule();
    changed[0].amount_subunit = 120_000;
    let refused = update(&clients, quote_id, payload(45, Some(changed)))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::PermissionDenied, "{refused:?}");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));

    update(&clients, quote_id, payload(45, Some(vec![])))
        .await
        .expect("clearing stays open");
    assert_eq!(stored(&env, quote_id).await, (vec![], 45));
}

/// A sent quote's payment schedule is the one signed: an update of the pending quote resending it
/// (its labels spaced differently) is accepted, one changing it or clearing it is refused whole.
#[tokio::test]
async fn a_sent_quote_keeps_its_payment_schedule() {
    let (env, clients) = open_env().await;
    let quote_id = create(&clients, payload(30, Some(schedule())))
        .await
        .expect("create with a schedule");
    env.store()
        .publish_quote(
            common_domain::actor::Actor::System,
            quote_id,
            ids::TENANT_ID,
        )
        .await
        .expect("published");

    let mut spaced = schedule();
    spaced[0].label = " Kick-off ".to_string();
    update(&clients, quote_id, payload(45, Some(spaced)))
        .await
        .expect("the signed schedule resent");
    assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));

    let mut changed = schedule();
    changed[0].amount_subunit = 120_000;
    for refused in [Some(changed), Some(vec![])] {
        let refused = update(&clients, quote_id, payload(60, refused))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
        assert_eq!(stored(&env, quote_id).await, (stored_schedule(), 45));
    }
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

/// Duplicated on June 10th, a quote starting September 1st copies its whole payment schedule;
/// duplicated on August 15th, the training milestone due that day is left out and named, the
/// others copied in order.
#[tokio::test]
async fn a_duplicate_copies_the_milestones_still_ahead() {
    let (env, clients) = open_env().await;
    let source = create(
        &clients,
        api::quotes::v1::CreateQuote {
            start_date: Some(date(9, 1).to_string()),
            ..payload(30, Some(schedule()))
        },
    )
    .await
    .expect("create with a schedule");

    let (copy, warnings) = duplicate(&clients, source).await;
    assert_ne!(copy, source);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(stored(&env, copy).await, (stored_schedule(), 30));

    env.set_now(date(8, 15).and_hms_opt(9, 0, 0).unwrap().and_utc());
    let (copy, warnings) = duplicate(&clients, source).await;
    assert_eq!(
        warnings,
        vec!["Milestone Training not copied: it was dated 2025-08-15".to_string()]
    );
    let mut ahead = stored_schedule();
    ahead.pop();
    assert_eq!(stored(&env, copy).await, (ahead, 30));
    assert_eq!(
        stored(&env, source).await,
        (stored_schedule(), 30),
        "the source kept as it is"
    );
}

/// Without `contract_terms_full`, a duplicate of a quote whose payment schedule was set before the
/// plan changed is made without it, named rather than refused.
#[tokio::test]
async fn a_duplicate_without_contract_terms_full_leaves_the_payment_schedule_out() {
    let (env, clients) = core_env().await;
    let source = create(&clients, payload(30, None))
        .await
        .expect("create without a schedule");
    env.services()
        .set_quote_milestones(ids::TENANT_ID, source, stored_schedule())
        .await
        .expect("a schedule set before the plan changed");

    let (copy, warnings) = duplicate(&clients, source).await;
    assert_eq!(
        warnings,
        vec!["Payment schedule not copied: not available for your plan".to_string()]
    );
    assert_eq!(stored(&env, copy).await, (vec![], 30));
    assert_eq!(stored(&env, source).await, (stored_schedule(), 30));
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

/// The form's payment schedule is in the preview's contract value: 1,800.00 of milestones (all in
/// its first year of 12 months) on its total, committed total, annual value and first year, the
/// 1,000.00 kick-off on signature on its first invoice; its recurring totals unchanged. Without a
/// schedule in the form, a saved quote's stored one is valued; an empty one in the form values
/// none.
#[tokio::test]
async fn the_totals_preview_values_the_payment_schedule() {
    let (_env, clients) = open_env().await;
    let without = preview(&clients, None, payload(30, None)).await;
    let with = preview(&clients, None, payload(30, Some(schedule()))).await;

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

    let saved = create(&clients, payload(30, Some(schedule())))
        .await
        .expect("create with a schedule");
    assert_eq!(
        preview(&clients, Some(saved), payload(30, None)).await,
        with
    );
    assert_eq!(
        preview(&clients, Some(saved), payload(30, Some(vec![]))).await,
        without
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
        ..payload(30, None)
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
