//! What a customer may change on their subscriptions themselves, as the edition's module decides
//! it. Core's refuses everything but cancelling.
use std::sync::Arc;

use common_domain::ids::{OrganizationId, ProductFamilyId, TenantId};
use error_stack::Report;
use meteroid_domain::SubscriptionDetails;
use meteroid_domain::checkout_sessions::{CheckoutSession, CheckoutType};
use meteroid_domain::errors::StoreError;
use meteroid_domain::invoice_lines::ComputedInvoiceContent;
use meteroid_domain::portal_policy::PortalPolicy;
use meteroid_domain::usage_levels::ChosenLevel;
use meteroid_grpc::meteroid::portal::checkout::v1 as checkout_proto;
use meteroid_store::services::signup::SignupOffer;
use tonic::Status;

pub const SELF_SERVICE_UNAVAILABLE: &str =
    "Changing a subscription from the portal is not available; please contact your provider";

pub const RESTRICTIONS_UNAVAILABLE: &str =
    "Limiting what customers may do in the portal is not available";

pub fn self_service_unavailable() -> Status {
    Status::permission_denied(SELF_SERVICE_UNAVAILABLE)
}

/// What the customer may change on a subscription, its policy aside.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SelfServeAccess {
    pub change_plan: bool,
    pub change_quantities: bool,
    pub change_level: bool,
    pub level_downgrade: bool,
}

/// What a checkout the customer started on their subscription bills.
pub struct SelfServeCheckout {
    pub subscription_details: SubscriptionDetails,
    pub invoice_content: ComputedInvoiceContent,
    pub checkout_type: checkout_proto::CheckoutType,
    pub plan_change_context: Option<checkout_proto::PlanChangeCheckoutContext>,
    pub addon_purchase_context: Option<checkout_proto::AddOnPurchaseCheckoutContext>,
}

pub const SIGNUP_UNAVAILABLE: &str = "Sign-up plans are not available";

#[derive(Debug)]
pub enum SignupRefusal {
    Unavailable,
    Store(Report<StoreError>),
}

/// A checkout changing a subscription the customer holds, started from the portal.
pub fn changes_subscription(session: &CheckoutSession) -> bool {
    matches!(
        session.checkout_type,
        CheckoutType::PlanChange | CheckoutType::AddonPurchase
    )
}

#[async_trait::async_trait]
pub trait PortalSelfService: Send + Sync {
    /// Whether the tenant's customers may change their subscriptions in the portal.
    async fn open(&self, _tenant_id: TenantId) -> Result<bool, Status> {
        Ok(false)
    }

    async fn access(
        &self,
        _tenant_id: TenantId,
        _details: &SubscriptionDetails,
        _policy: &PortalPolicy,
    ) -> Result<SelfServeAccess, Status> {
        Ok(SelfServeAccess::default())
    }

    /// Refuses completing a checkout that changes a subscription unless it may still be made.
    async fn ensure_checkout_allowed(
        &self,
        _tenant_id: TenantId,
        session: &CheckoutSession,
    ) -> Result<(), Status> {
        if changes_subscription(session) && session.can_complete() {
            Err(self_service_unavailable())
        } else {
            Ok(())
        }
    }

    async fn checkout(
        &self,
        _tenant_id: TenantId,
        _session: &CheckoutSession,
        _coupon_code: Option<&str>,
    ) -> Result<SelfServeCheckout, Status> {
        Err(self_service_unavailable())
    }

    /// Refuses limiting what customers may do in the portal when `restricts`.
    async fn ensure_restrictions(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        restricts: bool,
    ) -> Result<(), Status> {
        if restricts {
            Err(Status::permission_denied(RESTRICTIONS_UNAVAILABLE))
        } else {
            Ok(())
        }
    }

    /// The sign-up plan a customer created asking for it starts on.
    async fn signup_offer(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        _product_family_id: Option<ProductFamilyId>,
        _currency: Option<&str>,
        _levels: &[ChosenLevel],
    ) -> Result<SignupOffer, SignupRefusal> {
        Err(SignupRefusal::Unavailable)
    }
}

pub struct CorePortalSelfService;

impl PortalSelfService for CorePortalSelfService {}

pub fn core_portal_self_service() -> Arc<dyn PortalSelfService> {
    Arc::new(CorePortalSelfService)
}
