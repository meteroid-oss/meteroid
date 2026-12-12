//! What a tenant may newly set up in credits, as the edition's module decides it. Billing and
//! reading what is already stored never ask.
use std::sync::Arc;

use common_domain::ids::{OrganizationId, TenantId};
use tonic::Status;

pub const CREDIT_PRICING_UNAVAILABLE: &str = "Selling and pricing in credits is not available.";
pub const SCOPED_CREDIT_UNAVAILABLE: &str = "Credit for part of the bill only is not available.";
pub const CREDIT_LIMITS_UNAVAILABLE: &str =
    "Limits counted from a credit balance are not available.";

/// Each check refuses only a change that introduces what it guards. Core's refuses them all.
#[async_trait::async_trait]
pub trait CreditPolicy: Send + Sync {
    /// Credit packs, prices and rate cards in a credit unit.
    async fn ensure_credit_pricing(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        introduces: bool,
    ) -> Result<(), Status> {
        refuse(introduces, CREDIT_PRICING_UNAVAILABLE)
    }

    /// Credit given to a subscription, to usage or to products only.
    async fn ensure_scoped_credit(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        scoped: bool,
    ) -> Result<(), Status> {
        refuse(scoped, SCOPED_CREDIT_UNAVAILABLE)
    }

    /// A feature limit counted from a credit balance.
    async fn ensure_credit_limits(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        introduces: bool,
    ) -> Result<(), Status> {
        refuse(introduces, CREDIT_LIMITS_UNAVAILABLE)
    }

    /// Whether customers may buy credit units from the portal.
    async fn portal_unit_top_ups(&self, _tenant_id: TenantId) -> Result<bool, Status> {
        Ok(false)
    }
}

fn refuse(introduces: bool, message: &'static str) -> Result<(), Status> {
    if introduces {
        Err(Status::permission_denied(message))
    } else {
        Ok(())
    }
}

pub struct CoreCreditPolicy;

impl CreditPolicy for CoreCreditPolicy {}

pub fn core_credit_policy() -> Arc<dyn CreditPolicy> {
    Arc::new(CoreCreditPolicy)
}
