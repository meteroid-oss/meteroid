//! Customers asking the merchant for features, from the portal or a licensed installation: taken in
//! by the edition's module. Core's refuses, keeping only the requests already stored and their
//! resolution email.
use std::sync::Arc;

use common_domain::actor::Actor;
use common_domain::ids::{CustomerId, TenantId};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::feature_requests::{FeatureRequest, FeatureRequestNew};

pub const FEATURE_REQUESTS_UNAVAILABLE: &str = "Feature requests are not available.";

#[async_trait::async_trait]
pub trait FeatureRequestIntake: Send + Sync {
    async fn create(
        &self,
        _actor: &Actor,
        _tenant_id: TenantId,
        _request: FeatureRequestNew,
    ) -> StoreResult<FeatureRequest> {
        Err(unavailable())
    }

    /// The customer's, newest first, `limit` at most.
    async fn list_for_customer(
        &self,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _limit: u32,
    ) -> StoreResult<Vec<FeatureRequest>> {
        Err(unavailable())
    }
}

fn unavailable() -> Report<StoreError> {
    Report::new(StoreError::Forbidden(
        FEATURE_REQUESTS_UNAVAILABLE.to_owned(),
    ))
}

pub struct CoreFeatureRequestIntake;

impl FeatureRequestIntake for CoreFeatureRequestIntake {}

pub fn core_feature_request_intake() -> Arc<dyn FeatureRequestIntake> {
    Arc::new(CoreFeatureRequestIntake)
}
