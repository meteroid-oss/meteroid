//! The email answering a feature request, sent only when the operator wrote its message.
use crate::repositories::feature_requests::FeatureRequestsInterface;
use crate::services::Services;
use common_domain::ids::{FeatureRequestId, TenantId};
use meteroid_domain::StoreResult;
use meteroid_domain::feature_requests::FeatureRequestStatus;
use meteroid_mailer::render::Body;

impl Services {
    /// `None` once the request is open again or carries no message.
    pub(super) async fn feature_request_body(
        &self,
        tenant_id: TenantId,
        id: FeatureRequestId,
    ) -> StoreResult<Option<Body>> {
        let request = self.store.get_feature_request(tenant_id, id).await?;
        let accepted = match request.status {
            FeatureRequestStatus::Accepted => true,
            FeatureRequestStatus::Declined => false,
            FeatureRequestStatus::Open => return Ok(None),
        };
        let Some(message) = request.customer_message.clone() else {
            return Ok(None);
        };
        let targets: Vec<_> = request.items.iter().map(|item| item.target).collect();
        let catalog = self
            .store
            .feature_request_names(tenant_id, &targets)
            .await?;
        let names = targets.into_iter().map(|t| catalog.name(t)).collect();
        Ok(Some(Body::FeatureRequestResolved {
            accepted,
            features: names,
            message,
        }))
    }
}
