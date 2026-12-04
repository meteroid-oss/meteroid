//! Quotes state their offer and freeze it when published (R-187): the conversion gives the grants
//! frozen, whatever the offer became. A quote on Starter sells its platform fee alone, 29.00 a
//! month from January 1, for Uber.

use std::collections::BTreeMap;

use chrono::Utc;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CouponId, OfferGrantId, QuoteId, SubscriptionId};
use diesel_models::applied_coupons::AppliedCouponDetailedRow;
use diesel_models::offers::OfferApplicationRow;
use meteroid_domain::coupons::{CouponDiscount, CouponNew, CouponStatusPatch, CouponTerms};
use meteroid_domain::offers::{
    GrantAnchor, GrantDefinition, GrantDiscount, GrantDuration, GrantWindow, Keep, Offer,
    OfferGrantNew, OfferNew, OfferPatch, StartOfferChange,
};
use meteroid_domain::quote_document::QuoteDocument;
use meteroid_domain::quotes::{DetailedQuote, QuoteOfferAsk};
use meteroid_domain::trials::TrialEligibility;
use meteroid_store::repositories::coupons::{CouponInterface, CouponInterfaceAuto};
use meteroid_store::repositories::quotes::QuotesInterface;
use rstest::rstest;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{InvoicesAssertExt, TestEnv, test_env};
use crate::helpers::phases::{at, day};

fn discount(percent: Decimal, months: u32) -> OfferGrantNew {
    OfferGrantNew {
        window: GrantWindow {
            anchor: GrantAnchor::BillingStart,
            duration: GrantDuration::Months(months),
        },
        definition: GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Percentage(percent),
            fixed_amounts: BTreeMap::new(),
            add_on_ids: vec![],
        }),
    }
}

async fn catalog_offer(env: &TestEnv, grants: Vec<OfferGrantNew>) -> Offer {
    env.services()
        .create_offer(
            TENANT_ID,
            OfferNew {
                name: "Winter 2026".to_string(),
                description: None,
                trial: None,
                grants,
                eligibility: TrialEligibility::Offer,
            },
        )
        .await
        .expect("a catalog offer")
}

async fn set_start_offer(env: &TestEnv, grants: Vec<OfferGrantNew>) -> Offer {
    env.services()
        .set_plan_start_offer(
            Actor::User { id: USER_ID },
            TENANT_ID,
            PLAN_STARTER_ID,
            StartOfferChange::Inline {
                trial: Keep::Set(None),
                grants: Keep::Set(grants),
                eligibility: None,
            },
        )
        .await
        .expect("the plan's start offer")
        .expect("a start offer")
        .offer
}

fn grant_ids(offer: &Offer) -> Vec<OfferGrantId> {
    offer.grants.iter().map(|grant| grant.id).collect()
}

/// A draft quote stating `offer`, with `coupons`.
async fn draft(env: &TestEnv, offer: Option<QuoteOfferAsk>, coupons: &[CouponId]) -> QuoteId {
    use meteroid_domain::SubscriptionActivationCondition;
    use meteroid_domain::enums::{QuoteStatusEnum, SubscriptionFeeBillingPeriod};
    use meteroid_domain::quotes::{QuoteCouponNew, QuoteNew, QuotePriceComponentNew};
    use meteroid_domain::subscription_components::SubscriptionFee;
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
                quote_number: format!("Q-{}", quote_id.as_base62()),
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
                offer,
            },
            vec![QuotePriceComponentNew {
                name: "Platform Fee".to_string(),
                quote_id,
                price_component_id: Some(COMP_STARTER_PLATFORM_FEE_ID),
                product_id: None,
                period: SubscriptionFeeBillingPeriod::Monthly,
                fee: SubscriptionFee::Rate { rate: dec!(29.00) },
                is_override: false,
                price_id: None,
                example_usage_quantity: None,
                description: None,
                sort_order: 0,
                discount_percent: None,
                list_fee: None,
            }],
            vec![],
            coupons
                .iter()
                .map(|coupon_id| QuoteCouponNew {
                    quote_id,
                    coupon_id: *coupon_id,
                })
                .collect(),
            vec![],
            None,
            None,
            Actor::System,
        )
        .await
        .expect("a quote");
    quote_id
}

async fn detailed(env: &TestEnv, quote_id: QuoteId) -> DetailedQuote {
    env.store()
        .get_detailed_quote_by_id(TENANT_ID, quote_id)
        .await
        .expect("the quote")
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

async fn convert(env: &TestEnv, quote_id: QuoteId) -> SubscriptionId {
    let sub_id = env
        .services()
        .convert_quote_to_subscription(Actor::System, TENANT_ID, quote_id)
        .await
        .expect("converted")
        .subscription
        .id;
    env.run_until(day(1, 2)).await;
    sub_id
}

async fn applications(env: &TestEnv, sub_id: SubscriptionId) -> Vec<OfferApplicationRow> {
    let mut conn = env.conn().await;
    OfferApplicationRow::list_by_subscriptions(&mut conn, &TENANT_ID, &[sub_id])
        .await
        .expect("the offers applied")
}

async fn only_application(env: &TestEnv, sub_id: SubscriptionId) -> OfferApplicationRow {
    let mut applied = applications(env, sub_id).await;
    assert_eq!(applied.len(), 1, "one application: {applied:?}");
    applied.remove(0)
}

fn some(ids: Vec<OfferGrantId>) -> Vec<Option<OfferGrantId>> {
    ids.into_iter().map(Some).collect()
}

/// Published with 20 % for 3 months, the quote converts with that offer's grant, as a QUOTE
/// application: 23.20 billed in January. Its document names the offer and the grant.
/// Rules: R-187
#[rstest]
#[tokio::test]
async fn a_quote_converts_with_the_offer_frozen_at_publish(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, vec![discount(dec!(20), 3)]).await;
    let quote_id = draft(&env, Some(QuoteOfferAsk::Offer(offer.id)), &[]).await;

    let stated = detailed(&env, quote_id).await.offer.expect("its offer");
    assert_eq!(
        (stated.ask, stated.offer_id, stated.frozen_at),
        (QuoteOfferAsk::Offer(offer.id), Some(offer.id), None)
    );

    publish(&env, quote_id).await;
    let published = detailed(&env, quote_id).await;
    let frozen = published.offer.clone().expect("its offer");
    assert!(frozen.frozen_at.is_some(), "frozen at publish");
    assert_eq!(
        frozen.grants.iter().map(|g| g.id).collect::<Vec<_>>(),
        grant_ids(&offer)
    );
    let document = QuoteDocument::from_detailed(&published);
    assert_eq!(published.quote.document_hash, Some(document.hash()));
    let named = document.offer.expect("the document names its offer");
    assert_eq!(named.name, "Winter 2026");
    assert_eq!(
        named
            .grants
            .iter()
            .map(|g| g.label.as_str())
            .collect::<Vec<_>>(),
        vec!["20% off"]
    );

    accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id).await;
    let application = only_application(&env, sub_id).await;
    assert_eq!(
        (application.offer_id, application.source.as_str()),
        (offer.id, "QUOTE")
    );
    assert_eq!(application.grant_ids, some(grant_ids(&offer)));
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_subtotal(2900)
        .has_discount(580);
}

/// Published with 20 % for 3 months, the offer edited to 10 % before signature: the signed
/// document keeps its hash and the quote converts at 20 %.
/// Rules: R-187
#[rstest]
#[tokio::test]
async fn an_offer_edited_after_publish_does_not_change_the_signed_quote(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, vec![discount(dec!(20), 3)]).await;
    let quote_id = draft(&env, Some(QuoteOfferAsk::Offer(offer.id)), &[]).await;
    publish(&env, quote_id).await;
    let signed_hash = detailed(&env, quote_id).await.quote.document_hash;

    let edited = env
        .services()
        .update_offer(
            TENANT_ID,
            offer.id,
            OfferPatch {
                grants: Some(vec![discount(dec!(10), 3)]),
                ..Default::default()
            },
        )
        .await
        .expect("the offer edited");
    assert_ne!(grant_ids(&edited), grant_ids(&offer), "its grants replaced");

    let after = detailed(&env, quote_id).await;
    assert_eq!(
        after
            .offer
            .as_ref()
            .expect("its offer")
            .grants
            .iter()
            .map(|g| g.id)
            .collect::<Vec<_>>(),
        grant_ids(&offer)
    );
    assert_eq!(
        Some(QuoteDocument::from_detailed(&after).hash()),
        signed_hash
    );

    accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id).await;
    assert_eq!(
        only_application(&env, sub_id).await.grant_ids,
        some(grant_ids(&offer))
    );
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_discount(580);
}

/// A quote saved before quotes stated an offer states none: its plan's start offer, 20 % for 3
/// months, is not given and its document hashes without an offer.
/// Rules: R-187
#[rstest]
#[tokio::test]
async fn a_quote_saved_before_release_2_converts_with_no_offer(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    set_start_offer(&env, vec![discount(dec!(20), 3)]).await;
    let quote_id = draft(&env, None, &[]).await;
    publish(&env, quote_id).await;

    let published = detailed(&env, quote_id).await;
    assert!(published.offer.is_none());
    let document = serde_json::to_value(QuoteDocument::from_detailed(&published)).unwrap();
    assert!(document.get("offer").is_none(), "no offer in its document");

    accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id).await;
    assert!(applications(&env, sub_id).await.is_empty());
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_subtotal(2900)
        .has_discount(0);
}

/// TEN, 10 %, archived after the quote was signed: the quote still converts with it.
/// Rules: R-181, R-187
#[rstest]
#[tokio::test]
async fn a_signed_quotes_coupon_archived_after_signature_still_converts(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let coupon_id = env.create_percentage_coupon("TEN", 10).await;
    let quote_id = draft(&env, None, &[coupon_id]).await;
    publish(&env, quote_id).await;
    accept(&env, quote_id).await;
    env.store()
        .update_coupon_status(
            Actor::User { id: USER_ID },
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: TENANT_ID,
                archived_at: Some(Some(Utc::now().naive_utc())),
                disabled: None,
            },
        )
        .await
        .expect("the coupon archived");

    let sub_id = convert(&env, quote_id).await;
    let mut conn = env.conn().await;
    let applied = AppliedCouponDetailedRow::list_by_subscription_id(&mut conn, &sub_id)
        .await
        .expect("applied coupons");
    assert_eq!(
        applied
            .iter()
            .map(|row| row.applied_coupon.coupon_id)
            .collect::<Vec<_>>(),
        vec![coupon_id]
    );
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_discount(290);
}

/// TEN offered by a pending quote cannot be archived: the quote could no longer be signed.
/// Rules: R-194
#[rstest]
#[tokio::test]
async fn a_pending_quotes_coupon_is_not_archived(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let coupon_id = env.create_percentage_coupon("TEN", 10).await;
    let quote_id = draft(&env, None, &[coupon_id]).await;
    publish(&env, quote_id).await;
    let refused = env
        .store()
        .update_coupon_status(
            Actor::User { id: USER_ID },
            CouponStatusPatch {
                id: coupon_id,
                tenant_id: TENANT_ID,
                archived_at: Some(Some(Utc::now().naive_utc())),
                disabled: None,
            },
        )
        .await;
    assert!(
        format!("{:?}", refused.expect_err("refused"))
            .contains("a coupon's availability cannot change while open quotes offer it")
    );
}

/// Asking the plan's start offer, the quote reads it live as a draft and freezes it at publish:
/// the start offer replaced afterwards, it converts with the grant it froze.
/// Rules: R-187
#[rstest]
#[tokio::test]
async fn a_quote_asking_the_plans_offer_freezes_the_plans_start_offer_at_publish(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let start = set_start_offer(&env, vec![discount(dec!(20), 3)]).await;
    let quote_id = draft(&env, Some(QuoteOfferAsk::Plan), &[]).await;

    let stated = detailed(&env, quote_id).await.offer.expect("its offer");
    assert_eq!(
        (stated.ask, stated.offer_id, stated.frozen_at),
        (QuoteOfferAsk::Plan, Some(start.id), None)
    );

    publish(&env, quote_id).await;
    let replaced = set_start_offer(&env, vec![discount(dec!(10), 1)]).await;
    assert_ne!(grant_ids(&replaced), grant_ids(&start));

    let frozen = detailed(&env, quote_id).await.offer.expect("its offer");
    assert!(frozen.frozen_at.is_some());
    assert_eq!(frozen.offer_id, Some(start.id));
    assert_eq!(
        frozen.grants.iter().map(|g| g.id).collect::<Vec<_>>(),
        grant_ids(&start)
    );

    accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id).await;
    let application = only_application(&env, sub_id).await;
    assert_eq!(
        (
            application.offer_id,
            application.source.as_str(),
            application.grant_ids
        ),
        (start.id, "QUOTE", some(grant_ids(&start)))
    );
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_discount(580);
}

/// A catalog offer archived while the quote is a draft: the quote is not published with it.
/// Rules: R-187
#[rstest]
#[tokio::test]
async fn a_quote_stating_an_archived_offer_is_not_published(#[future] test_env: TestEnv) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, vec![discount(dec!(20), 3)]).await;
    let quote_id = draft(&env, Some(QuoteOfferAsk::Offer(offer.id)), &[]).await;
    env.services()
        .archive_offer(TENANT_ID, offer.id)
        .await
        .expect("archived");

    let refused = env
        .store()
        .publish_quote(Actor::System, quote_id, TENANT_ID)
        .await
        .expect_err("refused");
    assert!(
        format!("{refused:?}").contains("The offer Winter 2026 is archived"),
        "{refused:?}"
    );
    assert_eq!(
        detailed(&env, quote_id).await.quote.status,
        meteroid_domain::enums::QuoteStatusEnum::Draft
    );
}

/// LAUNCH gives "Winter 2026", 20 % for 3 months; the offer edited to 10 % after the quote was
/// published, the quote's document keeps its hash and the code redeems the grant it froze.
/// Rules: R-181, R-182, R-187
#[rstest]
#[tokio::test]
async fn a_signed_quotes_offer_coupon_converts_with_the_grants_it_froze(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    env.set_now(at(1, 1, 12));
    let offer = catalog_offer(&env, vec![discount(dec!(20), 3)]).await;
    let coupon_id = env
        .create_coupon(CouponNew {
            code: "LAUNCH".to_string(),
            description: String::new(),
            tenant_id: TENANT_ID,
            terms: CouponTerms::Offer(offer.id),
            expires_at: None,
            redemption_limit: None,
            recurring_value: None,
            reusable: false,
            plan_ids: vec![],
        })
        .await;
    let quote_id = draft(&env, None, &[coupon_id]).await;
    let coupon_grants = |quote: &DetailedQuote| {
        quote.coupons[0]
            .offer
            .as_ref()
            .expect("the coupon's offer")
            .grant_ids()
    };
    assert_eq!(
        coupon_grants(&detailed(&env, quote_id).await),
        grant_ids(&offer)
    );

    publish(&env, quote_id).await;
    let published = detailed(&env, quote_id).await;
    let signed_hash = published.quote.document_hash.clone();
    let document = QuoteDocument::from_detailed(&published);
    assert_eq!(signed_hash, Some(document.hash()));
    let given = document.coupons[0]
        .offer
        .as_ref()
        .expect("the document names the coupon's offer");
    assert_eq!(
        (
            given.name.as_str(),
            given
                .grants
                .iter()
                .map(|g| g.label.as_str())
                .collect::<Vec<_>>()
        ),
        ("Winter 2026", vec!["20% off"])
    );

    env.services()
        .update_offer(
            TENANT_ID,
            offer.id,
            OfferPatch {
                grants: Some(vec![discount(dec!(10), 3)]),
                ..Default::default()
            },
        )
        .await
        .expect("the offer edited");
    let after = detailed(&env, quote_id).await;
    assert_eq!(coupon_grants(&after), grant_ids(&offer));
    assert_eq!(
        Some(QuoteDocument::from_detailed(&after).hash()),
        signed_hash
    );

    accept(&env, quote_id).await;
    let sub_id = convert(&env, quote_id).await;
    let application = only_application(&env, sub_id).await;
    assert_eq!(
        (
            application.offer_id,
            application.coupon_id,
            application.source.as_str(),
            application.grant_ids
        ),
        (offer.id, Some(coupon_id), "COUPON", some(grant_ids(&offer)))
    );
    assert_eq!(
        env.store()
            .get_coupon_by_id(TENANT_ID, coupon_id)
            .await
            .expect("the coupon")
            .redemption_count,
        1
    );
    env.get_invoices(sub_id)
        .await
        .assert()
        .invoice_at(0)
        .has_discount(580);
}
