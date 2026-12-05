//! `/api/v2/feature-requests`: a customer asking for features (access, a trial or more of a
//! limit), a plan, an add-on or a product. Accepting one may grant overrides of the features
//! asked; the customer is emailed only when the operator writes them a message.
use crate::AppState;
use crate::v2::Reader;
use crate::v2::customers::resources::{ResourceName, resource_refs, stored_resource_id};
use crate::v2::entitlements::model::granted_feature;
use crate::v2::extract::{Body, Path, Query};
use crate::v2::idempotency::committed_write;
use crate::v2::ids;
use crate::v2::pagination::{Cursor, ListQuery, Order, keyset};
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::refs::{
    AddOnRef, CustomerRef, FeatureRef, PlanRef, ProductRef, ReferenceIds, Refs, ResourceRef,
    SubscriptionRef,
};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use common_domain::ids::{BaseId, EntitlementId, FeatureRequestId, FeatureRequestItemId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_domain::feature_requests::{
    self as domain, CustomerNotice, FeatureRequestDecision, FeatureRequestGrant,
    FeatureRequestItemNew, FeatureRequestListFilter, FeatureRequestNew, GrantEnd, RequestTarget,
    ResolveFeatureRequest,
};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::FeatureRequestsInterface;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

crate::v2_list!(FeatureRequestList, FeatureRequest);

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_feature_requests, create_feature_request))
        .routes(routes!(get_feature_request))
        .routes(routes!(accept_feature_request))
        .routes(routes!(decline_feature_request))
}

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
    pub(crate) fn render(item: domain::FeatureRequestItem, refs: &Refs) -> Self {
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
pub(crate) fn item_reference_ids<'a>(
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

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct FeatureRequestListQuery {
    /// Only those in one of these statuses: repeat the parameter for several.
    #[param(style = Form, explode)]
    pub status: Option<Vec<FeatureRequestStatus>>,
    /// Only the customer's (id or external id).
    pub customer: Option<String>,
    /// Only those asking for this feature (code or id).
    pub feature: Option<String>,
    /// Only those asking for this plan (code or id).
    pub plan: Option<String>,
    /// Only those asking for this add-on (code or id).
    pub add_on: Option<String>,
    /// Only those asking for this product (code or id).
    pub product: Option<String>,
    pub limit: Option<u32>,
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<Order>,
}

/// What to ask for: a feature, a plan, an add-on or a product.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CreateFeatureRequestItem {
    Feature(RequestFeature),
    Plan(RequestPlan),
    AddOn(RequestAddOn),
    Product(RequestProduct),
}

/// A feature: access with no `value`, or a limit (a decimal or `unlimited`) or a value.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RequestFeature {
    /// The feature, by code or id.
    pub feature: String,
    #[serde(default)]
    pub value: Option<String>,
    /// Asks for a trial of so many days (1 to 365).
    #[serde(default)]
    pub trial_days: Option<i32>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RequestPlan {
    /// The plan, by code or id.
    pub plan: String,
    /// Asks for a trial of so many days (1 to 365).
    #[serde(default)]
    pub trial_days: Option<i32>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RequestAddOn {
    /// The add-on, by code or id.
    pub add_on: String,
    /// Asks for a trial of so many days (1 to 365).
    #[serde(default)]
    pub trial_days: Option<i32>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct RequestProduct {
    /// The product, by code or id.
    pub product: String,
    /// Asks for a trial of so many days (1 to 365).
    #[serde(default)]
    pub trial_days: Option<i32>,
}

/// A field naming nothing of the tenant's reads as refused at `pointer`.
fn not_found_at(pointer: &str, raw: &str) -> impl FnOnce(Problem) -> Problem {
    let pointer = pointer.to_owned();
    let raw = raw.trim().to_owned();
    move |problem| match problem.code {
        ProblemCode::NotFound => Problem::field(&pointer, "not_found", format!("No '{raw}'")),
        _ => problem,
    }
}

/// The items as the store takes them, each target read from the tenant's catalog.
pub(crate) async fn requested_items(
    state: &AppState,
    tenant_id: TenantId,
    items: Vec<CreateFeatureRequestItem>,
) -> Result<Vec<FeatureRequestItemNew>, Problem> {
    let mut requested = Vec::with_capacity(items.len());
    for (index, item) in items.into_iter().enumerate() {
        let at = |field: &str| format!("/items/{index}/{field}");
        let (target, requested_value, trial_days) = match item {
            CreateFeatureRequestItem::Feature(f) => {
                let feature = granted_feature(state, tenant_id, &f.feature, &at("feature")).await?;
                (RequestTarget::Feature(feature.id), f.value, f.trial_days)
            }
            CreateFeatureRequestItem::Plan(p) => {
                let id = ids::plan_id(state, tenant_id, &p.plan)
                    .await
                    .map_err(not_found_at(&at("plan"), &p.plan))?;
                (RequestTarget::Plan(id), None, p.trial_days)
            }
            CreateFeatureRequestItem::AddOn(a) => {
                let id = ids::add_on_id(state, tenant_id, &a.add_on)
                    .await
                    .map_err(not_found_at(&at("add_on"), &a.add_on))?;
                (RequestTarget::AddOn(id), None, a.trial_days)
            }
            CreateFeatureRequestItem::Product(p) => {
                let id = ids::product_id(state, tenant_id, &p.product)
                    .await
                    .map_err(not_found_at(&at("product"), &p.product))?;
                (RequestTarget::Product(id), None, p.trial_days)
            }
        };
        requested.push(FeatureRequestItemNew {
            target,
            requested_value,
            trial_days,
        });
    }
    Ok(requested)
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateFeatureRequest {
    /// The customer, by id or external id.
    pub customer: String,
    /// One of the customer's subscriptions the request is about, by id or external id.
    #[serde(default)]
    pub subscription: Option<String>,
    /// One of the customer's stored resources the request is about.
    #[serde(default)]
    pub resource: Option<ResourceName>,
    /// 1 to 20 things asked for, each once.
    pub items: Vec<CreateFeatureRequestItem>,
    #[serde(default)]
    pub message: Option<String>,
    /// Who asked (an email or a name).
    #[serde(default)]
    pub requested_by: Option<String>,
}

/// An override to grant for a requested feature.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct FeatureRequestGrantInput {
    /// The requested feature, by code or id.
    pub feature: String,
    /// In place of the value asked for.
    #[serde(default)]
    pub value: Option<String>,
    /// When the override ends: left out, after the trial asked for (else never); `null`, never.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub valid_until: Option<Option<ApiDateTime>>,
}

/// An email to the customer: sent only when given.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct NotifyCustomer {
    pub message: String,
}

#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct AcceptFeatureRequest {
    /// The overrides to grant. Left out, every feature as asked (a plan, an add-on or a product
    /// asked for is handled outside the request); `[]` grants none (an upgrade answers it).
    #[serde(default)]
    pub grants: Option<Vec<FeatureRequestGrantInput>>,
    /// An internal note, never shown to the customer.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub notify_customer: Option<NotifyCustomer>,
}

#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct DeclineFeatureRequest {
    /// An internal note, never shown to the customer.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub notify_customer: Option<NotifyCustomer>,
}

fn request_id(raw: &str) -> Result<FeatureRequestId, Problem> {
    ids::plain_id::<FeatureRequestId>(raw, "feature request")
}

/// The requests as responses read them, the keys of everything they name read once.
pub(crate) async fn render_all(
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
            resolved_at: request.resolved_at.map(Into::into),
            customer_message: request.customer_message,
            customer_notified_at: request.customer_notified_at.map(Into::into),
            created_at: request.created_at.into(),
        })
        .collect())
}

/// The request as `GET /feature-requests/{id}` reads it.
pub(crate) async fn render(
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

/// List feature requests
///
/// Newest first unless `order=asc`; filter by status, customer or feature.
#[utoipa::path(
    get,
    tag = "Feature requests",
    path = "/api/v2/feature-requests",
    params(FeatureRequestListQuery),
    responses(
        (status = 200, description = "A page of feature requests", body = FeatureRequestList),
        (status = 404, description = "The customer or the feature is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The cursor or limit is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_feature_requests(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<FeatureRequestListQuery>,
) -> Result<Json<FeatureRequestList>, Problem> {
    const LIST: &str = "feature_requests";
    let tenant_id = auth.tenant_id;
    let paging = ListQuery::new(query.limit, query.after, query.order);
    let limit = paging.limit()?;
    let cursor = paging.cursor(LIST)?;
    let customer_id = match query.customer.as_deref() {
        Some(raw) => Some(ids::customer(&state, tenant_id, raw).await?.id),
        None => None,
    };
    let target = match (
        query.feature.as_deref(),
        query.plan.as_deref(),
        query.add_on.as_deref(),
        query.product.as_deref(),
    ) {
        (None, None, None, None) => None,
        (Some(raw), None, None, None) => Some(RequestTarget::Feature(
            ids::feature(&state, tenant_id, raw).await?.id,
        )),
        (None, Some(raw), None, None) => Some(RequestTarget::Plan(
            ids::plan_id(&state, tenant_id, raw).await?,
        )),
        (None, None, Some(raw), None) => Some(RequestTarget::AddOn(
            ids::add_on_id(&state, tenant_id, raw).await?,
        )),
        (None, None, None, Some(raw)) => Some(RequestTarget::Product(
            ids::product_id(&state, tenant_id, raw).await?,
        )),
        _ => {
            return Err(Problem::field(
                "/feature",
                "invalid",
                "Filter by one of feature, plan, add_on or product",
            ));
        }
    };
    let filter = FeatureRequestListFilter {
        statuses: query
            .status
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect(),
        customer_id,
        target,
        after: cursor.map(|Cursor(after)| FeatureRequestId::from(after)),
        oldest_first: !paging.newest_first(),
    };
    let limit_plus_one = u32::try_from(limit + 1).unwrap_or(u32::MAX);
    let requests = state
        .store
        .list_feature_requests(tenant_id, filter, limit_plus_one)
        .await?;
    let paged = keyset(requests, limit, LIST, |request| request.id.as_uuid());
    Ok(Json(FeatureRequestList {
        data: render_all(&state, tenant_id, paged.data).await?,
        next_cursor: paged.next_cursor,
        has_more: paged.has_more,
    }))
}

/// Create a feature request
///
/// A customer asks for features (access, a trial with `trial_days`, or more of a limit with
/// `value`), a plan, an add-on or a product. It lands on the customer, open, and sends
/// `feature_request.created`.
#[utoipa::path(
    post,
    tag = "Feature requests",
    path = "/api/v2/feature-requests",
    request_body(
        content = CreateFeatureRequest,
        example = json!({
            "customer": "acme",
            "items": [
                {"type": "feature", "feature": "sso"},
                {"type": "feature", "feature": "seats", "value": "50"},
                {"type": "add_on", "add_on": "audit_log", "trial_days": 14},
                {"type": "plan", "plan": "enterprise"}
            ],
            "message": "We are rolling out to the whole team next month",
            "requested_by": "ops@acme.com"
        })
    ),
    responses(
        (status = 201, description = "Created", body = FeatureRequest),
        (status = 404, description = "The customer, the subscription, the resource or a feature is not found", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_feature_request(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Body(body): Body<CreateFeatureRequest>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let customer = ids::customer(&state, tenant_id, &body.customer).await?;
    let subscription_id = match body.subscription.as_deref() {
        Some(raw) => Some(ids::subscription_id(&state, tenant_id, raw).await?),
        None => None,
    };
    let resource_id = match &body.resource {
        Some(name) => {
            Some(stored_resource_id(&state, tenant_id, customer.id, name, "/resource").await?)
        }
        None => None,
    };
    let items = requested_items(&state, tenant_id, body.items).await?;
    let created = state
        .store
        .create_feature_request(
            &auth.as_actor(),
            tenant_id,
            FeatureRequestNew {
                customer_id: customer.id,
                subscription_id,
                resource_id,
                license_id: None,
                source: domain::FeatureRequestSource::Api,
                message: body.message.unwrap_or_default(),
                requested_by: body.requested_by,
                items,
            },
        )
        .await
        .map_err(|error| Problem::at("", error))?;
    let id = created.id;
    Ok(committed_write(
        StatusCode::CREATED,
        render_all(&state, tenant_id, vec![created])
            .await
            .and_then(|mut rendered| rendered.pop().ok_or_else(Problem::internal)),
        || serde_json::json!({ "id": id.to_string() }),
    ))
}

/// Get a feature request
#[utoipa::path(
    get,
    tag = "Feature requests",
    path = "/api/v2/feature-requests/{id}",
    params(("id" = String, Path, description = "Feature request id")),
    responses(
        (status = 200, description = "The feature request", body = FeatureRequest),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_feature_request(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<FeatureRequest>, Problem> {
    Ok(Json(
        render(&state, auth.tenant_id, request_id(&id)?).await?,
    ))
}

fn notice(notify: Option<NotifyCustomer>) -> Option<CustomerNotice> {
    notify.map(|notify| CustomerNotice {
        message: notify.message,
    })
}

async fn resolve(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    id: FeatureRequestId,
    resolve: ResolveFeatureRequest,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let resolved = state
        .store
        .resolve_feature_request(&auth.as_actor(), tenant_id, id, resolve)
        .await
        .map_err(|error| Problem::at("", error))?;
    Ok(committed_write(
        StatusCode::OK,
        render_all(state, tenant_id, vec![resolved])
            .await
            .and_then(|mut rendered| rendered.pop().ok_or_else(Problem::internal)),
        || serde_json::json!({ "id": id.to_string() }),
    ))
}

/// Accept a feature request
///
/// Grants a customer override per feature in `grants` (every feature as asked when left out)
/// and sends `feature_request.resolved`. The customer is emailed only with `notify_customer`.
#[utoipa::path(
    post,
    tag = "Feature requests",
    path = "/api/v2/feature-requests/{id}/accept",
    params(("id" = String, Path, description = "Feature request id")),
    request_body(
        content = AcceptFeatureRequest,
        example = json!({
            "grants": [
                {"feature": "seats", "value": "40", "valid_until": "2027-03-01T00:00:00Z"}
            ],
            "note": "40 until the renewal call",
            "notify_customer": {"message": "We raised your seats to 40 until March."}
        })
    ),
    responses(
        (status = 200, description = "Accepted", body = FeatureRequest),
        (status = 404, description = "Not found, or a granted feature is not requested", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The request is already resolved", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn accept_feature_request(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Body(body): Body<AcceptFeatureRequest>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let id = request_id(&id)?;
    let request = state.store.get_feature_request(tenant_id, id).await?;
    let grants = match body.grants {
        None => request
            .items
            .iter()
            .filter(|item| item.feature_id().is_some())
            .map(FeatureRequestGrant::as_requested)
            .collect(),
        Some(inputs) => {
            let mut grants = Vec::with_capacity(inputs.len());
            for (index, input) in inputs.into_iter().enumerate() {
                let pointer = format!("/grants/{index}/feature");
                let feature = ids::feature(&state, tenant_id, &input.feature)
                    .await
                    .map_err(|problem| match problem.code {
                        ProblemCode::NotFound => Problem::field(
                            &pointer,
                            "not_found",
                            format!("No feature '{}'", input.feature.trim()),
                        ),
                        _ => problem,
                    })?;
                let item = request
                    .items
                    .iter()
                    .find(|item| item.feature_id() == Some(feature.id))
                    .ok_or_else(|| {
                        Problem::field(
                            &pointer,
                            "not_requested",
                            "The request does not ask for this feature",
                        )
                    })?;
                grants.push(FeatureRequestGrant {
                    item_id: item.id,
                    value: input.value,
                    ends: match input.valid_until {
                        None => GrantEnd::AfterTrial,
                        Some(None) => GrantEnd::Never,
                        Some(Some(until)) => GrantEnd::At(until.into()),
                    },
                });
            }
            grants
        }
    };
    resolve(
        &state,
        &auth,
        id,
        ResolveFeatureRequest {
            decision: FeatureRequestDecision::Accept { grants },
            note: body.note,
            notify_customer: notice(body.notify_customer),
        },
    )
    .await
}

/// Decline a feature request
///
/// Sends `feature_request.resolved`. The customer is emailed only with `notify_customer`.
#[utoipa::path(
    post,
    tag = "Feature requests",
    path = "/api/v2/feature-requests/{id}/decline",
    params(("id" = String, Path, description = "Feature request id")),
    request_body(
        content = DeclineFeatureRequest,
        example = json!({
            "note": "Not on the roadmap this year",
            "notify_customer": {"message": "SSO is part of the Enterprise plan; happy to talk upgrades."}
        })
    ),
    responses(
        (status = 200, description = "Declined", body = FeatureRequest),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The request is already resolved", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn decline_feature_request(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Body(body): Body<DeclineFeatureRequest>,
) -> Result<Response, Problem> {
    let id = request_id(&id)?;
    resolve(
        &state,
        &auth,
        id,
        ResolveFeatureRequest {
            decision: FeatureRequestDecision::Decline,
            note: body.note,
            notify_customer: notice(body.notify_customer),
        },
    )
    .await
}
