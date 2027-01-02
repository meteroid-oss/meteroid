//! An accepted quote converts once into its subscription, whoever converts it and however often:
//! a failure is kept with the quote and announced once, cancelling settles it, and what was
//! signed (terms, properties, lines, ramp, coupon, option) is what the subscription gets.
use std::sync::Arc;

use common_domain::actor::Actor;
use common_domain::country::CountryCode;
use common_domain::ids::{
    BankAccountId, BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, QuoteId,
};
use common_domain::pgmq::{MessageReadQty, MessageReadVtSec};
use diesel_models::entity_activity::EntityActivityRow;
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use diesel_models::quote_lifecycle::QuoteConversionFailureRow;
use meteroid_domain::BankAccountNew;
use meteroid_domain::custom_property_definitions::{
    CustomPropertyDefinitionNew, PropertyConfig, SelectOption,
};
use meteroid_domain::enums::{
    BankAccountFormat, BillingPeriodEnum, CustomPropertyEntityType, CustomPropertyType,
    FeeTypeEnum, QuoteStatusEnum, SubscriptionFeeBillingPeriod,
};
use meteroid_domain::errors::StoreError;
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_domain::pgmq::{PgmqMessage, PgmqQueue};
use meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew;
use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::quotes::{
    QuoteAddOnNew, QuoteCouponNew, QuoteNew, QuotePriceComponentNew, QuoteSchedule,
    RecipientDetails,
};
use meteroid_domain::subscription_components::SubscriptionFee;
use meteroid_domain::subscription_phases::{PhaseComponent, PhaseTerms, QuoteTerm};
use meteroid_domain::subscriptions::PaymentMethodsConfig;
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_domain::{StoreResult, SubscriptionActivationCondition};
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::bank_accounts::BankAccountsInterface;
use meteroid_store::repositories::pgmq::PgmqInterface;
use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;
use meteroid_store::repositories::quotes::QuotesInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use meteroid_store::services::{QuoteConversion as Conversion, QuoteConversionResult};
use meteroid_testkit::custom_properties::create_custom_property_definition;
use meteroid_workers::pgmq::processor::PgmqHandler;
use meteroid_workers::pgmq::quote_conversion::QuoteConversion;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp, SeedPrice, option_id};
use crate::harness::{TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day};

/// A draft quote on Starter for Uber starting January 1, signed by its one recipient.
fn quote_new(quote_id: QuoteId) -> QuoteNew {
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
        billing_start_date: Some(day(1, 1)),
        billing_end_date: None,
        billing_day_anchor: None,
        activation_condition: SubscriptionActivationCondition::OnStart,
        valid_until: None,
        expires_at: None,
        internal_notes: None,
        cover_image: None,
        overview: None,
        terms_and_services: None,
        net_terms: 0,
        attachments: vec![],
        pdf_document_id: None,
        sharing_key: None,
        recipients: vec![RecipientDetails {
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
    }
}

/// Starter's platform fee at `rate` a month.
fn platform(quote_id: QuoteId, rate: Decimal) -> QuotePriceComponentNew {
    QuotePriceComponentNew {
        name: "Platform Fee".to_string(),
        quote_id,
        price_component_id: Some(COMP_STARTER_PLATFORM_FEE_ID),
        product_id: None,
        period: SubscriptionFeeBillingPeriod::Monthly,
        fee: SubscriptionFee::Rate { rate },
        is_override: false,
        price_id: None,
        example_usage_quantity: None,
        description: None,
        sort_order: 0,
        discount_percent: None,
        list_fee: None,
    }
}

async fn insert(
    env: &TestEnv,
    quote: QuoteNew,
    components: Vec<QuotePriceComponentNew>,
    add_ons: Vec<QuoteAddOnNew>,
    coupons: Vec<QuoteCouponNew>,
    schedule: Option<QuoteSchedule>,
) -> StoreResult<QuoteId> {
    env.store()
        .insert_quote_with_details(
            quote,
            components,
            add_ons,
            coupons,
            vec![],
            None,
            schedule,
            Actor::System,
        )
        .await
        .map(|quote| quote.id)
}

/// A draft selling the platform fee alone at 29.00 a month.
async fn draft(env: &TestEnv, quote: QuoteNew) -> QuoteId {
    let quote_id = quote.id;
    insert(
        env,
        quote,
        vec![platform(quote_id, dec!(29.00))],
        vec![],
        vec![],
        None,
    )
    .await
    .expect("a draft quote")
}

async fn publish(env: &TestEnv, quote_id: QuoteId) {
    env.store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("published");
}

async fn accept(env: &TestEnv, quote_id: QuoteId) {
    env.store()
        .accept_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect("accepted");
}

async fn publish_and_accept(env: &TestEnv, quote_id: QuoteId) {
    publish(env, quote_id).await;
    accept(env, quote_id).await;
}

async fn convert(env: &TestEnv, quote_id: QuoteId) -> StoreResult<QuoteConversionResult> {
    env.services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
}

async fn quote_of(env: &TestEnv, quote_id: QuoteId) -> meteroid_domain::Quote {
    env.store()
        .get_quote_by_id(TENANT_ID, quote_id)
        .await
        .expect("the quote")
}

async fn detailed(env: &TestEnv, quote_id: QuoteId) -> meteroid_domain::quotes::DetailedQuote {
    env.store()
        .get_detailed_quote_by_id(TENANT_ID, quote_id)
        .await
        .expect("the detailed quote")
}

fn term(months: u32, auto_renew: bool, renewal_months: u32) -> QuoteTerm {
    QuoteTerm {
        term_months: months,
        auto_renew,
        renewal_months,
        notice_days: 0,
        uplift_percent: None,
        cancellation: Default::default(),
    }
}

async fn subscriptions_of(env: &TestEnv, quote_id: QuoteId) -> i64 {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::subscription::dsl as s;
    s::subscription
        .filter(s::tenant_id.eq(TENANT_ID))
        .filter(s::quote_id.eq(Some(quote_id.as_uuid())))
        .count()
        .get_result(&mut env.conn().await)
        .await
        .expect("a count of the quote's subscriptions")
}

async fn failure_rows(env: &TestEnv, quote_id: QuoteId) -> Vec<QuoteConversionFailureRow> {
    QuoteConversionFailureRow::list_for(&mut env.conn().await, TENANT_ID, &[quote_id])
        .await
        .expect("the quote's failed conversions")
}

async fn webhook_events(env: &TestEnv) -> Vec<OutboxEvent> {
    env.store()
        .pgmq_read(
            PgmqQueue::WebhookOut,
            MessageReadQty(500),
            MessageReadVtSec(0),
        )
        .await
        .expect("read the webhook_out queue")
        .into_iter()
        .filter_map(|m| m.message)
        .filter_map(|m| serde_json::from_value::<OutboxEvent>(m.0).ok())
        .collect()
}

async fn failures_announced(env: &TestEnv, quote_id: QuoteId) -> usize {
    webhook_events(env)
        .await
        .iter()
        .filter(|e| matches!(e, OutboxEvent::QuoteConversionFailed(f) if f.quote_id == quote_id))
        .count()
}

/// The quote's acceptance as the conversion worker reads it from its queue.
async fn accepted_message(env: &TestEnv, quote_id: QuoteId) -> PgmqMessage {
    env.store()
        .pgmq_read(
            PgmqQueue::QuoteConversion,
            MessageReadQty(50),
            MessageReadVtSec(0),
        )
        .await
        .expect("read the quote_conversion queue")
        .into_iter()
        .find(|msg| {
            msg.message
                .as_ref()
                .and_then(|m| serde_json::from_value::<OutboxEvent>(m.0.clone()).ok())
                .is_some_and(
                    |e| matches!(e, OutboxEvent::QuoteAccepted(a) if a.quote_id == quote_id),
                )
        })
        .expect("the quote's acceptance on the conversion queue")
}

fn worker(env: &TestEnv) -> QuoteConversion {
    QuoteConversion::new(Arc::new(env.services().clone()))
}

fn refused(err: &error_stack::Report<StoreError>, says: &str) -> bool {
    err.current_context().to_string().contains(says) || format!("{err:?}").contains(says)
}

/// Accepted with `create_subscription_on_acceptance`, the quote is converted by the worker from
/// its acceptance message; the message delivered again is acked and converts nothing more: one
/// subscription. Accepted without it, the message is acked and the quote stays unconverted.
#[rstest]
#[tokio::test]
async fn the_conversion_worker_converts_an_accepted_quote_once(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let handler = worker(&env);

    let mut on_acceptance = quote_new(QuoteId::new());
    on_acceptance.create_subscription_on_acceptance = true;
    let converting = draft(&env, on_acceptance).await;
    publish_and_accept(&env, converting).await;
    let message = accepted_message(&env, converting).await;

    let handled = handler
        .handle(std::slice::from_ref(&message))
        .await
        .expect("handled");
    assert_eq!(handled.succeeded, vec![message.msg_id]);
    assert!(handled.failed.is_empty(), "{:?}", handled.failed);
    let sub_id = quote_of(&env, converting)
        .await
        .converted_to_subscription_id
        .expect("converted by the worker");
    assert_eq!(subscriptions_of(&env, converting).await, 1);

    let redelivered = handler
        .handle(std::slice::from_ref(&message))
        .await
        .expect("handled again");
    assert_eq!(redelivered.succeeded, vec![message.msg_id]);
    assert!(redelivered.failed.is_empty(), "{:?}", redelivered.failed);
    assert_eq!(
        quote_of(&env, converting)
            .await
            .converted_to_subscription_id,
        Some(sub_id)
    );
    assert_eq!(subscriptions_of(&env, converting).await, 1);

    let manual = draft(&env, quote_new(QuoteId::new())).await;
    publish_and_accept(&env, manual).await;
    let message = accepted_message(&env, manual).await;
    let handled = handler
        .handle(std::slice::from_ref(&message))
        .await
        .expect("handled");
    assert_eq!(handled.succeeded, vec![message.msg_id]);
    assert!(handled.failed.is_empty(), "{:?}", handled.failed);
    assert_eq!(
        quote_of(&env, manual).await.converted_to_subscription_id,
        None
    );
    assert_eq!(subscriptions_of(&env, manual).await, 0);
}

/// Two conversions of one accepted quote at once both succeed with the same subscription, only
/// one of them creating it: one subscription, no failure recorded or announced. A third one
/// afterwards returns that subscription as converted already.
#[rstest]
#[tokio::test]
async fn concurrent_conversions_create_one_subscription(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let quote_id = draft(&env, quote_new(QuoteId::new())).await;
    publish_and_accept(&env, quote_id).await;

    let (first, second) = tokio::join!(convert(&env, quote_id), convert(&env, quote_id));
    let first = first.expect("the first conversion");
    let second = second.expect("the second conversion");
    assert_eq!(first.subscription.id, second.subscription.id);
    assert_eq!(
        [&first, &second]
            .iter()
            .filter(|result| !result.already_converted)
            .count(),
        1,
        "exactly one of them created the subscription"
    );
    assert_eq!(subscriptions_of(&env, quote_id).await, 1);
    assert_eq!(
        quote_of(&env, quote_id).await.converted_to_subscription_id,
        Some(first.subscription.id)
    );
    assert!(failure_rows(&env, quote_id).await.is_empty());
    assert!(detailed(&env, quote_id).await.conversion_failure.is_none());
    assert_eq!(failures_announced(&env, quote_id).await, 0);

    let third = convert(&env, quote_id).await.expect("a third conversion");
    assert!(third.already_converted);
    assert_eq!(third.subscription.id, first.subscription.id);
    assert_eq!(subscriptions_of(&env, quote_id).await, 1);
}

/// A 1-month term from January 1 that does not renew, accepted on January 1, cannot convert on
/// February 5: its term ended on February 1. The failure is kept with the quote and announced
/// once; the worker failing again on February 6 updates it without a second announcement.
/// Cancelling the accepted quote settles it: no failure shown, a conversion refused without being
/// recorded, and the worker acks its acceptance.
#[rstest]
#[tokio::test]
async fn a_failed_conversion_is_recorded_announced_once_and_settled_by_cancelling(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let mut new = quote_new(QuoteId::new());
    new.create_subscription_on_acceptance = true;
    let quote_id = new.id;
    insert(
        &env,
        new,
        vec![platform(quote_id, dec!(29.00))],
        vec![],
        vec![],
        Some(QuoteSchedule {
            phases: vec![],
            term: Some(term(1, false, 12)),
        }),
    )
    .await
    .expect("a quote with a 1-month term");
    publish_and_accept(&env, quote_id).await;
    let message = accepted_message(&env, quote_id).await;

    env.set_now(at(2, 5, 12));
    let failed = convert(&env, quote_id).await.expect_err("its term ended");
    assert!(
        refused(&failed, "contract term ended on 2024-02-01"),
        "{failed:?}"
    );
    let failure = detailed(&env, quote_id)
        .await
        .conversion_failure
        .expect("the failure kept with the quote");
    assert_eq!(
        failure.error,
        "the quote's contract term ended on 2024-02-01: it cannot convert, cancel the quote"
    );
    assert!(failure.failed_at >= at(2, 5, 12).naive_utc());
    assert!(failure.failed_at < at(2, 6, 12).naive_utc());
    assert_eq!(failures_announced(&env, quote_id).await, 1);
    assert_eq!(subscriptions_of(&env, quote_id).await, 0);

    env.set_now(at(2, 6, 12));
    let retried = worker(&env)
        .handle(std::slice::from_ref(&message))
        .await
        .expect("handled");
    assert!(retried.succeeded.is_empty());
    assert_eq!(
        retried.failed.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![message.msg_id]
    );
    let again = detailed(&env, quote_id)
        .await
        .conversion_failure
        .expect("still failing");
    assert!(again.failed_at >= at(2, 6, 12).naive_utc(), "{again:?}");
    assert_eq!(failures_announced(&env, quote_id).await, 1);

    let cancelled = env
        .store()
        .cancel_quote(
            Actor::System,
            quote_id,
            TENANT_ID,
            Some("Term over".to_string()),
        )
        .await
        .expect("an accepted quote without its subscription is cancelled");
    assert_eq!(cancelled.status, QuoteStatusEnum::Cancelled);
    assert!(detailed(&env, quote_id).await.conversion_failure.is_none());
    assert!(failure_rows(&env, quote_id).await.is_empty());

    let refused_after = convert(&env, quote_id).await.expect_err("cancelled");
    assert!(
        matches!(
            refused_after.current_context(),
            StoreError::InvalidArgument(_)
        ),
        "{refused_after:?}"
    );
    assert_eq!(failures_announced(&env, quote_id).await, 1);

    let acked = worker(&env)
        .handle(std::slice::from_ref(&message))
        .await
        .expect("handled");
    assert_eq!(acked.succeeded, vec![message.msg_id]);
    assert!(acked.failed.is_empty(), "{:?}", acked.failed);
    assert_eq!(subscriptions_of(&env, quote_id).await, 0);
    assert_eq!(failures_announced(&env, quote_id).await, 1);
}

/// A 1-month term from January 1 renewing every 2 months, converted on February 10 after its
/// first end (February 1), rolls on by its renewal: its term ends on April 1, the first renewal
/// after that day.
#[rstest]
#[tokio::test]
async fn an_auto_renewing_term_already_ended_converts_on_its_next_renewal(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let new = quote_new(QuoteId::new());
    let quote_id = new.id;
    insert(
        &env,
        new,
        vec![platform(quote_id, dec!(29.00))],
        vec![],
        vec![],
        Some(QuoteSchedule {
            phases: vec![],
            term: Some(term(1, true, 2)),
        }),
    )
    .await
    .expect("a quote with a renewing term");
    publish_and_accept(&env, quote_id).await;

    env.set_now(at(2, 10, 12));
    let sub_id = convert(&env, quote_id)
        .await
        .expect("converted past its first end")
        .subscription
        .id;
    let term = env
        .services()
        .get_subscription_term(TENANT_ID, sub_id)
        .await
        .expect("read its term")
        .expect("a term");
    assert_eq!(term.term_end, day(4, 1));
    assert!(term.auto_renew);
    assert_eq!(term.renewal_months, 2);
}

/// A converted quote cannot be cancelled. An accepted quote cancelled before its conversion is
/// not converted: the conversion is refused, nothing recorded nor announced.
#[rstest]
#[tokio::test]
async fn cancel_and_convert_exclude_each_other(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let converted = draft(&env, quote_new(QuoteId::new())).await;
    publish_and_accept(&env, converted).await;
    let sub_id = convert(&env, converted)
        .await
        .expect("converted")
        .subscription
        .id;
    let refused_cancel = env
        .store()
        .cancel_quote(Actor::System, converted, TENANT_ID, None)
        .await
        .expect_err("converted");
    assert!(
        refused(
            &refused_cancel,
            "Cannot cancel a quote converted to a subscription"
        ),
        "{refused_cancel:?}"
    );
    let kept = quote_of(&env, converted).await;
    assert_eq!(kept.status, QuoteStatusEnum::Accepted);
    assert_eq!(kept.converted_to_subscription_id, Some(sub_id));

    let cancelled = draft(&env, quote_new(QuoteId::new())).await;
    publish_and_accept(&env, cancelled).await;
    env.store()
        .cancel_quote(Actor::System, cancelled, TENANT_ID, None)
        .await
        .expect("cancelled before its conversion");
    let outcome = env
        .services()
        .convert_quote(Actor::System, TENANT_ID, cancelled)
        .await
        .expect("a settled outcome");
    assert!(
        matches!(outcome, Conversion::NotAccepted(QuoteStatusEnum::Cancelled)),
        "{outcome:?}"
    );
    let refused_convert = convert(&env, cancelled).await.expect_err("cancelled");
    assert!(
        matches!(
            refused_convert.current_context(),
            StoreError::InvalidArgument(_)
        ),
        "{refused_convert:?}"
    );
    assert_eq!(subscriptions_of(&env, cancelled).await, 0);
    assert!(failure_rows(&env, cancelled).await.is_empty());
    assert_eq!(failures_announced(&env, cancelled).await, 0);
}

/// A draft saves without a recipient but is neither published nor sent without one, and a pending
/// quote cannot be edited to have none. Without a start date it starts when signed, so a quote
/// ending June 30 is published only when it expires before then: not without an expiry, nor
/// expiring June 30 or July 1, but expiring June 29.
#[rstest]
#[tokio::test]
async fn a_quote_is_sent_only_with_a_recipient_and_a_start_or_an_expiry_before_its_end(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let mut unaddressed = quote_new(QuoteId::new());
    unaddressed.recipients = vec![];
    let unaddressed = draft(&env, unaddressed).await;
    let publish_refused = env
        .store()
        .publish_quote(Actor::System, unaddressed, TENANT_ID)
        .await
        .expect_err("no recipient");
    assert!(
        refused(&publish_refused, "A quote needs a recipient to be sent"),
        "{publish_refused:?}"
    );
    let send_refused = env
        .store()
        .send_quote(Actor::System, unaddressed, TENANT_ID, None, None)
        .await
        .expect_err("no recipient");
    assert!(
        refused(&send_refused, "A quote needs a recipient to be sent"),
        "{send_refused:?}"
    );
    assert_eq!(
        quote_of(&env, unaddressed).await.status,
        QuoteStatusEnum::Draft
    );

    let pending = draft(&env, quote_new(QuoteId::new())).await;
    publish(&env, pending).await;
    let mut emptied = quote_new(pending);
    emptied.quote_number = quote_of(&env, pending).await.quote_number;
    emptied.recipients = vec![];
    let edit_refused = env
        .store()
        .replace_quote(
            emptied,
            vec![platform(pending, dec!(29.00))],
            vec![],
            vec![],
            vec![],
            None,
            None,
            Actor::System,
            false,
            None,
        )
        .await
        .expect_err("a pending quote keeps a recipient");
    assert!(
        refused(&edit_refused, "A quote needs a recipient to be sent"),
        "{edit_refused:?}"
    );
    let kept = quote_of(&env, pending).await;
    assert_eq!(kept.status, QuoteStatusEnum::Pending);
    assert_eq!(kept.recipients.len(), 1);

    let ending = |expires_at: Option<chrono::NaiveDateTime>| {
        let mut quote = quote_new(QuoteId::new());
        quote.billing_start_date = None;
        quote.billing_end_date = Some(day(6, 30));
        quote.expires_at = expires_at.map(meteroid_domain::quotes::QuoteExpiry::At);
        quote
    };
    for expires_at in [
        None,
        Some(at(6, 30, 0).naive_utc()),
        Some(at(7, 1, 0).naive_utc()),
    ] {
        let quote_id = draft(&env, ending(expires_at)).await;
        let refused_end = env
            .store()
            .publish_quote(Actor::System, quote_id, TENANT_ID)
            .await
            .expect_err("it could be signed after its end");
        assert!(
            refused(&refused_end, "must expire before then"),
            "{expires_at:?}: {refused_end:?}"
        );
        assert_eq!(
            quote_of(&env, quote_id).await.status,
            QuoteStatusEnum::Draft
        );
    }
    let in_time = draft(&env, ending(Some(at(6, 29, 0).naive_utc()))).await;
    publish(&env, in_time).await;
    assert_eq!(
        quote_of(&env, in_time).await.status,
        QuoteStatusEnum::Pending
    );
}

#[allow(clippy::too_many_arguments)]
async fn property(
    env: &TestEnv,
    entity_type: CustomPropertyEntityType,
    key: &str,
    name: &str,
    property_type: CustomPropertyType,
    options: &[&str],
    required: bool,
    default_value: Option<serde_json::Value>,
) {
    create_custom_property_definition(
        env.store(),
        CustomPropertyDefinitionNew {
            tenant_id: TENANT_ID,
            entity_type,
            key: key.to_string(),
            name: name.to_string(),
            description: None,
            property_type,
            config: PropertyConfig {
                options: (!options.is_empty()).then(|| {
                    options
                        .iter()
                        .map(|value| SelectOption {
                            value: value.to_string(),
                            label: None,
                        })
                        .collect()
                }),
                ..Default::default()
            },
            required,
            default_value,
            display_order: 0,
        },
    )
    .await;
}

/// A quote's properties carried to its subscription: `signed_on` (a datetime there) normalised
/// to UTC; `region` "us", not an option of the subscription's, dropped and named in its warnings
/// and its conversion's activity, its default "eu" taken; `segment`, which the quote lacks, its
/// default "smb"; `deal_stage`, a quote property only, not carried. A subscription property
/// required without default that the quote lacks is named, the conversion goes on and the
/// others are carried as well.
#[rstest]
#[tokio::test]
async fn a_quotes_custom_properties_carry_to_its_subscription(#[future] test_env: TestEnv) {
    use CustomPropertyEntityType::{Quote, Subscription};
    use CustomPropertyType::{Datetime, SingleSelect, Text};
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    property(
        &env,
        Quote,
        "signed_on",
        "Signed on",
        Text,
        &[],
        false,
        None,
    )
    .await;
    property(
        &env,
        Quote,
        "region",
        "Region",
        SingleSelect,
        &["eu", "us"],
        false,
        None,
    )
    .await;
    property(
        &env,
        Quote,
        "deal_stage",
        "Deal stage",
        Text,
        &[],
        false,
        None,
    )
    .await;
    property(
        &env,
        Subscription,
        "signed_on",
        "Signed on",
        Datetime,
        &[],
        false,
        None,
    )
    .await;
    property(
        &env,
        Subscription,
        "region",
        "Region",
        SingleSelect,
        &["eu", "apac"],
        false,
        Some(serde_json::json!("eu")),
    )
    .await;
    property(
        &env,
        Subscription,
        "segment",
        "Segment",
        Text,
        &[],
        false,
        Some(serde_json::json!("smb")),
    )
    .await;

    let signed = || {
        let mut quote = quote_new(QuoteId::new());
        quote.custom_properties = serde_json::json!({
            "signed_on": "2024-01-01T10:00:00+02:00",
            "region": "us",
            "deal_stage": "won",
        });
        quote
    };
    let carried = serde_json::json!({
        "signed_on": "2024-01-01T08:00:00Z",
        "region": "eu",
        "segment": "smb",
    });
    let region_dropped =
        "Custom property Region not kept: its value is not valid for a subscription".to_string();

    let quote_id = draft(&env, signed()).await;
    publish_and_accept(&env, quote_id).await;
    let created = convert(&env, quote_id)
        .await
        .expect("converted")
        .subscription;
    assert!(
        created.warnings.contains(&region_dropped),
        "{:?}",
        created.warnings
    );
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, created.id)
        .await
        .expect("details");
    assert_eq!(details.subscription.custom_properties, carried);
    let activity = EntityActivityRow::list_by_entity_and_type(
        &mut env.conn().await,
        TENANT_ID,
        "quote",
        quote_id.as_uuid(),
        "quote.converted",
    )
    .await
    .expect("the conversion's activity");
    assert_eq!(activity.len(), 1);
    assert_eq!(
        activity[0].metadata,
        Some(serde_json::json!({ "adjustments": [region_dropped.clone()] }))
    );

    property(&env, Subscription, "owner", "Owner", Text, &[], true, None).await;
    let quote_id = draft(&env, signed()).await;
    publish_and_accept(&env, quote_id).await;
    let created = convert(&env, quote_id)
        .await
        .expect("converted without its required property")
        .subscription;
    for warning in [
        region_dropped.clone(),
        "Custom property Owner is required: the quote does not set it".to_string(),
    ] {
        assert!(
            created.warnings.contains(&warning),
            "{warning}: {:?}",
            created.warnings
        );
    }
    let details = env
        .store()
        .get_subscription_details(TENANT_ID, created.id)
        .await
        .expect("details");
    assert_eq!(details.subscription.custom_properties, carried);
}

/// The purchase order, memo, invoice threshold, 45-day net terms, external payment, manual
/// activation, end date and billing day the quote states are its subscription's.
#[rstest]
#[tokio::test]
async fn a_quotes_billing_terms_reach_its_subscription(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let mut new = quote_new(QuoteId::new());
    new.net_terms = 45;
    new.invoice_memo = Some("Per MSA 2024-17".to_string());
    new.payment_methods_config = Some(PaymentMethodsConfig::External);
    new.activation_condition = SubscriptionActivationCondition::Manual;
    new.billing_end_date = Some(day(12, 31));
    new.billing_day_anchor = Some(15);
    let quote_id = draft(&env, new).await;
    publish(&env, quote_id).await;
    env.store()
        .set_quote_purchase_order(quote_id, TENANT_ID, Some("PO-7781".to_string()))
        .await
        .expect("the buyer's purchase order");
    accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;

    let sub = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("details")
        .subscription;
    assert_eq!(sub.quote_id, Some(quote_id));
    assert_eq!(sub.purchase_order.as_deref(), Some("PO-7781"));
    assert_eq!(sub.invoice_memo.as_deref(), Some("Per MSA 2024-17"));
    assert_eq!(sub.net_terms, 45);
    assert_eq!(
        sub.payment_methods_config,
        Some(PaymentMethodsConfig::External)
    );
    assert!(!sub.charge_automatically);
    assert_eq!(
        sub.activation_condition,
        SubscriptionActivationCondition::Manual
    );
    assert_eq!(sub.start_date, day(1, 1));
    assert_eq!(sub.end_date, Some(day(12, 31)));
    assert_eq!(sub.billing_day_anchor, 15);
}

/// Support (20.00 a month, up to 5 instances) quoted 3 times at 25 % off, 15.00 each, and the
/// platform fee at 10 % off, 26.10: the subscription holds 3 instances at 15.00 and the fee at
/// 26.10, and its January invoice bills 26.10 + 3 × 15.00 = 71.10.
#[rstest]
#[tokio::test]
async fn a_quotes_add_on_quantity_and_line_discounts_reach_its_subscription(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let support = env
        .store()
        .create_add_on_from_ref(
            "Support".to_string(),
            ProductRef::New {
                name: "Support Product".to_string(),
                fee_type: FeeTypeEnum::Rate,
                fee_structure: FeeStructure::Rate {},
            },
            PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_string(),
                pricing: Pricing::Rate { rate: dec!(20.00) },
                credit_unit: None,
            }),
            None,
            true,
            Some(5),
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("an add-on");
    env.store()
        .attach_add_on_to_plan_version(PlanVersionAddOnNew {
            plan_version_id: PLAN_VERSION_STARTER_ID,
            add_on_id: support.id,
            price_id: None,
            self_serviceable: None,
            max_instances_per_subscription: None,
            tenant_id: TENANT_ID,
        })
        .await
        .expect("offered on Starter");

    let new = quote_new(QuoteId::new());
    let quote_id = new.id;
    let discounted_platform = QuotePriceComponentNew {
        fee: SubscriptionFee::Rate { rate: dec!(26.10) },
        is_override: true,
        discount_percent: Some(dec!(10)),
        list_fee: Some(SubscriptionFee::Rate { rate: dec!(29.00) }),
        ..platform(quote_id, dec!(29.00))
    };
    insert(
        &env,
        new,
        vec![discounted_platform],
        vec![QuoteAddOnNew {
            name: "Support".to_string(),
            quote_id,
            add_on_id: support.id,
            period: SubscriptionFeeBillingPeriod::Monthly,
            fee: SubscriptionFee::Rate { rate: dec!(15.00) },
            product_id: Some(support.product_id),
            price_id: None,
            quantity: 3,
            description: None,
            sort_order: 0,
            discount_percent: Some(dec!(25)),
            list_fee: Some(SubscriptionFee::Rate { rate: dec!(20.00) }),
        }],
        vec![],
        None,
    )
    .await
    .expect("a quote with a discounted add-on");
    publish_and_accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;

    let details = env
        .store()
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .expect("details");
    assert_eq!(details.add_ons.len(), 1);
    let add_on = &details.add_ons[0];
    assert_eq!(add_on.add_on_id, support.id);
    assert_eq!(add_on.quantity, 3);
    assert!(
        matches!(add_on.fee, SubscriptionFee::Rate { rate } if rate == dec!(15.00)),
        "{:?}",
        add_on.fee
    );
    assert_eq!(details.price_components.len(), 1);
    let fee = &details.price_components[0].fee;
    assert!(
        matches!(fee, SubscriptionFee::Rate { rate } if *rate == dec!(26.10)),
        "{fee:?}"
    );

    env.run_until(day(1, 2)).await;
    let invoices = env.get_invoices(sub_id).await;
    assert_eq!(invoices.len(), 1);
    assert_eq!(invoices[0].subtotal, 7110);
    let support_line = invoices[0]
        .line_items
        .iter()
        .find(|line| line.name.contains("Support"))
        .expect("the add-on's line");
    assert_eq!(support_line.quantity, Some(Decimal::from(3)));
    assert_eq!(support_line.amount_subtotal, 4500);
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

/// A 12-month quote ramping the platform fee from 29.00 to 39.00 in February, with a 10 % coupon
/// for good: January bills 29.00 less 2.90, February 39.00 less 3.90.
#[rstest]
#[tokio::test]
async fn a_quotes_ramp_bills_with_its_coupon(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let coupon_id = env.create_percentage_coupon("RAMP10", 10).await;
    let new = quote_new(QuoteId::new());
    let quote_id = new.id;
    insert(
        &env,
        new,
        vec![platform(quote_id, dec!(29.00))],
        vec![],
        vec![QuoteCouponNew {
            quote_id,
            coupon_id,
        }],
        Some(QuoteSchedule {
            phases: vec![platform_at(0, dec!(29.00)), platform_at(1, dec!(39.00))],
            term: Some(term(12, false, 12)),
        }),
    )
    .await
    .expect("a quote with a ramp and a coupon");
    publish_and_accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;

    env.run_until(day(2, 2)).await;
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|invoice| (
                invoice.billing_period_start,
                invoice.subtotal,
                invoice.discount
            ))
            .collect::<Vec<_>>(),
        vec![(day(1, 1), 2900, 290), (day(2, 1), 3900, 390)]
    );
}

/// A plan sold Monthly (10.00 a month) or Annual (100.00 a year): a quote naming no option, or an
/// option renamed since ("yearly"), converts into the option whose cells hold the prices it
/// quotes, Annual for the annual price and Monthly for the monthly one.
#[rstest]
#[tokio::test]
async fn a_quote_without_an_option_converts_into_the_option_holding_its_prices(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    let (component, monthly, annual) = (PriceComponentId::new(), PriceId::new(), PriceId::new());
    let mut platform_charge = SeedComp::rate(
        component,
        "Platform",
        PRODUCT_PLATFORM_FEE_ID,
        monthly,
        DieselBillingPeriodEnum::Monthly,
        dec!(10),
    );
    platform_charge.prices.push(SeedPrice {
        id: annual,
        cadence: DieselBillingPeriodEnum::Annual,
        pricing: Pricing::Rate { rate: dec!(100) },
    });
    PlanSeed::new(plan, "Optioned", version)
        .options(&[
            ("Monthly", DieselBillingPeriodEnum::Monthly),
            ("Annual", DieselBillingPeriodEnum::Annual),
        ])
        .components(vec![platform_charge])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan sold in two options");

    for (price_id, period, rate, alias, named) in [
        (
            annual,
            SubscriptionFeeBillingPeriod::Annual,
            dec!(100),
            "annual",
            None,
        ),
        (
            monthly,
            SubscriptionFeeBillingPeriod::Monthly,
            dec!(10),
            "monthly",
            None,
        ),
        (
            annual,
            SubscriptionFeeBillingPeriod::Annual,
            dec!(100),
            "annual",
            Some("yearly"),
        ),
    ] {
        let mut new = quote_new(QuoteId::new());
        new.plan_version_id = version;
        new.plan_option = named.map(str::to_string);
        let quote_id = new.id;
        insert(
            &env,
            new,
            vec![QuotePriceComponentNew {
                name: "Platform".to_string(),
                quote_id,
                price_component_id: Some(component),
                product_id: Some(PRODUCT_PLATFORM_FEE_ID),
                period,
                fee: SubscriptionFee::Rate { rate },
                is_override: false,
                price_id: Some(price_id),
                example_usage_quantity: None,
                description: None,
                sort_order: 0,
                discount_percent: None,
                list_fee: None,
            }],
            vec![],
            vec![],
            None,
        )
        .await
        .expect("a quote naming no option");
        publish_and_accept(&env, quote_id).await;
        let sub_id = convert(&env, quote_id)
            .await
            .expect("converted")
            .subscription
            .id;
        let details = env
            .store()
            .get_subscription_details(TENANT_ID, sub_id)
            .await
            .expect("details");
        assert_eq!(
            details.subscription.plan_option_id,
            Some(option_id(version, alias)),
            "{alias}"
        );
        assert_eq!(
            details.plan_option.map(|option| option.alias).as_deref(),
            Some(alias)
        );
    }
}

/// Charged automatically online without a payment provider, the quote converts with automatic
/// charging off and its payment external; both adjustments are the subscription's warnings, and
/// its `quote.converted` event and activity carry them.
#[rstest]
#[tokio::test]
async fn a_conversion_without_a_payment_provider_names_its_adjustments(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let mut new = quote_new(QuoteId::new());
    new.charge_automatically = true;
    new.payment_methods_config = Some(PaymentMethodsConfig::Online { config: None });
    let quote_id = draft(&env, new).await;
    publish_and_accept(&env, quote_id).await;
    let created = convert(&env, quote_id)
        .await
        .expect("converted")
        .subscription;

    let adjustments = vec![
        "Charge automatically turned off: no payment provider is configured".to_string(),
        "Online payment changed to external: no payment provider is configured".to_string(),
    ];
    for adjustment in &adjustments {
        assert!(
            created.warnings.contains(adjustment),
            "{adjustment}: {:?}",
            created.warnings
        );
    }
    let sub = env
        .store()
        .get_subscription_details(TENANT_ID, created.id)
        .await
        .expect("details")
        .subscription;
    assert!(!sub.charge_automatically);
    assert_eq!(
        sub.payment_methods_config,
        Some(PaymentMethodsConfig::External)
    );

    let announced: Vec<Vec<String>> = webhook_events(&env)
        .await
        .into_iter()
        .filter_map(|event| match event {
            OutboxEvent::QuoteConverted(e) if e.quote_id == quote_id => {
                assert_eq!(e.subscription_id, created.id);
                Some(e.adjustments)
            }
            _ => None,
        })
        .collect();
    assert_eq!(announced, vec![adjustments.clone()]);

    let activity = EntityActivityRow::list_by_entity_and_type(
        &mut env.conn().await,
        TENANT_ID,
        "quote",
        quote_id.as_uuid(),
        "quote.converted",
    )
    .await
    .expect("the conversion's activity");
    assert_eq!(activity.len(), 1);
    assert_eq!(
        activity[0].metadata,
        Some(serde_json::json!({ "adjustments": adjustments }))
    );
}

/// The acceptances of the quote queued for the conversion worker.
async fn acceptances_queued(env: &TestEnv, quote_id: QuoteId) -> usize {
    env.store()
        .pgmq_read(
            PgmqQueue::QuoteConversion,
            MessageReadQty(50),
            MessageReadVtSec(0),
        )
        .await
        .expect("read the quote_conversion queue")
        .into_iter()
        .filter_map(|msg| msg.message)
        .filter_map(|m| serde_json::from_value::<OutboxEvent>(m.0).ok())
        .filter(|e| matches!(e, OutboxEvent::QuoteAccepted(a) if a.quote_id == quote_id))
        .count()
}

/// Bank transfers signed to an EUR account deleted since, and to a USD account for this EUR quote,
/// each convert paying the invoicing entity's account: the subscription's transfer names no
/// account, the change is its warning, and its `quote.converted` event and activity carry it as
/// the one adjustment. A subscription created naming either account is still refused.
#[rstest]
#[tokio::test]
async fn a_signed_bank_account_no_longer_valid_converts_to_the_invoicing_entitys(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    env.seed_bank_account().await;
    let account = |currency: &str,
                   bank_name: &str,
                   format: BankAccountFormat,
                   account_numbers: &str| BankAccountNew {
        id: BankAccountId::new(),
        tenant_id: TENANT_ID,
        currency: currency.to_string(),
        country: CountryCode::default(),
        bank_name: bank_name.to_string(),
        format,
        account_numbers: account_numbers.to_string(),
    };
    let deleted = env
        .store()
        .insert_bank_account(
            Actor::System,
            account(
                "EUR",
                "Closed Bank",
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
            Actor::System,
            account(
                "USD",
                "Dollar Bank",
                BankAccountFormat::AccountRouting,
                "000123456789 110000000",
            ),
        )
        .await
        .expect("an account in USD")
        .id;
    let transfer_to = |account_id| PaymentMethodsConfig::BankTransfer {
        account_id: Some(account_id),
    };

    let mut signed = vec![];
    for account_id in [deleted, dollars] {
        let mut new = quote_new(QuoteId::new());
        new.payment_methods_config = Some(transfer_to(account_id));
        let quote_id = draft(&env, new).await;
        publish_and_accept(&env, quote_id).await;
        signed.push(quote_id);
    }
    env.store()
        .delete_bank_account(deleted, TENANT_ID)
        .await
        .expect("deleted after the quote was signed");

    let adjustment = "Bank transfers paid to the invoicing entity's account: the quote's account \
                      is no longer available in its currency"
        .to_string();
    for quote_id in signed {
        let created = convert(&env, quote_id)
            .await
            .expect("converted")
            .subscription;
        assert!(
            created.warnings.contains(&adjustment),
            "{:?}",
            created.warnings
        );
        let sub = env
            .store()
            .get_subscription_details(TENANT_ID, created.id)
            .await
            .expect("details")
            .subscription;
        assert_eq!(
            sub.payment_methods_config,
            Some(PaymentMethodsConfig::BankTransfer { account_id: None })
        );

        let announced: Vec<Vec<String>> = webhook_events(&env)
            .await
            .into_iter()
            .filter_map(|event| match event {
                OutboxEvent::QuoteConverted(e) if e.quote_id == quote_id => {
                    assert_eq!(e.subscription_id, created.id);
                    Some(e.adjustments)
                }
                _ => None,
            })
            .collect();
        assert_eq!(announced, vec![vec![adjustment.clone()]]);
        let activity = EntityActivityRow::list_by_entity_and_type(
            &mut env.conn().await,
            TENANT_ID,
            "quote",
            quote_id.as_uuid(),
            "quote.converted",
        )
        .await
        .expect("the conversion's activity");
        assert_eq!(activity.len(), 1);
        assert_eq!(
            activity[0].metadata,
            Some(serde_json::json!({ "adjustments": [adjustment.clone()] }))
        );
    }

    for account_id in [deleted, dollars] {
        let mut request = subscription()
            .customer(CUST_UBER_ID)
            .plan_version(PLAN_VERSION_STARTER_ID)
            .start_date(day(1, 1))
            .on_start()
            .no_trial()
            .request();
        request.subscription.payment_methods_config = Some(transfer_to(account_id));
        let refused = env
            .services()
            .insert_subscription(Actor::System, request, TENANT_ID)
            .await
            .expect_err("a subscription created naming the account");
        assert!(
            matches!(
                refused.current_context(),
                StoreError::InvalidArgument(m) if m.contains("bank_account")
            ),
            "{refused:?}"
        );
    }
}

/// Only a pending quote is accepted: a draft, a pending quote cancelled and a quote accepted
/// already are refused, each kept as it was (the accepted one with its acceptance, queued once);
/// a pending quote is accepted.
#[rstest]
#[tokio::test]
async fn only_a_pending_quote_is_accepted(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let drafted = draft(&env, quote_new(QuoteId::new())).await;
    let cancelled = draft(&env, quote_new(QuoteId::new())).await;
    publish(&env, cancelled).await;
    env.store()
        .cancel_quote(Actor::System, cancelled, TENANT_ID, None)
        .await
        .expect("a pending quote cancelled");
    let accepted = draft(&env, quote_new(QuoteId::new())).await;
    publish_and_accept(&env, accepted).await;
    let accepted_at = quote_of(&env, accepted).await.accepted_at;
    assert!(accepted_at.is_some());

    env.set_now(at(1, 2, 12));
    for (quote_id, status) in [
        (drafted, QuoteStatusEnum::Draft),
        (cancelled, QuoteStatusEnum::Cancelled),
        (accepted, QuoteStatusEnum::Accepted),
    ] {
        let refused = env
            .store()
            .accept_quote(Actor::System, quote_id, TENANT_ID)
            .await
            .expect_err("not pending");
        assert!(
            matches!(
                refused.current_context(),
                StoreError::InvalidArgument(m) if m == "Only a pending quote can be accepted"
            ),
            "{status:?}: {refused:?}"
        );
        assert_eq!(quote_of(&env, quote_id).await.status, status);
    }
    assert_eq!(quote_of(&env, accepted).await.accepted_at, accepted_at);
    assert_eq!(acceptances_queued(&env, accepted).await, 1);
    assert_eq!(acceptances_queued(&env, drafted).await, 0);
    assert_eq!(acceptances_queued(&env, cancelled).await, 0);

    let pending = draft(&env, quote_new(QuoteId::new())).await;
    publish(&env, pending).await;
    let signed = env
        .store()
        .accept_quote(Actor::System, pending, TENANT_ID)
        .await
        .expect("a pending quote is accepted");
    assert_eq!(signed.status, QuoteStatusEnum::Accepted);
    assert_eq!(
        quote_of(&env, pending).await.status,
        QuoteStatusEnum::Accepted
    );
    assert_eq!(acceptances_queued(&env, pending).await, 1);
}

/// A fee the quote sells besides the plan's (support at 20.00 a month), repriced to 30.00 by the
/// phase from February, named by its name before the subscription exists: January bills 29.00 +
/// 20.00, February 29.00 + 30.00. A phase naming a fee the quote does not sell is refused.
#[rstest]
#[tokio::test]
async fn a_quotes_phase_reprices_a_fee_sold_at_the_start(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let support = |quote_id: QuoteId| QuotePriceComponentNew {
        name: "Support".to_string(),
        quote_id,
        price_component_id: None,
        product_id: Some(PRODUCT_EXTRA_ADVANCE_ID),
        period: SubscriptionFeeBillingPeriod::Monthly,
        fee: SubscriptionFee::Rate { rate: dec!(20) },
        is_override: true,
        price_id: None,
        example_usage_quantity: None,
        description: None,
        sort_order: 1,
        discount_percent: None,
        list_fee: None,
    };
    let start_fee = |name: &str, price: Decimal| PlanPhaseTemplate {
        offset_months: 1,
        label: None,
        terms: PhaseTerms {
            components: vec![PhaseComponent {
                start_fee: Some(name.to_string()),
                price: Some(price),
                ..PhaseComponent::default()
            }],
            ..PhaseTerms::default()
        },
    };

    // Billed yearly, it is repriced on a renewal only: not at 6 months.
    let yearly = quote_new(QuoteId::new());
    let yearly_id = yearly.id;
    let refused = insert(
        &env,
        yearly,
        vec![
            platform(yearly_id, dec!(29.00)),
            QuotePriceComponentNew {
                period: SubscriptionFeeBillingPeriod::Annual,
                ..support(yearly_id)
            },
        ],
        vec![],
        vec![],
        Some(QuoteSchedule {
            phases: vec![PlanPhaseTemplate {
                offset_months: 6,
                ..start_fee("Support", dec!(300))
            }],
            term: None,
        }),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");

    let unknown = quote_new(QuoteId::new());
    let unknown_id = unknown.id;
    let refused = insert(
        &env,
        unknown,
        vec![platform(unknown_id, dec!(29.00)), support(unknown_id)],
        vec![],
        vec![],
        Some(QuoteSchedule {
            phases: vec![start_fee("Onboarding", dec!(30))],
            term: None,
        }),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");

    let new = quote_new(QuoteId::new());
    let quote_id = new.id;
    insert(
        &env,
        new,
        vec![platform(quote_id, dec!(29.00)), support(quote_id)],
        vec![],
        vec![],
        Some(QuoteSchedule {
            phases: vec![start_fee("Support", dec!(30))],
            term: None,
        }),
    )
    .await
    .expect("a quote repricing its support fee");
    publish_and_accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;

    env.run_until(day(2, 2)).await;
    let mut invoices = env.get_invoices(sub_id).await;
    invoices.sort_by_key(|invoice| invoice.billing_period_start);
    assert_eq!(
        invoices
            .iter()
            .map(|invoice| (invoice.billing_period_start, invoice.subtotal))
            .collect::<Vec<_>>(),
        vec![(day(1, 1), 4900), (day(2, 1), 5900)]
    );
}
