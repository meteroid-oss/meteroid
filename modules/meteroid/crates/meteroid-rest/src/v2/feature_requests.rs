//! A feature request as API v2 reads it: `GET /api/v2/feature-requests/{id}` of the edition's
//! module, and the `data` of its `feature_request.*` webhooks.
use crate::v2::Reader;
use crate::v2::customers::resources::resource_refs;
use crate::v2::problem::Problem;
use crate::v2::refs::{
    AddOnRef, CustomerRef, FeatureRef, PlanRef, ProductRef, ReferenceIds, Refs, ResourceRef,
    SubscriptionRef,
};
use common_domain::ids::{EntitlementId, FeatureRequestId, FeatureRequestItemId, TenantId};
use meteroid_domain::feature_requests::{self as domain, RequestTarget};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::FeatureRequestsInterface;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FeatureRequestStatus {
    Open,
    Accepted,
    Declined,
}

impl From<domain::FeatureRequestStatus> for FeatureRequestStatus {
    fn from(status: domain::FeatureRequestStatus) -> Self {
        match status {
            domain::FeatureRequestStatus::Open => Self::Open,
            domain::FeatureRequestStatus::Accepted => Self::Accepted,
            domain::FeatureRequestStatus::Declined => Self::Declined,
        }
    }
}

impl From<FeatureRequestStatus> for domain::FeatureRequestStatus {
    fn from(status: FeatureRequestStatus) -> Self {
        match status {
            FeatureRequestStatus::Open => Self::Open,
            FeatureRequestStatus::Accepted => Self::Accepted,
            FeatureRequestStatus::Declined => Self::Declined,
        }
    }
}

/// Where the request was made.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FeatureRequestSource {
    Dashboard,
    Api,
    /// Your app, through the client API.
    Client,
    Portal,
    /// A licensed self-hosted installation.
    License,
}

impl From<domain::FeatureRequestSource> for FeatureRequestSource {
    fn from(source: domain::FeatureRequestSource) -> Self {
        match source {
            domain::FeatureRequestSource::Dashboard => Self::Dashboard,
            domain::FeatureRequestSource::Api => Self::Api,
            domain::FeatureRequestSource::Client => Self::Client,
            domain::FeatureRequestSource::Portal => Self::Portal,
            domain::FeatureRequestSource::License => Self::License,
        }
    }
}

/// What a request asks for: a feature, a plan, an add-on or a product.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FeatureRequestItem {
    Feature(RequestedFeature),
    Plan(RequestedPlan),
    AddOn(RequestedAddOn),
    Product(RequestedProduct),
}

/// A feature asked for: access, a trial, or more of a limit.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct RequestedFeature {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: FeatureRequestItemId,
    pub feature: FeatureRef,
    /// A limit (a decimal or `unlimited`) or a value; none asks for access.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// A trial: the override granted ends after so many days.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial_days: Option<i32>,
    /// The customer override accepting the request granted for this feature.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "common_domain::ids::string_serde_opt::serialize"
    )]
    #[schema(value_type = Option<String>)]
    pub entitlement_id: Option<EntitlementId>,
}

/// A plan asked for, or a trial of it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct RequestedPlan {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: FeatureRequestItemId,
    pub plan: PlanRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial_days: Option<i32>,
}

/// An add-on asked for, or a trial of it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct RequestedAddOn {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: FeatureRequestItemId,
    pub add_on: AddOnRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial_days: Option<i32>,
}

/// A product asked for, or a trial of it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct RequestedProduct {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: FeatureRequestItemId,
    pub product: ProductRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial_days: Option<i32>,
}

impl FeatureRequestItem {
    pub fn render(item: domain::FeatureRequestItem, refs: &Refs) -> Self {
        let id = item.id;
        let trial_days = item.trial_days;
        match item.target {
            RequestTarget::Feature(feature) => Self::Feature(RequestedFeature {
                id,
                feature: refs.feature(feature),
                value: item.requested_value,
                trial_days,
                entitlement_id: item.entitlement_id,
            }),
            RequestTarget::Plan(plan) => Self::Plan(RequestedPlan {
                id,
                plan: refs.plan(plan, None, None),
                trial_days,
            }),
            RequestTarget::AddOn(add_on) => Self::AddOn(RequestedAddOn {
                id,
                add_on: refs.add_on(add_on),
                trial_days,
            }),
            RequestTarget::Product(product) => Self::Product(RequestedProduct {
                id,
                product: refs.product(product),
                trial_days,
            }),
        }
    }
}

/// The keys of everything the requests' items name.
pub fn item_reference_ids<'a>(
    items: impl Iterator<Item = &'a domain::FeatureRequestItem>,
    mut ids: ReferenceIds,
) -> ReferenceIds {
    for item in items {
        match item.target {
            RequestTarget::Feature(id) => ids.features.push(id),
            RequestTarget::Plan(id) => ids.plans.push(id),
            RequestTarget::AddOn(id) => ids.add_ons.push(id),
            RequestTarget::Product(id) => ids.products.push(id),
        }
    }
    ids
}

#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct FeatureRequest {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: FeatureRequestId,
    pub customer: CustomerRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceRef>,
    pub source: FeatureRequestSource,
    pub status: FeatureRequestStatus,
    pub message: String,
    /// Who asked, as the requester wrote it (an email or a name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    pub items: Vec<FeatureRequestItem>,
    /// The operator's internal note on resolving it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<ApiDateTime>,
    /// What the customer was emailed on resolving it, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub customer_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub customer_notified_at: Option<ApiDateTime>,
    pub created_at: ApiDateTime,
}

/// The requests as responses read them, the keys of everything they name read once.
pub async fn render_all(
    reader: &impl Reader,
    tenant_id: TenantId,
    requests: Vec<domain::FeatureRequest>,
) -> Result<Vec<FeatureRequest>, Problem> {
    let ids = item_reference_ids(
        requests.iter().flat_map(|r| r.items.iter()),
        ReferenceIds {
            customers: requests.iter().map(|r| r.customer_id).collect(),
            subscriptions: requests.iter().filter_map(|r| r.subscription_id).collect(),
            ..ReferenceIds::default()
        },
    );
    let refs = Refs::load(reader.store(), tenant_id, &ids).await?;
    let resources = resource_refs(
        reader,
        tenant_id,
        requests.iter().filter_map(|r| r.resource_id),
    )
    .await?;
    Ok(requests
        .into_iter()
        .map(|request| FeatureRequest {
            id: request.id,
            customer: refs.customer(request.customer_id),
            subscription: request.subscription_id.map(|id| refs.subscription(id)),
            resource: request.resource_id.map(|id| {
                resources
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| ResourceRef::of_id(id))
            }),
            source: request.source.into(),
            status: request.status.into(),
            message: request.message,
            requested_by: request.requested_by,
            items: request
                .items
                .into_iter()
                .map(|item| FeatureRequestItem::render(item, &refs))
                .collect(),
            resolution_note: request.resolution_note,
            resolved_at: request.resolved_at.map(ApiDateTime::utc),
            customer_message: request.customer_message,
            customer_notified_at: request.customer_notified_at.map(ApiDateTime::utc),
            created_at: ApiDateTime::utc(request.created_at),
        })
        .collect())
}

/// The request as `GET /feature-requests/{id}` reads it.
pub async fn render(
    reader: &impl Reader,
    tenant_id: TenantId,
    id: FeatureRequestId,
) -> Result<FeatureRequest, Problem> {
    let request = reader.store().get_feature_request(tenant_id, id).await?;
    render_all(reader, tenant_id, vec![request])
        .await?
        .into_iter()
        .next()
        .ok_or_else(Problem::internal)
}
