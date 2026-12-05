//! A customer asking for features (access, a trial, or more of a limit), a plan, an add-on or a
//! product, with a message. It lands on the customer; accepting it may grant customer overrides,
//! one per feature asked for.
use crate::entitlement_fold::{GrantValue, LimitValue};
use crate::entitlements::{EntitlementSpec, Feature, FeatureKind, LimitCountedBy, ValueType};
use crate::errors::StoreError;
use chrono::{DateTime, Duration, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, CustomerId, EntitlementId, EventId, FeatureId, FeatureRequestId,
    FeatureRequestItemId, LicenseId, PlanId, ProductId, ResourceId, SubscriptionId, TenantId,
};
use diesel_models::enums::{FeatureRequestSourceEnum, FeatureRequestStatusEnum};
use diesel_models::feature_requests::{
    FeatureRequestItemRow, FeatureRequestRow, TargetIds, TargetNameRow,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use std::collections::HashMap;
use std::str::FromStr;
use uuid::Uuid;

pub const MAX_MESSAGE_LENGTH: usize = 4000;
pub const MAX_ITEMS: usize = 20;
pub const MAX_REQUESTED_BY_LENGTH: usize = 320;
pub const MAX_VALUE_LENGTH: usize = 200;
pub const MAX_TRIAL_DAYS: i32 = 365;
pub const UNLIMITED: &str = "unlimited";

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

impl FeatureRequestNew {
    /// The checks that need no feature: lengths, counts, duplicates.
    pub fn validate(&mut self) -> Result<(), StoreError> {
        self.message = self.message.trim().to_owned();
        self.requested_by = self
            .requested_by
            .take()
            .map(|by| by.trim().to_owned())
            .filter(|by| !by.is_empty());
        if self.message.chars().count() > MAX_MESSAGE_LENGTH {
            return Err(invalid(format!(
                "message: at most {MAX_MESSAGE_LENGTH} characters"
            )));
        }
        if self
            .requested_by
            .as_ref()
            .is_some_and(|by| by.chars().count() > MAX_REQUESTED_BY_LENGTH)
        {
            return Err(invalid(format!(
                "requested_by: at most {MAX_REQUESTED_BY_LENGTH} characters"
            )));
        }
        if self.items.is_empty() {
            return Err(invalid("items: ask for at least one thing"));
        }
        if self.items.len() > MAX_ITEMS {
            return Err(invalid(format!("items: at most {MAX_ITEMS}")));
        }
        let mut seen = std::collections::HashSet::new();
        for item in &mut self.items {
            if !seen.insert(item.target) {
                return Err(invalid("items: the same thing is asked for twice"));
            }
            item.requested_value = item
                .requested_value
                .take()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            if item.requested_value.is_some() && item.target.feature_id().is_none() {
                return Err(invalid("items: only a feature takes a value"));
            }
            if item
                .trial_days
                .is_some_and(|days| !(1..=MAX_TRIAL_DAYS).contains(&days))
            {
                return Err(invalid(format!(
                    "items: trial days are between 1 and {MAX_TRIAL_DAYS}"
                )));
            }
        }
        Ok(())
    }
}

fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::InvalidArgument(message.into())
}

/// What a requested value reads as for the feature, `None` asking for access alone.
pub fn requested_grant_value(
    feature: &Feature,
    requested: Option<&str>,
) -> Result<GrantValue, StoreError> {
    let code = &feature.code;
    match (&feature.kind, requested) {
        (FeatureKind::Boolean | FeatureKind::Limit(LimitCountedBy::Credits(_)), None) => {
            Ok(GrantValue::Boolean(true))
        }
        (FeatureKind::Boolean | FeatureKind::Limit(LimitCountedBy::Credits(_)), Some(_)) => Err(
            invalid(format!("{code}: a switch takes no requested value")),
        ),
        (FeatureKind::Limit(_), None) => Ok(GrantValue::Limit(LimitValue::Unlimited)),
        (FeatureKind::Limit(_), Some(value)) if value.eq_ignore_ascii_case(UNLIMITED) => {
            Ok(GrantValue::Limit(LimitValue::Unlimited))
        }
        (FeatureKind::Limit(_), Some(value)) => Ok(GrantValue::Limit(LimitValue::Amount(
            non_negative(code, value)?,
        ))),
        (FeatureKind::Value(_), None) => Err(invalid(format!("{code}: name the value asked for"))),
        (FeatureKind::Value(ValueType::Number { .. }), Some(value)) => {
            Ok(GrantValue::Number(decimal(code, value)?))
        }
        (FeatureKind::Value(ValueType::Select { options, .. }), Some(value)) => options
            .iter()
            .find(|option| option.as_str() == value)
            .map(|option| GrantValue::Text(option.clone()))
            .ok_or_else(|| invalid(format!("{code}: `{value}` is none of its options"))),
        (FeatureKind::Value(ValueType::Text), Some(value)) => {
            if value.chars().count() > MAX_VALUE_LENGTH {
                Err(invalid(format!(
                    "{code}: a value is at most {MAX_VALUE_LENGTH} characters"
                )))
            } else {
                Ok(GrantValue::Text(value.to_owned()))
            }
        }
        (FeatureKind::Value(ValueType::Json), Some(_)) => Err(invalid(format!(
            "{code}: a JSON value cannot be requested; describe it in the message"
        ))),
    }
}

fn decimal(code: &str, value: &str) -> Result<Decimal, StoreError> {
    Decimal::from_str(value).map_err(|_| invalid(format!("{code}: `{value}` is not a number")))
}

fn non_negative(code: &str, value: &str) -> Result<Decimal, StoreError> {
    let amount = decimal(code, value)?;
    if amount.is_sign_negative() {
        return Err(invalid(format!("{code}: a limit is not negative")));
    }
    Ok(amount.normalize())
}

/// When a granted override ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GrantEnd {
    /// At the end of the trial the item asked for, else never.
    #[default]
    AfterTrial,
    Never,
    At(DateTime<Utc>),
}

/// One override granted on acceptance: the item's value unless `value` replaces it.
#[derive(Debug, Clone)]
pub struct FeatureRequestGrant {
    pub item_id: FeatureRequestItemId,
    pub value: Option<String>,
    pub ends: GrantEnd,
}

impl FeatureRequestGrant {
    pub fn as_requested(item: &FeatureRequestItem) -> Self {
        Self {
            item_id: item.id,
            value: None,
            ends: GrantEnd::AfterTrial,
        }
    }

    pub fn spec(
        &self,
        feature: &Feature,
        item: &FeatureRequestItem,
        request_id: FeatureRequestId,
        now: DateTime<Utc>,
    ) -> Result<EntitlementSpec, StoreError> {
        let value = requested_grant_value(
            feature,
            self.value.as_deref().or(item.requested_value.as_deref()),
        )?;
        let valid_until = match self.ends {
            GrantEnd::AfterTrial => item
                .trial_days
                .map(|days| now + Duration::days(i64::from(days))),
            GrantEnd::Never => None,
            GrantEnd::At(until) => Some(until),
        };
        if valid_until.is_some_and(|until| until <= now) {
            return Err(invalid(format!(
                "{}: the override ends in the future",
                feature.code
            )));
        }
        let mut spec = EntitlementSpec::new(feature.id, value);
        spec.valid_until = valid_until;
        spec.reason = Some(format!("Feature request {}", request_id.as_base62()));
        Ok(spec)
    }
}

#[derive(Debug, Clone)]
pub enum FeatureRequestDecision {
    /// Grants none, some or every item; a request may be accepted with no grant (an upsell).
    Accept {
        grants: Vec<FeatureRequestGrant>,
    },
    Decline,
}

/// What the operator chose to tell the customer: nothing unless they opt in.
#[derive(Debug, Clone)]
pub struct CustomerNotice {
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ResolveFeatureRequest {
    pub decision: FeatureRequestDecision,
    pub note: Option<String>,
    pub notify_customer: Option<CustomerNotice>,
}

#[derive(Debug, Clone, Default)]
pub struct FeatureRequestListFilter {
    pub statuses: Vec<FeatureRequestStatus>,
    pub customer_id: Option<CustomerId>,
    pub target: Option<RequestTarget>,
    pub after: Option<FeatureRequestId>,
    pub oldest_first: bool,
}

/// How often something is asked for.
#[derive(Debug, Clone)]
pub struct RequestDemand {
    pub target: RequestTarget,
    pub open: i64,
    pub total: i64,
    pub customers: i64,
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

    fn new_request(items: Vec<FeatureRequestItemNew>) -> FeatureRequestNew {
        FeatureRequestNew {
            customer_id: CustomerId::new(),
            subscription_id: None,
            resource_id: None,
            license_id: None,
            source: FeatureRequestSource::Api,
            message: "  more seats please ".to_owned(),
            requested_by: Some("  ".to_owned()),
            items,
        }
    }

    fn item(feature_id: FeatureId) -> FeatureRequestItemNew {
        FeatureRequestItemNew {
            target: RequestTarget::Feature(feature_id),
            requested_value: Some(" 25 ".to_owned()),
            trial_days: None,
        }
    }

    #[test]
    fn a_request_is_trimmed_and_names_each_feature_once() {
        let feature = FeatureId::new();
        let mut request = new_request(vec![item(feature)]);
        request.validate().unwrap();
        assert_eq!(request.message, "more seats please");
        assert_eq!(request.requested_by, None);
        assert_eq!(request.items[0].requested_value.as_deref(), Some("25"));

        assert!(
            new_request(vec![item(feature), item(feature)])
                .validate()
                .is_err()
        );
        assert!(new_request(vec![]).validate().is_err());
        let mut plan_value = item(feature);
        plan_value.target = RequestTarget::Plan(PlanId::new());
        assert!(new_request(vec![plan_value.clone()]).validate().is_err());
        plan_value.requested_value = None;
        new_request(vec![item(feature), plan_value])
            .validate()
            .unwrap();
        let mut long_trial = new_request(vec![item(feature)]);
        long_trial.items[0].trial_days = Some(MAX_TRIAL_DAYS + 1);
        assert!(long_trial.validate().is_err());
    }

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
