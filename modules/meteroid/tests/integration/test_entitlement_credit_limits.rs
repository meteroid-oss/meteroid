//! ADR 0011 §3.15: limits counted from a credit balance, against the store (core reads the
//! ledger), the gRPC gate and REST v2.
use crate::data::ids::{
    CUST_UBER_ID, METRIC_BANDWIDTH, PLAN_LEETCODE_ID, PLAN_STARTER_ID, PLAN_VERSION_STARTER_ID,
    PRODUCT_FAMILY_ID, TENANT_ID, USER_ID,
};
use crate::helpers::rest_v2::{fixture, refused};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::{MeteroidSetup, SeedLevel};
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, AliasOr, BaseId, CreditUnitId, EntitlementEntityId, PlanVersionId, ResourceId,
};
use diesel_models::query::credit_rules::PlanVersionCreditRuleRow;
use meteroid::module::Modules;
use meteroid_app::features::CREDIT_LIMITS_NOT_IN_PLAN;
use meteroid_domain::StoreResult;
use meteroid_domain::add_ons::AddOn;
use meteroid_domain::credit_exhausted::{CreditExhaustedRule, RuleSetter};
use meteroid_domain::credit_grants::{
    CreditAmount, CreditGrant, CreditGrantWrite, CreditPeriod, GrantedAmount, NotEditable,
};
use meteroid_domain::credit_units::{CreditUnitNew, CreditUnitPatch, PriceCreditUnit};
use meteroid_domain::entitlement_checks::{
    CheckReason, CheckRequest, CheckResponse, ReasonType, SnapshotRead, UsageSource,
};
use meteroid_domain::entitlement_fold::{Effect, EvalLevel, GrantValue, LimitValue, RowLevel};
use meteroid_domain::entitlement_policy::{AtLimit, FeaturePolicy, Resets};
use meteroid_domain::entitlements::{
    Entitlement, EntitlementNew, EntitlementSpec, Feature, FeatureKind, FeatureNew, LimitCountedBy,
};
use meteroid_domain::enums::{BillingPeriodEnum, FeatureStatusEnum, FeeTypeEnum};
use meteroid_domain::errors::{EntitlementRefusal, StoreError};
use meteroid_domain::price_components::{
    CreditExpiry, PriceComponent, PriceEntry, PriceInput, ProductRef, UsagePricingModel,
};
use meteroid_domain::prices::{FeeStructure, Pricing, UsageModel};
use meteroid_domain::resources::ResourceInput;
use meteroid_grpc::meteroid::api::entitlements::v1 as grpc;
use meteroid_store::Store;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::price_components::{
    PriceComponentInterface, PriceComponentInterfaceAuto,
};
use meteroid_store::repositories::resources::ResourceTypeNew;
use meteroid_store::repositories::{
    CreditUnitsInterface, EntitlementsInterface, ResourcesInterface,
};
use reqwest::StatusCode;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tonic::Code;

const UNIT: &str = "EMAILS";
const PLURAL: &str = "Email credits";

struct Env {
    setup: MeteroidSetup,
    unit: CreditUnitId,
}

fn invalid<T: std::fmt::Debug>(result: StoreResult<T>) -> String {
    match result.expect_err("refused").current_context() {
        StoreError::InvalidArgument(message) => message.clone(),
        other => panic!("expected a 400, got {other:?}"),
    }
}

impl Env {
    /// Deny access on a credit limit needs the usage controls: the edition claims them, the
    /// balance read stays core's (OSS reads: `test_entitlement_credit_balance`).
    async fn new() -> Self {
        crate::helpers::init::logging();
        let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
        let modules = meteroid_testkit::editions::core_test_modules_claiming_credit_controls();
        let instance = modules.edition.instance();
        let setup = meteroid_it::container::start_meteroid_with_modules(
            database,
            SeedLevel::PLANS,
            instance,
            modules,
        )
        .await;
        let unit = setup
            .store
            .create_credit_unit(
                CreditUnitNew::new(TENANT_ID, UNIT, "Email credit", PLURAL, None, 0).unwrap(),
            )
            .await
            .unwrap()
            .id;
        Self { setup, unit }
    }

    fn store(&self) -> &Store {
        &self.setup.store
    }

    async fn feature(
        &self,
        code: &str,
        level_type_id: Option<common_domain::ids::ResourceTypeId>,
        policy: Option<FeaturePolicy>,
        default: Option<GrantValue>,
    ) -> StoreResult<Feature> {
        self.store()
            .create_feature(
                Actor::System,
                FeatureNew {
                    group: None,
                    tenant_id: TENANT_ID,
                    product_id: None,
                    name: code.into(),
                    code: code.into(),
                    description: None,
                    kind: FeatureKind::Limit(LimitCountedBy::Credits(self.unit)),
                    unit: Some("emails".into()),
                    level_type_id,
                    policy,
                    default,
                    custom_properties: serde_json::Value::Null,
                },
            )
            .await
    }

    async fn fund(&self, amount: i64) {
        crate::helpers::credit::fund(self.store(), TENANT_ID, CUST_UBER_ID, Some(UNIT), amount)
            .await;
    }

    async fn check(
        &self,
        feature: &Feature,
        requested: i64,
        resources: &[(&str, &str)],
    ) -> CheckResponse {
        self.store()
            .check_entitlement(
                TENANT_ID,
                CUST_UBER_ID,
                AliasOr::Alias(feature.code.clone()),
                CheckRequest {
                    requested: Some(Decimal::from(requested)),
                    resources: resources
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                    explain: true,
                    ..CheckRequest::default()
                },
            )
            .await
            .unwrap()
    }

    async fn customer_row(
        &self,
        spec: EntitlementSpec,
        resource_id: Option<ResourceId>,
    ) -> StoreResult<Entitlement> {
        self.store()
            .create_entitlement(
                &Actor::User { id: USER_ID },
                EntitlementNew {
                    tenant_id: TENANT_ID,
                    entity: EntitlementEntityId::Customer(CUST_UBER_ID),
                    resource_id,
                    spec,
                },
            )
            .await
    }

    async fn snapshot(&self, if_none_match: Option<&str>) -> SnapshotRead {
        self.store()
            .entitlement_snapshot(
                TENANT_ID,
                CUST_UBER_ID,
                &ResourceInput::default(),
                if_none_match,
            )
            .await
            .unwrap()
    }
}

/// Rules: ADR 0011 §3.15 (reading, check, snapshot)
#[tokio::test]
async fn test_a_credit_limit_answers_from_the_wallet_balance() {
    let env = Env::new().await;
    let emails = env
        .feature("emails", None, None, Some(GrantValue::Boolean(true)))
        .await
        .unwrap();
    assert_eq!(
        emails.policy_or_default(),
        FeaturePolicy {
            resets: Resets::Never,
            at_limit: AtLimit::DenyNew,
            ..FeaturePolicy::default()
        }
    );

    // No wallet in the unit reads 0.
    let empty = env.check(&emails, 1, &[]).await;
    assert!(!empty.allowed);
    assert_eq!(empty.reason, Some(CheckReason::CreditExhausted));
    assert_eq!(empty.reason_type, Some(ReasonType::Denied));
    assert_eq!(empty.retry_after, None);
    assert!(empty.near_limit);
    assert_eq!(empty.levels[0].remaining, Some(Decimal::ZERO));
    let read = empty.levels[0]
        .explain
        .as_ref()
        .and_then(|e| e.credit_balance)
        .expect("the balance read");
    assert_eq!((read.wallet_id, read.balance), (None, Decimal::ZERO));

    env.fund(600).await;
    let within = env.check(&emails, 600, &[]).await;
    assert!(within.allowed, "{within:?}");
    assert_eq!(within.usage_source, UsageSource::Read);
    assert_eq!(within.value, Some(GrantValue::Boolean(true)));
    let level = &within.levels[0];
    assert_eq!(level.level, EvalLevel::Customer);
    assert_eq!(
        (
            level.remaining,
            level.used,
            level.limit,
            level.window.clone()
        ),
        (Some(Decimal::from(600)), None, None, None)
    );
    assert!(!level.near_limit);
    let read = level
        .explain
        .as_ref()
        .and_then(|e| e.credit_balance)
        .expect("the balance read");
    assert!(read.wallet_id.is_some());
    assert_eq!(read.balance, Decimal::from(600));
    assert!(!read.live, "core reads the ledger");

    let past = env.check(&emails, 601, &[]).await;
    assert!(!past.allowed);
    assert_eq!(past.reason, Some(CheckReason::CreditExhausted));
    assert_eq!(past.levels[0].denial, Some(CheckReason::CreditExhausted));
    assert_eq!(past.levels[0].remaining, Some(Decimal::from(600)));

    // The answer follows the balance: a top-up allows at once.
    env.fund(10).await;
    assert!(env.check(&emails, 601, &[]).await.allowed);

    // The snapshot carries the balance as usage: outside the etag.
    let SnapshotRead::Modified(before) = env.snapshot(None).await else {
        panic!("a snapshot");
    };
    let feature = before
        .features
        .iter()
        .find(|f| f.feature.id == emails.id)
        .expect("the feature in the snapshot");
    assert_eq!(feature.value, Some(GrantValue::Boolean(true)));
    assert_eq!(feature.levels.len(), 1);
    assert_eq!(feature.levels[0].remaining, Some(Decimal::from(610)));
    assert_eq!(feature.levels[0].used, None);
    env.fund(5).await;
    assert!(matches!(
        env.snapshot(Some(&before.etag)).await,
        SnapshotRead::NotModified { .. }
    ));

    // Switched off for the customer: not entitled, whatever the balance.
    env.customer_row(
        EntitlementSpec {
            effect: Some(Effect::Set),
            ..EntitlementSpec::new(emails.id, GrantValue::Boolean(false))
        },
        None,
    )
    .await
    .unwrap();
    let off = env.check(&emails, 1, &[]).await;
    assert!(!off.allowed);
    assert_eq!(off.reason, Some(CheckReason::NotEntitled));
    assert_eq!(off.levels[0].remaining, None);
}

/// Rules: ADR 0011 §3.15 (model, customer-wide)
#[tokio::test]
async fn test_a_credit_limit_takes_on_or_off_for_the_whole_customer() {
    let env = Env::new().await;
    let site = env
        .store()
        .create_resource_type(ResourceTypeNew {
            tenant_id: TENANT_ID,
            code: "site".into(),
            name: "Site".into(),
            plural_name: "Sites".into(),
            parent_type_id: None,
            keys: vec!["site_id".into()],
            attributes: BTreeMap::new(),
        })
        .await
        .unwrap();

    let amount = GrantValue::Limit(LimitValue::Amount(Decimal::from(100)));
    assert!(
        invalid(
            env.feature("amount", None, None, Some(amount.clone()))
                .await
        )
        .contains("on or off")
    );
    assert!(
        invalid(env.feature("per_site", Some(site.id), None, None).await)
            .contains("whole customer")
    );
    let thresholds = FeaturePolicy {
        resets: Resets::Never,
        at_limit: AtLimit::DenyNew,
        thresholds: vec![80],
        ..FeaturePolicy::default()
    };
    assert!(
        invalid(
            env.feature("alerts", None, Some(thresholds.clone()), None)
                .await
        )
        .contains("low-balance")
    );
    let billed = FeaturePolicy {
        at_limit: AtLimit::AllowAndBill,
        ..thresholds.clone()
    };
    assert!(
        invalid(env.feature("billed", None, Some(billed), None).await).contains("from credits")
    );

    let emails = env
        .feature("emails", None, None, Some(GrantValue::Boolean(true)))
        .await
        .unwrap();
    let on = || EntitlementSpec::new(emails.id, GrantValue::Boolean(true));
    for value in [amount, GrantValue::Limit(LimitValue::Unlimited)] {
        let spec = EntitlementSpec::new(emails.id, value);
        assert!(invalid(env.customer_row(spec, None).await).contains("on or off"));
    }
    let per_site = EntitlementSpec {
        level: RowLevel::Type(site.id),
        ..on()
    };
    assert!(invalid(env.customer_row(per_site, None).await).contains("whole customer"));
    let overriding = EntitlementSpec {
        effect: Some(Effect::Set),
        policy_override: Some(FeaturePolicy {
            thresholds: vec![],
            ..thresholds
        }),
        ..on()
    };
    assert!(invalid(env.customer_row(overriding, None).await).contains("no policy override"));

    // A check naming a site answers the customer level: every site draws on one balance.
    env.fund(50).await;
    let answer = env.check(&emails, 1, &[("site_id", "s1")]).await;
    assert!(answer.allowed, "{answer:?}");
    assert_eq!(answer.levels.len(), 1);
    assert_eq!(answer.levels[0].level, EvalLevel::Customer);
    assert_eq!(answer.levels[0].remaining, Some(Decimal::from(50)));

    // A unit is archived once no live feature counts from it, then takes no new limit.
    env.store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Archived,
        )
        .await
        .unwrap();
    env.store()
        .update_credit_unit(
            CreditUnitPatch::new(TENANT_ID, env.unit, None, None, None, Some(true)).unwrap(),
        )
        .await
        .unwrap();
    assert!(invalid(env.feature("later", None, None, None).await).contains("archived"));
}

/// Rules: ADR 0011 §3.15 (editions): no credit units, no limit counted from them
#[tokio::test]
async fn test_a_credit_limit_needs_credit_units() {
    crate::helpers::init::logging();
    let modules = Modules::core();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::MINIMAL,
        instance,
        modules,
    )
    .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let request = |code: &str, counted_by: grpc::LimitCountedBy, unit: Option<String>| {
        grpc::CreateFeatureRequest {
            name: code.into(),
            code: code.into(),
            kind: grpc::FeatureKind::Limit.into(),
            limit: Some(grpc::FeatureLimitSpec {
                counted_by: counted_by.into(),
                metric_id: None,
                credit_unit_id: unit,
            }),
            ..Default::default()
        }
    };
    let refusal = clients
        .entitlements
        .clone()
        .create_feature(request(
            "emails",
            grpc::LimitCountedBy::Credits,
            Some(CreditUnitId::new().as_proto()),
        ))
        .await
        .expect_err("refused without credit units");
    assert_eq!(refusal.code(), Code::PermissionDenied);
    assert_eq!(refusal.message(), CREDIT_LIMITS_NOT_IN_PLAN);

    clients
        .entitlements
        .clone()
        .create_feature(request("projects", grpc::LimitCountedBy::App, None))
        .await
        .expect("a limit counted by the app needs no credit units");

    // REST: refused before the unit is looked up, which no unit would find; v1 says why.
    let api_key = clients
        .api_tokens
        .clone()
        .create_api_token(
            meteroid_grpc::meteroid::api::apitokens::v1::CreateApiTokenRequest {
                name: "credit-limits".to_owned(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .into_inner()
        .api_key;
    let f = crate::helpers::rest_v2::Fixture {
        setup,
        client: http_client_tracing::client(),
        api_key,
    };
    let v1 = f
        .post(
            "/api/v1/features",
            json!({"name": "Emails", "code": "emails", "kind": "LIMIT",
                   "limit": {"counted_by": "CREDITS",
                             "credit_unit_id": CreditUnitId::new().as_proto()}}),
        )
        .await;
    assert_eq!(v1.status, StatusCode::FORBIDDEN, "{:#}", v1.body);
    assert_eq!(
        v1.body["message"], CREDIT_LIMITS_NOT_IN_PLAN,
        "{:#}",
        v1.body
    );
    let v2 = f
        .post(
            "/api/v2/features",
            json!({"code": "emails", "name": "Emails",
                   "type": {"type": "limit", "counted_by": "credits", "credit_unit": "NOPE_UNIT"}}),
        )
        .await;
    assert_eq!(v2.status, StatusCode::FORBIDDEN, "{:#}", v2.body);
    assert_eq!(v2.body["code"], "feature_not_available", "{:#}", v2.body);
    assert_eq!(
        v2.body["detail"], CREDIT_LIMITS_NOT_IN_PLAN,
        "{:#}",
        v2.body
    );
}

/// Rules: ADR-0013 §23 (a limit counted from credits)
#[tokio::test]
async fn test_rest_v2_a_credit_limit() {
    let f = fixture().await;
    let unit = f
        .post(
            "/api/v2/credit-units",
            json!({"code": UNIT, "name": "Email credit", "plural_name": "Email credits",
                   "precision": 0}),
        )
        .await;
    assert_eq!(unit.status, StatusCode::CREATED, "{:#}", unit.body);

    let credits = |extra: serde_json::Value| {
        let mut feature = json!({"code": "emails", "name": "Emails",
                                 "type": {"type": "limit", "counted_by": "credits"}});
        for (key, value) in extra.as_object().unwrap() {
            if key == "type" {
                for (k, v) in value.as_object().unwrap() {
                    feature["type"][k] = v.clone();
                }
            } else {
                feature[key] = value.clone();
            }
        }
        feature
    };
    let refusals = [
        (credits(json!({})), "/type/credit_unit", "required"),
        (
            credits(json!({"type": {"credit_unit": "NOPE_UNIT"}})),
            "/type/credit_unit",
            "not_found",
        ),
        (
            credits(json!({"type": {"credit_unit": UNIT, "metric": "bandwidth"}})),
            "/type/metric",
            "invalid",
        ),
        (
            credits(json!({"type": {"credit_unit": UNIT}, "applies_per": "site"})),
            "/applies_per",
            "invalid",
        ),
        (
            credits(json!({"type": {"credit_unit": UNIT,
                                    "policy": {"resets": {"type": "never"},
                                               "at_limit": "allow_and_bill",
                                               "threshold_percents": ["80"]}}})),
            "/type/policy",
            "invalid",
        ),
        (
            credits(json!({"type": {"credit_unit": UNIT},
                           "defaults": [{"feature": "emails",
                                         "value": {"type": "limit", "limit": "600"}}]})),
            "/defaults/0/value",
            "invalid",
        ),
    ];
    for (body, path, code) in refusals {
        refused(&f.post("/api/v2/features", body).await, path, code);
    }

    let created = f
        .post(
            "/api/v2/features",
            credits(json!({"type": {"credit_unit": UNIT}, "unit": "emails",
                           "defaults": [{"feature": "emails", "value": {"type": "on"}}]})),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    assert_eq!(
        created.body["type"],
        json!({"type": "limit", "counted_by": "credits", "credit_unit": UNIT,
               "policy": {"resets": {"type": "never"}, "at_limit": "allow_and_bill",
                          "grace_percent": "0", "threshold_percents": []}})
    );
    assert!(created.body.get("applies_per").is_none());

    crate::helpers::credit::fund(&f.setup.store, TENANT_ID, CUST_UBER_ID, Some(UNIT), 600).await;

    let read = f.get("/api/v2/customers/uber/entitlements/emails").await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    let level = &read.body["levels"][0];
    assert_eq!(level["remaining"], "600", "{:#}", read.body);
    assert!(level.get("used").is_none());
    assert!(level.get("window").is_none());

    let check = "/api/v2/customers/uber/entitlements/check";
    let past = f
        .post(
            check,
            json!({"feature": "emails", "requested": "601", "explain": true}),
        )
        .await;
    // Without the usage controls the balance is the invoiced one: past it is allowed, billed.
    assert_eq!(past.status, StatusCode::OK, "{:#}", past.body);
    assert_eq!(past.body["allowed"], true, "{:#}", past.body);
    assert_eq!(past.body["in_overage"], true, "{:#}", past.body);
    assert_eq!(past.body["remaining"], "600");
    assert!(past.body.get("limit").is_none());
    assert!(past.body.get("retry_at").is_none());
    assert_eq!(past.body["usage_source"], "read");
    let balance = &past.body["levels"][0]["explain"]["credit_balance"];
    assert_eq!(balance["balance"], "600", "{:#}", past.body);
    assert_eq!(balance["live"], false);

    let within = f
        .post(check, json!({"feature": "emails", "requested": "600"}))
        .await;
    assert_eq!(within.body["allowed"], true, "{:#}", within.body);
    assert_eq!(within.body["levels"][0]["remaining"], "600");

    assert_eq!(past.body["levels"][0]["in_overage"], true);

    // Deny access needs the usage controls.
    let denied = f
        .patch(
            "/api/v2/features/emails",
            json!({"type": {"policy": {"resets": {"type": "never"}, "at_limit": "deny_new"}}}),
        )
        .await;
    assert_eq!(
        denied.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        denied.body
    );
    assert_eq!(
        denied.body["errors"][0]["path"], "/type/policy/at_limit",
        "{:#}",
        denied.body
    );
    let thresholds = f
        .patch(
            "/api/v2/features/emails",
            json!({"type": {"policy": {"resets": {"type": "never"}, "at_limit": "allow_and_bill",
                                       "threshold_percents": ["80"]}}}),
        )
        .await;
    refused(&thresholds, "/type/policy", "invalid");
}

// ── Amounts read from the credit charges, Deny or Allow overage (ADR 0011 §3.15) ──────────────

const VERSION: PlanVersionId = PLAN_VERSION_STARTER_ID;

fn credit_policy(at_limit: AtLimit) -> FeaturePolicy {
    FeaturePolicy {
        resets: Resets::Never,
        at_limit,
        ..FeaturePolicy::default()
    }
}

fn pack(unit: CreditUnitId, price: Decimal, credits: Decimal, once: bool) -> Pricing {
    Pricing::Credit {
        unit_price: price,
        quantity: 1,
        credit_amount: credits,
        expiry: (!once).then_some(CreditExpiry::BillingPeriod),
        credit_unit_id: Some(unit),
        rollover: None,
        once,
        pays_for: Vec::new(),
    }
}

fn eur(pricing: Pricing) -> PriceInput {
    PriceInput {
        cadence: BillingPeriodEnum::Monthly,
        currency: "EUR".to_owned(),
        pricing,
        credit_unit: None,
    }
}

fn version_owner() -> EntitlementEntityId {
    EntitlementEntityId::PlanVersion(VERSION)
}

impl Env {
    async fn credit_feature(&self, code: &str, at_limit: AtLimit) -> StoreResult<Feature> {
        self.feature(code, None, Some(credit_policy(at_limit)), None)
            .await
    }

    async fn set_draft(&self, draft: bool) {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query("UPDATE plan_version SET is_draft_version = $1 WHERE id = $2")
            .bind::<diesel::sql_types::Bool, _>(draft)
            .bind::<diesel::sql_types::Uuid, _>(*VERSION)
            .execute(&mut self.store().get_conn().await.unwrap())
            .await
            .expect("the version's draft flag");
    }

    async fn credit_charge(&self, name: &str, pricing: Pricing) -> PriceComponent {
        self.store()
            .create_charge_from_ref(
                name.to_owned(),
                ProductRef::New {
                    name: name.to_owned(),
                    fee_type: FeeTypeEnum::Credit,
                    fee_structure: FeeStructure::Credit {},
                },
                Some(FeeStructure::Credit {}),
                vec![PriceEntry::New(eur(pricing))],
                VERSION,
                TENANT_ID,
            )
            .await
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    /// A usage charge of bandwidth priced in the unit, at `rate` per credit past zero.
    async fn usage_in_credits(&self, name: &str, rate: Decimal) -> PriceComponent {
        self.store()
            .create_charge_from_ref(
                name.to_owned(),
                ProductRef::New {
                    name: name.to_owned(),
                    fee_type: FeeTypeEnum::Usage,
                    fee_structure: FeeStructure::Usage {
                        metric_id: METRIC_BANDWIDTH,
                        model: UsageModel::PerUnit,
                    },
                },
                Some(FeeStructure::Usage {
                    metric_id: METRIC_BANDWIDTH,
                    model: UsageModel::PerUnit,
                }),
                vec![PriceEntry::New(PriceInput {
                    credit_unit: Some(PriceCreditUnit {
                        unit_id: self.unit,
                        rate,
                    }),
                    ..eur(Pricing::Usage(UsagePricingModel::PerUnit {
                        rate: Decimal::ONE,
                    }))
                })],
                VERSION,
                TENANT_ID,
            )
            .await
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    async fn grants(&self, owner: EntitlementEntityId) -> Vec<CreditGrant> {
        self.store()
            .credit_grants_of_owner(TENANT_ID, owner)
            .await
            .expect("the owner's credit grants")
    }

    async fn grant(&self, owner: EntitlementEntityId, feature: &Feature) -> CreditGrant {
        self.grants(owner)
            .await
            .into_iter()
            .find(|grant| grant.feature_id == feature.id)
            .unwrap_or_else(|| panic!("a credit grant of {}", feature.code))
    }

    async fn set_credits(
        &self,
        owner: EntitlementEntityId,
        feature: &Feature,
        period: CreditPeriod,
        amount: Option<Decimal>,
    ) -> StoreResult<CreditGrantWrite> {
        self.store()
            .set_credit_grant_amount(
                &Actor::User { id: USER_ID },
                TENANT_ID,
                owner,
                feature.id,
                period,
                amount,
                None,
            )
            .await
    }

    async fn credit_components(&self) -> Vec<PriceComponent> {
        self.store()
            .list_price_components(VERSION, TENANT_ID)
            .await
            .expect("components")
            .into_iter()
            .filter(|c| {
                c.fee_structure
                    .as_ref()
                    .is_some_and(FeeStructure::is_credit)
            })
            .collect()
    }

    async fn version_row(&self, feature: &Feature) -> Entitlement {
        self.store()
            .create_entitlement(
                &Actor::User { id: USER_ID },
                EntitlementNew {
                    tenant_id: TENANT_ID,
                    entity: version_owner(),
                    resource_id: None,
                    spec: EntitlementSpec::new(feature.id, GrantValue::Boolean(true)),
                },
            )
            .await
            .expect("the version's row")
    }
}

fn granted(amount: &CreditAmount) -> Option<GrantedAmount> {
    amount.granted
}

fn credit_of(component: &PriceComponent) -> Vec<(String, Decimal, Decimal)> {
    let mut credits: Vec<(String, Decimal, Decimal)> = component
        .prices
        .iter()
        .filter_map(|price| match &price.pricing {
            Pricing::Credit {
                unit_price,
                credit_amount,
                ..
            } => Some((
                price.currency.clone(),
                unit_price.normalize(),
                credit_amount.normalize(),
            )),
            _ => None,
        })
        .collect();
    credits.sort();
    credits
}

/// Rules: ADR 0011 §3.15 (amounts read from the credit charges)
#[tokio::test]
async fn test_a_credit_limit_reads_its_amounts_from_the_credit_charges() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    env.set_draft(true).await;

    // No charge, no row: nothing to read. A row alone reads no credit, which a draft can add.
    assert!(env.grants(version_owner()).await.is_empty());
    env.version_row(&emails).await;
    let none = env.grant(version_owner(), &emails).await;
    assert_eq!(none.unit_code, UNIT);
    assert_eq!(granted(&none.amounts.per_cycle), None);
    assert_eq!(granted(&none.amounts.once), None);
    assert!(none.amounts.per_cycle.editable() && none.amounts.once.editable());

    // Included credits every period, and a pack sold once: both read, apart.
    env.credit_charge(
        "Email credits",
        pack(env.unit, Decimal::ZERO, dec!(1000), false),
    )
    .await;
    env.credit_charge("Email pack", pack(env.unit, dec!(10), dec!(500), true))
        .await;
    let both = env.grant(version_owner(), &emails).await;
    assert_eq!(both.amounts.per_cycle.amount(), Some(dec!(1000)));
    assert!(!both.amounts.per_cycle.paid && both.amounts.per_cycle.editable());
    assert_eq!(both.amounts.once.amount(), Some(dec!(500)));
    assert!(both.amounts.once.paid && both.amounts.once.editable());
    assert!(both.overage_prices.is_empty(), "denying, no overage price");

    // A second recurring charge in the unit: summed, edited in pricing only.
    env.credit_charge("More credits", pack(env.unit, dec!(2), dec!(200), false))
        .await;
    let several = env.grant(version_owner(), &emails).await;
    assert_eq!(several.amounts.per_cycle.amount(), Some(dec!(1200)));
    assert_eq!(
        several.amounts.per_cycle.not_editable,
        Some(NotEditable::SeveralCharges)
    );
    assert!(several.amounts.per_cycle.paid);
    assert!(
        invalid(
            env.set_credits(
                version_owner(),
                &emails,
                CreditPeriod::Cycle,
                Some(dec!(10))
            )
            .await
        )
        .contains("several credit charges")
    );

    // Published: read, never edited from the grant.
    env.set_draft(false).await;
    let published = env.grant(version_owner(), &emails).await;
    assert_eq!(published.amounts.per_cycle.amount(), Some(dec!(1200)));
    assert_eq!(
        published.amounts.once.not_editable,
        Some(NotEditable::Published)
    );
    let refused = env
        .set_credits(
            version_owner(),
            &emails,
            CreditPeriod::Once,
            Some(dec!(600)),
        )
        .await
        .expect_err("a published version is fixed");
    assert!(
        matches!(refused.current_context(), StoreError::FailedPrecondition(_)),
        "{refused:?}"
    );
}

/// Rules: ADR 0011 §3.15 (an amount varying across prices)
#[tokio::test]
async fn test_a_credit_amount_varies_across_currencies_but_not_with_the_money_price() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    env.set_draft(true).await;
    env.version_row(&emails).await;
    let charge = env
        .credit_charge(
            "Email credits",
            pack(env.unit, Decimal::ZERO, dec!(1000), false),
        )
        .await;

    // In USD at another money price but the same credit: one amount.
    let usd = |price: Decimal, credits: Decimal| PriceInput {
        currency: "USD".to_owned(),
        ..eur(pack(env.unit, price, credits, false))
    };
    env.store()
        .set_component_price(TENANT_ID, charge.id, vec![], usd(dec!(5), dec!(1000)))
        .await
        .expect("a USD price");
    let one = env.grant(version_owner(), &emails).await;
    assert_eq!(one.amounts.per_cycle.amount(), Some(dec!(1000)));
    assert!(one.amounts.per_cycle.editable());
    assert!(one.amounts.per_cycle.paid, "the USD price is a pack's");

    // A credit differing in USD: it varies, edited in pricing only.
    env.store()
        .set_component_price(TENANT_ID, charge.id, vec![], usd(dec!(5), dec!(2000)))
        .await
        .expect("another USD credit");
    let varies = env.grant(version_owner(), &emails).await;
    assert_eq!(
        granted(&varies.amounts.per_cycle),
        Some(GrantedAmount::Varies)
    );
    assert_eq!(varies.amounts.per_cycle.amount(), None);
    assert_eq!(
        varies.amounts.per_cycle.not_editable,
        Some(NotEditable::Varies)
    );
    assert!(
        invalid(
            env.set_credits(
                version_owner(),
                &emails,
                CreditPeriod::Cycle,
                Some(dec!(10))
            )
            .await
        )
        .contains("differ")
    );
}

/// Rules: ADR 0011 §3.15 (writing an amount)
#[tokio::test]
async fn test_setting_a_credit_grant_writes_the_credit_charges() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    env.set_draft(true).await;

    // No charge and no row: the included charge and the `on` row are written together.
    let CreditGrantWrite {
        grant,
        written: row,
        feature_off,
    } = env
        .set_credits(
            version_owner(),
            &emails,
            CreditPeriod::Cycle,
            Some(dec!(1000)),
        )
        .await
        .expect("included credits");
    assert_eq!(grant.amounts.per_cycle.amount(), Some(dec!(1000)));
    assert!(!grant.amounts.per_cycle.paid);
    assert!(!feature_off);
    let row = row.expect("the on row");
    assert_eq!(row.value, GrantValue::Boolean(true));
    let created = env.credit_components().await;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].name, "Email credits");
    let included_product = created[0].product_id.expect("a product");
    assert_eq!(
        credit_of(&created[0]),
        vec![("EUR".to_owned(), Decimal::ZERO, dec!(1000))]
    );

    // Edited: the credit changes, the row is not written again.
    let CreditGrantWrite {
        grant: edited,
        written: again,
        ..
    } = env
        .set_credits(
            version_owner(),
            &emails,
            CreditPeriod::Cycle,
            Some(dec!(1500)),
        )
        .await
        .expect("an edit");
    assert_eq!(edited.amounts.per_cycle.amount(), Some(dec!(1500)));
    assert!(again.is_none());
    assert_eq!(
        credit_of(&env.credit_components().await[0]),
        vec![("EUR".to_owned(), Decimal::ZERO, dec!(1500))]
    );

    // Removed: the included charge goes, the row stays.
    let CreditGrantWrite { grant: removed, .. } = env
        .set_credits(version_owner(), &emails, CreditPeriod::Cycle, None)
        .await
        .expect("removed");
    assert_eq!(granted(&removed.amounts.per_cycle), None);
    assert!(env.credit_components().await.is_empty());
    assert_eq!(
        env.store()
            .list_entitlements_by_entity(version_owner(), TENANT_ID)
            .await
            .unwrap()
            .iter()
            .filter(|row| row.feature_id == emails.id)
            .count(),
        1
    );

    // A pack sold once: its credit is edited, its price kept; it is never removed from here.
    env.credit_charge("Email pack", pack(env.unit, dec!(10), dec!(500), true))
        .await;
    let CreditGrantWrite { grant: sold, .. } = env
        .set_credits(
            version_owner(),
            &emails,
            CreditPeriod::Once,
            Some(dec!(800)),
        )
        .await
        .expect("a pack's credit");
    assert_eq!(sold.amounts.once.amount(), Some(dec!(800)));
    assert_eq!(
        credit_of(&env.credit_components().await[0]),
        vec![("EUR".to_owned(), dec!(10), dec!(800))]
    );
    assert!(
        invalid(
            env.set_credits(version_owner(), &emails, CreditPeriod::Once, None)
                .await
        )
        .contains("sold")
    );

    // Every period again, beside the pack: a new included charge, expiring with each period.
    env.set_credits(
        version_owner(),
        &emails,
        CreditPeriod::Cycle,
        Some(dec!(100)),
    )
    .await
    .expect("included credits again");
    let components = env.credit_components().await;
    assert_eq!(components.len(), 2);
    let included = components
        .iter()
        .find(|c| {
            matches!(
                c.prices.first().map(|p| &p.pricing),
                Some(Pricing::Credit {
                    once: false,
                    expiry: Some(CreditExpiry::BillingPeriod),
                    ..
                })
            )
        })
        .expect("the included charge");
    // Added again, it bills the product it billed before: the catalog gains no duplicate.
    assert_eq!(included.product_id, Some(included_product));

    // Published versions are fixed, as every edit of them.
    env.set_draft(false).await;
    let refused = env
        .set_credits(version_owner(), &emails, CreditPeriod::Cycle, Some(dec!(5)))
        .await
        .expect_err("a published version is fixed");
    assert!(matches!(
        refused.current_context(),
        StoreError::FailedPrecondition(_)
    ));
}

/// Rules: ADR 0011 §3.15 (features on one unit agree)
#[tokio::test]
async fn test_features_counted_from_one_unit_agree_at_their_limit() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    let message = invalid(env.credit_feature("sms", AtLimit::AllowAndBill).await);
    assert!(message.contains("emails"), "{message}");
    let sms = env.credit_feature("sms", AtLimit::DenyNew).await.unwrap();

    // One alone can't change while the other disagrees; archiving it drops its say.
    let to_allow = |_: &Feature| meteroid_domain::FeatureUpdate {
        policy: Some(credit_policy(AtLimit::AllowAndBill)),
        ..Default::default()
    };
    let refused = env
        .store()
        .update_feature(sms.id, TENANT_ID, to_allow(&sms))
        .await;
    assert!(invalid(refused).contains("emails"));
    env.store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Archived,
        )
        .await
        .unwrap();
    env.store()
        .update_feature(sms.id, TENANT_ID, to_allow(&sms))
        .await
        .expect("alone, sms allows overage");
    let unarchive = env
        .store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Active,
        )
        .await;
    assert!(invalid(unarchive).contains("sms"));
}

/// Rules: ADR 0011 §3.15 (the rule in effect per unit, the plan names its feature; the overage
/// price)
#[tokio::test]
async fn test_a_plan_version_names_the_feature_setting_its_credit_rule() {
    let env = Env::new().await;
    env.set_draft(true).await;
    let calls = env.usage_in_credits("Calls", dec!(0.02)).await;
    let rules = env
        .store()
        .plan_version_credit_rules(TENANT_ID, VERSION)
        .await
        .unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].unit_code, UNIT);
    // Unset on the draft: read as its publish settles it for usage priced in a credit unit.
    assert_eq!(rules[0].rule, CreditExhaustedRule::Pause);
    assert_eq!(rules[0].set_by, None);

    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    let denied = env
        .store()
        .plan_version_credit_rules(TENANT_ID, VERSION)
        .await
        .unwrap();
    assert_eq!(denied[0].rule, CreditExhaustedRule::Pause);
    assert_eq!(
        denied[0].set_by,
        Some(RuleSetter {
            feature_id: emails.id,
            feature_name: "emails".to_owned(),
        })
    );

    // Allow overage keeps the version's cap on the unit; another denomination keeps its rule.
    {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query(
            "UPDATE plan_version SET credit_exhausted_rule = 'INVOICE_UP_TO',
                 credit_exhausted_caps = '{\"EMAILS\": 300, \"EUR\": 5000}'::jsonb WHERE id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(*VERSION)
        .execute(&mut env.store().get_conn().await.unwrap())
        .await
        .unwrap();
    }
    env.store()
        .update_feature(
            emails.id,
            TENANT_ID,
            meteroid_domain::FeatureUpdate {
                policy: Some(credit_policy(AtLimit::AllowAndBill)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let capped = env
        .store()
        .plan_version_credit_rules(TENANT_ID, VERSION)
        .await
        .unwrap();
    assert_eq!(capped[0].rule.allowance(UNIT), Some(300));
    let mut conn = env.store().get_conn().await.unwrap();
    let other = PlanVersionCreditRuleRow::list(
        &mut conn,
        TENANT_ID,
        &[VERSION],
        &["EUR".to_owned(), UNIT.to_owned()],
    )
    .await
    .unwrap();
    let eur_rule = other.iter().find(|row| row.denomination == "EUR").unwrap();
    assert_eq!(eur_rule.set_by_feature_id, None);
    assert_eq!(
        CreditExhaustedRule::from_row(
            eur_rule.credit_exhausted_rule,
            &eur_rule.credit_exhausted_caps
        )
        .allowance("EUR"),
        Some(5000)
    );
    drop(conn);

    // The overage price: the components' own when they agree, the unit's value for those that
    // set none, `varies` when they differ.
    env.version_row(&emails).await;
    let overage = env.grant(version_owner(), &emails).await.overage_prices;
    assert_eq!(overage.len(), 1);
    assert_eq!(
        (
            overage[0].currency.as_str(),
            overage[0].price,
            overage[0].varies
        ),
        ("EUR", Some(dec!(0.02)), false)
    );
    env.store()
        .set_credit_unit_price(TENANT_ID, env.unit, "EUR", dec!(0.01))
        .await
        .unwrap();
    env.usage_in_credits("More calls", Decimal::ZERO).await;
    let differing = env.grant(version_owner(), &emails).await.overage_prices;
    assert_eq!((differing[0].price, differing[0].varies), (None, true));
    env.store()
        .delete_price_component(calls.id, TENANT_ID)
        .await
        .unwrap();
    let valued = env.grant(version_owner(), &emails).await.overage_prices;
    assert_eq!(
        (valued[0].price, valued[0].varies),
        (Some(dec!(0.01)), false)
    );

    // Archived, the feature gives the unit back to the version's rule.
    env.store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Archived,
        )
        .await
        .unwrap();
    let back = env
        .store()
        .plan_version_credit_rules(TENANT_ID, VERSION)
        .await
        .unwrap();
    assert_eq!(back[0].set_by, None);
    assert_eq!(back[0].rule.allowance(UNIT), Some(300));
}

/// Rules: ADR 0011 §3.15 (the check: Deny or Allow overage)
#[tokio::test]
async fn test_a_credit_limit_allowing_overage_allows_past_the_balance() {
    let env = Env::new().await;
    let emails = env
        .feature(
            "emails",
            None,
            Some(credit_policy(AtLimit::AllowAndBill)),
            Some(GrantValue::Boolean(true)),
        )
        .await
        .unwrap();
    env.fund(100).await;
    let within = env.check(&emails, 100, &[]).await;
    assert!(within.allowed && !within.levels[0].in_overage, "{within:?}");
    let past = env.check(&emails, 101, &[]).await;
    assert!(past.allowed, "{past:?}");
    assert_eq!(past.reason, None);
    assert!(past.levels[0].in_overage);
    assert_eq!(past.levels[0].remaining, Some(Decimal::from(100)));

    env.store()
        .update_feature(
            emails.id,
            TENANT_ID,
            meteroid_domain::FeatureUpdate {
                policy: Some(credit_policy(AtLimit::DenyNew)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let denied = env.check(&emails, 101, &[]).await;
    assert_eq!(denied.reason, Some(CheckReason::CreditExhausted));
    assert!(!denied.levels[0].in_overage);
}

/// Rules: ADR-0013 §23 (`credits` on a plan version's and an add-on's rows)
#[tokio::test]
async fn test_rest_v2_rows_read_their_credits_from_the_charges() {
    let f = fixture().await;
    let unit = f
        .post(
            "/api/v2/credit-units",
            json!({"code": UNIT, "name": "Email credit", "plural_name": "Email credits",
                   "precision": 0}),
        )
        .await;
    assert_eq!(unit.status, StatusCode::CREATED, "{:#}", unit.body);
    let unit_id = unit.body["id"].as_str().unwrap().to_owned();
    for code in ["email-credits", "email-pack"] {
        let product = f
            .post("/api/v2/products", json!({"code": code, "name": code}))
            .await;
        assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    }
    let feature = f
        .post(
            "/api/v2/features",
            json!({"code": "emails", "name": "Emails",
                   "type": {"type": "limit", "counted_by": "credits", "credit_unit": UNIT}}),
        )
        .await;
    assert_eq!(feature.status, StatusCode::CREATED, "{:#}", feature.body);

    let included = json!({"product": "email-credits", "preset": "credit_pack", "prices": [
        {"currency": "EUR", "model": {"type": "flat", "price": "0"},
         "grant": {"amount_decimal": "1000", "credit_unit": unit_id,
                    "expires_after": {"unit": "billing_period"}}}
    ]});
    let draft = |rows: Value| json!({"charges": [included.clone()], "entitlements": rows});
    let plan = f
        .post(
            "/api/v2/plans",
            json!({"code": "mailer", "name": "Mailer",
                   "draft": draft(json!([{"feature": "emails", "value": {"type": "on"}}]))}),
        )
        .await;
    assert_eq!(plan.status, StatusCode::CREATED, "{:#}", plan.body);
    let row = &plan.body["version"]["entitlements"][0];
    assert_eq!(
        row["credits"],
        json!({"unit": UNIT,
               "per_cycle": {"amount": "1000", "varies": false, "paid": false,
                             "cadence": "monthly", "cadence_varies": false,
                             "expires_after": {"unit": "billing_period"},
                             "expiry_varies": false}}),
        "{:#}",
        plan.body
    );

    // A list read is written back as is: `credits` is read-only.
    let rows = plan.body["version"]["entitlements"].clone();
    let again = f.put("/api/v2/plans/mailer/draft", draft(rows)).await;
    assert_eq!(again.status, StatusCode::OK, "{:#}", again.body);
    assert_eq!(
        again.body["version"]["entitlements"][0]["credits"],
        row["credits"]
    );

    // An amount on the row is refused, pointing at the credit charges.
    let amount = f
        .put(
            "/api/v2/plans/mailer/draft",
            draft(json!([{"feature": "emails", "value": {"type": "limit", "limit": "1000"}}])),
        )
        .await;
    refused(&amount, "/entitlements/0/value", "invalid");
    assert!(
        amount.body["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("credit charges")),
        "{:#}",
        amount.body
    );

    // An add-on selling a pack once reads it once, paid.
    let add_on = f
        .post(
            "/api/v2/add-ons",
            json!({"code": "email-pack", "name": "Email pack",
                   "charge": {"product": "email-pack", "preset": "credit_pack",
                              "timing": {"recurrence": "one_time", "billing": "advance"},
                              "prices": [{"currency": "EUR", "model": {"type": "flat", "price": "10"},
                                          "grant": {"amount_decimal": "1000", "credit_unit": unit_id}}]},
                   "entitlements": [{"feature": "emails", "value": {"type": "on"}}]}),
        )
        .await;
    assert_eq!(add_on.status, StatusCode::CREATED, "{:#}", add_on.body);
    assert_eq!(
        add_on.body["entitlements"][0]["credits"],
        json!({"unit": UNIT,
               "once": {"amount": "1000", "varies": false, "paid": true,
                        "cadence_varies": false, "expiry_varies": false}}),
        "{:#}",
        add_on.body
    );

    // Its amount is edited from the grant (the dashboard's write), its price kept.
    let add_on_id: AddOnId = add_on.body["id"].as_str().unwrap().parse().unwrap();
    let emails = f
        .setup
        .store
        .get_feature_by_id_or_code(AliasOr::Alias("emails".into()), TENANT_ID)
        .await
        .unwrap();
    let CreditGrantWrite {
        grant,
        written: row,
        ..
    } = f
        .setup
        .store
        .set_credit_grant_amount(
            &Actor::User { id: USER_ID },
            TENANT_ID,
            EntitlementEntityId::AddOn(add_on_id),
            emails.id,
            CreditPeriod::Once,
            Some(dec!(2000)),
            None,
        )
        .await
        .expect("the add-on's credit");
    assert_eq!(grant.amounts.once.amount(), Some(dec!(2000)));
    assert!(row.is_none(), "the add-on has its row");
    let read = f.get("/api/v2/add-ons/email-pack").await;
    assert_eq!(
        read.body["charge"]["prices"][0]["model"]["price"], "10",
        "{:#}",
        read.body
    );
    assert_eq!(
        read.body["charge"]["prices"][0]["grant"]["amount_decimal"],
        "2000"
    );
    // An add-on gains no charge, and its pack is not removed from its grant.
    let cycle = f
        .setup
        .store
        .set_credit_grant_amount(
            &Actor::User { id: USER_ID },
            TENANT_ID,
            EntitlementEntityId::AddOn(add_on_id),
            emails.id,
            CreditPeriod::Cycle,
            Some(dec!(10)),
            None,
        )
        .await;
    assert!(invalid(cycle).contains("add-on"));
    let removal = f
        .setup
        .store
        .set_credit_grant_amount(
            &Actor::User { id: USER_ID },
            TENANT_ID,
            EntitlementEntityId::AddOn(add_on_id),
            emails.id,
            CreditPeriod::Once,
            None,
            None,
        )
        .await;
    assert!(invalid(removal).contains("add-on"));
}

// ── Overage priced before it bills, under the unit's lock (ADR 0011 §3.15) ────────────────────

fn allow_overage() -> meteroid_domain::FeatureUpdate {
    meteroid_domain::FeatureUpdate {
        policy: Some(credit_policy(AtLimit::AllowAndBill)),
        ..Default::default()
    }
}

fn deny_access() -> meteroid_domain::FeatureUpdate {
    meteroid_domain::FeatureUpdate {
        policy: Some(credit_policy(AtLimit::DenyNew)),
        ..Default::default()
    }
}

impl Env {
    async fn publish(&self) -> StoreResult<meteroid_domain::PlanVersion> {
        use meteroid_store::repositories::plans::PlansInterface;
        self.store()
            .publish_plan_version(Actor::System, VERSION, TENANT_ID)
            .await
    }

    async fn unit_value_id(&self) -> common_domain::ids::CreditUnitPriceId {
        self.store()
            .list_credit_unit_prices(TENANT_ID, vec![self.unit], false)
            .await
            .unwrap()
            .into_iter()
            .find(|price| price.currency == "EUR")
            .expect("the unit's EUR value")
            .id
    }

    async fn set_version_rule(&self, rule: &str) {
        use diesel_models::run::RunQueryDsl;
        diesel::sql_query(
            "UPDATE plan_version
             SET credit_exhausted_rule = $1::\"CreditExhaustedRuleEnum\" WHERE id = $2",
        )
        .bind::<diesel::sql_types::Text, _>(rule)
        .bind::<diesel::sql_types::Uuid, _>(*VERSION)
        .execute(&mut self.store().get_conn().await.unwrap())
        .await
        .expect("the version's rule");
    }
}

/// Rules: ADR 0011 §3.15 (overage priced before it bills): a publish, a feature write and a value
/// removed are each refused when they would leave a published version billing credits past zero
/// at no price
#[tokio::test]
async fn test_credits_past_zero_are_priced_before_a_version_or_a_feature_bills_them() {
    use meteroid_store::repositories::plans::PlansInterface;
    let env = Env::new().await;
    // No published version prices usage in the unit yet: allowing overage is free to choose.
    let emails = env
        .credit_feature("emails", AtLimit::AllowAndBill)
        .await
        .unwrap();
    env.set_draft(true).await;
    env.usage_in_credits("Calls", Decimal::ZERO).await;

    // Allowed past zero, with no overage price and no value of the unit: the publish is refused.
    let refused = invalid(env.publish().await);
    assert!(
        refused.contains(PLURAL) && refused.contains("EUR"),
        "{refused}"
    );
    env.store()
        .set_credit_unit_price(TENANT_ID, env.unit, "EUR", dec!(0.01))
        .await
        .unwrap();
    env.publish().await.expect("billed at the unit's value");

    // The published version now relies on the unit's value: removing it is refused.
    let value = env.unit_value_id().await;
    let removal = env
        .store()
        .archive_credit_unit_price(TENANT_ID, env.unit, value)
        .await;
    assert!(invalid(removal).contains("need a value in EUR"));

    // Denying access stops usage at zero: the value may go.
    env.store()
        .update_feature(emails.id, TENANT_ID, deny_access())
        .await
        .expect("deny access");
    env.store()
        .archive_credit_unit_price(TENANT_ID, env.unit, value)
        .await
        .expect("nothing is billed past zero");

    // Allowing overage again would bill the published version's credits at nothing.
    let flip = invalid(
        env.store()
            .update_feature(emails.id, TENANT_ID, allow_overage())
            .await,
    );
    assert!(
        flip.contains("(version ") && flip.contains(PLURAL),
        "{flip}"
    );
    // An archived plan's subscriptions still bill: it is refused the same.
    env.store()
        .archive_plan(Actor::System, PLAN_STARTER_ID, TENANT_ID)
        .await
        .unwrap();
    assert!(
        invalid(
            env.store()
                .update_feature(emails.id, TENANT_ID, allow_overage())
                .await
        )
        .contains(PLURAL)
    );
    env.store()
        .unarchive_plan(PLAN_STARTER_ID, TENANT_ID)
        .await
        .unwrap();

    // Archiving the only feature on the unit gives it back to a version that invoices.
    env.set_version_rule("INVOICE").await;
    let archive = env
        .store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Archived,
        )
        .await;
    assert!(invalid(archive).contains(PLURAL));
    env.set_version_rule("PAUSE").await;
    env.store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Archived,
        )
        .await
        .expect("the version pauses at zero on its own");
}

#[derive(diesel::QueryableByName)]
struct BackendPid {
    #[diesel(sql_type = diesel::sql_types::Integer)]
    pid: i32,
}

#[derive(diesel::QueryableByName)]
struct Waiting {
    #[diesel(sql_type = diesel::sql_types::Integer)]
    count: i32,
}

/// Holds the unit's row lock on a transaction of its own, runs `write` and releases the lock
/// only once `write` waits for it: `write` reads and writes under the unit's lock.
async fn under_the_unit_lock<T: Send + 'static>(
    env: &Env,
    write: impl std::future::Future<Output = T> + Send + 'static,
) -> T {
    use diesel_models::run::RunQueryDsl;
    let mut holder = env.store().get_conn().await.unwrap();
    diesel::sql_query("BEGIN")
        .execute(&mut holder)
        .await
        .unwrap();
    diesel::sql_query("SELECT id FROM credit_unit WHERE id = $1 FOR UPDATE")
        .bind::<diesel::sql_types::Uuid, _>(*env.unit)
        .execute(&mut holder)
        .await
        .unwrap();
    let BackendPid { pid } = diesel::sql_query("SELECT pg_backend_pid() AS pid")
        .get_result::<BackendPid>(&mut holder)
        .await
        .unwrap();
    let task = tokio::spawn(write);
    let mut probe = env.store().get_conn().await.unwrap();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let Waiting { count } = diesel::sql_query(
            "SELECT count(*)::int AS count FROM pg_stat_activity
             WHERE $1 = ANY(pg_blocking_pids(pid))",
        )
        .bind::<diesel::sql_types::Integer, _>(pid)
        .get_result::<Waiting>(&mut probe)
        .await
        .unwrap();
        if count > 0 {
            break;
        }
        assert!(
            !task.is_finished(),
            "the write ran without waiting for the unit's lock"
        );
        assert!(
            tokio::time::Instant::now() < deadline,
            "the write never waited for the unit's lock"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    diesel::sql_query("COMMIT")
        .execute(&mut holder)
        .await
        .unwrap();
    task.await.expect("the write")
}

/// Rules: ADR 0011 §3.15 (one lock orders them): a publish and a feature write on the unit each
/// wait for the unit's lock before reading what the other writes
#[tokio::test]
async fn test_a_publish_and_a_feature_write_wait_for_the_credit_units_lock() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    env.set_draft(true).await;
    env.usage_in_credits("Calls", dec!(0.02)).await;

    let store = env.store().clone();
    under_the_unit_lock(&env, async move {
        use meteroid_store::repositories::plans::PlansInterface;
        store
            .publish_plan_version(Actor::System, VERSION, TENANT_ID)
            .await
    })
    .await
    .expect("published once the unit is released");

    let store = env.store().clone();
    under_the_unit_lock(&env, async move {
        store
            .update_feature(emails.id, TENANT_ID, allow_overage())
            .await
    })
    .await
    .expect("priced at the usage's own overage price");
}

// ── The portal's credit limits (ADR 0011 §3.15) ─────────────────────────────────────────────────

/// Rules: ADR 0011 §3.15 (plan readout: the portal's credit limit)
#[tokio::test]
async fn test_the_portal_lists_a_credit_limit_with_what_is_left() {
    use meteroid_domain::portal_credit::PortalCreditLimit;
    let env = Env::new().await;
    let emails = env
        .feature(
            "emails",
            None,
            Some(credit_policy(AtLimit::AllowAndBill)),
            Some(GrantValue::Boolean(true)),
        )
        .await
        .unwrap();
    let limits = || async {
        env.setup
            .services
            .portal_credit_limits(TENANT_ID, CUST_UBER_ID)
            .await
            .expect("the portal's credit limits")
    };
    let only = |limits: Vec<PortalCreditLimit>| -> PortalCreditLimit {
        assert_eq!(limits.len(), 1, "{limits:?}");
        limits.into_iter().next().unwrap()
    };

    // No wallet, allowing overage: nothing left, billed past zero, never capped in core.
    let billed = only(limits().await);
    assert_eq!(billed.feature_id, emails.id);
    assert_eq!(billed.remaining, Decimal::ZERO);
    assert_eq!(billed.unit_plural_name, "Email credits");
    assert!(billed.billed_past_zero && !billed.exhausted && billed.warning);
    assert!(!billed.overage_capped, "core runs no cap");
    assert_eq!(billed.wallet_id, None);

    // Denying access: exhausted at zero.
    env.store()
        .update_feature(emails.id, TENANT_ID, deny_access())
        .await
        .unwrap();
    let exhausted = only(limits().await);
    assert!(exhausted.exhausted && !exhausted.billed_past_zero);

    // Funded: what is left, in its wallet.
    env.fund(600).await;
    let on = only(limits().await);
    assert_eq!(on.remaining, Decimal::from(600));
    assert!(!on.exhausted && !on.warning);
    assert!(on.wallet_id.is_some());

    // Switched off for the customer: not listed.
    env.customer_row(
        EntitlementSpec {
            effect: Some(Effect::Set),
            ..EntitlementSpec::new(emails.id, GrantValue::Boolean(false))
        },
        None,
    )
    .await
    .unwrap();
    assert!(limits().await.is_empty());
}

// ── The legacy readouts (ADR 0011 §3.15) ────────────────────────────────────────────────────────

/// The `value` v1 lists for `code`.
fn listed_value(body: &Value, code: &str) -> Value {
    body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("a list: {body:#}"))
        .iter()
        .find(|e| e["feature"]["code"] == code)
        .unwrap_or_else(|| panic!("{code} listed: {body:#}"))["value"]
        .clone()
}

/// Rules: ADR 0011 §3.15 (snapshot and readouts): v1's customer and subscription readouts and
/// gRPC `GetEffectiveEntitlements` list a credit limit, with the balance left
#[tokio::test]
async fn test_the_legacy_readouts_list_a_credit_limit_with_its_balance() {
    use meteroid_domain::entitlements::EffectiveEntitlementValue;
    use meteroid_grpc::meteroid::api::apitokens::v1::CreateApiTokenRequest;
    let env = Env::new().await;
    let auth = meteroid_it::svc_auth::login(env.setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        env.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let api_key = clients
        .api_tokens
        .clone()
        .create_api_token(CreateApiTokenRequest {
            name: "credit-readouts".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .api_key;
    let http = http_client_tracing::client();
    let url = |path: &str| format!("{}{path}", env.setup.config.rest_api_external_url);
    let get = |path: String| {
        let request = http.get(url(&path)).bearer_auth(&api_key);
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            response.json::<Value>().await.unwrap()
        }
    };

    // Included by the subscription's plan, and by its default alone: both draw on one balance.
    let emails = env.feature("emails", None, None, None).await.unwrap();
    let texts = env
        .feature("texts", None, None, Some(GrantValue::Boolean(true)))
        .await
        .unwrap();
    env.store()
        .create_entitlement(
            &Actor::System,
            EntitlementNew {
                tenant_id: TENANT_ID,
                entity: EntitlementEntityId::Plan(PLAN_LEETCODE_ID),
                resource_id: None,
                spec: EntitlementSpec::new(emails.id, GrantValue::Boolean(true)),
            },
        )
        .await
        .unwrap();
    let created = http
        .post(url("/api/v1/subscriptions"))
        .bearer_auth(&api_key)
        .json(&json!({
            "plan_id": PLAN_LEETCODE_ID.as_base62(),
            "customer_id_or_alias": CUST_UBER_ID.as_base62(),
            "start_date": chrono::Utc::now().date_naive(),
            "activation_condition": "ON_START",
            "charge_automatically": false,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let subscription = created.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let subscription_path = format!("/api/v1/subscriptions/{subscription}/entitlements");
    let customer_path = format!(
        "/api/v1/customers/{}/entitlements",
        CUST_UBER_ID.as_base62()
    );
    let credit = |enabled: bool, remaining: Option<&str>| {
        let mut value = json!({"type": "CREDIT_BALANCE", "enabled": enabled});
        if let Some(remaining) = remaining {
            value["remaining"] = json!(remaining);
        }
        value
    };

    // No wallet in the unit reads 0.
    let listed = get(subscription_path.clone()).await;
    assert_eq!(listed_value(&listed, "emails"), credit(true, Some("0")));

    env.fund(600).await;
    for path in [&subscription_path, &customer_path] {
        let listed = get(path.clone()).await;
        assert_eq!(
            listed_value(&listed, "emails"),
            credit(true, Some("600")),
            "{path}"
        );
        assert_eq!(
            listed_value(&listed, "texts"),
            credit(true, Some("600")),
            "{path}"
        );
    }

    // A top-up shows at once, on gRPC and the single-feature read too.
    env.fund(50).await;
    for path in [&subscription_path, &customer_path] {
        let listed = get(path.clone()).await;
        assert_eq!(
            listed_value(&listed, "emails"),
            credit(true, Some("650")),
            "{path}"
        );
    }
    let effective = clients
        .entitlements
        .clone()
        .get_effective_entitlements(grpc::GetEffectiveEntitlementsRequest {
            customer_id: CUST_UBER_ID.as_proto(),
        })
        .await
        .unwrap()
        .into_inner();
    for feature in [&emails, &texts] {
        let value = effective
            .entitlements
            .iter()
            .find(|e| {
                e.feature
                    .as_ref()
                    .is_some_and(|f| f.id == feature.id.as_proto())
            })
            .unwrap_or_else(|| panic!("{} on gRPC: {effective:?}", feature.code))
            .value
            .clone();
        assert_eq!(
            value,
            Some(grpc::effective_entitlement::Value::CreditBalance(
                grpc::effective_entitlement::CreditBalanceEntitlement {
                    enabled: true,
                    remaining: Some("650".to_owned()),
                }
            ))
        );
    }
    let single = env
        .setup
        .services
        .get_effective_entitlement_for_feature(CUST_UBER_ID, TENANT_ID, emails.id)
        .await
        .unwrap()
        .expect("the credit limit");
    assert!(
        matches!(
            single.value,
            EffectiveEntitlementValue::CreditBalance { enabled: true, remaining: Some(r) }
                if r == dec!(650)
        ),
        "{single:?}"
    );

    // Switched off for the customer: listed off, with nothing left to draw.
    env.customer_row(
        EntitlementSpec {
            effect: Some(Effect::Set),
            ..EntitlementSpec::new(emails.id, GrantValue::Boolean(false))
        },
        None,
    )
    .await
    .unwrap();
    for path in [&subscription_path, &customer_path] {
        let listed = get(path.clone()).await;
        assert_eq!(
            listed_value(&listed, "emails"),
            credit(false, None),
            "{path}"
        );
        assert_eq!(
            listed_value(&listed, "texts"),
            credit(true, Some("650")),
            "{path}"
        );
    }
}

// ── Through the dashboard's gRPC service (ADR 0011 §3.15) ───────────────────────────────────────

/// Rules: ADR 0011 §3.15 (writing an amount, plan readout): `SetCreditGrantAmount`,
/// `ListEntitlementsByEntity.credit_grants`, `GetPlanVersionCreditRules`
#[tokio::test]
async fn test_grpc_credit_grants_and_rules() {
    use grpc::entitlement_entity::EntityId;
    use meteroid_grpc::meteroid::api::plans::v1 as plans;
    let env = Env::new().await;
    let auth = meteroid_it::svc_auth::login(env.setup.channel.clone()).await;
    let clients = AllClients::from_channel(
        env.setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    env.set_draft(true).await;
    let owner = || grpc::EntitlementEntity {
        entity_id: Some(EntityId::PlanVersionId(VERSION.as_proto())),
    };
    let set =
        |period: grpc::CreditGrantPeriod, amount: Option<&str>| grpc::SetCreditGrantAmountRequest {
            owner: Some(owner()),
            feature_id: emails.id.as_proto(),
            period: period.into(),
            amount: amount.map(str::to_owned),
            cadence: None,
        };

    // A period is named.
    let unnamed = clients
        .entitlements
        .clone()
        .set_credit_grant_amount(set(grpc::CreditGrantPeriod::Unspecified, Some("1000")))
        .await
        .expect_err("an unspecified period");
    assert_eq!(unnamed.code(), Code::InvalidArgument);

    // Off on the version: the credits are written, the row stays off and the answer says so.
    env.store()
        .create_entitlement(
            &Actor::User { id: USER_ID },
            EntitlementNew {
                tenant_id: TENANT_ID,
                entity: version_owner(),
                resource_id: None,
                spec: EntitlementSpec::new(emails.id, GrantValue::Boolean(false)),
            },
        )
        .await
        .expect("an off row");
    let written = clients
        .entitlements
        .clone()
        .set_credit_grant_amount(set(grpc::CreditGrantPeriod::Cycle, Some("1000")))
        .await
        .expect("included credits")
        .into_inner();
    assert!(written.feature_off);
    assert!(written.entitlement.is_none(), "the off row is kept");
    let grant = written.grant.expect("the grant");
    assert_eq!(grant.credit_unit_code, UNIT);
    let per_cycle = grant.per_cycle.expect("per cycle");
    assert_eq!(per_cycle.amount.as_deref(), Some("1000"));
    assert!(per_cycle.editable);
    assert_eq!(per_cycle.lock(), grpc::CreditGrantLock::Unspecified);

    // Listed with the version's rows, its feature once.
    let listed = clients
        .entitlements
        .clone()
        .list_entitlements_by_entity(grpc::ListEntitlementsByEntityRequest {
            entity: Some(owner()),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed.credit_grants.len(), 1);
    assert_eq!(listed.credit_grants[0].feature_id, emails.id.as_proto());
    assert_eq!(
        listed.credit_grants[0]
            .per_cycle
            .as_ref()
            .and_then(|amount| amount.amount.as_deref()),
        Some("1000")
    );
    assert_eq!(
        listed
            .features
            .iter()
            .filter(|feature| feature.id == emails.id.as_proto())
            .count(),
        1
    );

    // The rule in effect per unit the version prices in, and the feature setting it.
    env.usage_in_credits("Calls", dec!(0.02)).await;
    let rules = clients
        .plans
        .clone()
        .get_plan_version_credit_rules(plans::GetPlanVersionCreditRulesRequest {
            plan_version_id: VERSION.as_proto(),
        })
        .await
        .unwrap()
        .into_inner()
        .rules;
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert_eq!(rules[0].credit_unit_code, UNIT);
    assert_eq!(
        rules[0].rule.as_ref().map(|rule| rule.kind()),
        Some(plans::credit_exhausted_rule::Kind::Pause)
    );
    assert_eq!(
        rules[0].set_by_feature_id.as_deref(),
        Some(emails.id.as_proto().as_str())
    );
    assert_eq!(rules[0].set_by_feature_name.as_deref(), Some("emails"));

    // A limit counted from events names no credit unit.
    let mixed = clients
        .entitlements
        .clone()
        .create_feature(grpc::CreateFeatureRequest {
            name: "Calls".into(),
            code: "calls".into(),
            kind: grpc::FeatureKind::Limit.into(),
            limit: Some(grpc::FeatureLimitSpec {
                counted_by: grpc::LimitCountedBy::Events.into(),
                metric_id: Some(METRIC_BANDWIDTH.as_proto()),
                credit_unit_id: Some(env.unit.as_proto()),
            }),
            ..Default::default()
        })
        .await
        .expect_err("events and a credit unit");
    assert_eq!(mixed.code(), Code::InvalidArgument);
}

/// Rules: ADR-0013 §5 (`credit_rules`), §23 (`credits`: amounts varying across terms, `locked`,
/// `overage_prices`)
#[tokio::test]
async fn test_rest_v2_a_version_reads_its_credit_rules_and_overage_prices() {
    // Deny access at zero needs the usage controls: the edition claims them.
    let f = crate::helpers::rest_v2::credit_controls_fixture().await;
    let unit = f
        .post(
            "/api/v2/credit-units",
            json!({"code": UNIT, "name": "Email credit", "plural_name": "Email credits",
                   "precision": 0}),
        )
        .await;
    assert_eq!(unit.status, StatusCode::CREATED, "{:#}", unit.body);
    let unit_id = unit.body["id"].as_str().unwrap().to_owned();
    f.setup
        .store
        .set_credit_unit_price(TENANT_ID, unit_id.parse().unwrap(), "EUR", dec!(0.01))
        .await
        .expect("the unit's value");
    for code in ["email-credits", "calls", "more-calls"] {
        let product = f
            .post("/api/v2/products", json!({"code": code, "name": code}))
            .await;
        assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    }
    let feature = f
        .post(
            "/api/v2/features",
            json!({"code": "emails", "name": "Emails",
                   "type": {"type": "limit", "counted_by": "credits", "credit_unit": UNIT,
                            "policy": {"resets": {"type": "never"},
                                       "at_limit": "allow_and_bill"}}}),
        )
        .await;
    assert_eq!(feature.status, StatusCode::CREATED, "{:#}", feature.body);

    // Monthly and annual terms granting different credits: the amount varies.
    let included = json!({"product": "email-credits", "preset": "credit_pack", "prices": [
        {"option": "monthly", "currency": "EUR", "cadence": "monthly",
         "model": {"type": "flat", "price": "0"},
         "grant": {"amount_decimal": "1000", "credit_unit": unit_id,
                    "expires_after": {"unit": "billing_period"}}},
        {"option": "annual", "currency": "EUR", "cadence": "annual",
         "model": {"type": "flat", "price": "0"},
         "grant": {"amount_decimal": "12000", "credit_unit": unit_id,
                    "expires_after": {"unit": "billing_period"}}}
    ]});
    let usage = |product: &str, rate: &str| {
        json!({"product": product, "quantity": {"type": "metered", "metric": "bandwidth"},
               "prices": [{"currency": "EUR", "model": {"type": "per_unit", "unit_price": "1"},
                           "credit_unit": {"unit": unit_id, "rate": rate}}]})
    };
    let draft = |charges: Vec<Value>| {
        json!({"options": [{"alias": "monthly", "name": "Monthly"},
                           {"alias": "annual", "name": "Annual"}],
               "charges": charges,
               "entitlements": [{"feature": "emails", "value": {"type": "on"}}]})
    };
    let row = |answer: &crate::helpers::rest_v2::Answer| {
        answer.body["version"]["entitlements"][0].clone()
    };

    let plan = f
        .post(
            "/api/v2/plans",
            json!({"code": "mailer", "name": "Mailer",
                   "draft": draft(vec![included.clone(), usage("calls", "0.002")])}),
        )
        .await;
    assert_eq!(plan.status, StatusCode::CREATED, "{:#}", plan.body);
    assert_eq!(
        row(&plan)["credits"],
        json!({"unit": UNIT,
               "per_cycle": {"varies": true, "paid": false, "locked": "varies",
                             "cadence_varies": true,
                             "expires_after": {"unit": "billing_period"},
                             "expiry_varies": false},
               "overage_prices": [{"currency": "EUR", "price": "0.002", "varies": false}]}),
        "{:#}",
        plan.body
    );
    assert_eq!(
        plan.body["version"]["credit_rules"],
        json!([{"credit_unit": UNIT, "at_zero": "allow_and_bill", "set_by": "emails"}]),
        "{:#}",
        plan.body
    );

    // Read back, the version is written as is: its credit rules are read only.
    let again = f
        .put("/api/v2/plans/mailer/draft", plan.body["version"].clone())
        .await;
    assert_eq!(again.status, StatusCode::OK, "{:#}", again.body);

    // A second usage charge setting no overage price bills at the unit's value: they differ.
    let differing = f
        .put(
            "/api/v2/plans/mailer/draft",
            draft(vec![
                included.clone(),
                usage("calls", "0.002"),
                usage("more-calls", "0"),
            ]),
        )
        .await;
    assert_eq!(differing.status, StatusCode::OK, "{:#}", differing.body);
    assert_eq!(
        row(&differing)["credits"]["overage_prices"],
        json!([{"currency": "EUR", "varies": true}]),
        "{:#}",
        differing.body
    );

    // Alone, it bills at the unit's value.
    let valued = f
        .put(
            "/api/v2/plans/mailer/draft",
            draft(vec![included.clone(), usage("more-calls", "0")]),
        )
        .await;
    assert_eq!(valued.status, StatusCode::OK, "{:#}", valued.body);
    assert_eq!(
        row(&valued)["credits"]["overage_prices"],
        json!([{"currency": "EUR", "price": "0.01", "varies": false}]),
        "{:#}",
        valued.body
    );

    // Deny access: the unit pauses at zero on the version, no overage price is read.
    let denied = f
        .patch(
            "/api/v2/features/emails",
            json!({"type": {"policy": {"resets": {"type": "never"}, "at_limit": "deny_new"}}}),
        )
        .await;
    assert_eq!(denied.status, StatusCode::OK, "{:#}", denied.body);
    let read = f.get("/api/v2/plans/mailer?version=draft").await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(
        read.body["version"]["credit_rules"],
        json!([{"credit_unit": UNIT, "at_zero": "deny_new", "set_by": "emails"}]),
        "{:#}",
        read.body
    );
    assert!(
        row(&read)["credits"].get("overage_prices").is_none(),
        "{:#}",
        read.body
    );
}

// ── Overage priced before it bills: add-ons, the unit, the add-on row (ADR 0011 §3.15) ─────────

impl Env {
    /// An add-on billing bandwidth in the unit at `rate` per credit past zero.
    async fn usage_add_on(&self, name: &str, rate: Decimal) -> StoreResult<AddOn> {
        self.store()
            .create_add_on_with_prices(
                name.to_owned(),
                ProductRef::New {
                    name: name.to_owned(),
                    fee_type: FeeTypeEnum::Usage,
                    fee_structure: FeeStructure::Usage {
                        metric_id: METRIC_BANDWIDTH,
                        model: UsageModel::PerUnit,
                    },
                },
                None,
                vec![PriceEntry::New(PriceInput {
                    credit_unit: Some(PriceCreditUnit {
                        unit_id: self.unit,
                        rate,
                    }),
                    ..eur(Pricing::Usage(UsagePricingModel::PerUnit {
                        rate: Decimal::ONE,
                    }))
                })],
                None,
                true,
                None,
                TENANT_ID,
                PRODUCT_FAMILY_ID,
                vec![],
            )
            .await
    }
}

fn refusal_of<T: std::fmt::Debug>(result: StoreResult<T>) -> (Option<EntitlementRefusal>, String) {
    let error = result.expect_err("refused");
    (EntitlementRefusal::of(&error), format!("{error:?}"))
}

/// Rules: ADR 0011 §3.15 (overage priced before it bills): an add-on's price is sold to any
/// version selling its currency, so one with no overage price is refused where the unit bills
/// past zero and has no value; a feature flip is refused while such an add-on is sold
#[tokio::test]
async fn test_an_add_on_price_in_a_unit_is_priced_before_it_bills() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::AllowAndBill)
        .await
        .unwrap();

    let (refusal, message) = refusal_of(env.usage_add_on("Calls", Decimal::ZERO).await);
    assert_eq!(
        refusal,
        Some(EntitlementRefusal::CreditOverageUnpriced),
        "{message}"
    );
    assert!(
        message.contains("add-on") && message.contains(PLURAL) && message.contains("EUR"),
        "{message}"
    );
    env.usage_add_on("Calls", dec!(0.02))
        .await
        .expect("an overage price of its own");

    // Denying access pauses usage at zero: a price with none is fine, and allowing overage
    // again is refused while the add-on is sold.
    env.store()
        .update_feature(emails.id, TENANT_ID, deny_access())
        .await
        .expect("deny access");
    let unpriced = env
        .usage_add_on("More calls", Decimal::ZERO)
        .await
        .expect("nothing is billed past zero");
    let (refusal, message) = refusal_of(
        env.store()
            .update_feature(emails.id, TENANT_ID, allow_overage())
            .await,
    );
    assert_eq!(
        refusal,
        Some(EntitlementRefusal::CreditOverageUnpriced),
        "{message}"
    );
    assert!(message.contains("More calls"), "{message}");

    // Archived, the add-on is sold no more: the flip goes through, and unarchiving it is refused.
    env.store()
        .archive_add_on(Actor::System, unpriced.id, TENANT_ID)
        .await
        .unwrap();
    env.store()
        .update_feature(emails.id, TENANT_ID, allow_overage())
        .await
        .expect("no add-on sold bills past zero at nothing");
    let (refusal, message) = refusal_of(env.store().unarchive_add_on(unpriced.id, TENANT_ID).await);
    assert_eq!(
        refusal,
        Some(EntitlementRefusal::CreditOverageUnpriced),
        "{message}"
    );
}

/// Rules: ADR 0011 §3.15 (model): a unit a live feature counts from is not archived
#[tokio::test]
async fn test_a_credit_unit_a_live_feature_counts_from_is_not_archived() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    let archive =
        || CreditUnitPatch::new(TENANT_ID, env.unit, None, None, None, Some(true)).unwrap();
    let refused = env
        .store()
        .update_credit_unit(archive())
        .await
        .expect_err("a live feature counts from it");
    match refused.current_context() {
        StoreError::FailedPrecondition(message) => {
            assert!(
                message.contains("emails") && message.contains(PLURAL),
                "{message}"
            )
        }
        other => panic!("expected a failed precondition, got {other:?}"),
    }
    env.store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Archived,
        )
        .await
        .unwrap();
    let archived = env
        .store()
        .update_credit_unit(archive())
        .await
        .expect("no live feature counts from it");
    assert!(archived.archived_at.is_some());
}

/// Rules: ADR 0011 §3.15 (the amount is the balance): the `on` row a grant writes on an add-on
/// is Raise to, however many instances are held
#[tokio::test]
async fn test_a_grant_turns_a_credit_limit_on_an_add_on_with_raise_to() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    let add_on = env
        .store()
        .create_add_on_with_prices(
            "Email pack".to_owned(),
            ProductRef::New {
                name: "Email pack".to_owned(),
                fee_type: FeeTypeEnum::Credit,
                fee_structure: FeeStructure::Credit {},
            },
            Some(FeeStructure::Credit {}),
            vec![PriceEntry::New(eur(pack(
                env.unit,
                dec!(10),
                dec!(1000),
                true,
            )))],
            None,
            true,
            None,
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
        .expect("a pack bought any number of times");
    let written = env
        .set_credits(
            EntitlementEntityId::AddOn(add_on.id),
            &emails,
            CreditPeriod::Once,
            Some(dec!(2000)),
        )
        .await
        .expect("the add-on's credit")
        .written
        .expect("the add-on had no row");
    assert_eq!(written.effect, Effect::RaiseTo);
    assert_eq!(written.value, GrantValue::Boolean(true));
}

/// Rules: ADR 0011 §3.15 (features on one unit agree): a disabled feature keeps its say on the
/// unit's rule and on what another feature may choose
#[tokio::test]
async fn test_a_disabled_credit_limit_keeps_its_say() {
    let env = Env::new().await;
    let emails = env
        .credit_feature("emails", AtLimit::DenyNew)
        .await
        .unwrap();
    env.store()
        .set_feature_status(
            Actor::System,
            emails.id,
            TENANT_ID,
            FeatureStatusEnum::Disabled,
        )
        .await
        .unwrap();

    let (refusal, message) = refusal_of(env.credit_feature("sms", AtLimit::AllowAndBill).await);
    assert_eq!(
        refusal,
        Some(EntitlementRefusal::CreditRuleDisagreement),
        "{message}"
    );
    assert!(
        message.contains("emails already denies access for Email credits"),
        "{message}"
    );

    let mut conn = env.store().get_conn().await.unwrap();
    let rules = PlanVersionCreditRuleRow::list(&mut conn, TENANT_ID, &[VERSION], &[UNIT.into()])
        .await
        .unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(
        CreditExhaustedRule::from_row(
            rules[0].credit_exhausted_rule,
            &rules[0].credit_exhausted_caps
        ),
        CreditExhaustedRule::Pause
    );
    assert_eq!(rules[0].set_by_feature_id, Some(emails.id));
}

/// Rules: ADR-0013 §5 (`credit_rules`: a draft reads the rule its publish will store)
#[tokio::test]
async fn test_rest_v2_a_draft_reads_the_credit_rule_it_publishes_with() {
    let f = crate::helpers::rest_v2::credit_controls_fixture().await;
    let unit = f
        .post(
            "/api/v2/credit-units",
            json!({"code": "TOKENS", "name": "Token", "plural_name": "Tokens", "precision": 0}),
        )
        .await;
    assert_eq!(unit.status, StatusCode::CREATED, "{:#}", unit.body);
    let unit_id = unit.body["id"].as_str().unwrap().to_owned();
    let product = f
        .post(
            "/api/v2/products",
            json!({"code": "calls", "name": "Calls"}),
        )
        .await;
    assert_eq!(product.status, StatusCode::CREATED, "{:#}", product.body);
    let draft = json!({"charges": [
        {"product": "calls", "quantity": {"type": "metered", "metric": "bandwidth"},
         "prices": [{"currency": "EUR", "model": {"type": "per_unit", "unit_price": "1"},
                     "credit_unit": {"unit": unit_id, "rate": "0.01"}}]}
    ]});
    let created = f
        .post(
            "/api/v2/plans",
            json!({"code": "tokens", "name": "Tokens", "draft": draft}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let rule = |version: &serde_json::Value| {
        version["credit_rules"]
            .as_array()
            .and_then(|rules| rules.iter().find(|rule| rule["credit_unit"] == "TOKENS"))
            .map(|rule| rule["at_zero"].clone())
            .unwrap_or_else(|| panic!("no rule for TOKENS: {version:#}"))
    };
    let as_draft = f.get("/api/v2/plans/tokens?version=draft").await;
    assert_eq!(as_draft.status, StatusCode::OK, "{:#}", as_draft.body);
    let published = f
        .post("/api/v2/plans/tokens/draft/publish", json!({}))
        .await;
    assert!(published.status.is_success(), "{:#}", published.body);
    assert_eq!(rule(&published.body["version"]), "deny_new");
    assert_eq!(
        rule(&as_draft.body["version"]),
        rule(&published.body["version"]),
        "the draft read as it publishes"
    );
}
