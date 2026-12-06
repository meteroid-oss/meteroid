//! What a customer may do with a subscription in the portal, as the edition's module decides it.
use std::sync::Arc;

use common_domain::ids::{SubscriptionId, TenantId};
use meteroid_domain::portal_policy::{PortalAction, PortalPolicy};
use tonic::Status;

/// What a customer may do with a subscription in the customer portal; without one, everything
/// is allowed.
#[async_trait::async_trait]
pub trait PortalPolicies: Send + Sync {
    async fn resolve(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> Result<PortalPolicy, Status>;
}

/// Without a module deciding, everything is allowed and increases are paid at checkout.
#[derive(Clone, Default)]
pub struct Policies(pub Option<Arc<dyn PortalPolicies>>);

impl Policies {
    pub async fn of(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> Result<PortalPolicy, Status> {
        match &self.0 {
            Some(policies) => policies.resolve(tenant_id, subscription_id).await,
            None => Ok(PortalPolicy::default()),
        }
    }

    /// Refuses `action` unless the subscription's policy allows it.
    pub async fn ensure(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        action: PortalAction,
    ) -> Result<PortalPolicy, Status> {
        let policy = self.of(tenant_id, subscription_id).await?;
        policy
            .ensure(action)
            .map_err(|refusal| Status::failed_precondition(refusal.message()))?;
        Ok(policy)
    }
}
