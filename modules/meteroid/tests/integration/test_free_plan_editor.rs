//! A typed Free plan holds products without a price; made paid, it is priced (ADR-0028).
use crate::data::ids::TENANT_ID;
use crate::meteroid_it::container::SeedLevel;
use crate::{helpers, meteroid_it};
use common_domain::actor::Actor;
use common_domain::ids::{PlanId, PlanVersionId};
use meteroid_domain::enums::{BillingPeriodEnum, FeeTypeEnum, PlanTypeEnum};
use meteroid_domain::plan_minimums::MinimumScope;
use meteroid_domain::price_components::{PriceEntry, PriceInput, ProductRef};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_grpc::meteroid::api;
use meteroid_store::repositories::PlansInterface;
use meteroid_store::repositories::TenantInterface;
use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;
use meteroid_store::repositories::price_components::PriceComponentInterface;
use rust_decimal::Decimal;

struct Editor {
    setup: meteroid_it::container::MeteroidSetup,
    clients: meteroid_it::clients::AllClients,
}

async fn editor() -> Editor {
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
    Editor { setup, clients }
}

impl Editor {
    /// A FREE draft plan created as the editor creates it, `currency` sent.
    async fn free_draft(&self, currency: &str) -> (PlanId, PlanVersionId, String) {
        let created = self
            .clients
            .plans
            .clone()
            .create_draft_plan(api::plans::v1::CreateDraftPlanRequest {
                sold_for_resource_type_id: None,
                name: "Community".into(),
                product_family_local_id: "default".into(),
                description: None,
                plan_type: api::plans::v1::PlanType::Free as i32,
                currency: currency.to_owned(),
                entitlements: vec![],
                tax_inclusive: false,
            })
            .await
            .expect("a free draft plan")
            .into_inner()
            .plan
            .expect("the plan");
        let plan = created.plan.expect("its plan");
        let version = created.version.expect("its draft");
        (
            PlanId::from_proto(&plan.id).unwrap(),
            PlanVersionId::from_proto(&version.id).unwrap(),
            version.currency,
        )
    }

    async fn charge(
        &self,
        version: PlanVersionId,
        name: &str,
        fee_type: FeeTypeEnum,
        fee_structure: FeeStructure,
        prices: Vec<PriceInput>,
    ) -> meteroid_domain::StoreResult<meteroid_domain::PriceComponent> {
        self.setup
            .store
            .create_charge_from_ref(
                name.to_owned(),
                ProductRef::New {
                    name: name.to_owned(),
                    fee_type,
                    fee_structure: fee_structure.clone(),
                },
                Some(fee_structure),
                prices.into_iter().map(PriceEntry::New).collect(),
                version,
                TENANT_ID,
            )
            .await
    }

    async fn reporting_currency(&self) -> String {
        self.setup
            .store
            .find_tenant_by_id(TENANT_ID)
            .await
            .expect("the tenant")
            .tenant
            .reporting_currency
    }
}

fn rate(currency: &str, amount: i64) -> PriceInput {
    PriceInput {
        cadence: BillingPeriodEnum::Monthly,
        currency: currency.to_owned(),
        pricing: Pricing::Rate {
            rate: Decimal::from(amount),
        },
        credit_unit: None,
    }
}

fn refused_as_free<T: std::fmt::Debug>(result: meteroid_domain::StoreResult<T>, what: &str) {
    let error = format!("{:?}", result.expect_err(what));
    assert!(error.contains("free plan"), "{what}: {error}");
}

#[tokio::test]
async fn a_free_plan_is_created_without_a_currency() {
    let editor = editor().await;
    let (_, _, currency) = editor.free_draft("JPY").await;
    assert_eq!(
        currency,
        editor.reporting_currency().await,
        "a free plan's column takes the tenant's currency, whatever is sent"
    );
}

#[tokio::test]
async fn a_free_plan_refuses_prices_a_minimum_credit_and_add_ons() {
    let editor = editor().await;
    let (_, version, currency) = editor.free_draft("").await;

    let included = editor
        .charge(
            version,
            "Workspace",
            FeeTypeEnum::Rate,
            FeeStructure::Rate {},
            vec![],
        )
        .await
        .expect("a product without a price is the free plan's charge");
    assert!(included.prices.is_empty());

    refused_as_free(
        editor
            .charge(
                version,
                "Platform",
                FeeTypeEnum::Rate,
                FeeStructure::Rate {},
                vec![rate(&currency, 10)],
            )
            .await,
        "a priced charge",
    );
    refused_as_free(
        editor
            .charge(
                version,
                "Platform at zero",
                FeeTypeEnum::Rate,
                FeeStructure::Rate {},
                vec![rate(&currency, 0)],
            )
            .await,
        "a zero price is in a currency",
    );
    let credit = editor
        .charge(
            version,
            "Included credit",
            FeeTypeEnum::Credit,
            FeeStructure::Credit {},
            vec![PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: currency.clone(),
                pricing: Pricing::Credit {
                    unit_price: Decimal::ZERO,
                    quantity: 1,
                    credit_amount: Decimal::from(100),
                    expiry: None,
                    credit_unit_id: None,
                    rollover: None,
                    once: false,
                    pays_for: Vec::new(),
                },
                credit_unit: None,
            }],
        )
        .await;
    assert!(
        credit.is_err(),
        "included credit mints a wallet in a currency"
    );
    refused_as_free(
        editor
            .setup
            .store
            .set_plan_minimum(version, TENANT_ID, 1_000, MinimumScope::AllComponents)
            .await,
        "a minimum",
    );
    assert!(
        editor
            .setup
            .store
            .set_component_price(TENANT_ID, included.id, vec![], rate(&currency, 5))
            .await
            .is_err(),
        "a price on its product"
    );

    let add_on = editor
        .clients
        .add_ons
        .clone()
        .create_add_on(api::addons::v1::CreateAddOnRequest {
            name: "Extra seats".into(),
            product: Some(api::components::v1::ProductRef {
                r#ref: Some(api::components::v1::product_ref::Ref::NewProduct(
                    api::components::v1::NewProduct {
                        name: "Extra seats".into(),
                        fee_type: api::prices::v1::FeeType::Rate.into(),
                        fee_structure: Some(api::prices::v1::FeeStructure {
                            structure: Some(api::prices::v1::fee_structure::Structure::Rate(
                                api::prices::v1::fee_structure::RateStructure {},
                            )),
                        }),
                    },
                )),
            }),
            price: Some(api::components::v1::PriceEntry {
                entry: Some(api::components::v1::price_entry::Entry::NewPrice(
                    api::components::v1::PriceInput {
                        cadence: api::shared::v1::BillingPeriod::Monthly.into(),
                        currency: currency.clone(),
                        pricing: Some(api::components::v1::price_input::Pricing::RatePricing(
                            api::prices::v1::RatePricing {
                                rate: "9.99".into(),
                            },
                        )),
                        credit_unit: None,
                    },
                )),
            }),
            description: None,
            self_serviceable: true,
            max_instances_per_subscription: None,
            product_family_local_id: None,
            entitlements: vec![],
            prices: vec![],
            fee_structure: None,
        })
        .await
        .expect("an add-on")
        .into_inner()
        .add_on
        .expect("the add-on");
    refused_as_free(
        editor
            .setup
            .store
            .attach_add_on_to_plan_version(
                meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew {
                    plan_version_id: version,
                    add_on_id: common_domain::ids::AddOnId::from_proto(&add_on.id).unwrap(),
                    price_id: None,
                    self_serviceable: Some(true),
                    max_instances_per_subscription: None,
                    tenant_id: TENANT_ID,
                },
            )
            .await,
        "an add-on is always priced",
    );

    editor
        .setup
        .store
        .publish_plan_version(Actor::System, version, TENANT_ID)
        .await
        .expect("a free plan of products without a price is published");
}

#[tokio::test]
async fn a_free_plan_made_paid_is_priced_in_the_currency_asked() {
    let editor = editor().await;
    let store = &editor.setup.store;
    let (plan_id, version, _) = editor.free_draft("").await;
    editor
        .charge(
            version,
            "Workspace",
            FeeTypeEnum::Rate,
            FeeStructure::Rate {},
            vec![],
        )
        .await
        .expect("an included product");
    store
        .publish_plan_version(Actor::System, version, TENANT_ID)
        .await
        .expect("published");

    let tenant = store
        .find_tenant_by_id(TENANT_ID)
        .await
        .expect("the tenant")
        .tenant;
    let available: Vec<String> = tenant
        .available_currencies
        .iter()
        .flatten()
        .cloned()
        .collect();
    let currency = available
        .iter()
        .find(|c| !c.eq_ignore_ascii_case(&tenant.reporting_currency))
        .cloned()
        .unwrap_or_else(|| tenant.reporting_currency.clone());

    let unknown = store
        .make_plan_paid(Actor::System, plan_id, TENANT_ID, "ZZZ".into())
        .await;
    assert!(unknown.is_err(), "an unknown currency");
    if let Some(unavailable) = ["JPY", "CHF", "SEK", "AUD", "NOK"]
        .into_iter()
        .find(|c| !available.iter().any(|a| a.eq_ignore_ascii_case(c)))
    {
        let refused = store
            .make_plan_paid(Actor::System, plan_id, TENANT_ID, unavailable.into())
            .await;
        assert!(refused.is_err(), "a currency the tenant does not sell in");
    }

    let paid = store
        .make_plan_paid(Actor::System, plan_id, TENANT_ID, currency.to_lowercase())
        .await
        .expect("a free plan is made paid");
    assert_eq!(paid.plan.plan_type, PlanTypeEnum::Standard);
    let draft = paid
        .version
        .expect("a draft drafted from the published version");
    assert!(draft.is_draft_version);
    assert_ne!(draft.id, version);
    assert_eq!(draft.currency, currency);
    assert!(
        store
            .plan_version_bills_nothing(version, TENANT_ID)
            .await
            .expect("read"),
        "its published version, unpriced, still bills nothing"
    );

    let priced = editor
        .charge(
            draft.id,
            "Platform",
            FeeTypeEnum::Rate,
            FeeStructure::Rate {},
            vec![rate(&currency, 10)],
        )
        .await
        .expect("a paid plan takes prices");
    assert_eq!(priced.prices.len(), 1);
    assert!(
        !store
            .plan_version_bills_nothing(draft.id, TENANT_ID)
            .await
            .expect("read")
    );

    let again = store
        .make_plan_paid(Actor::System, plan_id, TENANT_ID, currency.clone())
        .await;
    assert!(again.is_err(), "a paid plan is made paid once");
}
