//! A quote's schedule saved with it, its value over its whole term, and its lifecycle: what is
//! signed is what converts.
use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, QuoteId};
use meteroid_domain::SubscriptionActivationCondition;
use meteroid_domain::enums::{QuoteStatusEnum, SubscriptionFeeBillingPeriod};
use meteroid_domain::quotes::{QuoteNew, QuotePriceComponentNew, QuoteSchedule};
use meteroid_domain::subscription_components::SubscriptionFee;
use meteroid_domain::subscription_phases::{PhaseComponent, PhaseTerms, QuoteTerm};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_store::repositories::quotes::QuotesInterface;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{TestEnv, test_env};
use crate::helpers::phases::{at, day, documents};

/// A draft quote on Starter for Uber selling its platform fee alone at 29.00 a month, written
/// with `schedule` in one request.
async fn quote(
    env: &TestEnv,
    start: Option<NaiveDate>,
    expires_at: Option<chrono::NaiveDateTime>,
    schedule: Option<QuoteSchedule>,
) -> meteroid_domain::StoreResult<QuoteId> {
    let quote_id = QuoteId::new();
    env.store()
        .insert_quote_with_details(
            QuoteNew {
                id: quote_id,
                status: QuoteStatusEnum::Draft,
                tenant_id: TENANT_ID,
                customer_id: CUST_UBER_ID,
                plan_version_id: PLAN_VERSION_STARTER_ID,
                currency: "EUR".to_string(),
                quote_number: String::new(),
                trial_duration_days: None,
                trial_free: None,
                trial_plan_id: None,
                trial_end_action: Default::default(),
                resource_id: None,
                billing_start_date: start,
                billing_end_date: None,
                billing_day_anchor: None,
                activation_condition: SubscriptionActivationCondition::OnStart,
                valid_until: None,
                expires_at: expires_at.map(meteroid_domain::quotes::QuoteExpiry::At),
                internal_notes: None,
                cover_image: None,
                overview: None,
                terms_and_services: None,
                net_terms: 0,
                attachments: vec![],
                pdf_document_id: None,
                sharing_key: None,
                recipients: vec![meteroid_domain::quotes::RecipientDetails {
                    name: "Uber Buyer".to_string(),
                    email: "buyer@uber.example".to_string(),
                }],
                auto_advance_invoices: true,
                charge_automatically: false,
                invoice_memo: None,
                create_subscription_on_acceptance: false,
                payment_methods_config: None,
                custom_properties: serde_json::Value::Null,
                entitlements: vec![],
                owner_id: None,
                template_id: None,
                display_options: Default::default(),
                sections: vec![],
                signature_level: Default::default(),
                consent_text: None,
                countersigners: vec![],
                hubspot_deal_id: None,
                max_discount_percent: None,
                allow_questions: true,
                allow_change_requests: true,
                allow_decline: true,
                plan_option: None,
                offer: None,
            },
            vec![QuotePriceComponentNew {
                name: "Platform Fee".to_string(),
                quote_id,
                price_component_id: Some(COMP_STARTER_PLATFORM_FEE_ID),
                product_id: None,
                period: SubscriptionFeeBillingPeriod::Monthly,
                fee: SubscriptionFee::Rate {
                    rate: Decimal::new(2900, 2),
                },
                is_override: false,
                price_id: None,
                example_usage_quantity: None,
                description: None,
                sort_order: 0,
                discount_percent: None,
                list_fee: None,
            }],
            vec![],
            vec![],
            vec![],
            None,
            schedule,
            Actor::System,
        )
        .await
        .map(|_| quote_id)
}

fn platform_at(offset_months: u32, price: Decimal) -> PlanPhaseTemplate {
    PlanPhaseTemplate {
        offset_months,
        label: None,
        terms: PhaseTerms {
            components: vec![PhaseComponent {
                plan_component: Some(COMP_STARTER_PLATFORM_FEE_ID),
                price: Some(price),
                ..PhaseComponent::default()
            }],
            ..PhaseTerms::default()
        },
    }
}

fn term(months: u32) -> QuoteTerm {
    QuoteTerm {
        term_months: months,
        auto_renew: false,
        renewal_months: 12,
        notice_days: 0,
        uplift_percent: None,
        cancellation: Default::default(),
    }
}

async fn detailed(env: &TestEnv, quote_id: QuoteId) -> meteroid_domain::quotes::DetailedQuote {
    env.store()
        .get_detailed_quote_by_id(TENANT_ID, quote_id)
        .await
        .expect("the quote")
}

/// A quote created with a ramp (29.00, then 39.00 from month 12) and an 84-month term in one
/// request is numbered by its tenant and valued over all of its term: 12 × 29.00 + 72 × 39.00 =
/// 3,156.00, its last year 468.00.
/// Rules: R-155, R-165
#[rstest]
#[tokio::test]
async fn a_quote_is_created_with_its_schedule_and_valued_over_its_term(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let quote_id = quote(
        &env,
        Some(day(1, 1)),
        None,
        Some(QuoteSchedule {
            phases: vec![platform_at(0, dec!(29.00)), platform_at(12, dec!(39.00))],
            term: Some(term(84)),
        }),
    )
    .await
    .expect("a quote with its schedule");
    let stored = detailed(&env, quote_id).await;
    assert!(stored.quote.quote_number.starts_with("Q-0"));
    assert_eq!(stored.phases.len(), 2);
    assert_eq!(stored.term.as_ref().map(|t| t.term_months), Some(84));

    let value = env
        .services()
        .quote_contract_value(TENANT_ID, &stored)
        .await
        .expect("valued");
    assert_eq!(value.total, dec!(3156.00));
    assert_eq!(value.years.len(), 7);
    assert_eq!(value.years[0], dec!(348.00));
    assert_eq!(value.years[6], dec!(468.00));
    assert_eq!(value.first_invoice_on, Some(day(1, 1)));
}

/// A quote starting February 1 with a ramp (29.00, then 39.00 from month 3) over 6 months is
/// valued 3 × 29.00 + 3 × 39.00 = 204.00, and converted on January 10, before its start, bills
/// 29.00 in February, March and April, then 39.00 in May.
/// Rules: R-165, R-193
#[rstest]
#[tokio::test]
async fn a_quote_starting_later_converts_with_its_ramp(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let quote_id = quote(
        &env,
        Some(day(2, 1)),
        None,
        Some(QuoteSchedule {
            phases: vec![platform_at(0, dec!(29.00)), platform_at(3, dec!(39.00))],
            term: Some(term(6)),
        }),
    )
    .await
    .expect("a quote starting later");
    let value = env
        .services()
        .quote_contract_value(TENANT_ID, &detailed(&env, quote_id).await)
        .await
        .expect("valued before its start");
    assert_eq!(value.total, dec!(204.00));

    env.store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("published");
    env.store()
        .accept_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("accepted");
    let sub_id = env
        .services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
        .expect("converted before its start")
        .subscription
        .id;
    // Both phases listed, the first from the start though its price is in the rows (R-193).
    assert_eq!(
        env.services()
            .list_subscription_phases(TENANT_ID, sub_id)
            .await
            .expect("phases")
            .iter()
            .map(|phase| (phase.start_date, phase.end_date))
            .collect::<Vec<_>>(),
        vec![(day(2, 1), Some(day(5, 1))), (day(5, 1), None)]
    );
    env.run_until(day(5, 2)).await;
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|invoice| (invoice.billing_period_start, invoice.subtotal))
            .collect::<Vec<_>>(),
        vec![
            (day(2, 1), 2900),
            (day(3, 1), 2900),
            (day(4, 1), 2900),
            (day(5, 1), 3900),
        ]
    );
}

/// A schedule that cannot convert is refused with the quote: nothing is stored.
/// Rules: R-155
#[rstest]
#[tokio::test]
async fn a_quote_whose_term_cannot_convert_is_not_created(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let refused = quote(
        &env,
        Some(day(1, 1)),
        None,
        Some(QuoteSchedule {
            phases: vec![],
            term: Some(term(0)),
        }),
    )
    .await;
    assert!(format!("{:?}", refused.expect_err("refused")).contains("1 to 120 months"));
}

/// A quote with no start date accepted on January 10 and converted on February 3 starts on
/// January 10, its first invoice that day's: 29.00 for January 10 to February 10.
/// Rules: R-194
#[rstest]
#[tokio::test]
async fn a_quote_without_a_start_starts_when_accepted(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 10, 12));
    let quote_id = quote(&env, None, None, None).await.expect("a quote");
    env.store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("published");
    env.store()
        .accept_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("accepted");
    env.set_now(at(2, 3, 12));
    let sub_id = env
        .services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;
    assert_eq!(env.get_subscription(sub_id).await.start_date, day(1, 10));
    env.run_until(day(2, 4)).await;
    assert_eq!(
        documents(&env, sub_id).await[..1],
        ["Recurring 2024-01-10: Platform Fee 2024-01-10..2024-02-10 2900"]
    );
}

/// A pending quote past its expiry expires and can no longer be signed; one still valid is kept.
/// Rules: R-194
#[rstest]
#[tokio::test]
async fn a_pending_quote_expires_past_its_date(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let overdue = quote(&env, Some(day(2, 1)), Some(at(1, 15, 0).naive_utc()), None)
        .await
        .expect("a quote");
    let valid = quote(&env, Some(day(2, 1)), Some(at(3, 1, 0).naive_utc()), None)
        .await
        .expect("a quote");
    for id in [overdue, valid] {
        env.store()
            .publish_quote(Actor::System, id, TENANT_ID)
            .await
            .expect("published");
    }
    env.set_now(at(1, 20, 12));
    let expired = env.store().expire_overdue_quotes(100).await.expect("swept");
    assert_eq!(expired, 1);
    assert_eq!(
        detailed(&env, overdue).await.quote.status,
        QuoteStatusEnum::Expired
    );
    assert_eq!(
        detailed(&env, valid).await.quote.status,
        QuoteStatusEnum::Pending
    );
    let again = env
        .store()
        .publish_quote(Actor::System, overdue, TENANT_ID)
        .await;
    assert!(format!("{:?}", again.expect_err("expired")).contains("draft"));
}

/// A quote duplicated is a new draft with its lines, ramp and term, and a number of its own.
/// Rules: R-155
#[rstest]
#[tokio::test]
async fn a_duplicated_quote_keeps_its_schedule(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let source_id = quote(
        &env,
        Some(day(1, 1)),
        None,
        Some(QuoteSchedule {
            phases: vec![platform_at(0, dec!(29.00)), platform_at(3, dec!(39.00))],
            term: Some(term(12)),
        }),
    )
    .await
    .expect("a quote");
    let source = detailed(&env, source_id).await;
    let copy = source.copy_as(QuoteId::new(), None, None);
    let created = env
        .store()
        .insert_quote_with_details(
            copy.quote,
            copy.components,
            copy.add_ons,
            copy.coupons,
            vec![],
            copy.minimum,
            Some(copy.schedule),
            Actor::System,
        )
        .await
        .expect("duplicated");
    let duplicate = detailed(&env, created.id).await;
    assert_eq!(duplicate.quote.status, QuoteStatusEnum::Draft);
    assert_ne!(duplicate.quote.quote_number, source.quote.quote_number);
    assert_eq!(duplicate.components.len(), 1);
    assert_eq!(
        duplicate
            .phases
            .iter()
            .map(|p| (p.offset_months, p.terms.components[0].price))
            .collect::<Vec<_>>(),
        vec![(0, Some(dec!(29.00))), (3, Some(dec!(39.00)))]
    );
    assert_eq!(duplicate.term.map(|t| t.term_months), Some(12));
}
