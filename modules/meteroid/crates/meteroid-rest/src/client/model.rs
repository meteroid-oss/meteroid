//! The client API's own resources. The routes v2.3.3 served answer as it did (its fields,
//! statuses and list), with what this release adds beside them in API v2's conventions; each is
//! a projection of what v2 reads, so nothing only the merchant reads (custom properties, MRR,
//! invoicing, tax) can reach a browser through a shared struct.
use crate::entitlements::model::EffectiveEntitlement;
use crate::subscriptions::model::SubscriptionStatusEnum;
use crate::v2::charges::Cadence;
use crate::v2::customers::entitlements::EntitlementSnapshot;
use crate::v2::customers::model::CustomerKind;
use crate::v2::subscriptions::model::{CurrentPeriod, Dates, SubscriptionTrial};
use chrono::NaiveDate;
use common_domain::ids::{CustomerId, PlanId, SubscriptionId, string_serde};
use meteroid_rest_common::model::BillingPeriodEnum;
use serde::Serialize;
use utoipa::ToSchema;

/// The customer the token was minted for: who it is, as v2 reads a customer.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ClientCustomer {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: CustomerId,
    /// The merchant's own id of the customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(rename = "type")]
    pub kind: CustomerKind,
    /// A company's name, or a person's full name.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_name: Option<String>,
    /// The billing email.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// What the customer is billed in (ISO 4217); absent until its first subscription, invoice
    /// or wallet credit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Deprecated: read `email`.
    #[schema(deprecated)]
    pub billing_email: Option<String>,
    /// Deprecated: read `external_id`. `null` when it has none, as v2.3.3 sent it.
    #[schema(deprecated)]
    pub alias: Option<String>,
}

/// The plan a subscription is on, by code, with its name to show.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ClientPlanRef {
    pub code: String,
    pub name: String,
    pub version: i32,
    /// The option bought, by alias; none for a subscription older than options.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
}

/// A subscription of the customer, as v2's summary reads it (`GET
/// /api/v2/subscriptions/{id}/summary`), less what only the merchant reads: its MRR, invoicing,
/// custom properties, resource and external id.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ClientSubscription {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: SubscriptionId,
    pub plan: ClientPlanRef,
    /// As v2.3.3 sent it (`ACTIVE`, `TRIAL_ACTIVE`…).
    pub status: SubscriptionStatusEnum,
    pub currency: String,
    /// How often it renews.
    #[serde(rename = "cadence")]
    pub period: Cadence,
    pub dates: Dates,
    pub current_period: CurrentPeriod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial: Option<SubscriptionTrial>,
    /// Deprecated: read `plan`.
    #[serde(serialize_with = "string_serde::serialize")]
    #[schema(deprecated)]
    pub plan_id: PlanId,
    /// Deprecated: read `plan.name`.
    #[schema(deprecated)]
    pub plan_name: String,
    /// Deprecated: read `plan.version`.
    #[schema(deprecated)]
    pub plan_version: u32,
    /// Deprecated: read `cadence`.
    #[schema(deprecated)]
    pub billing_period: Option<BillingPeriodEnum>,
    /// Deprecated: read `dates.start_date`.
    #[schema(deprecated)]
    pub start_date: NaiveDate,
    /// Deprecated: read `dates.end_date`.
    #[schema(deprecated)]
    pub end_date: Option<NaiveDate>,
    /// Deprecated: read `current_period.start`.
    #[schema(deprecated)]
    pub current_period_start: NaiveDate,
    /// Deprecated: read `current_period.end`.
    #[schema(deprecated)]
    pub current_period_end: Option<NaiveDate>,
}

/// The customer's current subscriptions, newest first, at most 100, as v2.3.3 listed them.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ClientSubscriptionListResponse {
    pub data: Vec<ClientSubscription>,
}

/// The entitlement snapshot, with v2.3.3's list of the customer's effective entitlements beside
/// it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ClientEntitlements {
    #[serde(flatten)]
    pub(crate) snapshot: EntitlementSnapshot,
    /// Deprecated: read `entitlements`. The customer's effective entitlements in v2.3.3's shape
    /// (the server API v1's `EffectiveEntitlement`).
    #[schema(deprecated, value_type = Vec<Object>)]
    pub(crate) data: Vec<EffectiveEntitlement>,
}
