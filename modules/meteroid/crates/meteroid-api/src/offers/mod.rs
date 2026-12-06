//! Offers (ADR 0019).
use std::collections::HashMap;

use common_domain::ids::{OfferId, TenantId};
use error_stack::Report;
use meteroid_domain::errors::{OfferRefusal, StoreError};
use meteroid_domain::offers::OfferKeys;
use meteroid_grpc::meteroid::api::offers::v1::offers_service_server::OffersServiceServer;
use meteroid_store::Services;
use tonic::Status;

pub(crate) mod mapping;
mod service;

pub struct OfferServiceComponents {
    pub services: Services,
}

pub fn service(services: Services) -> OffersServiceServer<OfferServiceComponents> {
    OffersServiceServer::new(OfferServiceComponents { services })
}

/// A refused offer or code answers with its message (R-181): not found when nothing is named,
/// invalid when several codes match, else a precondition of the subscription or the customer.
pub(crate) fn refusal_status(refusal: OfferRefusal, message: String) -> Status {
    match refusal {
        OfferRefusal::Unavailable | OfferRefusal::CodeUnknown => Status::not_found(message),
        OfferRefusal::CodeAmbiguous => Status::invalid_argument(message),
        OfferRefusal::AlreadyGiven
        | OfferRefusal::AlreadyApplied
        | OfferRefusal::TrialNotApplicable
        | OfferRefusal::NotRedeemable(_)
        | OfferRefusal::CodeAlreadyRedeemed
        | OfferRefusal::NotEligible
        | OfferRefusal::NotApplicable(_) => Status::failed_precondition(message),
    }
}

pub(crate) fn store_status(report: Report<StoreError>) -> Status {
    if let Some(refusal) = OfferRefusal::of(&report) {
        let message = match report.current_context() {
            StoreError::InvalidArgument(message) => message.clone(),
            other => other.to_string(),
        };
        return refusal_status(refusal, message);
    }
    meteroid_app::errors::store_status("The offer request failed", &report)
}

/// The codes and names of the offers `ids` name, in one read.
pub(crate) async fn offer_keys(
    services: &meteroid_store::Services,
    tenant_id: TenantId,
    ids: &[OfferId],
) -> Result<HashMap<OfferId, OfferKeys>, Status> {
    services
        .offer_keys(tenant_id, ids)
        .await
        .map_err(store_status)
}
