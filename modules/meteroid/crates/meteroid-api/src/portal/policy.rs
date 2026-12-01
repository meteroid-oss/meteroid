//! What a customer may do in the portal, as the edition's module decides it.
use std::sync::Arc;

use common_domain::ids::TenantId;
use meteroid_domain::Customer;
use meteroid_domain::portal_policy::{PortalAction, PortalPolicy};
use meteroid_kit::PortalPolicies;
use tonic::Status;

/// Without a module deciding, everything is allowed and increases are paid at checkout.
#[derive(Clone, Default)]
pub struct Policies(pub Option<Arc<dyn PortalPolicies>>);

impl Policies {
    pub async fn of(
        &self,
        tenant_id: TenantId,
        customer: &Customer,
    ) -> Result<PortalPolicy, Status> {
        match &self.0 {
            Some(policies) => policies.resolve(tenant_id, customer).await,
            None => Ok(PortalPolicy::default()),
        }
    }

    /// Refuses `action` unless the customer's policy allows it.
    pub async fn ensure(
        &self,
        tenant_id: TenantId,
        customer: &Customer,
        action: PortalAction,
    ) -> Result<PortalPolicy, Status> {
        let policy = self.of(tenant_id, customer).await?;
        policy
            .ensure(action)
            .map_err(|refusal| Status::failed_precondition(refusal.message()))?;
        Ok(policy)
    }
}
