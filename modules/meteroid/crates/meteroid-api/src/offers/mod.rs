//! Offers (ADR 0019): reads, a plan's own start offer and the plan's or no offer at creation are
//! Core; the catalog, a catalog offer anywhere, add-on grants and mid-life application are behind
//! `subscription_phases`.
use std::collections::HashMap;
use std::sync::Arc;

use common_domain::ids::{OfferId, OrganizationId, TenantId};
use error_stack::Report;
use meteroid_app::features::{Entitlements, gates};
use meteroid_grpc::meteroid::api::offers::v1::offers_service_server::OffersServiceServer;
use meteroid_store::Services;
use meteroid_store::domain::offers::OfferKeys;
use meteroid_store::errors::{OfferRefusal, StoreError};
use tonic::Status;

pub(crate) mod mapping;
mod service;

pub const OFFERS_NOT_IN_PLAN: &str = "Offers are not included in your plan";
pub const OFFER_COUPONS_NOT_IN_PLAN: &str = "Coupons giving an offer are not included in your plan";
pub const RUNNING_OFFERS_NOT_IN_PLAN: &str =
    "Applying offers to running subscriptions is not included in your plan";

pub struct OfferServiceComponents {
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub fn service(
    services: Services,
    feature_resolver: Arc<dyn Entitlements>,
) -> OffersServiceServer<OfferServiceComponents> {
    OffersServiceServer::new(OfferServiceComponents {
        services,
        feature_resolver,
    })
}

pub(crate) async fn ensure_offers_allowed(
    resolver: &dyn Entitlements,
    organization_id: OrganizationId,
    changes: bool,
) -> Result<(), Status> {
    ensure_gate(resolver, organization_id, changes, OFFERS_NOT_IN_PLAN).await
}

/// `subscription_phases` with the words naming what it refuses.
pub(crate) async fn ensure_gate(
    resolver: &dyn Entitlements,
    organization_id: OrganizationId,
    changes: bool,
    refusal: &'static str,
) -> Result<(), Status> {
    meteroid_app::features::ensure_change_allowed(
        resolver,
        organization_id,
        gates::SUBSCRIPTION_PHASES,
        changes,
        refusal,
    )
    .await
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
    match report.current_context() {
        StoreError::InvalidArgument(message) => Status::invalid_argument(message.clone()),
        StoreError::ValueNotFound(message) => Status::not_found(message.clone()),
        StoreError::Conflict(message) | StoreError::FailedPrecondition(message) => {
            Status::failed_precondition(message.clone())
        }
        StoreError::Forbidden(message) => Status::permission_denied(message.clone()),
        StoreError::DuplicateValue { entity, .. } => {
            Status::already_exists(format!("{entity} already exists"))
        }
        _ => {
            log::error!("offers: {report:?}");
            Status::internal("The offer request failed")
        }
    }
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
