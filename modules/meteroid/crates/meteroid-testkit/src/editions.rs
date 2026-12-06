//! Editions for tests, deciding what the modules under test are entitled to.
use std::sync::Arc;

use common_domain::ids::{OrganizationId, SubscriptionId, TenantId};
use meteroid::module::{ApiModule, Edition, Modules, PortalPolicies};
use meteroid_app::features::{
    Entitlements, FeatureGate, OssEntitlements, ResolvedEntitlements, gates, quotas,
};
use meteroid_domain::portal_policy::PortalPolicy;
use meteroid_store::Store;
use meteroid_store::repositories::PortalPoliciesInterface;

/// Every gate open and nothing capped, as a legacy license grants.
pub struct OpenEdition;

impl Edition for OpenEdition {
    fn entitlements(&self, _store: &Store) -> Arc<dyn Entitlements> {
        Arc::new(OpenEntitlements)
    }
}

pub struct OpenEntitlements;

#[async_trait::async_trait]
impl Entitlements for OpenEntitlements {
    async fn resolve(&self, _org_id: OrganizationId) -> ResolvedEntitlements {
        ResolvedEntitlements::open()
    }
}

static CORE_TESTED: [FeatureGate; 6] = [
    FeatureGate::bundled(gates::CREDIT_PRICING),
    FeatureGate::bundled(gates::SCOPED_CREDIT),
    FeatureGate::bundled(gates::USAGE_COSTS),
    FeatureGate::bundled(gates::CUSTOMER_EMAILS),
    FeatureGate::bundled(gates::PORTAL_SELF_SERVICE),
    FeatureGate::bundled(gates::CPQ),
];

/// Opens portal self-service, so it also resolves portal policies as the module bringing that
/// gate does: a subscription's own policy, else its plan's, else the built-in.
struct CoreTestedGates;

#[async_trait::async_trait]
impl ApiModule for CoreTestedGates {
    fn id(&self) -> &'static str {
        "test-core-tested-gates"
    }

    fn feature_gates(&self) -> &'static [FeatureGate] {
        &CORE_TESTED
    }

    fn portal_policies(&self, store: &Store) -> Option<Arc<dyn PortalPolicies>> {
        Some(Arc::new(StorePortalPolicies {
            store: store.clone(),
        }))
    }
}

struct StorePortalPolicies {
    store: Store,
}

#[async_trait::async_trait]
impl PortalPolicies for StorePortalPolicies {
    async fn resolve(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> Result<PortalPolicy, tonic::Status> {
        self.store
            .resolve_subscription_portal_policy(tenant_id, subscription_id)
            .await
            .map_err(|report| {
                meteroid_app::errors::store_status("Error resolving the portal policy", &report)
            })
    }
}

/// The default test edition: OSS with the gates of the engines core tests cover open.
pub fn core_test_modules() -> Modules {
    Modules {
        api: vec![Arc::new(CoreTestedGates)],
        ..Modules::new(Arc::new(CoreTestEdition))
    }
}

/// OSS, but with as many workspace tenants and product lines as a test makes: OSS holds one of
/// each, which tests of isolation and catalogs would trip (the real edition's caps are checked by
/// `test_organization` and `test_product_family`).
struct CoreTestEdition;

impl Edition for CoreTestEdition {
    fn entitlements(&self, _store: &Store) -> Arc<dyn Entitlements> {
        Arc::new(UncappedWorkspace)
    }
}

struct UncappedWorkspace;

#[async_trait::async_trait]
impl Entitlements for UncappedWorkspace {
    async fn resolve(&self, org_id: OrganizationId) -> ResolvedEntitlements {
        OssEntitlements.resolve(org_id).await
    }

    async fn limit(
        &self,
        org_id: OrganizationId,
        tenant_id: Option<TenantId>,
        gate: &FeatureGate,
    ) -> Option<u32> {
        if [quotas::TENANTS.code, quotas::PRODUCT_LINES.code].contains(&gate.code) {
            return None;
        }
        OssEntitlements.limit(org_id, tenant_id, gate).await
    }
}

/// Opens `gates` beside the ones core tests cover, as a module bundling them would.
struct BundledGates(&'static [FeatureGate]);

#[async_trait::async_trait]
impl ApiModule for BundledGates {
    fn id(&self) -> &'static str {
        "test-bundled-gates"
    }

    fn feature_gates(&self) -> &'static [FeatureGate] {
        self.0
    }
}

/// `core_test_modules`, `gates` open too: a test of a gate the module bringing it would add.
pub fn core_test_modules_with(gates: &'static [FeatureGate]) -> Modules {
    let mut modules = core_test_modules();
    modules.api.push(Arc::new(BundledGates(gates)));
    modules
}

/// Claims the usage controls without running their engine, so a core test sees what the store
/// decides in an edition running them (Deny access on a credit limit, pausing rules); the balance
/// stays core's ledger reading.
struct ClaimedCreditControls;

#[async_trait::async_trait]
impl meteroid_store::hooks::CreditControlHooks for ClaimedCreditControls {
    fn available(&self) -> bool {
        true
    }
}

struct CreditControlsClaimed;

#[async_trait::async_trait]
impl ApiModule for CreditControlsClaimed {
    fn id(&self) -> &'static str {
        "test-credit-controls-claimed"
    }

    fn credit_control_hooks(&self) -> Option<Arc<dyn meteroid_store::hooks::CreditControlHooks>> {
        Some(Arc::new(ClaimedCreditControls))
    }
}

/// `core_test_modules`, claiming the usage controls (`ClaimedCreditControls`).
pub fn core_test_modules_claiming_credit_controls() -> Modules {
    Modules {
        api: vec![Arc::new(CoreTestedGates), Arc::new(CreditControlsClaimed)],
        ..Modules::core()
    }
}
