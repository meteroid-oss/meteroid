//! Where a pricing page's self-serve buttons lead: the merchant's sign-up URL, or the product
//! line's hosted checkout, selling the plan, currency and option a card passes.
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId};
use diesel::{ExpressionMethods, QueryDsl};
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use diesel_models::run::RunQueryDsl;
use meteroid::services::proof_of_work::{self, ProofOfWork};
use meteroid::services::purchase_links::{
    BillingAddressInput, Buyer, PurchaseError, PurchaseLinks, StartPurchase, StartedPurchase,
};
use meteroid_domain::customer_acquisition::{AcquisitionCapture, AcquisitionMotion};
use meteroid_domain::prices::Pricing;
use meteroid_domain::pricing_pages::{PlanPricingPage, PricingPage, PricingPageRequest};
use meteroid_domain::product_family_journeys::{GetStarted, ProductFamilyJourney};
use meteroid_domain::purchase_links::{
    AllowedBuyerTypes, CheckoutChoice, CheckoutSettings, PurchaseSource, TaxIdCollection,
};
use meteroid_store::repositories::CustomerAcquisitionInterface;
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;
use meteroid_store::repositories::purchase_links::PurchaseLinksInterface;
use meteroid_store::repositories::{
    PlansInterface, PricingPagesInterface, ProductFamilyJourneysInterface,
};
use rate_limiter::RateLimiter;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::data::plans::{PlanSeed, SeedComp, SeedPrice};
use crate::harness::{TestEnv, test_env};

const SIGNUP: &str = "https://acme.test/signup?ref=pricing";

/// "Pro": Monthly at 20 a month or Annual at 200 a year, in EUR.
async fn pro_plan(env: &TestEnv, name: &'static str) -> (PlanId, PlanVersionId) {
    let (plan, version) = (PlanId::new(), PlanVersionId::new());
    let rate = |cadence, rate| SeedPrice {
        id: PriceId::new(),
        cadence,
        pricing: Pricing::Rate { rate },
    };
    let mut platform = SeedComp::rate(
        PriceComponentId::new(),
        "Platform",
        PRODUCT_PLATFORM_FEE_ID,
        PriceId::new(),
        DieselBillingPeriodEnum::Monthly,
        dec!(20),
    );
    platform.prices = vec![
        rate(DieselBillingPeriodEnum::Monthly, dec!(20)),
        rate(DieselBillingPeriodEnum::Annual, dec!(200)),
    ];
    PlanSeed::new(plan, name, version)
        .options(&[
            ("Monthly", DieselBillingPeriodEnum::Monthly),
            ("Annual", DieselBillingPeriodEnum::Annual),
        ])
        .components(vec![platform])
        .seed(&mut env.conn().await)
        .await
        .expect("a plan");
    (plan, version)
}

/// "Pro" sold self-serve and "Enterprise" sold by sales, on the ladder; "Legacy" off it.
struct Catalog {
    pro: PlanId,
    pro_version: PlanVersionId,
    enterprise: PlanId,
    legacy: PlanId,
}

async fn catalog(env: &TestEnv) -> Catalog {
    let (pro, pro_version) = pro_plan(env, "Pro").await;
    let (enterprise, _) = pro_plan(env, "Enterprise").await;
    let (legacy, _) = pro_plan(env, "Legacy").await;
    env.store()
        .set_self_serve_ladder(
            Actor::System,
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![pro, enterprise],
            None,
        )
        .await
        .expect("a ladder");
    env.store()
        .update_plan_pricing_page(
            TENANT_ID,
            PlanPricingPage {
                plan_id: enterprise,
                tagline: None,
                popular: false,
                cta_label: None,
                highlights: vec![],
                sales_led: true,
                hide_price: false,
                unlisted: false,
                contact_url: Some("https://acme.test/contact".to_string()),
                product_order: vec![],
                hidden_product_ids: vec![],
                custom_prices: vec![],
            },
        )
        .await
        .expect("sales-led");
    Catalog {
        pro,
        pro_version,
        enterprise,
        legacy,
    }
}

async fn save(
    env: &TestEnv,
    get_started: GetStarted,
    signup_url: Option<&str>,
) -> meteroid_domain::StoreResult<ProductFamilyJourney> {
    env.store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                get_started,
                signup_url: signup_url.map(str::to_owned),
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
}

/// The hosted checkout as the destination, with `checkout`.
async fn save_checkout(
    env: &TestEnv,
    checkout: CheckoutSettings,
) -> meteroid_domain::StoreResult<ProductFamilyJourney> {
    env.store()
        .save_product_family_journey(
            TENANT_ID,
            ProductFamilyJourney {
                get_started: GetStarted::Checkout,
                checkout,
                ..ProductFamilyJourney::default_for(PRODUCT_FAMILY_ID)
            },
        )
        .await
}

async fn start(
    env: &TestEnv,
    purchases: &PurchaseLinks,
    token: &str,
    attempt_id: &str,
    choice: &CheckoutChoice,
    coupon_code: Option<&str>,
) -> Result<StartedPurchase, PurchaseError> {
    purchases
        .start_hosted(purchase_input(env, token, attempt_id, coupon_code), choice)
        .await
}

/// A company buyer's purchase, as the page sends it.
fn purchase_input(
    env: &TestEnv,
    token: &str,
    attempt_id: &str,
    coupon_code: Option<&str>,
) -> StartPurchase {
    let challenge = ProofOfWork::new(&env.setup.config.jwt_secret).create_challenge(token);
    StartPurchase {
        token: token.to_string(),
        email: "buyer@acme.test".to_string(),
        buyer: Buyer::Company {
            name: "Acme".to_string(),
        },
        country: "FR".to_string(),
        address: BillingAddressInput {
            line1: Some("1 rue de Rivoli".to_string()),
            line2: None,
            city: Some("Paris".to_string()),
            state: None,
            zip_code: Some("75001".to_string()),
        },
        vat_number: None,
        legal_number: None,
        pow_solution: proof_of_work::solve(&challenge).expect("solvable challenge"),
        attempt_id: attempt_id.to_string(),
        license_request: None,
        client_ip: Some("10.0.0.1".to_string()),
        coupon_code: coupon_code.map(str::to_owned),
        levels: vec![],
        attribution: Default::default(),
        timezone: None,
    }
}

async fn page(env: &TestEnv, option: &str) -> PricingPage {
    env.store()
        .pricing_page(
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            PricingPageRequest {
                option: Some(option.to_string()),
                ..Default::default()
            },
        )
        .await
        .expect("a pricing page")
}

fn cta_url(page: &PricingPage, plan: PlanId) -> Option<String> {
    page.cards
        .iter()
        .find(|card| card.plan_id == plan)
        .expect("a card")
        .cta_url
        .clone()
}

fn purchases(env: &TestEnv) -> PurchaseLinks {
    PurchaseLinks::new(
        env.store().clone(),
        env.setup.config.jwt_secret.clone(),
        env.setup.config.public_url.clone(),
        &RateLimiter::default(),
    )
}

fn choice(plan_id: PlanId, currency: &str, option: Option<&str>) -> CheckoutChoice {
    CheckoutChoice {
        plan_id,
        currency: currency.to_string(),
        option: option.map(str::to_owned),
    }
}

async fn checkout_token(env: &TestEnv) -> String {
    save(env, GetStarted::Checkout, None)
        .await
        .expect("the hosted checkout")
        .checkout_token
        .expect("a checkout token")
}

/// A self-serve card leads to the sign-up URL with the plan, currency and option shown; a
/// sales-led card to its contact link only; no URL, no destination.
#[tokio::test]
async fn a_self_serve_card_leads_to_the_signup_url_with_its_choice() {
    let env = test_env().await;
    let catalog = catalog(&env).await;

    let unset = page(&env, "annual").await;
    assert_eq!(cta_url(&unset, catalog.pro), None, "no sign-up URL yet");

    save(&env, GetStarted::Signup, Some(&format!("  {SIGNUP} ")))
        .await
        .expect("a sign-up URL");
    let shown = page(&env, "annual").await;
    assert_eq!(
        cta_url(&shown, catalog.pro),
        Some(format!(
            "{SIGNUP}&plan={}&currency=EUR&option=annual",
            catalog.pro
        ))
    );
    assert_eq!(cta_url(&shown, catalog.enterprise), None, "sales-led");
}

/// The sign-up URL is an absolute http(s) URL of at most 2048 characters; blank is none.
#[tokio::test]
async fn the_signup_url_is_checked() {
    let env = test_env().await;
    for refused in [
        "acme.test/signup".to_string(),
        "ftp://acme.test/signup".to_string(),
        format!("https://acme.test/{}", "a".repeat(2048)),
    ] {
        assert!(
            save(&env, GetStarted::Signup, Some(&refused))
                .await
                .is_err(),
            "{refused} refused"
        );
    }
    let blank = save(&env, GetStarted::Signup, Some("  "))
        .await
        .expect("blank");
    assert_eq!(blank.signup_url, None);
}

/// The hosted checkout's token is made once, kept through other saves, and made again only for a
/// journey that lost it (a tenant copy's). Cards then lead to the hosted checkout.
#[tokio::test]
async fn the_checkout_token_is_made_once_and_kept() {
    let env = test_env().await;
    let catalog = catalog(&env).await;
    let signup = save(&env, GetStarted::Signup, Some(SIGNUP))
        .await
        .expect("sign-up");
    assert_eq!(signup.checkout_token, None);

    let token = checkout_token(&env).await;
    assert_eq!(token.len(), 32);
    let back = save(&env, GetStarted::Signup, Some(SIGNUP))
        .await
        .expect("back to sign-up");
    assert_eq!(back.checkout_token.as_deref(), Some(token.as_str()));
    assert_eq!(back.signup_url.as_deref(), Some(SIGNUP));
    // Back to the hosted checkout, the sign-up URL sent along as the editor sends its fields.
    let again = save(&env, GetStarted::Checkout, Some(SIGNUP))
        .await
        .expect("the hosted checkout again");
    assert_eq!(
        again.checkout_token.as_deref(),
        Some(token.as_str()),
        "kept"
    );
    let read = env
        .store()
        .get_product_family_journey(TENANT_ID, PRODUCT_FAMILY_ID)
        .await
        .expect("the journey");
    assert_eq!(read.checkout_token.as_deref(), Some(token.as_str()));
    assert_eq!(read.signup_url.as_deref(), Some(SIGNUP), "kept for later");

    let shown = page(&env, "monthly").await;
    let public_url = env.store().settings.public_url.trim_end_matches('/');
    assert_eq!(
        cta_url(&shown, catalog.pro),
        Some(format!(
            "{public_url}/purchase/{token}?plan={}&currency=EUR&option=monthly",
            catalog.pro
        ))
    );
    assert_eq!(cta_url(&shown, catalog.enterprise), None);

    {
        use diesel_models::schema::product_family_journey::dsl as j;
        diesel::update(
            j::product_family_journey.filter(j::product_family_id.eq(PRODUCT_FAMILY_ID)),
        )
        .set(j::checkout_token.eq(None::<String>))
        .execute(&mut env.conn().await)
        .await
        .expect("as a tenant copy leaves it");
    }
    let remade = env
        .store()
        .get_product_family_journey(TENANT_ID, PRODUCT_FAMILY_ID)
        .await
        .expect("the journey")
        .checkout_token
        .expect("a new token");
    assert_ne!(remade, token);
    assert_eq!(checkout_token(&env).await, remade, "kept");
}

/// The hosted checkout sells a self-serve plan of the ladder in the option and currency picked,
/// with the product line's checkout settings; anything else reads as an unknown link.
#[tokio::test]
async fn the_hosted_checkout_sells_the_choice_on_offer_only() {
    let env = test_env().await;
    let catalog = catalog(&env).await;
    let token = checkout_token(&env).await;
    let purchases = purchases(&env);

    let annual = purchases
        .get_hosted_offer(&token, &choice(catalog.pro, "eur", Some("ANNUAL")), None)
        .await
        .expect("the annual offer");
    assert_eq!(annual.currency, "EUR");
    assert_eq!(annual.option_name.as_deref(), Some("Annual"));
    assert_eq!(annual.sale.plan.id, catalog.pro);
    assert_eq!(annual.sale.option.as_deref(), Some("annual"));
    assert_eq!(
        annual.sale.source,
        PurchaseSource::ProductLine(PRODUCT_FAMILY_ID)
    );
    assert_eq!(annual.sale.settings, CheckoutSettings::default());
    assert_eq!(annual.coupon_code, None);

    let default = purchases
        .get_hosted_offer(&token, &choice(catalog.pro, "EUR", None), None)
        .await
        .expect("the default offer");
    assert_eq!(default.option_name.as_deref(), Some("Monthly"));

    for (refused, why) in [
        (choice(catalog.enterprise, "EUR", None), "sales-led"),
        (choice(catalog.legacy, "EUR", None), "off the ladder"),
        (choice(catalog.pro, "USD", None), "not sold in USD"),
        (choice(catalog.pro, "EUR", Some("weekly")), "no such option"),
    ] {
        assert!(
            matches!(
                purchases.get_hosted_offer(&token, &refused, None).await,
                Err(PurchaseError::NotFound)
            ),
            "{why}"
        );
    }
    assert!(matches!(
        purchases
            .get_hosted_offer(&"x".repeat(32), &choice(catalog.pro, "EUR", None), None)
            .await,
        Err(PurchaseError::NotFound)
    ));
    let links = env
        .store()
        .list_purchase_links(TENANT_ID, Some(catalog.pro), true)
        .await
        .expect("links");
    assert!(links.is_empty(), "no purchase link is made");

    save(&env, GetStarted::Signup, Some(SIGNUP))
        .await
        .expect("back to sign-up");
    assert!(
        matches!(
            purchases
                .get_hosted_offer(&token, &choice(catalog.pro, "EUR", None), None)
                .await,
            Err(PurchaseError::NotFound)
        ),
        "off while the sign-up is the destination"
    );
}

/// The product line's checkout settings, checked as a purchase link's.
#[tokio::test]
async fn the_checkout_settings_are_checked() {
    let env = test_env().await;
    for refused in ["acme.test/thanks", "javascript:alert(1)"] {
        let saved = save_checkout(
            &env,
            CheckoutSettings {
                success_url: Some(refused.to_string()),
                ..CheckoutSettings::default()
            },
        )
        .await;
        assert!(saved.is_err(), "{refused} refused");
    }
    let saved = save_checkout(
        &env,
        CheckoutSettings {
            allow_coupon_codes: true,
            require_billing_address: false,
            tax_id_collection: TaxIdCollection::Required,
            allowed_buyer_types: AllowedBuyerTypes::CompaniesOnly,
            success_url: Some(" https://acme.test/thanks ".to_string()),
            cancel_url: Some("  ".to_string()),
        },
    )
    .await
    .expect("settings");
    assert_eq!(
        saved.checkout,
        CheckoutSettings {
            allow_coupon_codes: true,
            require_billing_address: false,
            tax_id_collection: TaxIdCollection::Required,
            allowed_buyer_types: AllowedBuyerTypes::CompaniesOnly,
            success_url: Some("https://acme.test/thanks".to_string()),
            cancel_url: None,
        }
    );
    let read = env
        .store()
        .get_product_family_journey(TENANT_ID, PRODUCT_FAMILY_ID)
        .await
        .expect("the journey");
    assert_eq!(read.checkout, saved.checkout);
}

/// A purchase there checks out the plan's option picked, in the currency picked, returns to the
/// line's success URL and belongs to the product line, not to a link. Its attempt resumes for the
/// same choice only.
#[tokio::test]
async fn a_hosted_checkout_purchase_checks_out_the_choice() {
    let env = test_env().await;
    let catalog = catalog(&env).await;
    let saved = save_checkout(
        &env,
        CheckoutSettings {
            success_url: Some("https://acme.test/thanks".to_string()),
            ..CheckoutSettings::default()
        },
    )
    .await
    .expect("the hosted checkout");
    let token = saved.checkout_token.expect("a checkout token");
    let purchases = purchases(&env);
    let attempt = uuid::Uuid::new_v4().to_string();
    let annual = choice(catalog.pro, "EUR", Some("annual"));

    let started = start(&env, &purchases, &token, &attempt, &annual, None)
        .await
        .expect("a purchase");
    let checkout = env
        .store()
        .get_checkout_session(TENANT_ID, started.checkout_session_id)
        .await
        .expect("its checkout");
    assert_eq!(checkout.plan_version_id, Some(catalog.pro_version));
    assert_eq!(checkout.option.as_deref(), Some("annual"));
    assert_eq!(checkout.customer_id, started.customer_id);
    assert_eq!(
        checkout.success_url.as_deref(),
        Some("https://acme.test/thanks")
    );
    assert_eq!(checkout.cancel_url, None);

    {
        use diesel_models::schema::purchase_link_session::dsl as pls;
        let (link, family): (Option<uuid::Uuid>, Option<uuid::Uuid>) = pls::purchase_link_session
            .filter(pls::checkout_session_id.eq(started.checkout_session_id))
            .select((pls::purchase_link_id, pls::product_family_id))
            .first(&mut env.conn().await)
            .await
            .expect("its session");
        assert_eq!(link, None);
        assert_eq!(family, Some(PRODUCT_FAMILY_ID.as_uuid()));
    }
    assert_eq!(
        env.store()
            .hosted_checkout_counts(TENANT_ID, PRODUCT_FAMILY_ID)
            .await
            .expect("counts"),
        (1, 0)
    );

    let resumed = start(&env, &purchases, &token, &attempt, &annual, None)
        .await
        .expect("resumed");
    assert_eq!(resumed.checkout_session_id, started.checkout_session_id);
    let monthly = start(
        &env,
        &purchases,
        &token,
        &attempt,
        &choice(catalog.pro, "EUR", Some("monthly")),
        None,
    )
    .await
    .expect("another choice");
    assert_ne!(monthly.checkout_session_id, started.checkout_session_id);
    let checkout = env
        .store()
        .get_checkout_session(TENANT_ID, monthly.checkout_session_id)
        .await
        .expect("its checkout");
    assert_eq!(checkout.option.as_deref(), Some("monthly"));
}

/// Coupon codes follow the product line's setting, at the purchase and at its checkout.
#[tokio::test]
async fn coupon_codes_follow_the_product_lines_setting() {
    let env = test_env().await;
    let catalog = catalog(&env).await;
    env.create_percentage_coupon("SAVE10", 10).await;
    let token = checkout_token(&env).await;
    let purchases = purchases(&env);
    let annual = choice(catalog.pro, "EUR", Some("annual"));

    let refused = start(
        &env,
        &purchases,
        &token,
        &uuid::Uuid::new_v4().to_string(),
        &annual,
        Some("SAVE10"),
    )
    .await;
    assert!(
        matches!(refused, Err(PurchaseError::CouponCode(_))),
        "codes off by default"
    );
    let started = start(
        &env,
        &purchases,
        &token,
        &uuid::Uuid::new_v4().to_string(),
        &annual,
        None,
    )
    .await
    .expect("a purchase");
    assert!(
        !env.store()
            .checkout_accepts_coupon_codes(TENANT_ID, started.checkout_session_id)
            .await
            .expect("the checkout's rule")
    );

    save_checkout(
        &env,
        CheckoutSettings {
            allow_coupon_codes: true,
            ..CheckoutSettings::default()
        },
    )
    .await
    .expect("codes on");
    let started = start(
        &env,
        &purchases,
        &token,
        &uuid::Uuid::new_v4().to_string(),
        &annual,
        Some("SAVE10"),
    )
    .await
    .expect("a code accepted");
    let checkout = env
        .store()
        .get_checkout_session(TENANT_ID, started.checkout_session_id)
        .await
        .expect("its checkout");
    assert_eq!(checkout.coupon_code.as_deref(), Some("SAVE10"));
    assert!(
        env.store()
            .checkout_accepts_coupon_codes(TENANT_ID, started.checkout_session_id)
            .await
            .expect("the checkout's rule")
    );
}

/// A purchase opened with campaign parameters, as the page sends them, records them as the
/// customer's first touch, like a purchase link's.
#[tokio::test]
async fn a_hosted_checkout_purchase_records_its_campaign() {
    let env = test_env().await;
    let catalog = catalog(&env).await;
    let token = checkout_token(&env).await;
    let purchases = purchases(&env);
    let mut input = purchase_input(&env, &token, &uuid::Uuid::new_v4().to_string(), None);
    input.attribution = [
        ("utm_source", "newsletter"),
        ("utm_campaign", "spring-launch"),
        ("landing_page", "/purchase"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect();

    let started = purchases
        .start_hosted(input, &choice(catalog.pro, "EUR", Some("annual")))
        .await
        .expect("a purchase");
    let acquisition = env
        .store()
        .list_customer_acquisitions(TENANT_ID, &[started.customer_id])
        .await
        .expect("acquisitions")
        .pop()
        .expect("the customer's acquisition");
    assert_eq!(acquisition.touch.source.as_deref(), Some("newsletter"));
    assert_eq!(acquisition.touch.campaign.as_deref(), Some("spring-launch"));
    assert_eq!(acquisition.touch.landing_page.as_deref(), Some("/purchase"));
    assert_eq!(acquisition.motion, Some(AcquisitionMotion::SelfServe));
    assert_eq!(acquisition.created_via, Some(AcquisitionCapture::Checkout));
}
