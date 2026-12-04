use chrono::{DateTime, Utc};
use common_domain::ids::{CustomerId, PlanId, PortalPolicyId, QuoteId, SubscriptionId, TenantId};
use diesel::{Insertable, Queryable, Selectable};

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::named_portal_policy)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct NamedPortalPolicyRow {
    pub id: PortalPolicyId,
    pub tenant_id: TenantId,
    pub name: String,
    /// `self_serve` or `sales_led`.
    pub built_in: Option<String>,
    pub actions: serde_json::Value,
    pub increase_payment: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::plan_portal_policy)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PlanPortalPolicyRow {
    pub plan_id: PlanId,
    pub tenant_id: TenantId,
    pub portal_policy_id: PortalPolicyId,
}

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::subscription_portal_access)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct SubscriptionPortalAccessRow {
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub portal_policy_id: Option<PortalPolicyId>,
    pub actions: serde_json::Value,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::quote_portal_access)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuotePortalAccessRow {
    pub quote_id: QuoteId,
    pub tenant_id: TenantId,
    pub portal_policy_id: Option<PortalPolicyId>,
    pub actions: serde_json::Value,
    pub updated_at: DateTime<Utc>,
}

/// The tenant's account choices; its `increase_payment` and `rules` are no longer read.
#[derive(Debug, Clone, Queryable, Selectable)]
#[diesel(table_name = crate::schema::portal_policy)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PortalAccountRow {
    pub tenant_id: TenantId,
    pub actions: serde_json::Value,
    pub spend_limit_stops: bool,
}

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::customer_portal_override)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct CustomerPortalOverrideRow {
    pub customer_id: CustomerId,
    pub tenant_id: TenantId,
    pub actions: serde_json::Value,
    pub updated_at: DateTime<Utc>,
}
