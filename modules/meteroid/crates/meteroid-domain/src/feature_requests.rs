//! A customer asking for features (access, a trial, or more of a limit), a plan, an add-on or a
//! product, with a message. It lands on the customer; accepting it may grant customer overrides,
//! one per feature asked for.
use crate::errors::StoreError;
use chrono::{DateTime, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, CustomerId, EntitlementId, EventId, FeatureId, FeatureRequestId,
    FeatureRequestItemId, LicenseId, PlanId, ProductId, ResourceId, SubscriptionId, TenantId,
};
use diesel_models::enums::{FeatureRequestSourceEnum, FeatureRequestStatusEnum};
use diesel_models::feature_requests::{
    FeatureRequestItemRow, FeatureRequestRow, TargetIds, TargetNameRow,
};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use std::collections::HashMap;
use uuid::Uuid;

pub const MAX_ITEMS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureRequestStatus {
    Open,
    Accepted,
    Declined,
}

/// Where the request was made: the dashboard, the API, the client API (the tenant's own app),
/// the customer portal, or a licensed self-hosted installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureRequestSource {
    Dashboard,
    Api,
    Client,
    Portal,
    License,
}

impl From<FeatureRequestStatusEnum> for FeatureRequestStatus {
    fn from(value: FeatureRequestStatusEnum) -> Self {
        match value {
            FeatureRequestStatusEnum::Open => Self::Open,
            FeatureRequestStatusEnum::Accepted => Self::Accepted,
            FeatureRequestStatusEnum::Declined => Self::Declined,
        }
    }
}

impl From<FeatureRequestStatus> for FeatureRequestStatusEnum {
    fn from(value: FeatureRequestStatus) -> Self {
        match value {
            FeatureRequestStatus::Open => Self::Open,
            FeatureRequestStatus::Accepted => Self::Accepted,
            FeatureRequestStatus::Declined => Self::Declined,
        }
    }
}

impl From<FeatureRequestSourceEnum> for FeatureRequestSource {
    fn from(value: FeatureRequestSourceEnum) -> Self {
        match value {
            FeatureRequestSourceEnum::Dashboard => Self::Dashboard,
            FeatureRequestSourceEnum::Api => Self::Api,
            FeatureRequestSourceEnum::Client => Self::Client,
            FeatureRequestSourceEnum::Portal => Self::Portal,
            FeatureRequestSourceEnum::License => Self::License,
        }
    }
}

impl From<FeatureRequestSource> for FeatureRequestSourceEnum {
    fn from(value: FeatureRequestSource) -> Self {
        match value {
            FeatureRequestSource::Dashboard => Self::Dashboard,
            FeatureRequestSource::Api => Self::Api,
            FeatureRequestSource::Client => Self::Client,
            FeatureRequestSource::Portal => Self::Portal,
            FeatureRequestSource::License => Self::License,
        }
    }
}

/// What an item asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum RequestTarget {
    Feature(FeatureId),
    Plan(PlanId),
    AddOn(AddOnId),
    Product(ProductId),
}

impl RequestTarget {
    pub fn feature_id(self) -> Option<FeatureId> {
        match self {
            Self::Feature(id) => Some(id),
            _ => None,
        }
    }

    pub fn as_uuid(self) -> Uuid {
        match self {
            Self::Feature(id) => id.as_uuid(),
            Self::Plan(id) => id.as_uuid(),
            Self::AddOn(id) => id.as_uuid(),
            Self::Product(id) => id.as_uuid(),
        }
    }

    /// The prefixed id, as the APIs read it.
    pub fn id_string(self) -> String {
        match self {
            Self::Feature(id) => id.as_base62(),
            Self::Plan(id) => id.as_base62(),
            Self::AddOn(id) => id.as_base62(),
            Self::Product(id) => id.as_base62(),
        }
    }

    pub fn ids(self) -> TargetIds {
        let mut ids = TargetIds::default();
        match self {
            Self::Feature(id) => ids.feature_id = Some(id),
            Self::Plan(id) => ids.plan_id = Some(id),
            Self::AddOn(id) => ids.add_on_id = Some(id),
            Self::Product(id) => ids.product_id = Some(id),
        }
        ids
    }

    pub fn from_ids(ids: TargetIds) -> Option<Self> {
        match ids {
            TargetIds {
                feature_id: Some(id),
                ..
            } => Some(Self::Feature(id)),
            TargetIds {
                plan_id: Some(id), ..
            } => Some(Self::Plan(id)),
            TargetIds {
                add_on_id: Some(id),
                ..
            } => Some(Self::AddOn(id)),
            TargetIds {
                product_id: Some(id),
                ..
            } => Some(Self::Product(id)),
            _ => None,
        }
    }
}

/// The codes and names of what requests ask for, as the catalog reads them now.
#[derive(Debug, Clone, Default)]
pub struct TargetNames(HashMap<Uuid, (String, String)>);

impl TargetNames {
    pub fn from_rows(rows: Vec<TargetNameRow>) -> Self {
        Self(
            rows.into_iter()
                .map(|row| (row.id, (row.code, row.name)))
                .collect(),
        )
    }

    pub fn contains(&self, target: RequestTarget) -> bool {
        self.0.contains_key(&target.as_uuid())
    }

    pub fn code(&self, target: RequestTarget) -> String {
        self.0
            .get(&target.as_uuid())
            .map(|(code, _)| code.clone())
            .unwrap_or_default()
    }

    /// The name, else the prefixed id of something no longer in the catalog.
    pub fn name(&self, target: RequestTarget) -> String {
        self.0
            .get(&target.as_uuid())
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| target.id_string())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeatureRequestItem {
    pub id: FeatureRequestItemId,
    pub target: RequestTarget,
    /// A feature's limit (a decimal or `unlimited`) or value; none asks for access.
    pub requested_value: Option<String>,
    pub trial_days: Option<i32>,
    /// The override accepting the request granted for this item.
    pub entitlement_id: Option<EntitlementId>,
}

impl FeatureRequestItem {
    pub fn feature_id(&self) -> Option<FeatureId> {
        self.target.feature_id()
    }
}

#[derive(Debug, Clone)]
pub struct FeatureRequest {
    pub id: FeatureRequestId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub resource_id: Option<ResourceId>,
    pub license_id: Option<LicenseId>,
    pub source: FeatureRequestSource,
    pub message: String,
    /// Who asked, as the requester wrote it (an email or a name).
    pub requested_by: Option<String>,
    pub created_by: Option<Actor>,
    pub status: FeatureRequestStatus,
    pub resolution_note: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolved_by: Option<Actor>,
    /// What the operator chose to email the customer on resolving it, if anything.
    pub customer_message: Option<String>,
    pub customer_notified_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub items: Vec<FeatureRequestItem>,
}

impl TryFrom<FeatureRequestItemRow> for FeatureRequestItem {
    type Error = StoreError;

    fn try_from(row: FeatureRequestItemRow) -> Result<Self, StoreError> {
        let target = RequestTarget::from_ids(TargetIds {
            feature_id: row.feature_id,
            plan_id: row.plan_id,
            add_on_id: row.add_on_id,
            product_id: row.product_id,
        })
        .ok_or_else(|| {
            StoreError::InvalidArgument(format!("feature request item {} asks for nothing", row.id))
        })?;
        Ok(Self {
            id: row.id,
            target,
            requested_value: row.requested_value,
            trial_days: row.trial_days,
            entitlement_id: row.entitlement_id.map(EntitlementId::from),
        })
    }
}

impl FeatureRequest {
    pub fn from_rows(
        row: FeatureRequestRow,
        items: Vec<FeatureRequestItemRow>,
    ) -> Result<Self, StoreError> {
        let actor = |kind: Option<diesel_models::enums::ActorTypeEnum>, id: Option<Uuid>| {
            kind.map(|kind| Actor::from_parts(kind.into(), id, None))
        };
        Ok(Self {
            id: row.id,
            tenant_id: row.tenant_id,
            customer_id: row.customer_id,
            subscription_id: row.subscription_id,
            resource_id: row.resource_id,
            license_id: row.license_id,
            source: row.source.into(),
            message: row.message,
            requested_by: row.requested_by,
            created_by: actor(row.created_by_kind, row.created_by),
            status: row.status.into(),
            resolution_note: row.resolution_note,
            resolved_at: row.resolved_at,
            resolved_by: actor(row.resolved_by_kind, row.resolved_by),
            customer_message: row.customer_message,
            customer_notified_at: row.customer_notified_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
            items: items
                .into_iter()
                .map(FeatureRequestItem::try_from)
                .collect::<Result<_, _>>()?,
        })
    }
}

#[derive(Debug, Clone)]
pub struct FeatureRequestItemNew {
    pub target: RequestTarget,
    pub requested_value: Option<String>,
    pub trial_days: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct FeatureRequestNew {
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub resource_id: Option<ResourceId>,
    pub license_id: Option<LicenseId>,
    pub source: FeatureRequestSource,
    pub message: String,
    pub requested_by: Option<String>,
    pub items: Vec<FeatureRequestItemNew>,
}

const EVENT_NAMESPACE: Uuid = Uuid::from_u128(0x6f0a_3c1e_8b52_4d97_a1e4_29c7_50d3_b816);

#[skip_serializing_none]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeatureRequestEventItem {
    pub target: RequestTarget,
    pub code: String,
    pub name: String,
    pub requested_value: Option<String>,
    pub trial_days: Option<i32>,
    pub entitlement_id: Option<EntitlementId>,
}

/// `feature_request.created` and `feature_request.resolved`: each once per request.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureRequestEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub feature_request_id: FeatureRequestId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub source: FeatureRequestSource,
    pub status: FeatureRequestStatus,
    pub message: String,
    pub requested_by: Option<String>,
    pub items: Vec<FeatureRequestEventItem>,
    pub resolution_note: Option<String>,
    pub occurred_at: DateTime<Utc>,
}

impl FeatureRequestEvent {
    pub const CREATED_ROUTING_KEY: &'static str = "feature_request.created";
    pub const RESOLVED_ROUTING_KEY: &'static str = "feature_request.resolved";

    pub fn event_id(request_id: FeatureRequestId, resolved: bool) -> EventId {
        let tag: &[u8] = if resolved { b"resolved:" } else { b"created:" };
        EventId::from(Uuid::new_v5(
            &EVENT_NAMESPACE,
            &[tag, request_id.as_uuid().as_bytes()].concat(),
        ))
    }

    pub fn of(request: &FeatureRequest, names: &TargetNames, resolved: bool) -> Self {
        let items = request
            .items
            .iter()
            .map(|item| FeatureRequestEventItem {
                target: item.target,
                code: names.code(item.target),
                name: names.name(item.target),
                requested_value: item.requested_value.clone(),
                trial_days: item.trial_days,
                entitlement_id: item.entitlement_id,
            })
            .collect();
        Self {
            id: Self::event_id(request.id, resolved),
            tenant_id: request.tenant_id,
            feature_request_id: request.id,
            customer_id: request.customer_id,
            subscription_id: request.subscription_id,
            source: request.source,
            status: request.status,
            message: request.message.clone(),
            requested_by: request.requested_by.clone(),
            items,
            resolution_note: request.resolution_note.clone(),
            occurred_at: if resolved {
                request.resolved_at.unwrap_or(request.updated_at)
            } else {
                request.created_at
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_announces_its_creation_and_resolution_under_distinct_ids() {
        let id = FeatureRequestId::new();
        assert_eq!(
            FeatureRequestEvent::event_id(id, false),
            FeatureRequestEvent::event_id(id, false)
        );
        assert_ne!(
            FeatureRequestEvent::event_id(id, false),
            FeatureRequestEvent::event_id(id, true)
        );
    }
}
