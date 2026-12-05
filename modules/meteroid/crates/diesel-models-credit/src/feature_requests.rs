use crate::enums::{ActorTypeEnum, FeatureRequestSourceEnum, FeatureRequestStatusEnum};
use chrono::{DateTime, Utc};
use common_domain::ids::{
    AddOnId, CustomerId, FeatureId, FeatureRequestId, FeatureRequestItemId, LicenseId, PlanId,
    ProductId, ResourceId, SubscriptionId, TenantId,
};
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use uuid::Uuid;

#[derive(Debug, Clone, Identifiable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::feature_request)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FeatureRequestRow {
    pub id: FeatureRequestId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub resource_id: Option<ResourceId>,
    pub license_id: Option<LicenseId>,
    pub source: FeatureRequestSourceEnum,
    pub message: String,
    pub requested_by: Option<String>,
    pub created_by: Option<Uuid>,
    pub created_by_kind: Option<ActorTypeEnum>,
    pub status: FeatureRequestStatusEnum,
    pub resolution_note: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolved_by: Option<Uuid>,
    pub resolved_by_kind: Option<ActorTypeEnum>,
    pub customer_message: Option<String>,
    pub customer_notified_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::feature_request)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FeatureRequestRowNew {
    pub id: FeatureRequestId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub resource_id: Option<ResourceId>,
    pub license_id: Option<LicenseId>,
    pub source: FeatureRequestSourceEnum,
    pub message: String,
    pub requested_by: Option<String>,
    pub created_by: Option<Uuid>,
    pub created_by_kind: Option<ActorTypeEnum>,
}

#[derive(Debug, Clone, Identifiable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::feature_request_item)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FeatureRequestItemRow {
    pub id: FeatureRequestItemId,
    pub feature_request_id: FeatureRequestId,
    pub tenant_id: TenantId,
    pub feature_id: Option<FeatureId>,
    pub plan_id: Option<PlanId>,
    pub add_on_id: Option<AddOnId>,
    pub product_id: Option<ProductId>,
    pub position: i16,
    pub requested_value: Option<String>,
    pub trial_days: Option<i32>,
    pub entitlement_id: Option<Uuid>,
}

#[derive(Debug, Clone, Insertable)]
#[diesel(table_name = crate::schema::feature_request_item)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct FeatureRequestItemRowNew {
    pub id: FeatureRequestItemId,
    pub feature_request_id: FeatureRequestId,
    pub tenant_id: TenantId,
    pub feature_id: Option<FeatureId>,
    pub plan_id: Option<PlanId>,
    pub add_on_id: Option<AddOnId>,
    pub product_id: Option<ProductId>,
    pub position: i16,
    pub requested_value: Option<String>,
    pub trial_days: Option<i32>,
}

/// The resolution written once on an open request.
#[derive(Debug, Clone)]
pub struct FeatureRequestResolution {
    pub status: FeatureRequestStatusEnum,
    pub note: Option<String>,
    pub resolved_by: Option<Uuid>,
    pub resolved_by_kind: ActorTypeEnum,
}

#[derive(Debug, Clone, Default)]
pub struct FeatureRequestFilter {
    pub statuses: Vec<FeatureRequestStatusEnum>,
    pub customer_id: Option<CustomerId>,
    /// Requests asking for this.
    pub target: Option<TargetIds>,
    /// Requests past this id, in the order listed (keyset).
    pub after: Option<FeatureRequestId>,
    pub oldest_first: bool,
}

/// What an item asks for: exactly one of them is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Queryable)]
pub struct TargetIds {
    pub feature_id: Option<FeatureId>,
    pub plan_id: Option<PlanId>,
    pub add_on_id: Option<AddOnId>,
    pub product_id: Option<ProductId>,
}

/// How many requests ask for something.
#[derive(Debug, Clone, Queryable)]
pub struct RequestDemandRow {
    pub target: TargetIds,
    pub open: i64,
    pub total: i64,
    pub customers: i64,
}

/// The code and name of something an item asks for, by its id.
#[derive(Debug, Clone, Queryable)]
pub struct TargetNameRow {
    pub id: Uuid,
    pub code: String,
    pub name: String,
}
