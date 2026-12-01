//! ADR 0011 §3.15: what a grant writes on a draft's credit charges (the cadence it grants on, every
//! currency the draft sells in), what it reads back, and an annual term granting credits monthly.
use crate::data::ids::{PLAN_VERSION_STARTER_ID, TENANT_ID, USER_ID};
use crate::meteroid_it;
use crate::meteroid_it::container::{MeteroidSetup, SeedLevel};
use common_domain::actor::Actor;
use common_domain::ids::{CreditUnitId, EntitlementEntityId, PlanVersionId, PriceComponentId};
use meteroid_domain::StoreResult;
use meteroid_domain::credit_grants::{Agreed, CreditGrantWrite, CreditPeriod};
use meteroid_domain::credit_units::CreditUnitNew;
use meteroid_domain::entitlement_policy::{AtLimit, FeaturePolicy, Resets};
use meteroid_domain::entitlements::{Feature, FeatureKind, FeatureNew, LimitCountedBy};
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::PlanOption;
use meteroid_domain::price_components::{CreditExpiry, PriceComponent, PriceEntry, PriceInput};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::subscription_components::{ComponentOverride, CreateSubscriptionComponents};
use meteroid_store::Store;
use meteroid_store::repositories::price_components::{
    PriceComponentInterface, PriceComponentInterfaceAuto,
};
use meteroid_store::repositories::{
    CreditUnitsInterface, EntitlementsInterface, PlanOptionInterface,
};
use meteroid_testkit::halyard::{Halyard, Tax, at, day, expiring, lines, money};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

const VERSION: PlanVersionId = PLAN_VERSION_STARTER_ID;

struct Env {
    setup: MeteroidSetup,
    unit: CreditUnitId,
}

fn version_owner() -> EntitlementEntityId {
    EntitlementEntityId::PlanVersion(VERSION)
}

fn invalid<T: std::fmt::Debug>(result: StoreResult<T>) -> String {
    match result.expect_err("refused").current_context() {
        StoreError::InvalidArgument(message) => message.clone(),
        other => panic!("expected an invalid argument, got {other:?}"),
    }
}

impl Env {
    async fn new() -> Self {
        crate::helpers::init::logging();
        let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
        let setup = meteroid_it::container::start_meteroid(database, SeedLevel::PLANS).await;
        let unit = setup
            .store
            .create_credit_unit(
                CreditUnitNew::new(
                    TENANT_ID,
                    "EMAILS",
                    "Email credit",
                    "Email credits",
                    None,
                    0,
                )
                .unwrap(),
            )
            .await
            .unwrap()
            .id;
        let env = Self { setup, unit };
        env.set_draft().await;
        env
    }

    fn store(&self) -> &Store {
        &self.setup.store
    }

    async fn set_draft(&self) {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query("UPDATE plan_version SET is_draft_version = true WHERE id = $1")
            .bind::<diesel::sql_types::Uuid, _>(*VERSION)
            .execute(&mut self.store().get_conn().await.unwrap())
            .await
            .expect("the version is a draft");
    }

    async fn feature(&self) -> Feature {
        self.store()
            .create_feature(
                Actor::System,
                FeatureNew {
                    group: None,
                    tenant_id: TENANT_ID,
                    product_id: None,
                    name: "Emails".into(),
                    code: "emails".into(),
                    description: None,
                    kind: FeatureKind::Limit(LimitCountedBy::Credits(self.unit)),
                    unit: Some("emails".into()),
                    level_type_id: None,
                    policy: Some(FeaturePolicy {
                        resets: Resets::Never,
                        at_limit: AtLimit::AllowAndBill,
                        ..FeaturePolicy::default()
                    }),
                    default: None,
                    custom_properties: serde_json::Value::Null,
                },
            )
            .await
            .expect("a limit counted from credits")
    }

    async fn set_credits(
        &self,
        feature: &Feature,
        period: CreditPeriod,
        amount: Option<Decimal>,
        cadence: Option<BillingPeriodEnum>,
    ) -> StoreResult<CreditGrantWrite> {
        self.store()
            .set_credit_grant_amount(
                &Actor::User { id: USER_ID },
                TENANT_ID,
                version_owner(),
                feature.id,
                period,
                amount,
                cadence,
            )
            .await
    }

    async fn components(&self) -> Vec<PriceComponent> {
        self.store()
            .list_price_components(VERSION, TENANT_ID)
            .await
            .expect("components")
    }

    async fn credit_charges(&self) -> Vec<PriceComponent> {
        self.components()
            .await
            .into_iter()
            .filter(|c| {
                c.fee_structure
                    .as_ref()
                    .is_some_and(FeeStructure::is_credit)
            })
            .collect()
    }

    /// The draft's fixed charges, each priced again in `options` in `currency` on `cadence`.
    async fn reprice_fixed(
        &self,
        options: Vec<common_domain::ids::PlanOptionId>,
        currency: &str,
        cadence: BillingPeriodEnum,
    ) {
        for component in self.components().await {
            let Some(price) = component.prices.first() else {
                continue;
            };
            self.store()
                .set_component_price(
                    TENANT_ID,
                    component.id,
                    options.clone(),
                    PriceInput {
                        cadence,
                        currency: currency.to_owned(),
                        pricing: price.pricing.clone(),
                        credit_unit: None,
                    },
                )
                .await
                .unwrap_or_else(|e| panic!("{} repriced: {e:?}", component.name));
        }
    }

    async fn annual_option(&self) -> (PlanOption, PlanOption) {
        let standard = self
            .store()
            .list_plan_options(TENANT_ID, VERSION)
            .await
            .expect("options")
            .into_iter()
            .next()
            .expect("the default option");
        let annual = self
            .store()
            .create_plan_option(
                TENANT_ID,
                VERSION,
                "Annual".to_owned(),
                Some("annual".to_owned()),
                None,
            )
            .await
            .expect("an annual option");
        self.reprice_fixed(vec![annual.id], "EUR", BillingPeriodEnum::Annual)
            .await;
        (standard, annual)
    }
}

fn credit_cells(component: &PriceComponent) -> Vec<(String, BillingPeriodEnum, Decimal)> {
    let mut cells: Vec<(String, BillingPeriodEnum, Decimal)> = component
        .prices
        .iter()
        .filter_map(|price| match &price.pricing {
            Pricing::Credit { credit_amount, .. } => Some((
                price.currency.clone(),
                price.cadence,
                credit_amount.normalize(),
            )),
            _ => None,
        })
        .collect();
    cells.sort_by(|a, b| (&a.0, a.1.as_months()).cmp(&(&b.0, b.1.as_months())));
    cells
}

/// Rules: ADR 0011 §3.15 (the cadence a grant's included charge is created on)
#[tokio::test]
async fn test_a_grant_on_an_annual_option_chooses_its_cadence() {
    let env = Env::new().await;
    let emails = env.feature().await;
    let (standard, annual) = env.annual_option().await;

    // No cadence: each option's own, the same credits on each.
    let write = env
        .set_credits(&emails, CreditPeriod::Cycle, Some(dec!(1000)), None)
        .await
        .expect("included credits on each option's cadence");
    assert_eq!(write.grant.amounts.per_cycle.amount(), Some(dec!(1000)));
    assert_eq!(write.grant.amounts.per_cycle.cadence, Some(Agreed::Varies));
    let charges = env.credit_charges().await;
    assert_eq!(charges.len(), 1);
    assert_eq!(
        credit_cells(&charges[0]),
        vec![
            ("EUR".to_owned(), BillingPeriodEnum::Monthly, dec!(1000)),
            ("EUR".to_owned(), BillingPeriodEnum::Annual, dec!(1000)),
        ]
    );

    // An existing charge keeps its cadence: the grant never changes it.
    assert!(
        invalid(
            env.set_credits(
                &emails,
                CreditPeriod::Cycle,
                Some(dec!(1000)),
                Some(BillingPeriodEnum::Monthly)
            )
            .await
        )
        .contains("another cadence")
    );
    env.set_credits(&emails, CreditPeriod::Cycle, None, None)
        .await
        .expect("the included charge removed");
    assert!(env.credit_charges().await.is_empty());

    // Monthly on both options: one monthly price, in the annual option too.
    let monthly = env
        .set_credits(
            &emails,
            CreditPeriod::Cycle,
            Some(dec!(1000)),
            Some(BillingPeriodEnum::Monthly),
        )
        .await
        .expect("monthly included credits");
    let amount = &monthly.grant.amounts.per_cycle;
    assert_eq!(amount.amount(), Some(dec!(1000)));
    assert_eq!(
        amount.cadence,
        Some(Agreed::One(BillingPeriodEnum::Monthly))
    );
    assert_eq!(
        amount.expiry,
        Some(Agreed::One(Some(CreditExpiry::BillingPeriod)))
    );
    let charges = env.credit_charges().await;
    assert_eq!(
        credit_cells(&charges[0]),
        vec![("EUR".to_owned(), BillingPeriodEnum::Monthly, dec!(1000))]
    );
    let mut linked: Vec<_> = charges[0]
        .option_prices
        .iter()
        .map(|link| link.option_id)
        .collect();
    linked.sort_by_key(|id| id.to_string());
    let mut both = vec![standard.id, annual.id];
    both.sort_by_key(|id| id.to_string());
    assert_eq!(linked, both, "the annual option grants monthly too");

    // Its own cadence again: edited.
    let edited = env
        .set_credits(
            &emails,
            CreditPeriod::Cycle,
            Some(dec!(1200)),
            Some(BillingPeriodEnum::Monthly),
        )
        .await
        .expect("an edit on the same cadence");
    assert_eq!(edited.grant.amounts.per_cycle.amount(), Some(dec!(1200)));

    // Credits granted once have no cadence.
    assert!(
        invalid(
            env.set_credits(
                &emails,
                CreditPeriod::Once,
                Some(dec!(50)),
                Some(BillingPeriodEnum::Monthly)
            )
            .await
        )
        .contains("no cadence")
    );
}

/// Rules: ADR 0011 §3.15 (a pack's cadence is pricing's)
#[tokio::test]
async fn test_a_grant_never_changes_a_credit_packs_cadence() {
    let env = Env::new().await;
    let emails = env.feature().await;
    env.store()
        .create_charge_from_ref(
            "Email pack".to_owned(),
            meteroid_domain::price_components::ProductRef::New {
                name: "Email pack".to_owned(),
                fee_type: meteroid_domain::enums::FeeTypeEnum::Credit,
                fee_structure: FeeStructure::Credit {},
            },
            Some(FeeStructure::Credit {}),
            vec![PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_owned(),
                pricing: Pricing::Credit {
                    unit_price: dec!(10),
                    quantity: 1,
                    credit_amount: dec!(500),
                    expiry: Some(CreditExpiry::BillingPeriod),
                    credit_unit_id: Some(env.unit),
                    rollover: None,
                    once: false,
                    pays_for: Vec::new(),
                },
                credit_unit: None,
            })],
            VERSION,
            TENANT_ID,
        )
        .await
        .expect("a monthly pack");
    assert!(
        invalid(
            env.set_credits(
                &emails,
                CreditPeriod::Cycle,
                Some(dec!(600)),
                Some(BillingPeriodEnum::Annual)
            )
            .await
        )
        .contains("credit pack's cadence")
    );
    let kept = env
        .set_credits(
            &emails,
            CreditPeriod::Cycle,
            Some(dec!(600)),
            Some(BillingPeriodEnum::Monthly),
        )
        .await
        .expect("the pack's credit, on its own cadence");
    assert_eq!(kept.grant.amounts.per_cycle.amount(), Some(dec!(600)));
    assert!(kept.grant.amounts.per_cycle.paid);
}

/// Rules: ADR 0011 §3.15 (an included charge in every currency the draft sells in)
#[tokio::test]
async fn test_a_grant_on_a_multi_currency_draft_prices_every_currency() {
    let env = Env::new().await;
    let emails = env.feature().await;
    env.reprice_fixed(vec![], "USD", BillingPeriodEnum::Monthly)
        .await;

    let write = env
        .set_credits(&emails, CreditPeriod::Cycle, Some(dec!(1000)), None)
        .await
        .expect("included credits in each currency");
    let amount = &write.grant.amounts.per_cycle;
    assert_eq!(amount.amount(), Some(dec!(1000)));
    assert!(amount.editable());
    assert_eq!(
        amount.cadence,
        Some(Agreed::One(BillingPeriodEnum::Monthly))
    );
    let charges = env.credit_charges().await;
    assert_eq!(charges.len(), 1);
    assert_eq!(
        credit_cells(&charges[0]),
        vec![
            ("EUR".to_owned(), BillingPeriodEnum::Monthly, dec!(1000)),
            ("USD".to_owned(), BillingPeriodEnum::Monthly, dec!(1000)),
        ]
    );

    // Edited once, in every currency.
    env.set_credits(&emails, CreditPeriod::Cycle, Some(dec!(1500)), None)
        .await
        .expect("an edit");
    assert_eq!(
        credit_cells(&env.credit_charges().await[0]),
        vec![
            ("EUR".to_owned(), BillingPeriodEnum::Monthly, dec!(1500)),
            ("USD".to_owned(), BillingPeriodEnum::Monthly, dec!(1500)),
        ]
    );

    // Several owners read at once read as each alone.
    let alone = env
        .store()
        .credit_grants_of_owner(TENANT_ID, version_owner())
        .await
        .expect("the version's grants");
    let together = env
        .store()
        .credit_grants_of_owners(
            TENANT_ID,
            &[
                version_owner(),
                version_owner(),
                EntitlementEntityId::Customer(crate::data::ids::CUST_UBER_ID),
            ],
        )
        .await
        .expect("the owners' grants");
    assert_eq!(together.len(), 1, "a customer grants nothing from charges");
    assert_eq!(together.get(&version_owner()), Some(&alone));
}

async fn studio_fee(h: &Halyard) -> PriceComponentId {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::price_component::dsl as c;
    c::price_component
        .filter(c::plan_version_id.eq(h.studio))
        .filter(c::name.eq("Studio plan"))
        .select(c::id)
        .first::<PriceComponentId>(&mut h.env.conn().await)
        .await
        .expect("Studio's fee")
}

/// R-209: monthly included credit on an annual term (ADR 0011 §3.15).
#[tokio::test]
async fn test_an_annual_fee_beside_monthly_included_credit_grants_it_every_month() {
    let h = Halyard::new().await;
    let customer = h.customer("Annual", Tax::Untaxed).await;
    let mut request = h.request(customer, h.studio, day(8, 1));
    request.price_components = Some(CreateSubscriptionComponents {
        parameterized_components: vec![],
        overridden_components: vec![ComponentOverride {
            component_id: studio_fee(&h).await,
            name: "Studio plan".to_owned(),
            price_entry: PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Annual,
                currency: "USD".to_owned(),
                pricing: Pricing::Rate { rate: dec!(490) },
                credit_unit: None,
            }),
        }],
        extra_components: vec![],
        remove_components: vec![],
    });
    let (sub, first) = h.start(request).await;
    let first = first.expect("the first invoice");
    assert_eq!(
        money(&first).0,
        49_000,
        "the year's fee: {:?}",
        lines(&first)
    );
    h.pay(first.id, at(8, 1)).await;
    let grants = h.grants(customer).await;
    expiring(&grants, "INCLUDED_CREDIT", at(9, 1));

    // Each month bills the included credit alone, and grants it until the month's end.
    for (renewed_on, expires_on) in [(at(9, 1), at(10, 1)), (at(10, 1), at(11, 1))] {
        let renewal = h.renew(sub, renewed_on).await.expect("a monthly invoice");
        assert_eq!(
            money(&renewal).0,
            0,
            "no fee this month: {:?}",
            lines(&renewal)
        );
        let grants = h.grants(customer).await;
        let monthly = expiring(&grants, "INCLUDED_CREDIT", expires_on);
        assert_eq!(monthly.subscription_id, Some(sub));
    }
}
