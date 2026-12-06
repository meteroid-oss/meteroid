use common_domain::ids::{OrganizationId, TenantId};
use meteroid_domain::billable_metrics::normalize_usage_breakdown_key;
use meteroid_domain::enums::TenantEnvironmentEnum;
use meteroid_domain::subscription_phases::{PhaseTerms, introduces_minimum};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_store::Store;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A gate's code, as plans, licenses and subscriptions store it. Defined by the lowest crate
/// that checks it: core when core, or two modules, check it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FeatureCode(&'static str);

impl FeatureCode {
    pub const fn new(code: &'static str) -> Self {
        Self(code)
    }

    pub const fn as_str(&self) -> &'static str {
        self.0
    }
}

impl std::fmt::Display for FeatureCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::fmt::Debug for FeatureCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateKind {
    Boolean,
    Number,
    Limit,
}

/// Where a gate's value is read: for the organization (our customer), or for one of its
/// tenants, which our catalog's conditions can tell apart (`tenant.environment`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateLevel {
    Organization,
    Tenant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateValue {
    Off,
    On,
    Count(u64),
    Unlimited,
}

/// A gate a module's feature sits behind, as the module declares it (ADR 0011 §3.13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureGate {
    pub code: FeatureCode,
    pub kind: GateKind,
    pub unit: Option<&'static str>,
    pub level: GateLevel,
    /// Read while our billing can't be asked.
    pub outage: GateValue,
    /// Read when our catalog doesn't know the code, so code can ship before it is configured.
    pub default: GateValue,
    /// Open wherever the module is in the edition, whatever the license says.
    pub bundled: bool,
}

impl FeatureGate {
    /// A boolean gate of the organization, closed by default and on outage.
    pub const fn new(code: FeatureCode) -> Self {
        Self {
            code,
            kind: GateKind::Boolean,
            unit: None,
            level: GateLevel::Organization,
            outage: GateValue::Off,
            default: GateValue::Off,
            bundled: false,
        }
    }

    /// Opened by the module being in the edition (`with_bundled_gates`).
    pub const fn bundled(code: FeatureCode) -> Self {
        Self {
            bundled: true,
            ..Self::new(code)
        }
    }

    /// A cap the caller counts, unlimited by default and on outage.
    pub const fn limit(code: FeatureCode) -> Self {
        Self {
            kind: GateKind::Limit,
            outage: GateValue::Unlimited,
            default: GateValue::Unlimited,
            ..Self::new(code)
        }
    }

    /// A number the caller applies; unset (`Off`) leaves the caller's own default.
    pub const fn number(code: FeatureCode, unit: &'static str) -> Self {
        Self {
            kind: GateKind::Number,
            unit: Some(unit),
            ..Self::new(code)
        }
    }

    /// Open unless the plan or license lists it closed, and open on outage: a free feature
    /// that stays revocable.
    pub const fn open_by_default(code: FeatureCode) -> Self {
        Self {
            outage: GateValue::On,
            default: GateValue::On,
            ..Self::new(code)
        }
    }

    pub const fn per_tenant(self) -> Self {
        Self {
            level: GateLevel::Tenant,
            ..self
        }
    }
}

/// The gates core checks, or that more than one module checks.
pub mod gates {
    use super::FeatureCode;

    /// Hides "Powered by Meteroid" from customer emails, portals, checkout and dashboards.
    pub const WHITELABEL: FeatureCode = FeatureCode::new("whitelabel");
    /// One invoice for several subscriptions or entities (the consolidation module).
    pub const INVOICE_CONSOLIDATION: FeatureCode = FeatureCode::new("invoice_consolidation");
    /// Detail pages attached to invoices (the annexes module).
    pub const INVOICE_ANNEXES: FeatureCode = FeatureCode::new("invoice_annexes");
    /// Issuing software licenses to customers.
    pub const LICENSING: FeatureCode = FeatureCode::new("licensing");
    /// Creating sandboxes, every preset and template; the one made at signup needs none.
    pub const ADMIN_SANDBOXES: FeatureCode = FeatureCode::new("admin_sandboxes");
    /// Creating QA and staging tenants; Development needs none.
    pub const STAGING_ENVIRONMENTS: FeatureCode = FeatureCode::new("staging_environments");
    /// Custom roles: creating, editing and assigning organization-defined roles.
    pub const RBAC: FeatureCode = FeatureCode::new("rbac");
    /// Churn-risk and expansion rosters, per-customer signals.
    pub const CUSTOMER_SIGNALS: FeatureCode = FeatureCode::new("customer_signals");
    /// Organization Single Sign-On (OIDC).
    pub const SSO: FeatureCode = FeatureCode::new("sso");
    /// Enabling or changing a wallet's automatic top-up (the usage-controls module).
    pub const AUTO_TOP_UPS: FeatureCode = FeatureCode::new("auto_top_ups");
    /// Introducing or changing a minimum commitment on a plan, subscription or quote (the
    /// commitments module). Billing the minimums already stored stays open.
    pub const MINIMUM_COMMITMENTS: FeatureCode = FeatureCode::new("minimum_commitments");
    /// Advanced quoting: several signers, purchase orders, revisions, line editing and
    /// discounts, templates, approvals, countersignatures, verified signatures, CRM deal links,
    /// quote documents and quote analytics.
    pub const CPQ: FeatureCode = FeatureCode::new("cpq");
    /// Credit products, credit units and portal top-ups of credit units.
    pub const CREDIT_PRICING: FeatureCode = FeatureCode::new("credit_pricing");
    /// Credit granted to one subscription, to usage only or to some products.
    pub const SCOPED_CREDIT: FeatureCode = FeatureCode::new("scoped_credit");
    /// The AI module: the gateway, model costs and margin by model.
    pub const AI_MONETIZATION: FeatureCode = FeatureCode::new("ai_monetization");
    /// The usage cost reads and the running total of a subscription's current period.
    pub const USAGE_COSTS: FeatureCode = FeatureCode::new("usage_costs");
    /// Setting a billable metric's usage breakdown key (the usage-breakdown module). Invoices
    /// keep breaking down by a key already stored.
    pub const USAGE_BREAKDOWN: FeatureCode = FeatureCode::new("usage_breakdown");
    /// Plan, add-on, seat and promo code changes from the customer portal.
    pub const PORTAL_SELF_SERVICE: FeatureCode = FeatureCode::new("portal_self_service");
    /// The per-kind settings, audiences, sender settings, test sends and copy of customer emails,
    /// and the copy of reminder steps.
    pub const CUSTOMER_EMAILS: FeatureCode = FeatureCode::new("customer_emails");
    /// The portal cancel flow, renewal notices of periods, end dates and cancellations (term
    /// renewals are noticed without it), and dunning policies.
    pub const RETENTION: FeatureCode = FeatureCode::new("retention");
    /// Plan, quote and subscription phases (the phases module).
    pub const MULTIPLE_PHASES: FeatureCode = FeatureCode::new("multiple_phases");
    /// A contract term on a quote or a subscription: its length, renewal, notice and uplift (the
    /// phases module, core on quotes).
    pub const CONTRACT_TERMS: FeatureCode = FeatureCode::new("contract_terms");
    /// What a term enforces past its dates: a lock-in, an early-termination fee, milestones.
    pub const ENFORCED_TERMS: FeatureCode = FeatureCode::new("enforced_terms");
    /// Finance › Exports and the billing exports (invoices and credit notes, AR aging, payments).
    pub const FINANCE_EXPORTS: FeatureCode = FeatureCode::new("finance_exports");
    /// Volume agreements and naming one on a quote (the volume-agreements module).
    pub const VOLUME_AGREEMENTS: FeatureCode = FeatureCode::new("volume_agreements");
}

/// Granted to everyone unless a plan or license turns it off. Read with `enabled(&gate)`, never
/// `is_enabled`, which reads a code upstream doesn't list as closed.
pub const FINANCE_EXPORTS_GATE: FeatureGate =
    FeatureGate::open_by_default(gates::FINANCE_EXPORTS).per_tenant();

/// The gates core declares itself: those no module owns.
pub static CORE_GATES: [FeatureGate; 2] = [
    FeatureGate::new(gates::STAGING_ENVIRONMENTS),
    FINANCE_EXPORTS_GATE,
];

pub const ALERT_DEFINITIONS_CODE: &str = "alert_definitions";
pub const PRODUCTION_TENANTS_CODE: &str = "production_tenants";
pub const TENANTS_CODE: &str = "tenants";
pub const INVOICING_ENTITIES_CODE: &str = "invoicing_entities";
pub const PRODUCT_LINES_CODE: &str = "product_lines";
pub const USAGE_COSTS_RATE_LIMIT_CODE: &str = "usage_costs_rate_limit";
pub const METERING_EPS_RATE_LIMIT_CODE: &str = "metering_eps_rate_limit";
pub const SUBSCRIPTION_BACKDATE_DAYS_CODE: &str = "subscription_backdate_days";
/// The cap on a tenant's alert definitions where no plan or license sets one: against abuse,
/// not a plan's limit.
pub const DEFAULT_FREE_TIER_ALERT_LIMIT: u32 = 100;

/// The caps and numbers core reads; limits are counted by the caller (`current_count`).
pub mod quotas {
    use super::{
        ALERT_DEFINITIONS_CODE, FeatureCode, FeatureGate, INVOICING_ENTITIES_CODE,
        METERING_EPS_RATE_LIMIT_CODE, PRODUCT_LINES_CODE, PRODUCTION_TENANTS_CODE,
        SUBSCRIPTION_BACKDATE_DAYS_CODE, TENANTS_CODE, USAGE_COSTS_RATE_LIMIT_CODE,
    };

    pub const ALERT_DEFINITIONS: FeatureGate =
        FeatureGate::limit(FeatureCode::new(ALERT_DEFINITIONS_CODE)).per_tenant();
    pub const PRODUCTION_TENANTS: FeatureGate =
        FeatureGate::limit(FeatureCode::new(PRODUCTION_TENANTS_CODE));
    /// Development, QA, staging and demo tenants; sandboxes and Production don't count.
    pub const TENANTS: FeatureGate = FeatureGate::limit(FeatureCode::new(TENANTS_CODE));
    pub const INVOICING_ENTITIES: FeatureGate =
        FeatureGate::limit(FeatureCode::new(INVOICING_ENTITIES_CODE)).per_tenant();
    /// A tenant's live product lines; archived ones don't count.
    pub const PRODUCT_LINES: FeatureGate =
        FeatureGate::limit(FeatureCode::new(PRODUCT_LINES_CODE)).per_tenant();
    /// The usage cost reads' rate; the limiter stays in code.
    pub const USAGE_COSTS_RATE_LIMIT: FeatureGate = FeatureGate::number(
        FeatureCode::new(USAGE_COSTS_RATE_LIMIT_CODE),
        "requests per minute",
    )
    .per_tenant();
    /// The events ingested per second; the limiter stays in code.
    pub const METERING_EPS_RATE_LIMIT: FeatureGate = FeatureGate::number(
        FeatureCode::new(METERING_EPS_RATE_LIMIT_CODE),
        "events per second",
    )
    .per_tenant();
    /// How far back a subscription created through the API may start and bill its past.
    pub const SUBSCRIPTION_BACKDATE_DAYS: FeatureGate =
        FeatureGate::number(FeatureCode::new(SUBSCRIPTION_BACKDATE_DAYS_CODE), "days").per_tenant();
}

/// Resolved entitlement for a single gate.
///
/// `limit`/`remaining` are populated only for limits (quota display); `config` only for
/// values, which drive policy rather than a gate.
#[derive(Clone, Debug)]
pub struct FeatureEntitlement {
    pub code: String,
    pub enabled: bool,
    pub limit: Option<Decimal>,
    pub remaining: Option<Decimal>,
    pub config: Option<serde_json::Value>,
    /// Where a metered limit's current window began, when its reset period tells: what a
    /// caller counting its own usage counts from.
    pub window_start: Option<chrono::DateTime<chrono::Utc>>,
}

impl FeatureEntitlement {
    fn on(code: FeatureCode) -> Self {
        Self {
            enabled: true,
            ..Self::off(code)
        }
    }
    fn off(code: FeatureCode) -> Self {
        Self {
            code: code.to_string(),
            enabled: false,
            limit: None,
            remaining: None,
            config: None,
            window_start: None,
        }
    }

    fn value(&self, kind: GateKind) -> GateValue {
        let count = |n: Decimal| match n.trunc().to_u64() {
            Some(n) => GateValue::Count(n),
            None if n.is_sign_negative() => GateValue::Off,
            None => GateValue::Unlimited,
        };
        let number = self.config.as_ref().and_then(config_decimal);
        match kind {
            GateKind::Boolean if self.enabled => GateValue::On,
            GateKind::Boolean => GateValue::Off,
            GateKind::Number => number.map_or(GateValue::Off, count),
            GateKind::Limit => match number.or(self.limit) {
                Some(n) => count(n),
                None if self.enabled => GateValue::Unlimited,
                None => GateValue::Off,
            },
        }
    }
}

/// The product of our catalog a feature belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureProduct {
    pub code: String,
    pub name: String,
    pub description: Option<String>,
}

/// What our catalog says of a feature: how it is named and described, its product, and its text
/// properties (`surface`, `visibility`, …).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogFeature {
    pub name: String,
    pub description: Option<String>,
    pub product: Option<FeatureProduct>,
    pub properties: BTreeMap<String, String>,
}

#[derive(Clone)]
enum Resolution {
    /// Every gate on: an operator organization, or a legacy license that predates entitlements.
    Open,
    /// Resolved from upstream — only codes matched from upstream feature names. `unlisted`:
    /// the codes our catalog hides while closed, rather than shows locked; `catalog`: what our
    /// catalog says of each feature code.
    Resolved {
        entitlements: Arc<Vec<FeatureEntitlement>>,
        unlisted: Arc<BTreeSet<String>>,
        catalog: Arc<BTreeMap<String, CatalogFeature>>,
    },
    /// Upstream errored: declared gates read their outage value, others are closed.
    Closed,
}

#[derive(Clone)]
pub struct ResolvedEntitlements(Resolution);

impl ResolvedEntitlements {
    /// Every gate on, including gates added later.
    pub fn open() -> Self {
        Self(Resolution::Open)
    }

    /// The upstream could not be asked.
    pub fn outage() -> Self {
        Self(Resolution::Closed)
    }

    /// Exactly the listed entitlements.
    pub fn from_entitlements(entitlements: Vec<FeatureEntitlement>) -> Self {
        Self(Resolution::Resolved {
            entitlements: Arc::new(entitlements),
            unlisted: Arc::default(),
            catalog: Arc::default(),
        })
    }

    /// `codes` are hidden while closed; an open or outage resolution lists nothing.
    pub fn with_unlisted(self, codes: impl IntoIterator<Item = String>) -> Self {
        match self.0 {
            Resolution::Resolved {
                entitlements,
                catalog,
                ..
            } => Self(Resolution::Resolved {
                entitlements,
                unlisted: Arc::new(codes.into_iter().collect()),
                catalog,
            }),
            resolution => Self(resolution),
        }
    }

    /// What our catalog says of each feature code; an open or outage resolution says nothing.
    pub fn with_catalog(self, catalog: impl IntoIterator<Item = (String, CatalogFeature)>) -> Self {
        match self.0 {
            Resolution::Resolved {
                entitlements,
                unlisted,
                ..
            } => Self(Resolution::Resolved {
                entitlements,
                unlisted,
                catalog: Arc::new(catalog.into_iter().collect()),
            }),
            resolution => Self(resolution),
        }
    }

    pub fn catalog_of(&self, code: &str) -> Option<&CatalogFeature> {
        match &self.0 {
            Resolution::Resolved { catalog, .. } => catalog.get(code),
            Resolution::Open | Resolution::Closed => None,
        }
    }

    pub fn product_of(&self, code: &str) -> Option<&FeatureProduct> {
        self.catalog_of(code)?.product.as_ref()
    }

    pub fn is_unlisted(&self, code: &str) -> bool {
        match &self.0 {
            Resolution::Resolved { unlisted, .. } => unlisted.contains(code),
            Resolution::Open | Resolution::Closed => false,
        }
    }

    /// The upstream could not be asked: nothing is known.
    pub fn is_outage(&self) -> bool {
        matches!(self.0, Resolution::Closed)
    }

    /// Every gate on, whatever a plan says.
    pub fn is_open(&self) -> bool {
        matches!(self.0, Resolution::Open)
    }

    /// `codes` read enabled; an outage stays closed.
    pub fn with_bundled(self, codes: &[FeatureCode]) -> Self {
        self.with_on(codes.iter().map(FeatureCode::as_str))
    }

    /// `codes` read enabled, as `with_bundled`, for codes a file names.
    pub fn with_on<'a>(self, codes: impl IntoIterator<Item = &'a str>) -> Self {
        let Resolution::Resolved {
            entitlements: listed,
            unlisted,
            catalog,
        } = &self.0
        else {
            return self;
        };
        let codes: Vec<&str> = codes.into_iter().collect();
        if codes.is_empty() {
            return self;
        }
        let mut v: Vec<FeatureEntitlement> = listed
            .iter()
            .filter(|e| !codes.contains(&e.code.as_str()))
            .cloned()
            .collect();
        v.extend(codes.iter().map(|code| FeatureEntitlement {
            code: (*code).to_owned(),
            enabled: true,
            limit: None,
            remaining: None,
            config: None,
            window_start: None,
        }));
        Self(Resolution::Resolved {
            entitlements: Arc::new(v),
            unlisted: unlisted.clone(),
            catalog: catalog.clone(),
        })
    }

    fn find(&self, code: &str) -> Option<&FeatureEntitlement> {
        match &self.0 {
            Resolution::Resolved { entitlements, .. } => {
                entitlements.iter().find(|e| e.code == code)
            }
            Resolution::Open | Resolution::Closed => None,
        }
    }

    pub fn is_enabled(&self, code: FeatureCode) -> bool {
        self.enabled(&FeatureGate::new(code))
    }

    pub fn get(&self, code: FeatureCode) -> FeatureEntitlement {
        match &self.0 {
            Resolution::Open => FeatureEntitlement::on(code),
            Resolution::Resolved { .. } => self
                .find(code.as_str())
                .cloned()
                .unwrap_or_else(|| FeatureEntitlement::off(code)),
            Resolution::Closed => FeatureEntitlement::off(code),
        }
    }

    /// A declared gate's value: its default when upstream doesn't know it, its outage value
    /// when upstream can't be asked.
    pub fn value(&self, gate: &FeatureGate) -> GateValue {
        match &self.0 {
            Resolution::Open => match gate.kind {
                GateKind::Boolean => GateValue::On,
                GateKind::Limit => GateValue::Unlimited,
                GateKind::Number => gate.default,
            },
            Resolution::Resolved { .. } => self
                .find(gate.code.as_str())
                .map_or(gate.default, |e| e.value(gate.kind)),
            Resolution::Closed => gate.outage,
        }
    }

    pub fn enabled(&self, gate: &FeatureGate) -> bool {
        self.value(gate) != GateValue::Off
    }

    /// A limit gate's cap, `None` when uncapped.
    pub fn limit_of(&self, gate: &FeatureGate) -> Option<u32> {
        match self.value(gate) {
            GateValue::Off => Some(0),
            GateValue::Count(n) => Some(n.min(u32::MAX as u64) as u32),
            GateValue::On | GateValue::Unlimited => None,
        }
    }

    /// A number gate's value, `None` when unset.
    pub fn number(&self, gate: &FeatureGate) -> Option<u64> {
        match self.value(gate) {
            GateValue::Count(n) => Some(n),
            _ => None,
        }
    }

    /// The entitlements of `gates`, as the gate list shows them.
    pub fn all_entitlements(&self, gates: &[FeatureGate]) -> Vec<FeatureEntitlement> {
        gates
            .iter()
            .map(|gate| FeatureEntitlement {
                enabled: self.enabled(gate),
                ..self.get(gate.code)
            })
            .collect()
    }

    /// The explicit cap set under `code`: a Number config, or a metered feature's limit.
    pub fn limit(&self, code: &str) -> Option<u32> {
        let e = self.find(code)?;
        e.config
            .as_ref()
            .and_then(config_decimal)
            .or(e.limit)?
            .trunc()
            .clamp(Decimal::ZERO, Decimal::from(u32::MAX))
            .to_u32()
    }

    /// Requests per minute a tenant of the org may make to the usage cost reads, when its plan
    /// sets a number; otherwise the instance's default applies.
    pub fn usage_costs_rate_limit(&self) -> Option<u64> {
        self.number(&quotas::USAGE_COSTS_RATE_LIMIT)
            .filter(|n| *n > 0)
    }

    /// Events per second a tenant of the org may ingest, when its plan sets a number; otherwise
    /// the instance's default applies.
    pub fn metering_eps_rate_limit(&self) -> Option<u64> {
        self.number(&quotas::METERING_EPS_RATE_LIMIT)
            .filter(|n| *n > 0)
    }

    /// Days back a subscription may start and bill its past: the plan's number, else the default.
    pub fn subscription_backdate_days(&self) -> u32 {
        self.number(&quotas::SUBSCRIPTION_BACKDATE_DAYS).map_or(
            meteroid_domain::subscription_start::DEFAULT_BACKDATE_DAYS,
            |n| n.min(u64::from(u32::MAX)) as u32,
        )
    }
}

#[doc(hidden)]
impl ResolvedEntitlements {
    pub fn with_enabled(codes: &[FeatureCode]) -> Self {
        let v = codes.iter().map(|c| FeatureEntitlement::on(*c)).collect();
        Self::from_entitlements(v)
    }
}

/// A Number config value, which upstream carries as a decimal string.
fn config_decimal(value: &serde_json::Value) -> Option<Decimal> {
    match value {
        serde_json::Value::Number(number) => number.to_string().parse().ok(),
        serde_json::Value::String(raw) => raw.trim().parse().ok(),
        _ => None,
    }
}

/// A gate for a request that names a tenant, not an organization (the customer portal), checked
/// per tenant like every other gate. A failed tenant lookup is an error, never an open gate.
pub async fn portal_gate_open(
    resolver: &dyn Entitlements,
    store: &Store,
    tenant_id: TenantId,
    code: FeatureCode,
) -> meteroid_domain::StoreResult<bool> {
    gate_open_for_tenant(resolver, store, tenant_id, code).await
}

/// What a plan or license unlocks inside the code an edition ships. The edition picks the
/// implementation; its module list decides what code ships at all.
#[async_trait::async_trait]
pub trait Entitlements: Send + Sync {
    async fn resolve(&self, org_id: OrganizationId) -> ResolvedEntitlements;

    /// `resolve` for one tenant, which per-tenant gates and their conditions need. Editions
    /// without per-tenant grants answer for the organization.
    async fn resolve_tenant(
        &self,
        org_id: OrganizationId,
        _tenant_id: TenantId,
    ) -> ResolvedEntitlements {
        self.resolve(org_id).await
    }

    /// `resolve_tenant` as if the tenant were in `environment`, which the conditions on it read.
    /// Editions whose grants don't depend on the environment answer as `resolve_tenant`.
    async fn resolve_tenant_as(
        &self,
        org_id: OrganizationId,
        tenant_id: TenantId,
        _environment: TenantEnvironmentEnum,
    ) -> ResolvedEntitlements {
        self.resolve_tenant(org_id, tenant_id).await
    }

    /// The cap of a limit gate (the tenant's, for a per-tenant gate), or `None` when uncapped.
    async fn limit(
        &self,
        org_id: OrganizationId,
        tenant_id: Option<TenantId>,
        gate: &FeatureGate,
    ) -> Option<u32> {
        match (gate.level, tenant_id) {
            (GateLevel::Tenant, Some(tenant_id)) => self.resolve_tenant(org_id, tenant_id).await,
            _ => self.resolve(org_id).await,
        }
        .limit_of(gate)
    }

    /// Drops what was read of the organization's grants, changed elsewhere (a plan bought): the
    /// next read asks again.
    async fn forget(&self, _org_id: OrganizationId) {}
}

pub fn with_bundled_gates(
    inner: Arc<dyn Entitlements>,
    gates: &[FeatureGate],
) -> Arc<dyn Entitlements> {
    let codes: Vec<FeatureCode> = gates.iter().filter(|g| g.bundled).map(|g| g.code).collect();
    if codes.is_empty() {
        return inner;
    }
    Arc::new(BundledEntitlements { inner, codes })
}

struct BundledEntitlements {
    inner: Arc<dyn Entitlements>,
    codes: Vec<FeatureCode>,
}

#[async_trait::async_trait]
impl Entitlements for BundledEntitlements {
    async fn resolve(&self, org_id: OrganizationId) -> ResolvedEntitlements {
        self.inner.resolve(org_id).await.with_bundled(&self.codes)
    }

    async fn resolve_tenant(
        &self,
        org_id: OrganizationId,
        tenant_id: TenantId,
    ) -> ResolvedEntitlements {
        self.inner
            .resolve_tenant(org_id, tenant_id)
            .await
            .with_bundled(&self.codes)
    }

    async fn resolve_tenant_as(
        &self,
        org_id: OrganizationId,
        tenant_id: TenantId,
        environment: TenantEnvironmentEnum,
    ) -> ResolvedEntitlements {
        self.inner
            .resolve_tenant_as(org_id, tenant_id, environment)
            .await
            .with_bundled(&self.codes)
    }

    async fn limit(
        &self,
        org_id: OrganizationId,
        tenant_id: Option<TenantId>,
        gate: &FeatureGate,
    ) -> Option<u32> {
        self.inner.limit(org_id, tenant_id, gate).await
    }

    async fn forget(&self, org_id: OrganizationId) {
        self.inner.forget(org_id).await
    }
}

/// The OSS edition: no license and no gated feature, so every gate core checks is closed but
/// its environments. Like its single organization, its tenants (one Production, one Development,
/// the sandbox), one invoicing entity and one product line per tenant are the edition's, not a cap.
pub struct OssEntitlements;

#[async_trait::async_trait]
impl Entitlements for OssEntitlements {
    async fn resolve(&self, _org_id: OrganizationId) -> ResolvedEntitlements {
        ResolvedEntitlements::with_enabled(&[gates::STAGING_ENVIRONMENTS])
    }

    async fn limit(
        &self,
        _org_id: OrganizationId,
        _tenant_id: Option<TenantId>,
        gate: &FeatureGate,
    ) -> Option<u32> {
        [
            quotas::PRODUCTION_TENANTS.code,
            quotas::TENANTS.code,
            quotas::INVOICING_ENTITIES.code,
            quotas::PRODUCT_LINES.code,
        ]
        .contains(&gate.code)
        .then_some(1)
    }
}

/// Whether a gate is open for the tenant: per-tenant gates are decided by their conditions on it.
pub async fn tenant_gate_open(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    code: FeatureCode,
) -> bool {
    resolver
        .resolve_tenant(org_id, tenant_id)
        .await
        .is_enabled(code)
}

/// Refuses a finance export unless the tenant holds `finance_exports`.
pub async fn ensure_finance_exports(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
) -> Result<(), tonic::Status> {
    if resolver
        .resolve_tenant(org_id, tenant_id)
        .await
        .enabled(&FINANCE_EXPORTS_GATE)
    {
        return Ok(());
    }
    Err(tonic::Status::permission_denied(
        "Exports are not included in your plan",
    ))
}

/// `tenant_gate_open` when only the tenant is known: its organization is looked up, and a failed
/// lookup is an error, never an open gate.
pub async fn gate_open_for_tenant(
    resolver: &dyn Entitlements,
    store: &Store,
    tenant_id: TenantId,
    code: FeatureCode,
) -> meteroid_domain::StoreResult<bool> {
    use meteroid_store::repositories::tenants::TenantInterface;

    let tenant = store.find_tenant_by_id(tenant_id).await?;
    Ok(tenant_gate_open(resolver, tenant.organization.id, tenant_id, code).await)
}

/// Refuses one more of a limit gate when `current_count`, counted by the caller, reaches the
/// cap; `Err` carries the cap.
pub async fn check_count(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: Option<TenantId>,
    gate: &FeatureGate,
    current_count: usize,
) -> Result<(), u32> {
    match resolver.limit(org_id, tenant_id, gate).await {
        Some(limit) if current_count >= limit as usize => Err(limit),
        _ => Ok(()),
    }
}

/// Refuses subscriptions starting too far from today, or billing a past longer than the tenant's
/// `subscription_backdate_days` (`meteroid_domain::subscription_start`).
pub async fn check_subscription_starts<'a>(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    subscriptions: impl IntoIterator<Item = &'a meteroid_domain::subscriptions::SubscriptionNew>,
) -> Result<(), String> {
    let backdate_days = resolver
        .resolve_tenant(org_id, tenant_id)
        .await
        .subscription_backdate_days();
    let today = common_clock::now().date_naive();
    subscriptions.into_iter().try_for_each(|sub| {
        meteroid_domain::subscription_start::check_start(
            sub.start_date,
            sub.billing_start_date,
            sub.skip_past_invoices,
            today,
            backdate_days,
        )
    })
}

/// The org's `production_tenants` limit, which the store counts again in the transaction that
/// adds a Production tenant; `None` when unlimited.
pub async fn production_tenant_limit(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
) -> Option<u32> {
    resolver
        .limit(org_id, None, &quotas::PRODUCTION_TENANTS)
        .await
}

/// The tenants the org's plan lets it hold, which the store counts again in the transaction
/// that adds one.
pub async fn tenant_limits(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
) -> meteroid_domain::TenantLimits {
    meteroid_domain::TenantLimits {
        production: production_tenant_limit(resolver, org_id).await,
        workspace: resolver.limit(org_id, None, &quotas::TENANTS).await,
    }
}

/// Refuses a Production tenant past the org's `production_tenants` limit.
pub async fn ensure_production_tenant_allowed(
    resolver: &dyn Entitlements,
    store: &Store,
    org_id: OrganizationId,
) -> Result<(), tonic::Status> {
    use meteroid_store::repositories::OrganizationsInterface;

    let count = store
        .get_organizations_with_tenants_by_id(org_id)
        .await
        .map_err(|e| tonic::Status::internal(format!("Failed to count tenants: {e}")))?
        .tenants
        .iter()
        .filter(|t| t.environment == TenantEnvironmentEnum::Production && t.archived_at.is_none())
        .count();
    check_count(resolver, org_id, None, &quotas::PRODUCTION_TENANTS, count)
        .await
        .map_err(|limit| {
            tonic::Status::resource_exhausted(if store.instance.is_non_production() {
                "This instance's license is for non-production use: it allows no Production tenant"
                    .to_string()
            } else {
                format!("This organization can hold up to {limit} Production tenant(s)")
            })
        })
}

/// Refuses an invoicing entity past the `invoicing_entities` limit. Tenants already past it
/// keep the entities they have.
pub async fn ensure_invoicing_entity_allowed(
    resolver: &dyn Entitlements,
    store: &Store,
    org_id: OrganizationId,
    tenant_id: TenantId,
) -> Result<(), tonic::Status> {
    use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;

    let count = store
        .list_invoicing_entities(tenant_id)
        .await
        .map_err(|e| tonic::Status::internal(format!("Failed to count invoicing entities: {e}")))?
        .len();
    check_count(
        resolver,
        org_id,
        Some(tenant_id),
        &quotas::INVOICING_ENTITIES,
        count,
    )
    .await
    .map_err(|limit| {
        tonic::Status::resource_exhausted(format!(
            "This organization can hold up to {limit} invoicing entit{} per tenant",
            if limit == 1 { "y" } else { "ies" }
        ))
    })
}

/// Refuses a product line, created or unarchived, past the `product_lines` limit. Tenants already
/// past it keep the lines they have.
pub async fn ensure_product_line_allowed(
    resolver: &dyn Entitlements,
    store: &Store,
    org_id: OrganizationId,
    tenant_id: TenantId,
) -> Result<(), tonic::Status> {
    use meteroid_store::repositories::product_families::ProductFamilyInterface;

    let count = store
        .count_live_product_families(tenant_id)
        .await
        .map_err(|e| tonic::Status::internal(format!("Failed to count product lines: {e}")))?;
    check_count(
        resolver,
        org_id,
        Some(tenant_id),
        &quotas::PRODUCT_LINES,
        count,
    )
    .await
    .map_err(|limit| {
        tonic::Status::permission_denied(format!(
            "This organization can hold up to {limit} product line{} per tenant",
            if limit == 1 { "" } else { "s" }
        ))
    })
}

pub const MINIMUM_COMMITMENTS_NOT_IN_PLAN: &str =
    "Minimum commitments are not enabled for this organization.";

/// Whether the tenant may introduce or change minimum commitments. Without the gate a write may
/// still keep the stored minimum, so editing existing data survives a downgrade.
pub async fn minimum_commitments_open(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
) -> bool {
    tenant_gate_open(resolver, org_id, tenant_id, gates::MINIMUM_COMMITMENTS).await
}

pub fn minimum_commitments_refused() -> tonic::Status {
    tonic::Status::permission_denied(MINIMUM_COMMITMENTS_NOT_IN_PLAN)
}

pub const QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN: &str =
    "Quotes with more than one signer are not enabled for this organization.";
pub const SCOPED_CREDIT_NOT_IN_PLAN: &str = "Scoped credit is not enabled for this organization.";
pub const CREDIT_PRICING_NOT_IN_PLAN: &str =
    "Credit packs, credit units and scoped credit are not enabled for this organization.";
pub const PORTAL_SELF_SERVICE_NOT_IN_PLAN: &str =
    "Changing a subscription from the portal is not available; please contact your provider";
pub const CUSTOMER_EMAILS_NOT_IN_PLAN: &str = "Customer email customization is not in your plan";
pub const INVOICE_CONSOLIDATION_NOT_IN_PLAN: &str = "Invoice consolidation is not in your plan";
pub const INVOICE_ANNEXES_NOT_IN_PLAN: &str = "Invoice annexes are not in your plan";
pub const AI_MONETIZATION_NOT_IN_PLAN: &str = "AI Monetization is not in your plan";
pub const MULTIPLE_PHASES_NOT_IN_PLAN: &str = "Multiple phases are not in your plan";
pub const QUOTE_PURCHASE_ORDERS_NOT_IN_PLAN: &str =
    "Purchase orders on quotes are not enabled for this organization.";
pub const USAGE_BREAKDOWN_NOT_IN_PLAN: &str =
    "Usage breakdowns are not enabled for this organization.";

/// Refuses setting a metric's breakdown key without the gate, unless it is the key `stored`.
/// Keeping or removing the key stays open, so a metric stays editable after a downgrade.
pub async fn ensure_usage_breakdown_allowed(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    requested: Option<&str>,
    stored: Option<&str>,
) -> Result<(), tonic::Status> {
    let requested = normalize_usage_breakdown_key(requested.map(str::to_owned));
    let changes = requested.is_some() && requested.as_deref() != stored;
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::USAGE_BREAKDOWN,
        changes,
        USAGE_BREAKDOWN_NOT_IN_PLAN,
    )
    .await
}

pub const CPQ_NOT_IN_PLAN: &str = "CPQ is not in your plan";

pub async fn ensure_credit_pricing_allowed(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    introduces: bool,
) -> Result<(), tonic::Status> {
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::CREDIT_PRICING,
        introduces,
        CREDIT_PRICING_NOT_IN_PLAN,
    )
    .await
}

pub const CREDIT_LIMITS_NOT_IN_PLAN: &str = "Limits counted from a credit balance read credit units, which are not enabled for this organization.";

/// A limit counted from a credit balance needs the credit units the credit pricing gate opens.
pub async fn ensure_credit_limits_allowed(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    introduces: bool,
) -> Result<(), tonic::Status> {
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::CREDIT_PRICING,
        introduces,
        CREDIT_LIMITS_NOT_IN_PLAN,
    )
    .await
}

pub async fn ensure_portal_self_service(
    resolver: &dyn Entitlements,
    store: &Store,
    tenant_id: TenantId,
) -> Result<(), tonic::Status> {
    let open = portal_gate_open(resolver, store, tenant_id, gates::PORTAL_SELF_SERVICE)
        .await
        .map_err(|e| tonic::Status::internal(format!("Failed to resolve features: {e}")))?;
    if open {
        Ok(())
    } else {
        Err(tonic::Status::permission_denied(
            PORTAL_SELF_SERVICE_NOT_IN_PLAN,
        ))
    }
}

/// Refuses a change behind `code` unless the tenant holds it.
pub async fn ensure_change_allowed(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    code: FeatureCode,
    changes: bool,
    refusal: &'static str,
) -> Result<(), tonic::Status> {
    if !changes || tenant_gate_open(resolver, org_id, tenant_id, code).await {
        return Ok(());
    }
    Err(tonic::Status::permission_denied(refusal))
}

/// Refuses phases setting a minimum amount `stored` does not, without `minimum_commitments`.
pub async fn ensure_phase_minimums_allowed(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    asked: &[&PhaseTerms],
    stored: &[&PhaseTerms],
) -> Result<(), tonic::Status> {
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::MINIMUM_COMMITMENTS,
        introduces_minimum(asked.iter().copied(), stored),
        MINIMUM_COMMITMENTS_NOT_IN_PLAN,
    )
    .await
}

/// A quote's schedule against its gates: phases `multiple_phases`, a term `contract_terms`,
/// a lock-in or termination fee `enforced_terms`, a phase minimum not in `stored`
/// `minimum_commitments`.
pub async fn ensure_schedule_allowed(
    resolver: &dyn Entitlements,
    org_id: OrganizationId,
    tenant_id: TenantId,
    schedule: Option<&meteroid_domain::quotes::QuoteSchedule>,
    stored: &[PlanPhaseTemplate],
) -> Result<(), tonic::Status> {
    let Some(schedule) = schedule else {
        return Ok(());
    };
    let kept: Vec<&PhaseTerms> = stored.iter().map(|phase| &phase.terms).collect();
    ensure_phase_minimums_allowed(
        resolver,
        org_id,
        tenant_id,
        &schedule
            .phases
            .iter()
            .map(|phase| &phase.terms)
            .collect::<Vec<_>>(),
        &kept,
    )
    .await?;
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::MULTIPLE_PHASES,
        !schedule.phases.is_empty(),
        "Quote phases are not available for your plan",
    )
    .await?;
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::CONTRACT_TERMS,
        schedule.term.is_some(),
        "Contract terms are not available for your plan",
    )
    .await?;
    ensure_change_allowed(
        resolver,
        org_id,
        tenant_id,
        gates::ENFORCED_TERMS,
        schedule
            .term
            .as_ref()
            .is_some_and(|term| !term.cancellation.is_anytime()),
        "Lock-ins and early-termination fees are not available for your plan",
    )
    .await
}

/// [`gates::WHITELABEL`] hides "Powered by Meteroid" from customer emails, portals, checkout and
/// dashboards.
#[async_trait::async_trait]
pub trait WhitelabelResolver: Send + Sync {
    async fn is_whitelabel(&self, tenant_id: TenantId) -> bool;
}

/// Tenant → organization (cached lookup), then the org-keyed `resolve`; a lookup error fails
/// closed (footer shown).
pub struct EntitlementsWhitelabelResolver {
    store: Arc<Store>,
    features: Arc<dyn Entitlements>,
}

impl EntitlementsWhitelabelResolver {
    pub fn new(store: Arc<Store>, features: Arc<dyn Entitlements>) -> Self {
        Self { store, features }
    }
}

#[async_trait::async_trait]
impl WhitelabelResolver for EntitlementsWhitelabelResolver {
    async fn is_whitelabel(&self, tenant_id: TenantId) -> bool {
        is_whitelabel(self.features.as_ref(), &self.store, tenant_id).await
    }
}

/// Whether the tenant's organization hides Meteroid's branding; a lookup error shows it.
pub async fn is_whitelabel(
    features: &dyn Entitlements,
    store: &Store,
    tenant_id: TenantId,
) -> bool {
    use meteroid_store::repositories::tenants::TenantInterface;

    match store.find_tenant_by_id(tenant_id).await {
        Ok(t) => features
            .resolve(t.organization.id)
            .await
            .is_enabled(gates::WHITELABEL),
        Err(e) => {
            tracing::warn!("whitelabel check failed for {}: {:?}", tenant_id, e);
            false
        }
    }
}

/// Tests and `run_once_send_email`: never whitelabel.
pub struct NoWhitelabel;

#[async_trait::async_trait]
impl WhitelabelResolver for NoWhitelabel {
    async fn is_whitelabel(&self, _tenant_id: TenantId) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;
    use serde_json::json;

    const AUDIT_LOG: FeatureCode = FeatureCode::new("audit_log");
    const MFA_POLICY: FeatureCode = FeatureCode::new("mfa_policy");
    const ANALYTICS: FeatureGate = FeatureGate::new(FeatureCode::new("analytics")).per_tenant();

    const CHECKED_BY_CORE: [FeatureCode; 19] = [
        gates::CPQ,
        gates::CREDIT_PRICING,
        gates::SCOPED_CREDIT,
        gates::AI_MONETIZATION,
        gates::CUSTOMER_EMAILS,
        gates::PORTAL_SELF_SERVICE,
        gates::MULTIPLE_PHASES,
        gates::WHITELABEL,
        gates::INVOICE_CONSOLIDATION,
        gates::INVOICE_ANNEXES,
        gates::LICENSING,
        gates::ADMIN_SANDBOXES,
        gates::STAGING_ENVIRONMENTS,
        gates::RBAC,
        gates::CUSTOMER_SIGNALS,
        gates::SSO,
        gates::AUTO_TOP_UPS,
        gates::MINIMUM_COMMITMENTS,
        gates::USAGE_COSTS,
    ];

    fn entry(code: &str) -> FeatureEntitlement {
        FeatureEntitlement {
            code: code.to_string(),
            enabled: true,
            limit: None,
            remaining: None,
            config: None,
            window_start: None,
        }
    }

    fn resolved(entries: Vec<FeatureEntitlement>) -> ResolvedEntitlements {
        ResolvedEntitlements::from_entitlements(entries)
    }

    fn with_config(code: &str, value: serde_json::Value) -> ResolvedEntitlements {
        resolved(vec![FeatureEntitlement {
            enabled: false,
            config: Some(value),
            ..entry(code)
        }])
    }

    #[test]
    fn a_code_reads_as_the_string_it_is_stored_as() {
        assert_eq!(gates::WHITELABEL.to_string(), "whitelabel");
        assert_eq!(gates::CUSTOMER_SIGNALS.as_str(), "customer_signals");
        assert_eq!(format!("{:?}", gates::ADMIN_SANDBOXES), "admin_sandboxes");
        assert_eq!(FeatureCode::new("rbac"), gates::RBAC);
    }

    #[test]
    fn declarations_carry_kind_level_unit_and_their_outage_and_default_values() {
        assert_eq!(
            FeatureGate::new(AUDIT_LOG),
            FeatureGate {
                code: AUDIT_LOG,
                kind: GateKind::Boolean,
                unit: None,
                level: GateLevel::Organization,
                outage: GateValue::Off,
                default: GateValue::Off,
                bundled: false,
            }
        );
        assert_eq!(ANALYTICS.level, GateLevel::Tenant);
        assert_eq!(ANALYTICS.kind, GateKind::Boolean);

        for cap in [
            quotas::ALERT_DEFINITIONS,
            quotas::PRODUCTION_TENANTS,
            quotas::TENANTS,
            quotas::INVOICING_ENTITIES,
            quotas::PRODUCT_LINES,
        ] {
            assert_eq!(cap.kind, GateKind::Limit, "{:?}", cap.code);
            assert_eq!(cap.outage, GateValue::Unlimited, "{:?}", cap.code);
            assert_eq!(cap.default, GateValue::Unlimited, "{:?}", cap.code);
        }
        assert_eq!(quotas::ALERT_DEFINITIONS.level, GateLevel::Tenant);
        assert_eq!(quotas::PRODUCTION_TENANTS.level, GateLevel::Organization);
        assert_eq!(quotas::TENANTS.level, GateLevel::Organization);
        assert_eq!(quotas::INVOICING_ENTITIES.level, GateLevel::Tenant);
        assert_eq!(quotas::PRODUCT_LINES.level, GateLevel::Tenant);

        let rate = quotas::USAGE_COSTS_RATE_LIMIT;
        assert_eq!(rate.kind, GateKind::Number);
        assert_eq!(rate.unit, Some("requests per minute"));
        assert_eq!(rate.outage, GateValue::Off);

        let eps = quotas::METERING_EPS_RATE_LIMIT;
        assert_eq!(eps.kind, GateKind::Number);
        assert_eq!(eps.unit, Some("events per second"));
        assert_eq!(eps.outage, GateValue::Off);
    }

    #[test]
    fn an_outage_reads_the_declared_outage_values() {
        let outage = ResolvedEntitlements::outage();
        assert!(outage.is_outage());
        assert!(!outage.enabled(&ANALYTICS));
        assert_eq!(outage.limit_of(&quotas::PRODUCTION_TENANTS), None);
        assert_eq!(outage.number(&quotas::USAGE_COSTS_RATE_LIMIT), None);
        assert!(!outage.is_enabled(AUDIT_LOG));
        assert!(!ResolvedEntitlements::open().is_outage());
    }

    #[test]
    fn finance_exports_are_open_unless_listed_closed() {
        assert!(resolved(vec![]).enabled(&FINANCE_EXPORTS_GATE));
        assert!(ResolvedEntitlements::outage().enabled(&FINANCE_EXPORTS_GATE));
        assert!(ResolvedEntitlements::open().enabled(&FINANCE_EXPORTS_GATE));
        let revoked = resolved(vec![FeatureEntitlement {
            enabled: false,
            ..entry("finance_exports")
        }]);
        assert!(!revoked.enabled(&FINANCE_EXPORTS_GATE));
        assert!(CORE_GATES.contains(&FINANCE_EXPORTS_GATE));
    }

    #[test]
    fn a_gate_unknown_upstream_reads_its_default() {
        let empty = resolved(vec![]);
        assert!(!empty.enabled(&ANALYTICS));
        assert_eq!(empty.limit_of(&quotas::INVOICING_ENTITIES), None);
        assert_eq!(empty.value(&quotas::USAGE_COSTS_RATE_LIMIT), GateValue::Off);
    }

    #[test]
    fn limits_read_a_number_an_amount_unlimited_or_off() {
        let cap = &quotas::INVOICING_ENTITIES;
        let read = |e: FeatureEntitlement| resolved(vec![e]).limit_of(cap);
        let code = INVOICING_ENTITIES_CODE;
        assert_eq!(
            read(FeatureEntitlement {
                limit: Some(Decimal::from(4)),
                ..entry(code)
            }),
            Some(4)
        );
        assert_eq!(read(entry(code)), None);
        assert_eq!(
            read(FeatureEntitlement {
                enabled: false,
                ..entry(code)
            }),
            Some(0)
        );
        assert_eq!(
            read(FeatureEntitlement {
                config: Some(json!("2.9")),
                ..entry(code)
            }),
            Some(2)
        );
        assert_eq!(
            read(FeatureEntitlement {
                config: Some(json!("-1")),
                ..entry(code)
            }),
            Some(0)
        );
        assert_eq!(ResolvedEntitlements::open().limit_of(cap), None);
    }

    #[test]
    fn a_creation_cap_reads_a_number_config_or_a_metered_limit() {
        let number =
            |value| with_config(INVOICING_ENTITIES_CODE, value).limit(INVOICING_ENTITIES_CODE);
        assert_eq!(number(json!("3")), Some(3));
        assert_eq!(number(json!(2)), Some(2));
        assert_eq!(number(json!("2.9")), Some(2));
        assert_eq!(number(json!("-1")), Some(0));
        assert_eq!(number(json!({"production": 1})), None);

        let metered = resolved(vec![FeatureEntitlement {
            limit: Some(Decimal::from(4)),
            ..entry(PRODUCTION_TENANTS_CODE)
        }]);
        assert_eq!(metered.limit(PRODUCTION_TENANTS_CODE), Some(4));
        assert_eq!(metered.limit(INVOICING_ENTITIES_CODE), None);
    }

    #[test]
    fn metering_eps_rate_limit_reads_a_positive_number_and_defaults_otherwise() {
        let limit =
            |value| with_config(METERING_EPS_RATE_LIMIT_CODE, value).metering_eps_rate_limit();
        assert_eq!(limit(json!("20000")), Some(20_000));
        assert_eq!(limit(json!(50_000)), Some(50_000));
        assert_eq!(limit(json!("0")), None);
        assert_eq!(limit(json!("-5")), None);
        assert_eq!(
            with_config(USAGE_COSTS_RATE_LIMIT_CODE, json!("10")).metering_eps_rate_limit(),
            None
        );
        assert_eq!(
            ResolvedEntitlements::outage().metering_eps_rate_limit(),
            None
        );
    }

    #[test]
    fn usage_costs_rate_limit_reads_a_positive_number_and_defaults_otherwise() {
        let limit =
            |value| with_config(USAGE_COSTS_RATE_LIMIT_CODE, value).usage_costs_rate_limit();
        assert_eq!(limit(json!("1200")), Some(1200));
        assert_eq!(limit(json!(" 90.7 ")), Some(90));
        assert_eq!(limit(json!(300)), Some(300));
        assert_eq!(limit(json!(90.7)), Some(90));
        assert_eq!(limit(json!("0")), None);
        assert_eq!(limit(json!("-5")), None);
        assert_eq!(limit(json!({"production": 10})), None);
        assert_eq!(
            with_config("other", json!("10")).usage_costs_rate_limit(),
            None
        );
        assert_eq!(ResolvedEntitlements::open().usage_costs_rate_limit(), None);
        assert_eq!(
            ResolvedEntitlements::outage().usage_costs_rate_limit(),
            None
        );
    }

    #[test]
    fn unlisted_codes_survive_bundling_and_only_a_resolution_has_them() {
        let security = FeatureProduct {
            code: "security".to_owned(),
            name: "Security".to_owned(),
            description: None,
        };
        let audit_log = CatalogFeature {
            name: "Audit log".to_owned(),
            description: None,
            product: Some(security.clone()),
            properties: BTreeMap::from([("surface".to_owned(), "app".to_owned())]),
        };
        let resolved = resolved(vec![entry("audit_log")])
            .with_catalog([("audit_log".to_owned(), audit_log.clone())])
            .with_unlisted(["admin_sandboxes".to_owned()])
            .with_bundled(&[gates::RBAC]);
        assert_eq!(resolved.product_of("audit_log"), Some(&security));
        assert_eq!(resolved.product_of("rbac"), None);
        assert!(
            ResolvedEntitlements::open()
                .with_catalog([("audit_log".to_owned(), audit_log)])
                .product_of("audit_log")
                .is_none()
        );
        assert!(resolved.is_unlisted("admin_sandboxes"));
        assert!(!resolved.is_unlisted("audit_log"));
        assert!(resolved.is_enabled(gates::RBAC));
        let unlisted = || ["admin_sandboxes".to_owned()];
        assert!(
            !ResolvedEntitlements::open()
                .with_unlisted(unlisted())
                .is_unlisted("admin_sandboxes")
        );
        assert!(
            !ResolvedEntitlements::outage()
                .with_unlisted(unlisted())
                .is_unlisted("admin_sandboxes")
        );
    }

    #[test]
    fn the_listed_gates_are_exactly_the_declared_ones() {
        let gates = [
            ANALYTICS,
            FeatureGate::new(AUDIT_LOG),
            FeatureGate::new(MFA_POLICY),
        ];
        let out = resolved(vec![entry("audit_log"), entry("whitelabel")]).all_entitlements(&gates);
        let listed: Vec<(&str, bool)> = out.iter().map(|e| (e.code.as_str(), e.enabled)).collect();
        assert_eq!(
            listed,
            [
                ("analytics", false),
                ("audit_log", true),
                ("mfa_policy", false)
            ]
        );
    }

    #[test]
    fn map_lookup_respects_enabled_open_and_closed() {
        let r = resolved(vec![
            entry("audit_log"),
            FeatureEntitlement {
                enabled: false,
                ..entry("mfa_policy")
            },
        ]);
        assert!(r.is_enabled(AUDIT_LOG));
        assert!(!r.is_enabled(MFA_POLICY));
        assert!(!resolved(vec![]).is_enabled(AUDIT_LOG));
        assert!(ResolvedEntitlements::open().is_enabled(FeatureCode::new("a_gate_added_later")));
        assert!(!ResolvedEntitlements::outage().is_enabled(AUDIT_LOG));
    }

    struct PerTenant;

    #[async_trait::async_trait]
    impl Entitlements for PerTenant {
        async fn resolve(&self, _: OrganizationId) -> ResolvedEntitlements {
            resolved(vec![FeatureEntitlement {
                limit: Some(Decimal::from(5)),
                ..entry(INVOICING_ENTITIES_CODE)
            }])
        }

        async fn resolve_tenant(&self, _: OrganizationId, _: TenantId) -> ResolvedEntitlements {
            resolved(vec![
                FeatureEntitlement {
                    limit: Some(Decimal::from(2)),
                    ..entry(INVOICING_ENTITIES_CODE)
                },
                entry("analytics"),
            ])
        }
    }

    #[tokio::test]
    async fn a_per_tenant_gate_reads_the_tenant_and_the_caller_passes_its_count() {
        let (org, tenant) = (OrganizationId::new(), TenantId::new());
        let cap = &quotas::INVOICING_ENTITIES;
        assert_eq!(PerTenant.limit(org, Some(tenant), cap).await, Some(2));
        assert_eq!(PerTenant.limit(org, None, cap).await, Some(5));
        assert_eq!(
            PerTenant
                .limit(org, Some(tenant), &quotas::PRODUCTION_TENANTS)
                .await,
            None
        );
        assert_eq!(
            check_count(&PerTenant, org, Some(tenant), cap, 1).await,
            Ok(())
        );
        assert_eq!(
            check_count(&PerTenant, org, Some(tenant), cap, 2).await,
            Err(2)
        );
        assert!(tenant_gate_open(&PerTenant, org, tenant, ANALYTICS.code).await);
        assert!(!PerTenant.resolve(org).await.enabled(&ANALYTICS));
    }

    #[tokio::test]
    async fn oss_closes_every_gate_but_its_environments_and_holds_one_production_tenant_and_entity()
    {
        let (org, tenant) = (OrganizationId::new(), TenantId::new());
        let r = OssEntitlements.resolve(org).await;
        for code in CHECKED_BY_CORE {
            assert_eq!(
                r.is_enabled(code),
                code == gates::STAGING_ENVIRONMENTS,
                "{code:?}"
            );
        }
        assert!(r.enabled(&FINANCE_EXPORTS_GATE));
        assert!(!r.is_outage());
        assert_eq!(
            OssEntitlements
                .limit(org, Some(tenant), &quotas::ALERT_DEFINITIONS)
                .await,
            None
        );
        assert_eq!(
            OssEntitlements
                .limit(org, Some(tenant), &quotas::INVOICING_ENTITIES)
                .await,
            Some(1)
        );
        assert_eq!(
            OssEntitlements
                .limit(org, Some(tenant), &quotas::PRODUCT_LINES)
                .await,
            Some(1)
        );
        assert_eq!(
            OssEntitlements
                .limit(org, None, &quotas::PRODUCTION_TENANTS)
                .await,
            Some(1)
        );
        assert_eq!(
            OssEntitlements.limit(org, None, &quotas::TENANTS).await,
            Some(1),
            "its Development tenant"
        );
    }

    #[test]
    fn a_bundled_gate_opens_whatever_the_license_lists() {
        let r = resolved(vec![
            FeatureEntitlement {
                enabled: false,
                ..entry("audit_log")
            },
            entry("mfa_policy"),
        ])
        .with_bundled(&[AUDIT_LOG]);
        assert!(r.is_enabled(AUDIT_LOG));
        assert!(r.is_enabled(MFA_POLICY));
        assert!(!r.enabled(&ANALYTICS));
        assert!(
            resolved(vec![])
                .with_bundled(&[AUDIT_LOG])
                .is_enabled(AUDIT_LOG)
        );
        assert!(
            !ResolvedEntitlements::outage()
                .with_bundled(&[AUDIT_LOG])
                .is_enabled(AUDIT_LOG)
        );
    }

    #[tokio::test]
    async fn only_bundled_gates_are_opened_by_the_wrapper() {
        let (org, tenant) = (OrganizationId::new(), TenantId::new());
        let gates = [
            FeatureGate::bundled(AUDIT_LOG),
            FeatureGate::new(MFA_POLICY),
        ];
        let resolver = with_bundled_gates(Arc::new(PerTenant), &gates);
        assert!(resolver.resolve(org).await.is_enabled(AUDIT_LOG));
        assert!(!resolver.resolve(org).await.is_enabled(MFA_POLICY));
        let t = resolver.resolve_tenant(org, tenant).await;
        assert!(t.is_enabled(AUDIT_LOG) && t.enabled(&ANALYTICS));
        assert_eq!(
            resolver
                .limit(org, Some(tenant), &quotas::INVOICING_ENTITIES)
                .await,
            Some(2)
        );
        let oss = with_bundled_gates(Arc::new(OssEntitlements), &gates);
        assert_eq!(
            oss.limit(org, None, &quotas::PRODUCTION_TENANTS).await,
            Some(1)
        );
    }
}
