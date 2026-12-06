//! ADR 0011 §3.15 (reading, editions): a limit counted from a credit balance reads what the
//! subscription deciding it can spend, and core, reading the ledger, never refuses on it.
use crate::data::ids::{
    CUST_UBER_ID, PLAN_VERSION_1_LEETCODE_ID, PRODUCT_BANDWIDTH_ID, TENANT_ID, USER_ID,
};
use crate::meteroid_it;
use crate::meteroid_it::container::{MeteroidSetup, SeedLevel};
use common_domain::actor::Actor;
use common_domain::ids::{AliasOr, EntitlementEntityId, ProductId, SubscriptionId};
use meteroid_domain::credit::{CreditApplication, GrantClassification, GrantScope};
use meteroid_domain::credit_units::CreditUnitNew;
use meteroid_domain::entitlement_checks::{CheckRequest, CheckResponse, SnapshotRead, UsageSource};
use meteroid_domain::entitlement_fold::GrantValue;
use meteroid_domain::entitlement_policy::AtLimit;
use meteroid_domain::entitlements::{
    EntitlementNew, EntitlementSpec, Feature, FeatureKind, FeatureNew, LimitCountedBy,
};
use meteroid_domain::resources::ResourceInput;
use meteroid_domain::{CreateSubscription, SubscriptionActivationCondition, SubscriptionNew};
use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
use meteroid_store::repositories::credit::customer_credit::DEFAULT_PRIORITY;
use meteroid_store::repositories::credit::customer_credit_wallets::FundCustomerCreditWallet;
use meteroid_store::repositories::{CreditUnitsInterface, EntitlementsInterface};
use rust_decimal::Decimal;

const UNIT: &str = "EMAILS";

struct Env {
    setup: MeteroidSetup,
    unit: common_domain::ids::CreditUnitId,
}

impl Env {
    async fn new() -> Self {
        crate::helpers::init::logging();
        let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
        let setup = meteroid_it::container::start_meteroid(database, SeedLevel::PLANS).await;
        let unit = setup
            .store
            .create_credit_unit(
                CreditUnitNew::new(TENANT_ID, UNIT, "Email credit", "Email credits", None, 0)
                    .unwrap(),
            )
            .await
            .unwrap()
            .id;
        Self { setup, unit }
    }

    /// A credit limit of `product`, switched on by no tier of its own.
    async fn feature(&self, code: &str, product: Option<ProductId>) -> Feature {
        self.setup
            .store
            .create_feature(
                Actor::System,
                FeatureNew {
                    group: None,
                    tenant_id: TENANT_ID,
                    product_id: product,
                    name: code.into(),
                    code: code.into(),
                    description: None,
                    kind: FeatureKind::Limit(LimitCountedBy::Credits(self.unit)),
                    unit: None,
                    level_type_id: None,
                    policy: None,
                    default: None,
                    custom_properties: serde_json::Value::Null,
                },
            )
            .await
            .expect("a credit limit")
    }

    /// A subscription of the customer whose own rows switch `features` on.
    async fn subscription(&self, features: &[&Feature]) -> SubscriptionId {
        let today = chrono::Utc::now().date_naive();
        self.setup
            .services
            .insert_subscription(
                Actor::System,
                CreateSubscription {
                    currency: None,
                    portal: None,
                    option: None,
                    subscription: SubscriptionNew {
                        customer_id: CUST_UBER_ID,
                        plan_version_id: PLAN_VERSION_1_LEETCODE_ID,
                        net_terms: None,
                        invoice_memo: None,
                        start_date: today,
                        end_date: None,
                        billing_start_date: Some(today),
                        activation_condition: SubscriptionActivationCondition::OnStart,
                        trial: meteroid_domain::trials::TrialRequest::Plan,
                        offer: Default::default(),
                        billing_day_anchor: None,
                        payment_methods_config: None,
                        auto_advance_invoices: true,
                        charge_automatically: false,
                        purchase_order: None,
                        backdate_invoices: false,
                        skip_checkout_session: true,
                        skip_past_invoices: false,
                        resource_id: None,
                        custom_properties: serde_json::Value::Null,
                        external_id: None,
                    },
                    price_components: None,
                    add_ons: None,
                    coupons: None,
                    entitlements: features
                        .iter()
                        .map(|feature| EntitlementSpec::new(feature.id, GrantValue::Boolean(true)))
                        .collect(),
                    minimum_override: None,
                    drop_minimum: false,
                    phases: None,
                    term: Default::default(),
                },
                TENANT_ID,
            )
            .await
            .expect("a subscription")
            .id
    }

    /// Credits of the unit for `subscription_id`'s usage (none: any subscription's).
    async fn grant(&self, amount: i64, subscription_id: Option<SubscriptionId>) {
        let store = &self.setup.store;
        let wallet = store
            .create_customer_credit_wallet(TENANT_ID, CUST_UBER_ID, UNIT)
            .await
            .expect("the unit wallet");
        store
            .fund_scoped_customer_credit_wallet(
                FundCustomerCreditWallet {
                    tenant_id: TENANT_ID,
                    customer_id: CUST_UBER_ID,
                    wallet_id: wallet.id,
                    amount_minor: amount,
                    classification: GrantClassification::Promotional,
                    priority: DEFAULT_PRIORITY,
                    expires_at: None,
                    idempotency_key: uuid::Uuid::now_v7(),
                    reason: "Integration-test credit".to_owned(),
                    reference: None,
                    actor_id: None,
                    cost: None,
                },
                GrantScope {
                    subscription_id,
                    application: CreditApplication::Invoice,
                    product_ids: vec![],
                },
            )
            .await
            .expect("credit granted");
    }

    async fn check(&self, feature: &Feature, requested: i64) -> CheckResponse {
        self.setup
            .store
            .check_entitlement(
                TENANT_ID,
                CUST_UBER_ID,
                AliasOr::Alias(feature.code.clone()),
                CheckRequest {
                    requested: Some(Decimal::from(requested)),
                    explain: true,
                    ..CheckRequest::default()
                },
            )
            .await
            .expect("a check")
    }
}

/// Rules: ADR 0011 §3.15 (reading)
#[tokio::test]
async fn test_a_credit_limit_reads_what_its_deciding_subscription_can_spend() {
    let env = Env::new().await;
    let mail = env.feature("mail", Some(PRODUCT_BANDWIDTH_ID)).await;
    let texts = env.feature("texts", Some(PRODUCT_BANDWIDTH_ID)).await;
    let global = env.feature("global", None).await;
    let account = env.feature("account", Some(PRODUCT_BANDWIDTH_ID)).await;
    let a = env.subscription(&[&mail, &global]).await;
    let b = env.subscription(&[&texts]).await;
    env.setup
        .store
        .create_entitlement(
            &Actor::User { id: USER_ID },
            EntitlementNew {
                tenant_id: TENANT_ID,
                entity: EntitlementEntityId::Customer(CUST_UBER_ID),
                resource_id: None,
                spec: EntitlementSpec::new(account.id, GrantValue::Boolean(true)),
            },
        )
        .await
        .expect("switched on for the customer");

    env.grant(1_000, Some(a)).await;
    env.grant(700, Some(b)).await;
    env.grant(50, None).await;

    // Its subscription's credit and credit of none; credit in a unit is never restricted to products.
    for (feature, deciding, remaining) in [
        (&mail, Some(a), 1_050),
        (&texts, Some(b), 750),
        (&global, Some(a), 1_050),
        (&account, None, 50),
    ] {
        let checked = env.check(feature, 1).await;
        let level = &checked.levels[0];
        assert_eq!(level.deciding_subscription, deciding, "{}", feature.code);
        assert_eq!(
            level.remaining,
            Some(Decimal::from(remaining)),
            "{}: {checked:?}",
            feature.code
        );
        let read = level
            .explain
            .as_ref()
            .and_then(|explain| explain.credit_balance)
            .expect("the balance read");
        assert_eq!(read.balance, Decimal::from(remaining), "{}", feature.code);
    }

    // The snapshot reads each spender's balance once, the same figures.
    let SnapshotRead::Modified(snapshot) = env
        .setup
        .store
        .entitlement_snapshot(TENANT_ID, CUST_UBER_ID, &ResourceInput::default(), None)
        .await
        .expect("a snapshot")
    else {
        panic!("a snapshot");
    };
    let remaining = |feature: &Feature| {
        snapshot
            .features
            .iter()
            .find(|f| f.feature.id == feature.id)
            .and_then(|f| f.levels.first())
            .and_then(|level| level.remaining)
    };
    assert_eq!(remaining(&mail), Some(Decimal::from(1_050)));
    assert_eq!(remaining(&texts), Some(Decimal::from(750)));
    assert_eq!(remaining(&account), Some(Decimal::from(50)));

    let portal = env
        .setup
        .services
        .portal_credit_limits(TENANT_ID, CUST_UBER_ID)
        .await
        .expect("the portal's credit limits");
    let left = |feature: &Feature| {
        portal
            .iter()
            .find(|limit| limit.feature_id == feature.id)
            .map(|limit| limit.remaining)
    };
    assert_eq!(left(&mail), Some(Decimal::from(1_050)));
    assert_eq!(left(&texts), Some(Decimal::from(750)));
}

/// Rules: ADR 0011 §3.15 (editions): core reads the ledger and never refuses on it
#[tokio::test]
async fn test_without_the_usage_controls_a_credit_limit_allows_overage() {
    let env = Env::new().await;
    let mail = env.feature("mail", None).await;
    assert_eq!(mail.policy_or_default().at_limit, AtLimit::AllowAndBill);
    env.subscription(&[&mail]).await;
    env.grant(100, None).await;

    let within = env.check(&mail, 100).await;
    assert!(within.allowed, "{within:?}");
    assert!(!within.levels[0].in_overage);
    assert_eq!(within.usage_source, UsageSource::Read);

    let past = env.check(&mail, 101).await;
    assert!(past.allowed, "{past:?}");
    assert_eq!(past.reason, None);
    assert!(past.levels[0].in_overage, "{past:?}");
    assert_eq!(past.levels[0].remaining, Some(Decimal::from(100)));
    let read = past.levels[0]
        .explain
        .as_ref()
        .and_then(|explain| explain.credit_balance)
        .expect("the balance read");
    assert!(!read.live, "the balance as invoiced");

    let portal = env
        .setup
        .services
        .portal_credit_limits(TENANT_ID, CUST_UBER_ID)
        .await
        .expect("the portal's credit limits");
    assert!(
        portal[0].billed_past_zero && !portal[0].exhausted,
        "{portal:?}"
    );
}
