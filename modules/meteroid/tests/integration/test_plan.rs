use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use meteroid_grpc::meteroid::api;

#[tokio::test]
async fn test_plans_basic() {
    // Generic setup
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PRODUCT).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PRODUCT)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    // create plan
    let created_plan_details = clients
        .plans
        .clone()
        .create_draft_plan(api::plans::v1::CreateDraftPlanRequest {
            sold_for_resource_type_id: None,
            name: "plan_name".into(),
            product_family_local_id: "default".into(),
            description: Some("plan_description".into()),
            plan_type: api::plans::v1::PlanType::Standard as i32,
            currency: "EUR".to_string(),
            entitlements: vec![],
            tax_inclusive: false,
        })
        .await
        .unwrap()
        .into_inner()
        .plan
        .unwrap();

    let created_plan = created_plan_details.plan.clone().unwrap();
    let created_version = created_plan_details.version.clone().unwrap();

    println!("{:?}", created_plan);

    assert_eq!(
        created_plan.draft_version_id.clone().unwrap(),
        created_version.id.clone()
    );
    assert_eq!(created_plan.name.as_str(), "plan_name");
    assert_eq!(
        created_plan.description,
        Some("plan_description".to_string())
    );
    assert_eq!(
        created_plan.plan_status(),
        api::plans::v1::PlanStatus::Draft
    );
    assert_eq!(created_plan.plan_type(), api::plans::v1::PlanType::Standard);

    assert_eq!(created_version.version, 1);
    assert_eq!(created_version.currency.as_str(), "EUR");
    assert!(created_version.is_draft);

    // get plan by local_id
    let plan_details = clients
        .plans
        .clone()
        .get_plan_with_version(api::plans::v1::GetPlanWithVersionRequest {
            filter: Some(api::plans::v1::get_plan_with_version_request::Filter::Draft(())),
            local_id: created_plan.local_id.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .plan
        .unwrap();

    assert_eq!(&plan_details, &created_plan_details);

    let active_or_draft = |local_id: String| {
        let mut plans = clients.plans.clone();
        async move {
            plans
                .get_plan_with_version(api::plans::v1::GetPlanWithVersionRequest {
                    local_id,
                    filter: Some(
                        api::plans::v1::get_plan_with_version_request::Filter::ActiveOrDraft(()),
                    ),
                })
                .await
                .unwrap()
                .into_inner()
                .plan
                .unwrap()
        }
    };

    // never published: active_or_draft falls back to the draft
    assert_eq!(
        &active_or_draft(created_plan.local_id.clone()).await,
        &created_plan_details
    );

    // list plans
    let plans = clients
        .plans
        .clone()
        .list_plans(api::plans::v1::ListPlansRequest {
            product_family_local_id: None,
            order_by: None,
            pagination: None,
            filters: None,
        })
        .await
        .unwrap()
        .into_inner()
        .plans;

    assert_eq!(plans.len(), 1);
    let plan_list = plans.first().unwrap();
    assert_eq!(plan_list.name.as_str(), "plan_name");
    assert_eq!(plan_list.local_id.as_str(), created_plan.local_id);
    assert_eq!(plan_list.description, Some("plan_description".to_string()));
    assert_eq!(plan_list.plan_status(), api::plans::v1::PlanStatus::Draft);
    assert_eq!(plan_list.plan_type(), api::plans::v1::PlanType::Standard);

    // get_plan_with_version
    let plan_version = clients
        .plans
        .clone()
        .get_plan_with_version(api::plans::v1::GetPlanWithVersionRequest {
            local_id: created_plan.local_id.clone(),
            filter: Some(
                api::plans::v1::get_plan_with_version_request::Filter::Version(
                    created_version.version,
                ),
            ),
        })
        .await
        .unwrap()
        .into_inner()
        .plan
        .unwrap();

    assert_eq!(&plan_version.version.unwrap(), &created_version);

    // list_plan_version_by_id
    let plan_versions = clients
        .plans
        .clone()
        .list_plan_version_by_id(api::plans::v1::ListPlanVersionByIdRequest {
            plan_id: created_plan.id.clone(),
            pagination: None,
        })
        .await
        .unwrap()
        .into_inner()
        .plan_versions;

    assert_eq!(plan_versions.len(), 1);
    let plan_version = plan_versions.first().unwrap();
    assert_eq!(&plan_version.id, &created_version.id);
    assert_eq!(&plan_version.version, &created_version.version);
    assert_eq!(&plan_version.is_draft, &created_version.is_draft);
    assert_eq!(&plan_version.currency, &created_version.currency);

    // publish plan version
    let published_version = clients
        .plans
        .clone()
        .publish_plan_version(api::plans::v1::PublishPlanVersionRequest {
            plan_id: created_plan.id.clone(),
            plan_version_id: created_version.id.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .plan_version
        .unwrap();

    assert_eq!(&published_version.is_draft, &false);
    assert_eq!(
        published_version
            .credit_exhausted_rule
            .as_ref()
            .map(|rule| rule.kind()),
        Some(api::plans::v1::credit_exhausted_rule::Kind::Invoice),
        "publishing a version without credit sets the default: invoice"
    );

    // copy version to draft
    let copied_draft_version = clients
        .plans
        .clone()
        .copy_version_to_draft(api::plans::v1::CopyVersionToDraftRequest {
            plan_id: created_plan.id.clone(),
            plan_version_id: created_version.id.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .plan_version
        .unwrap();

    assert_ne!(copied_draft_version.id.clone(), created_version.id.clone());
    assert!(copied_draft_version.is_draft);
    assert_eq!(copied_draft_version.version, 2);

    // get last published version
    let last_published_version = clients
        .plans
        .clone()
        .get_plan_with_version(api::plans::v1::GetPlanWithVersionRequest {
            local_id: created_plan.local_id.clone(),
            filter: Some(api::plans::v1::get_plan_with_version_request::Filter::Active(())),
        })
        .await
        .unwrap()
        .into_inner()
        .plan
        .unwrap()
        .version
        .unwrap();

    assert_eq!(&last_published_version, &published_version);

    // published, with a newer draft: active_or_draft picks the published version
    assert_eq!(
        active_or_draft(created_plan.local_id.clone())
            .await
            .version
            .as_ref(),
        Some(&published_version)
    );

    // update draft plan
    let update = |kind: api::plans::v1::credit_exhausted_rule::Kind, caps| {
        api::plans::v1::UpdateDraftPlanOverviewRequest {
            plan_id: created_plan.id.clone(),
            plan_version_id: copied_draft_version.id.clone(),
            name: "new-plan-name".to_string(),
            description: Some("new-plan-desc".to_string()),
            currency: "AUD".to_string(),
            net_terms: 5,
            tax_inclusive: true,
            credit_exhausted_rule: Some(api::plans::v1::CreditExhaustedRule {
                kind: kind.into(),
                caps,
            }),
        }
    };
    // Refusing usage at zero or past a cap needs the usage controls, absent from this edition.
    for refused in [
        update(api::plans::v1::credit_exhausted_rule::Kind::Pause, vec![]),
        update(
            api::plans::v1::credit_exhausted_rule::Kind::InvoiceUpTo,
            vec![api::plans::v1::CreditCap {
                denomination: "aud".to_string(),
                amount: 50_000,
            }],
        ),
    ] {
        let status = clients
            .plans
            .clone()
            .update_draft_plan_overview(refused)
            .await
            .expect_err("a rule the edition cannot enforce");
        assert_eq!(status.code(), tonic::Code::InvalidArgument, "{status:?}");
        assert!(
            status
                .message()
                .contains("Usage controls are not available in this edition"),
            "{status:?}"
        );
    }
    let plan_with_version = clients
        .plans
        .clone()
        .update_draft_plan_overview(update(
            api::plans::v1::credit_exhausted_rule::Kind::Invoice,
            vec![],
        ))
        .await
        .unwrap()
        .into_inner()
        .plan
        .unwrap();

    let plan = plan_with_version.plan.unwrap();
    let version = plan_with_version.version.unwrap();

    assert_eq!(&plan.id, &created_plan.id);
    assert_eq!(&version.id, &copied_draft_version.id);
    assert_eq!(&plan.name, "new-plan-name");
    assert_eq!(&plan.description, &Some("new-plan-desc".to_string()));
    assert_eq!(&version.currency, "AUD");
    assert_eq!(&version.net_terms, &5);
    assert!(version.tax_inclusive);
    assert_eq!(
        version.credit_exhausted_rule,
        Some(api::plans::v1::CreditExhaustedRule {
            kind: api::plans::v1::credit_exhausted_rule::Kind::Invoice.into(),
            caps: vec![],
        })
    );

    // discard plan version
    clients
        .plans
        .clone()
        .discard_draft_version(api::plans::v1::DiscardDraftVersionRequest {
            plan_id: created_plan.id.clone(),
            plan_version_id: copied_draft_version.id.clone(),
        })
        .await
        .unwrap()
        .into_inner();

    let plan_versions = clients
        .plans
        .clone()
        .list_plan_version_by_id(api::plans::v1::ListPlanVersionByIdRequest {
            plan_id: created_plan.id.clone(),
            pagination: None,
        })
        .await
        .unwrap()
        .into_inner()
        .plan_versions;

    assert_eq!(plan_versions.len(), 1);

    // get plan overview by local_id
    let plan_overview = clients
        .plans
        .clone()
        .get_plan_overview(api::plans::v1::GetPlanOverviewRequest {
            local_id: created_plan.local_id,
        })
        .await
        .unwrap()
        .into_inner()
        .plan_overview
        .unwrap();

    assert_eq!(&plan_overview.id, &created_plan.id);
    assert_eq!(
        &plan_overview.active_version.map(|a| a.version),
        &Some(created_version.version)
    );

    // update published plan
    let plan_overview = clients
        .plans
        .clone()
        .update_published_plan_overview(api::plans::v1::UpdatePublishedPlanOverviewRequest {
            plan_id: created_plan.id.clone(),
            plan_version_id: created_version.id.clone(),
            name: "new-plan-name".to_string(),
            description: Some("new-plan-desc".to_string()),
            self_service_rank: None,
            issues_license: None,
        })
        .await
        .unwrap()
        .into_inner()
        .plan_overview
        .unwrap();

    assert_eq!(&plan_overview.id, &created_plan.id);
    assert_eq!(&plan_overview.name, "new-plan-name");
    assert_eq!(
        &plan_overview.description,
        &Some("new-plan-desc".to_string())
    );

    // teardown
    // meteroid_it::container::terminate_meteroid(setup.token, &setup.join_handle).await
}

/// A published version's components price live subscriptions: removing or adding one is refused
/// there (removal would cascade to every subscriber's line), allowed on a draft.
#[tokio::test]
async fn a_price_component_is_removed_from_a_draft_only() {
    use crate::data::ids::{
        COMP_NOTION_SEATS_ID, PLAN_VERSION_NOTION_ID, PRODUCT_SEATS_ID, TENANT_ID,
    };
    use meteroid_store::repositories::PlansInterface;
    use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let remove = |id: String| {
        let mut client = clients.price_components.clone();
        async move {
            client
                .remove_price_component(api::components::v1::RemovePriceComponentRequest {
                    price_component_id: id,
                })
                .await
        }
    };

    let refused = remove(COMP_NOTION_SEATS_ID.as_proto())
        .await
        .expect_err("a published version keeps its components");
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
    let published = setup
        .store
        .list_price_components(PLAN_VERSION_NOTION_ID, TENANT_ID)
        .await
        .expect("components");
    assert!(published.iter().any(|c| c.id == COMP_NOTION_SEATS_ID));

    let added = clients
        .price_components
        .clone()
        .create_price_component(api::components::v1::CreatePriceComponentRequest {
            plan_version_id: PLAN_VERSION_NOTION_ID.as_proto(),
            name: "One Time".to_string(),
            product: Some(api::components::v1::ProductRef {
                r#ref: Some(api::components::v1::product_ref::Ref::ExistingProductId(
                    PRODUCT_SEATS_ID.as_proto(),
                )),
            }),
            prices: vec![api::components::v1::PriceEntry {
                entry: Some(api::components::v1::price_entry::Entry::NewPrice(
                    api::components::v1::PriceInput {
                        cadence: api::shared::v1::BillingPeriod::Monthly.into(),
                        currency: "EUR".to_string(),
                        pricing: Some(api::components::v1::price_input::Pricing::OneTimePricing(
                            api::prices::v1::OneTimePricing {
                                unit_price: "1.00".to_string(),
                                quantity: 1,
                                model: None,
                            },
                        )),
                        credit_unit: None,
                    },
                )),
            }],
            fee_structure: None,
        })
        .await
        .expect_err("a published version takes no new component");
    assert_eq!(added.code(), tonic::Code::FailedPrecondition);

    let draft = setup
        .store
        .copy_plan_version_to_draft(PLAN_VERSION_NOTION_ID, TENANT_ID)
        .await
        .expect("a draft");
    let seats = setup
        .store
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("components")
        .into_iter()
        .find(|c| c.name == "Seats")
        .expect("the draft's seats");
    remove(seats.id.as_proto())
        .await
        .expect("removed from the draft");
    let missing = remove(seats.id.as_proto())
        .await
        .expect_err("nothing left to remove");
    assert_eq!(missing.code(), tonic::Code::NotFound);
    assert!(
        setup
            .store
            .list_price_components(draft.id, TENANT_ID)
            .await
            .expect("components")
            .iter()
            .all(|c| c.id != seats.id)
    );
}

/// "Included, no charge": a new product added without a price, and a priced charge left with
/// none, are included, their features only.
#[tokio::test]
async fn a_charge_without_a_price_is_included() {
    use crate::data::ids::{PLAN_VERSION_NOTION_ID, TENANT_ID};
    use meteroid_grpc::meteroid::api::components::v1 as components;
    use meteroid_store::repositories::PlansInterface;
    use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let draft = setup
        .store
        .copy_plan_version_to_draft(PLAN_VERSION_NOTION_ID, TENANT_ID)
        .await
        .expect("a draft");

    let added = clients
        .price_components
        .clone()
        .create_price_component(api::components::v1::CreatePriceComponentRequest {
            plan_version_id: draft.id.as_proto(),
            name: "Community workspace".to_string(),
            product: Some(components::ProductRef {
                r#ref: Some(components::product_ref::Ref::NewProduct(
                    components::NewProduct {
                        name: "Community workspace".into(),
                        ..Default::default()
                    },
                )),
            }),
            prices: vec![],
            fee_structure: None,
        })
        .await
        .expect("a new product is added included")
        .into_inner()
        .component
        .expect("the component");
    assert!(added.prices.is_empty(), "{added:?}");

    let seats = setup
        .store
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("components")
        .into_iter()
        .find(|c| c.name == "Seats")
        .expect("the draft's seats");
    assert!(!seats.prices.is_empty());
    let edited = clients
        .price_components
        .clone()
        .edit_price_component(api::components::v1::EditPriceComponentRequest {
            plan_version_id: draft.id.as_proto(),
            component: Some(components::PriceComponent {
                id: seats.id.as_proto(),
                name: seats.name.clone(),
                product_id: seats.product_id.map(|id| id.as_proto()),
                ..Default::default()
            }),
            prices: vec![],
            fee_structure: None,
        })
        .await
        .expect("a charge left without a price is included")
        .into_inner()
        .component
        .expect("the component");
    assert!(edited.prices.is_empty(), "{edited:?}");
    let listed = setup
        .store
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("components");
    for id in [added.id, seats.id.as_proto()] {
        let component = listed
            .iter()
            .find(|c| c.id.as_proto() == id)
            .expect("still on the draft");
        assert!(component.prices.is_empty(), "{component:?}");
        assert!(
            component.fee_structure.is_none(),
            "an included charge has no shape: {component:?}"
        );
    }
}

/// The list carries the products its components reference and the metrics those products bill on,
/// so a plan renders without a lookup per component.
#[tokio::test]
async fn price_components_come_with_their_products_and_metrics() {
    use crate::data::ids::{
        METRIC_BANDWIDTH, PLAN_VERSION_USAGE_ID, PRODUCT_BANDWIDTH_ID, PRODUCT_PLATFORM_FEE_ID,
    };

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    let res = clients
        .price_components
        .clone()
        .list_price_components(api::components::v1::ListPriceComponentRequest {
            plan_version_id: PLAN_VERSION_USAGE_ID.as_proto(),
        })
        .await
        .unwrap()
        .into_inner();

    assert!(
        res.components
            .iter()
            .any(|c| c.product_id == Some(PRODUCT_BANDWIDTH_ID.as_proto()))
    );
    let mut product_ids: Vec<_> = res.products.iter().map(|p| p.id.clone()).collect();
    product_ids.sort();
    let mut expected = vec![
        PRODUCT_BANDWIDTH_ID.as_proto(),
        PRODUCT_PLATFORM_FEE_ID.as_proto(),
    ];
    expected.sort();
    assert_eq!(product_ids, expected);
    let metric_ids: Vec<_> = res.metrics.iter().map(|m| m.id.clone()).collect();
    assert_eq!(metric_ids, vec![METRIC_BANDWIDTH.as_proto()]);
}

/// Three draft plans of the default product line: Starter, Team and Business.
async fn ladder_fixture() -> (
    meteroid_it::container::MeteroidSetup,
    meteroid_it::clients::AllClients,
    String,
    [String; 3],
) {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PRODUCT).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PRODUCT)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    let mut ids = vec![];
    for name in ["Starter", "Team", "Business"] {
        let plan = clients
            .plans
            .clone()
            .create_draft_plan(api::plans::v1::CreateDraftPlanRequest {
                name: name.into(),
                product_family_local_id: "default".into(),
                description: None,
                plan_type: api::plans::v1::PlanType::Standard as i32,
                currency: "EUR".to_string(),
                entitlements: vec![],
                tax_inclusive: false,
                sold_for_resource_type_id: None,
            })
            .await
            .unwrap()
            .into_inner()
            .plan
            .unwrap()
            .plan
            .unwrap();
        ids.push(plan.id);
    }
    let family = clients
        .plans
        .clone()
        .list_plans(api::plans::v1::ListPlansRequest {
            product_family_local_id: None,
            order_by: None,
            pagination: None,
            filters: None,
        })
        .await
        .unwrap()
        .into_inner()
        .plans
        .into_iter()
        .find(|p| p.id == ids[0])
        .unwrap()
        .product_family_local_id;
    let ids: [String; 3] = ids.try_into().unwrap();
    (setup, clients, family, ids)
}

async fn set_ladder(
    clients: &meteroid_it::clients::AllClients,
    family: &str,
    plan_ids: &[&String],
    expected: Option<&[&String]>,
) -> Result<(), tonic::Status> {
    let ids = |ids: &[&String]| ids.iter().map(|id| (*id).clone()).collect::<Vec<_>>();
    clients
        .plans
        .clone()
        .set_self_serve_ladder(api::plans::v1::SetSelfServeLadderRequest {
            product_family_local_id: family.to_string(),
            plan_ids: ids(plan_ids),
            expected: expected.map(|expected| api::plans::v1::SelfServeLadder {
                plan_ids: ids(expected),
            }),
        })
        .await
        .map(|_| ())
}

#[tokio::test]
async fn the_self_serve_ladder_orders_a_product_lines_plans() {
    let (_setup, clients, family, [starter, team, business]) = ladder_fixture().await;

    let ladder = |plan_ids: Vec<String>| {
        let clients = &clients;
        let family = family.clone();
        async move {
            let plan_ids = plan_ids.iter().collect::<Vec<_>>();
            set_ladder(clients, &family, &plan_ids, None).await
        }
    };
    let ranks = || {
        let mut plans = clients.plans.clone();
        let family = family.clone();
        async move {
            plans
                .list_plans(api::plans::v1::ListPlansRequest {
                    product_family_local_id: Some(family.clone()),
                    order_by: None,
                    pagination: None,
                    filters: None,
                })
                .await
                .unwrap()
                .into_inner()
                .plans
                .into_iter()
                .map(|p| (p.id, p.self_service_rank))
                .collect::<std::collections::HashMap<_, _>>()
        }
    };

    ladder(vec![business.clone(), starter.clone()])
        .await
        .unwrap();
    let r = ranks().await;
    assert_eq!(r[&business], Some(1));
    assert_eq!(r[&starter], Some(2));
    assert_eq!(r[&team], None, "a plan left out is off the ladder");

    let duplicate = ladder(vec![team.clone(), team.clone()]).await.unwrap_err();
    assert_eq!(duplicate.code(), tonic::Code::InvalidArgument);
    assert_eq!(
        ranks().await[&business],
        Some(1),
        "a refused save changes nothing"
    );

    clients
        .plans
        .clone()
        .archive_plan(api::plans::v1::ArchivePlanRequest {
            id: business.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        ranks().await[&business],
        None,
        "an archived plan leaves the ladder"
    );
    let archived = ladder(vec![business.clone()]).await.unwrap_err();
    assert_eq!(archived.code(), tonic::Code::InvalidArgument);
}

#[tokio::test]
async fn a_ladder_saved_from_a_stale_read_is_refused() {
    let (_setup, clients, family, [starter, team, business]) = ladder_fixture().await;
    let ranks = || async {
        let mut plans = clients
            .plans
            .clone()
            .list_plans(api::plans::v1::ListPlansRequest {
                product_family_local_id: Some(family.clone()),
                order_by: None,
                pagination: None,
                filters: None,
            })
            .await
            .unwrap()
            .into_inner()
            .plans
            .into_iter()
            .filter_map(|p| p.self_service_rank.map(|rank| (rank, p.id)))
            .collect::<Vec<_>>();
        plans.sort();
        plans.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    };

    set_ladder(&clients, &family, &[&starter], Some(&[]))
        .await
        .unwrap();

    // Both admins read [Starter]; the first offers Team, the second, still on that read, Business.
    set_ladder(&clients, &family, &[&starter, &team], Some(&[&starter]))
        .await
        .unwrap();
    let stale = set_ladder(&clients, &family, &[&starter, &business], Some(&[&starter]))
        .await
        .unwrap_err();
    assert_eq!(stale.code(), tonic::Code::Aborted);
    assert_eq!(
        ranks().await,
        vec![starter.clone(), team.clone()],
        "the refused save takes nothing off"
    );

    let reordered = set_ladder(
        &clients,
        &family,
        &[&starter, &team],
        Some(&[&team, &starter]),
    )
    .await
    .unwrap_err();
    assert_eq!(
        reordered.code(),
        tonic::Code::Aborted,
        "the order counts too"
    );

    set_ladder(
        &clients,
        &family,
        &[&starter, &team, &business],
        Some(&[&starter, &team]),
    )
    .await
    .unwrap();
    assert_eq!(
        ranks().await,
        vec![starter.clone(), team.clone(), business.clone()]
    );

    set_ladder(&clients, &family, &[&business], None)
        .await
        .unwrap();
    assert_eq!(
        ranks().await,
        vec![business],
        "without a read, the save is unconditional"
    );
}

/// The page's counts match a per-plan count of its pending, trialing and active subscriptions.
#[tokio::test]
async fn test_plan_subscription_counts() {
    use crate::data::ids::TENANT_ID;
    use common_domain::ids::BaseId;
    use diesel_models::run::RunQueryDsl;
    use meteroid_domain::{PaginationRequest, PlanFilters};
    use meteroid_store::repositories::PlansInterface;
    use meteroid_store::repositories::stats::StatsInterface;

    #[derive(diesel::QueryableByName)]
    struct Expected {
        #[diesel(sql_type = diesel::sql_types::Uuid)]
        id: uuid::Uuid,
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
        #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
        on_active: Option<i64>,
    }

    helpers::init::logging();
    let db = meteroid_it::container::create_test_database().await;
    let setup = meteroid_it::container::start_meteroid(db, SeedLevel::SUBSCRIPTIONS).await;
    let store = &setup.store;

    let expected: std::collections::HashMap<uuid::Uuid, (i64, Option<i64>)> = {
        let mut conn = store.pool.get().await.unwrap();
        diesel::sql_query(
            "SELECT p.id, (SELECT COUNT(*) FROM subscription s
                           JOIN plan_version pv ON pv.id = s.plan_version_id
                           WHERE pv.plan_id = p.id
                             AND s.status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE')) AS count,
                    CASE WHEN p.active_version_id IS NOT NULL THEN
                      (SELECT COUNT(*) FROM subscription s
                       WHERE s.plan_version_id = p.active_version_id
                         AND s.status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE'))
                    END AS on_active
             FROM plan p WHERE p.tenant_id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(TENANT_ID)
        .load::<Expected>(&mut conn)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.id, (row.count, row.on_active)))
        .collect()
    };
    assert!(
        expected.values().any(|(count, _)| *count > 0),
        "seed has active subscriptions"
    );

    let list = || async {
        store
            .list_plans(
                TENANT_ID,
                None,
                PlanFilters {
                    search: None,
                    filter_status: vec![],
                    filter_type: vec![],
                    filter_currency: None,
                },
                PaginationRequest {
                    per_page: Some(100),
                    page: 0,
                    exact_total: false,
                },
                None,
            )
            .await
            .unwrap()
            .items
    };
    let listed = list().await;
    assert_eq!(listed.len(), expected.len());
    for plan in &listed {
        let (count, on_active) = expected[&plan.id.as_uuid()];
        assert_eq!(plan.subscription_count, Some(count), "{}", plan.name);
        assert_eq!(
            plan.active_version_subscription_count, on_active,
            "{}",
            plan.name
        );
        let overview = store.get_plan_overview(plan.id, TENANT_ID).await.unwrap();
        assert_eq!(overview.subscription_count, plan.subscription_count);
        assert_eq!(
            overview.active_version_subscription_count,
            plan.active_version_subscription_count
        );
    }
    let listed_total: i64 = listed.iter().filter_map(|p| p.subscription_count).sum();
    assert_eq!(
        listed_total,
        store.active_subscriptions(TENANT_ID).await.unwrap(),
        "every subscription is on one plan, so the plans add up to the dashboard's count"
    );

    // An ended or expired-trial subscription leaves its plan's count, and only its count.
    #[derive(diesel::QueryableByName)]
    struct Counted {
        #[diesel(sql_type = diesel::sql_types::Uuid)]
        id: uuid::Uuid,
        #[diesel(sql_type = diesel::sql_types::Uuid)]
        plan_id: uuid::Uuid,
    }
    let mut conn = store.pool.get().await.unwrap();
    let counted: Counted = diesel::sql_query(
        "SELECT s.id, pv.plan_id FROM subscription s
         JOIN plan_version pv ON pv.id = s.plan_version_id
         WHERE s.tenant_id = $1 AND s.status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE')
         ORDER BY s.id LIMIT 1",
    )
    .bind::<diesel::sql_types::Uuid, _>(TENANT_ID)
    .get_result(&mut conn)
    .await
    .unwrap();
    for status in ["CANCELLED", "TRIAL_EXPIRED"] {
        diesel::sql_query(format!(
            "UPDATE subscription SET status = '{status}' WHERE id = $1"
        ))
        .bind::<diesel::sql_types::Uuid, _>(counted.id)
        .execute(&mut conn)
        .await
        .unwrap();
        for plan in list().await {
            let before = listed.iter().find(|p| p.id == plan.id).unwrap();
            let drop = i64::from(plan.id.as_uuid() == counted.plan_id);
            assert_eq!(
                plan.subscription_count,
                before.subscription_count.map(|c| c - drop),
                "{status}: {}",
                plan.name
            );
        }
    }
}

/// Two charges of one product under one name each keep their own prices in the next draft.
#[tokio::test]
async fn a_draft_copies_each_charge_with_its_own_prices() {
    use crate::data::ids::{PLAN_VERSION_NOTION_ID, TENANT_ID};
    use common_domain::actor::Actor;
    use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
    use meteroid_store::repositories::PlansInterface;
    use meteroid_store::repositories::price_components::PriceComponentInterface;
    use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::PLANS).await;
    let store = &setup.store;

    let draft = store
        .copy_plan_version_to_draft(PLAN_VERSION_NOTION_ID, TENANT_ID)
        .await
        .expect("a draft");
    let seats = store
        .list_price_components(draft.id, TENANT_ID)
        .await
        .expect("components")
        .into_iter()
        .find(|c| c.name == "Seats")
        .expect("the draft's seats");
    let price = seats.prices.first().expect("a seat price");
    let twin = store
        .create_charge_from_ref(
            seats.name.clone(),
            ProductRef::Existing(seats.product_id.expect("a product")),
            seats.fee_structure.clone(),
            vec![PriceEntry::New(PriceInput {
                cadence: price.cadence,
                currency: price.currency.clone(),
                pricing: price.pricing.clone(),
                credit_unit: None,
            })],
            draft.id,
            TENANT_ID,
        )
        .await
        .expect("a second charge of the product, under the same name");
    store
        .publish_plan_version(Actor::System, draft.id, TENANT_ID)
        .await
        .expect("published");

    let next = store
        .copy_plan_version_to_draft(draft.id, TENANT_ID)
        .await
        .expect("the next draft");
    let mut copied: Vec<_> = store
        .list_price_components(next.id, TENANT_ID)
        .await
        .expect("components")
        .into_iter()
        .filter(|c| c.name == "Seats")
        .map(|c| {
            let mut prices: Vec<_> = c.prices.iter().map(|p| p.id).collect();
            prices.sort();
            prices
        })
        .collect();
    copied.sort();
    let mut expected = vec![
        seats.prices.iter().map(|p| p.id).collect::<Vec<_>>(),
        twin.prices.iter().map(|p| p.id).collect::<Vec<_>>(),
    ];
    expected.iter_mut().for_each(|prices| prices.sort());
    expected.sort();
    assert_eq!(copied, expected);
}
