use crate::entitlements::mapping::actor_to_proto;
use chrono::{DateTime, Utc};
use common_domain::ids::{AddOnId, CustomerId, FeatureId, PlanId, ProductId};
use meteroid_domain::feature_requests::{
    FeatureRequest, FeatureRequestSource, FeatureRequestStatus, RequestDemand, RequestTarget,
    TargetNames,
};
use meteroid_grpc::meteroid::api::featurerequests::v1 as proto;
use meteroid_grpc_mapping::shared::mapping::datetime::{
    chrono_from_timestamp, chrono_to_timestamp,
};
use std::collections::HashMap;
use tonic::Status;

pub fn timestamp(at: DateTime<Utc>) -> prost_types::Timestamp {
    chrono_to_timestamp(at.naive_utc())
}

pub fn from_timestamp(at: prost_types::Timestamp) -> Result<DateTime<Utc>, Status> {
    Ok(chrono_from_timestamp(at)?.and_utc())
}

pub fn status_to_proto(status: FeatureRequestStatus) -> proto::FeatureRequestStatus {
    match status {
        FeatureRequestStatus::Open => proto::FeatureRequestStatus::Open,
        FeatureRequestStatus::Accepted => proto::FeatureRequestStatus::Accepted,
        FeatureRequestStatus::Declined => proto::FeatureRequestStatus::Declined,
    }
}

pub fn status_from_proto(status: i32) -> Result<FeatureRequestStatus, Status> {
    match proto::FeatureRequestStatus::try_from(status) {
        Ok(proto::FeatureRequestStatus::Open) => Ok(FeatureRequestStatus::Open),
        Ok(proto::FeatureRequestStatus::Accepted) => Ok(FeatureRequestStatus::Accepted),
        Ok(proto::FeatureRequestStatus::Declined) => Ok(FeatureRequestStatus::Declined),
        _ => Err(Status::invalid_argument("invalid feature request status")),
    }
}

fn source_to_proto(source: FeatureRequestSource) -> proto::FeatureRequestSource {
    match source {
        FeatureRequestSource::Dashboard => proto::FeatureRequestSource::Dashboard,
        FeatureRequestSource::Api => proto::FeatureRequestSource::Api,
        FeatureRequestSource::Client => proto::FeatureRequestSource::Client,
        FeatureRequestSource::Portal => proto::FeatureRequestSource::Portal,
        FeatureRequestSource::License => proto::FeatureRequestSource::License,
    }
}

pub fn target_to_proto(target: RequestTarget) -> proto::RequestTarget {
    let (kind, id) = match target {
        RequestTarget::Feature(id) => (proto::RequestTargetKind::Feature, id.as_proto()),
        RequestTarget::Plan(id) => (proto::RequestTargetKind::Plan, id.as_proto()),
        RequestTarget::AddOn(id) => (proto::RequestTargetKind::AddOn, id.as_proto()),
        RequestTarget::Product(id) => (proto::RequestTargetKind::Product, id.as_proto()),
    };
    proto::RequestTarget {
        kind: kind.into(),
        id,
    }
}

pub fn target_from_proto(target: Option<proto::RequestTarget>) -> Result<RequestTarget, Status> {
    let target = target.ok_or_else(|| Status::invalid_argument("a target is required"))?;
    match proto::RequestTargetKind::try_from(target.kind) {
        Ok(proto::RequestTargetKind::Feature) => {
            Ok(RequestTarget::Feature(FeatureId::from_proto(target.id)?))
        }
        Ok(proto::RequestTargetKind::Plan) => {
            Ok(RequestTarget::Plan(PlanId::from_proto(target.id)?))
        }
        Ok(proto::RequestTargetKind::AddOn) => {
            Ok(RequestTarget::AddOn(AddOnId::from_proto(target.id)?))
        }
        Ok(proto::RequestTargetKind::Product) => {
            Ok(RequestTarget::Product(ProductId::from_proto(target.id)?))
        }
        _ => Err(Status::invalid_argument("invalid target kind")),
    }
}

/// What a page names, read once beside it.
pub struct Names {
    pub customers: HashMap<CustomerId, String>,
    pub targets: TargetNames,
}

pub fn request_to_proto(request: FeatureRequest, names: &Names) -> proto::FeatureRequest {
    proto::FeatureRequest {
        id: request.id.as_proto(),
        customer_id: request.customer_id.as_proto(),
        customer_name: names
            .customers
            .get(&request.customer_id)
            .cloned()
            .unwrap_or_else(|| request.customer_id.as_proto()),
        subscription_id: request.subscription_id.map(|id| id.as_proto()),
        resource_id: request.resource_id.map(|id| id.as_proto()),
        license_id: request.license_id.map(|id| id.as_proto()),
        source: source_to_proto(request.source).into(),
        status: status_to_proto(request.status).into(),
        message: request.message,
        requested_by: request.requested_by,
        created_by: request.created_by.map(actor_to_proto),
        items: request
            .items
            .into_iter()
            .map(|item| proto::FeatureRequestItem {
                id: item.id.as_proto(),
                target: Some(target_to_proto(item.target)),
                code: names.targets.code(item.target),
                name: names.targets.name(item.target),
                requested_value: item.requested_value,
                trial_days: item.trial_days,
                entitlement_id: item.entitlement_id.map(|id| id.as_proto()),
            })
            .collect(),
        resolution_note: request.resolution_note,
        resolved_at: request.resolved_at.map(timestamp),
        resolved_by: request.resolved_by.map(actor_to_proto),
        customer_message: request.customer_message,
        customer_notified_at: request.customer_notified_at.map(timestamp),
        created_at: Some(timestamp(request.created_at)),
    }
}

pub fn demand_to_proto(demand: RequestDemand, names: &TargetNames) -> proto::RequestDemand {
    proto::RequestDemand {
        target: Some(target_to_proto(demand.target)),
        code: names.code(demand.target),
        name: names.name(demand.target),
        open: demand.open,
        total: demand.total,
        customers: demand.customers,
    }
}
