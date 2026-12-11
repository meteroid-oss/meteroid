//! Editions for tests, deciding what the modules under test are entitled to.
use std::sync::Arc;

use common_domain::ids::{OrganizationId, ProductFamilyId, SubscriptionId, TenantId};
use meteroid::module::{ApiModule, Edition, Modules, PortalPolicies};
use meteroid_app::credit_policy::CreditPolicy;
use meteroid_app::features::{
    Entitlements, FeatureCode, FeatureGate, OssEntitlements, ResolvedEntitlements,
    ensure_change_allowed, gates, quotas,
};
use meteroid_app::portal::self_service::{PortalSelfService, SignupRefusal};
use meteroid_app::schedule_writes::{ScheduleAsk, ScheduleWrites};
use meteroid_domain::portal_policy::PortalPolicy;
use meteroid_domain::usage_levels::ChosenLevel;
use meteroid_store::repositories::PortalPoliciesInterface;
use meteroid_store::services::signup::SignupOffer;
use meteroid_store::{Services, Store};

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

static CORE_TESTED: [FeatureGate; 1] = [FeatureGate::bundled(gates::CPQ)];

/// Resolves portal policies as the portal module does: a subscription's own policy, else its
/// plan's, else the built-in. Allows what core tests set up in credits, portal policies and
/// sign-up plans.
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

    fn credit_policy(
        &self,
        _store: &Store,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn CreditPolicy>> {
        Some(Arc::new(AllowedCredit))
    }

    fn portal_self_service(
        &self,
        _store: &Store,
        services: &Services,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn PortalSelfService>> {
        Some(Arc::new(SignupAndRestrictions {
            services: services.clone(),
        }))
    }

    fn schedule_writes(
        &self,
        feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn ScheduleWrites>> {
        Some(Arc::new(EntitledSchedules {
            feature_resolver: feature_resolver.clone(),
        }))
    }
}

/// Schedules as the edition's entitlements open them: all under [`OpenEdition`], none in core.
struct EntitledSchedules {
    feature_resolver: Arc<dyn Entitlements>,
}

#[async_trait::async_trait]
impl ScheduleWrites for EntitledSchedules {
    async fn ensure_schedule(
        &self,
        organization_id: OrganizationId,
        tenant_id: TenantId,
        ask: ScheduleAsk,
    ) -> Result<(), tonic::Status> {
        for (code, asked) in [
            ("multiple_phases", ask.phases),
            ("contract_terms", ask.term),
            ("enforced_terms", ask.enforced),
        ] {
            ensure_change_allowed(
                self.feature_resolver.as_ref(),
                organization_id,
                tenant_id,
                FeatureCode::new(code),
                asked,
                "Not available for your plan",
            )
            .await?;
        }
        Ok(())
    }
}

/// Sign-up plans and portal restrictions, without the customer's own changes.
struct SignupAndRestrictions {
    services: Services,
}

#[async_trait::async_trait]
impl PortalSelfService for SignupAndRestrictions {
    async fn ensure_restrictions(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        _restricts: bool,
    ) -> Result<(), tonic::Status> {
        Ok(())
    }

    async fn signup_offer(
        &self,
        _organization_id: OrganizationId,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        currency: Option<&str>,
        levels: &[ChosenLevel],
    ) -> Result<SignupOffer, SignupRefusal> {
        self.services
            .signup_offer_for(tenant_id, product_family_id, currency, levels)
            .await
            .map_err(SignupRefusal::Store)
    }
}

struct AllowedCredit;

#[async_trait::async_trait]
impl CreditPolicy for AllowedCredit {
    async fn ensure_credit_pricing(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        _introduces: bool,
    ) -> Result<(), tonic::Status> {
        Ok(())
    }

    async fn ensure_scoped_credit(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        _scoped: bool,
    ) -> Result<(), tonic::Status> {
        Ok(())
    }

    async fn ensure_credit_limits(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        _introduces: bool,
    ) -> Result<(), tonic::Status> {
        Ok(())
    }

    async fn portal_unit_top_ups(&self, _tenant_id: TenantId) -> Result<bool, tonic::Status> {
        Ok(true)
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
