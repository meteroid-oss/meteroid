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
/// disabled, `not_redeemable` for being disabled. A code giving a catalog offer is Enterprise.
#[tokio::test]
async fn a_coupon_code_check_answers_its_refusal_and_offer_coupons_are_enterprise() {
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
            meteroid_store::domain::offers::OfferNew {
                name: "Launch".to_owned(),
                description: None,
                trial: None,
                grants: vec![meteroid_store::domain::offers::OfferGrantNew {
                    window: meteroid_store::domain::offers::GrantWindow {
                        anchor: meteroid_store::domain::offers::GrantAnchor::BillingStart,
                        duration: meteroid_store::domain::offers::GrantDuration::Months(3),
                    },
                    definition: meteroid_store::domain::offers::GrantDefinition::Discount(
                        meteroid_store::domain::offers::GrantDiscount {
                            discount: meteroid_store::domain::coupons::CouponDiscount::Percentage(
                                rust_decimal::Decimal::from(20),
                            ),
                            fixed_amounts: std::collections::BTreeMap::new(),
                            add_on_ids: vec![],
                        },
                    ),
                }],
                eligibility: meteroid_store::domain::trials::TrialEligibility::Offer,
            },
        )
        .await
        .expect("a catalog offer");
    let refused = coupons
        .create_coupon(api::coupons::v1::CreateCouponRequest {
            code: "LAUNCH".into(),
            terms: Some(api::coupons::v1::create_coupon_request::Terms::OfferId(
                offer.id.as_proto(),
            )),
            ..Default::default()
        })
        .await
        .expect_err("a coupon giving an offer is Enterprise");
    assert_eq!(refused.code(), tonic::Code::PermissionDenied, "{refused:?}");
    assert_eq!(
        refused.message(),
        "Coupons giving an offer are not included in your plan"
    );
}
