use crate::meteroid_it::container::SeedLevel;
use crate::{helpers, meteroid_it};
use meteroid_grpc::meteroid::api;

#[tokio::test]
async fn test_coupons_basic() {
    // Generic setup
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    let fixed_discount = api::coupons::v1::CouponDiscount {
        discount_type: Some(api::coupons::v1::coupon_discount::DiscountType::Fixed(
            api::coupons::v1::coupon_discount::FixedDiscount {
                amount: "20.23".into(),
                currency: "USD".into(),
                amounts: vec![],
            },
        )),
    };

    let percentage_discount = api::coupons::v1::CouponDiscount {
        discount_type: Some(api::coupons::v1::coupon_discount::DiscountType::Percentage(
            api::coupons::v1::coupon_discount::PercentageDiscount {
                percentage: "14.01".into(),
            },
        )),
    };

    // create coupon
    let created = clients
        .coupons
        .clone()
        .create_coupon(api::coupons::v1::CreateCouponRequest {
            code: "test-code".into(),
            description: "test-desc".into(),
            terms: Some(api::coupons::v1::create_coupon_request::Terms::Discount(
                fixed_discount.clone(),
            )),
            expires_at: None,
            redemption_limit: Some(10),
            recurring_value: None,
            reusable: false,
            plan_ids: vec![],
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .coupon
        .unwrap();

    assert_eq!(created.code.as_str(), "test-code");
    assert_eq!(created.description.as_str(), "test-desc");
    assert_eq!(created.discount.as_ref(), Some(&fixed_discount));
    assert_eq!(created.expires_at, None);
    assert_eq!(created.redemption_limit, Some(10));

    // list coupons
    let coupons = clients
        .coupons
        .clone()
        .list_coupons(api::coupons::v1::ListCouponRequest {
            search: None,
            pagination: None,
            filter: api::coupons::v1::list_coupon_request::CouponFilter::All as i32,
            order_by: None,
            plan_id: None,
        })
        .await
        .unwrap()
        .into_inner()
        .coupons;

    assert_eq!(coupons.len(), 1);
    assert_eq!(coupons.first(), Some(&created));

    // edit coupon
    let edited = clients
        .coupons
        .clone()
        .edit_coupon(api::coupons::v1::EditCouponRequest {
            coupon_id: created.id.clone(),
            description: "test-desc-edited".into(),
            terms: Some(api::coupons::v1::edit_coupon_request::Terms::Discount(
                percentage_discount.clone(),
            )),
            plan_ids: vec![],
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .coupon
        .unwrap();

    assert_eq!(edited.code.as_str(), "test-code");
    assert_eq!(edited.description.as_str(), "test-desc-edited");
    assert_eq!(edited.discount.as_ref(), Some(&percentage_discount));
    assert_eq!(edited.expires_at, None);
    assert_eq!(edited.redemption_limit, Some(10));

    // delete coupon
    let _ = clients
        .coupons
        .clone()
        .remove_coupon(api::coupons::v1::RemoveCouponRequest {
            coupon_id: created.id.clone(),
        })
        .await
        .unwrap()
        .into_inner();

    let coupons = clients
        .coupons
        .clone()
        .list_coupons(api::coupons::v1::ListCouponRequest {
            search: None,
            pagination: None,
            filter: api::coupons::v1::list_coupon_request::CouponFilter::All as i32,
            order_by: None,
            plan_id: None,
        })
        .await
        .unwrap()
        .into_inner()
        .coupons;

    assert_eq!(coupons.len(), 0);
}

/// A code is checked without being redeemed (R-181): unknown, it is `not_found`; live, valid;
/// disabled, `not_redeemable` for being disabled. A coupon may give a catalog offer.
#[tokio::test]
async fn a_coupon_code_check_answers_its_refusal_and_a_coupon_gives_an_offer() {
    helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::MINIMAL).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let mut coupons = clients.coupons.clone();
    let check = |code: &str| api::coupons::v1::CheckCouponCodeRequest {
        code: code.to_owned(),
        ..Default::default()
    };

    let unknown = coupons
        .check_coupon_code(check("NOPE10"))
        .await
        .unwrap()
        .into_inner();
    assert!(!unknown.valid);
    assert_eq!(unknown.coupon, None);
    assert_eq!(
        unknown.refusal.map(|r| (r.code, r.reason)),
        Some(("not_found".to_owned(), None))
    );

    let created = coupons
        .create_coupon(api::coupons::v1::CreateCouponRequest {
            code: "CHECK10".into(),
            description: "Ten percent".into(),
            terms: Some(api::coupons::v1::create_coupon_request::Terms::Discount(
                api::coupons::v1::CouponDiscount {
                    discount_type: Some(
                        api::coupons::v1::coupon_discount::DiscountType::Percentage(
                            api::coupons::v1::coupon_discount::PercentageDiscount {
                                percentage: "10".into(),
                            },
                        ),
                    ),
                },
            )),
            reusable: true,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .coupon
        .unwrap();
    assert_eq!(created.offer, None);

    let valid = coupons
        .check_coupon_code(check("check10"))
        .await
        .unwrap()
        .into_inner();
    assert!(valid.valid, "{valid:?}");
    assert_eq!(valid.coupon.map(|c| c.id), Some(created.id.clone()));
    assert_eq!(
        valid.offer, None,
        "a discount coupon gives no catalog offer"
    );
    assert_eq!(valid.refusal, None);

    coupons
        .update_coupon_status(api::coupons::v1::UpdateCouponStatusRequest {
            coupon_id: created.id.clone(),
            action: api::coupons::v1::CouponAction::Disable as i32,
        })
        .await
        .unwrap();
    let disabled = coupons
        .check_coupon_code(check("CHECK10"))
        .await
        .unwrap()
        .into_inner();
    assert!(!disabled.valid);
    assert_eq!(
        disabled.refusal.map(|r| (r.code, r.reason)),
        Some(("not_redeemable".to_owned(), Some("disabled".to_owned())))
    );

    let offer = setup
        .services
        .create_offer(
            crate::data::ids::TENANT_ID,
            meteroid_domain::offers::OfferNew {
                name: "Launch".to_owned(),
                description: None,
                trial: None,
                grants: vec![meteroid_domain::offers::OfferGrantNew {
                    window: meteroid_domain::offers::GrantWindow {
                        anchor: meteroid_domain::offers::GrantAnchor::BillingStart,
                        duration: meteroid_domain::offers::GrantDuration::Months(3),
                    },
                    definition: meteroid_domain::offers::GrantDefinition::Discount(
                        meteroid_domain::offers::GrantDiscount {
                            discount: meteroid_domain::coupons::CouponDiscount::Percentage(
                                rust_decimal::Decimal::from(20),
                            ),
                            fixed_amounts: std::collections::BTreeMap::new(),
                            add_on_ids: vec![],
                        },
                    ),
                }],
                eligibility: meteroid_domain::trials::TrialEligibility::Offer,
            },
        )
        .await
        .expect("a catalog offer");
    let launch = coupons
        .create_coupon(api::coupons::v1::CreateCouponRequest {
            code: "LAUNCH".into(),
            terms: Some(api::coupons::v1::create_coupon_request::Terms::OfferId(
                offer.id.as_proto(),
            )),
            ..Default::default()
        })
        .await
        .expect("a coupon giving an offer")
        .into_inner()
        .coupon
        .expect("the coupon");
    assert_eq!(launch.offer.map(|o| o.id), Some(offer.id.as_proto()));
}

/// A check naming a customer and no currency reads the customer's, as their subscription bills:
/// a fixed discount in euros only is refused for a customer billed in dollars.
#[tokio::test]
async fn a_coupon_code_check_reads_the_customer_s_currency() {
    helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::MINIMAL).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let mut coupons = clients.coupons.clone();
    coupons
        .create_coupon(api::coupons::v1::CreateCouponRequest {
            code: "EUROS10".into(),
            terms: Some(api::coupons::v1::create_coupon_request::Terms::Discount(
                api::coupons::v1::CouponDiscount {
                    discount_type: Some(api::coupons::v1::coupon_discount::DiscountType::Fixed(
                        api::coupons::v1::coupon_discount::FixedDiscount {
                            amount: "10".into(),
                            currency: "EUR".into(),
                            amounts: vec![],
                        },
                    )),
                },
            )),
            reusable: true,
            ..Default::default()
        })
        .await
        .unwrap();
    let in_dollars = clients
        .customers
        .clone()
        .create_customer(api::customers::v1::CreateCustomerRequest {
            data: Some(api::customers::v1::CustomerNew {
                name: "Dollar Co".to_string(),
                customer_type: api::customers::v1::CustomerType::Company as i32,
                alias: Some("dollar-co".to_string()),
                billing_email: Some("dollar@meteroid.com".to_string()),
                currency: Some("USD".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .customer
        .unwrap();
    let check = |customer_id: Option<String>| api::coupons::v1::CheckCouponCodeRequest {
        code: "EUROS10".to_owned(),
        customer_id,
        ..Default::default()
    };

    let anyone = coupons
        .check_coupon_code(check(None))
        .await
        .unwrap()
        .into_inner();
    assert!(anyone.valid, "{anyone:?}");

    let dollars = coupons
        .check_coupon_code(check(Some(in_dollars.id)))
        .await
        .unwrap()
        .into_inner();
    assert!(!dollars.valid, "{dollars:?}");
    assert_eq!(
        dollars.refusal.map(|r| r.code),
        Some("not_applicable".to_owned())
    );
}
