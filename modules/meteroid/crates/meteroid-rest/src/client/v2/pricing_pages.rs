//! A product family's pricing page, read anonymously with a publishable key (cacheable, the same
//! for every visitor) or by a signed-in customer with its token, which adds where each card
//! stands for that customer.
use super::model::CardEligibility;
use crate::AppState;
use crate::client::public::cacheable;
use crate::client::{AuthorizedAsCustomer, AuthorizedAsPublishable};
use crate::v2::extract::{Path, Query};
use crate::v2::pricing_pages::{self, PricingPage, PricingPageQuery};
use crate::v2::problem::Problem;
use crate::v2::refs::SubscriptionRef;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use common_domain::ids::{BaseId, TenantId};
use http::HeaderMap;
use meteroid_domain::enums::SubscriptionStatusEnum;
use meteroid_domain::subscriptions::Subscription;
use meteroid_store::repositories::SubscriptionPagesInterface;
use meteroid_store::repositories::plans::PlansInterfaceAuto;
use meteroid_store::repositories::product_families::ProductFamilyInterface;
use meteroid_store::repositories::subscription_pages::SubscriptionPageFilter;
use serde::Serialize;
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// The customer's place on the page.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = PricingPageCustomer)]
pub struct PricingPageCustomer {
    /// The customer's subscription to a plan of the page; absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    /// Where each card stands for the customer, by plan code; empty without a subscription.
    pub eligibility: BTreeMap<String, CardEligibility>,
}

/// A pricing page, with the customer's place on it when read with a customer token.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[schema(as = ClientPricingPage)]
pub struct ClientPricingPage {
    #[serde(flatten)]
    pub page: PricingPage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub customer: Option<PricingPageCustomer>,
}

/// Get a pricing page
///
/// A product family's pricing page: its self-serve ladder priced in one currency and one
/// option, card by card, a sales-led plan's hidden price left out. With a publishable key, the
/// same for every visitor and cacheable (`Cache-Control: public`, a weak `ETag`). With a customer
/// token, `customer` adds where each card stands for the customer: its current plan, upgrades
/// and downgrades. `GET /api/client/v2/pricing-page` reads it without naming a family.
#[utoipa::path(
    get,
    tag = "Pricing pages",
    path = "/api/client/v2/pricing-pages/{family}",
    operation_id = "get_pricing_page",
    params(
        ("family" = String, Path, description = "Product family code or id, e.g. `default`: the family every tenant starts with"),
        PricingPageQuery,
    ),
    responses(
        (status = 200, description = "The pricing page", body = ClientPricingPage),
        (status = 304, description = "Unchanged since the `ETag` sent in `If-None-Match` (publishable key)"),
        (status = 403, description = "The publishable key is not accepted from the request's origin", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "No such product family", body = Problem, content_type = "application/problem+json"),
    ),
    security(("publishable_key" = []), ("customer_token" = []))
)]
pub async fn get_pricing_page(
    publishable: Option<Extension<AuthorizedAsPublishable>>,
    customer: Option<Extension<AuthorizedAsCustomer>>,
    State(state): State<AppState>,
    Path(family): Path<String>,
    Query(query): Query<PricingPageQuery>,
    headers: HeaderMap,
) -> Result<Response, Problem> {
    serve(publishable, customer, &state, Some(family), query, &headers).await
}

/// Get the default pricing page
///
/// The pricing page of the customer's family, the one its current subscription's plan is in,
/// with a customer token; else, and with a publishable key, of the tenant's default family (its
/// first live one, `default` unless renamed). As `GET /api/client/v2/pricing-pages/{family}`
/// otherwise.
#[utoipa::path(
    get,
    tag = "Pricing pages",
    path = "/api/client/v2/pricing-page",
    operation_id = "get_default_pricing_page",
    params(PricingPageQuery),
    responses(
        (status = 200, description = "The pricing page", body = ClientPricingPage),
        (status = 304, description = "Unchanged since the `ETag` sent in `If-None-Match` (publishable key)"),
        (status = 403, description = "The publishable key is not accepted from the request's origin", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "The tenant has no live product family", body = Problem, content_type = "application/problem+json"),
    ),
    security(("publishable_key" = []), ("customer_token" = []))
)]
pub async fn get_default_pricing_page(
    publishable: Option<Extension<AuthorizedAsPublishable>>,
    customer: Option<Extension<AuthorizedAsCustomer>>,
    State(state): State<AppState>,
    Query(query): Query<PricingPageQuery>,
    headers: HeaderMap,
) -> Result<Response, Problem> {
    serve(publishable, customer, &state, None, query, &headers).await
}

async fn serve(
    publishable: Option<Extension<AuthorizedAsPublishable>>,
    customer: Option<Extension<AuthorizedAsCustomer>>,
    state: &AppState,
    family: Option<String>,
    query: PricingPageQuery,
    headers: &HeaderMap,
) -> Result<Response, Problem> {
    match (publishable, customer) {
        (_, Some(Extension(auth))) => {
            let subscriptions = current_subscriptions(state, auth.tenant_id, &auth).await?;
            let family = match family {
                Some(family) => family,
                None => customer_family(state, auth.tenant_id, &subscriptions).await?,
            };
            let page = pricing_pages::render(state, auth.tenant_id, &family, query).await?;
            let customer = place(&subscriptions, &page);
            Ok(Json(ClientPricingPage {
                page,
                customer: Some(customer),
            })
            .into_response())
        }
        (Some(Extension(auth)), None) => {
            let family = match family {
                Some(family) => family,
                None => default_family(state, auth.tenant_id).await?,
            };
            let page = pricing_pages::render(state, auth.tenant_id, &family, query).await?;
            Ok(cacheable(
                headers,
                &ClientPricingPage {
                    page,
                    customer: None,
                },
            ))
        }
        (None, None) => Err(Problem::new(
            http::StatusCode::UNAUTHORIZED,
            crate::v2::problem::ProblemCode::Unauthorized,
            "A publishable key or a customer token is required.",
        )),
    }
}

async fn default_family(state: &AppState, tenant_id: TenantId) -> Result<String, Problem> {
    Ok(state
        .store
        .find_default_product_family(tenant_id)
        .await?
        .id
        .as_base62())
}

/// The family of the customer's newest current subscription, else the tenant's default.
async fn customer_family(
    state: &AppState,
    tenant_id: TenantId,
    subscriptions: &[Subscription],
) -> Result<String, Problem> {
    let Some(subscription) = subscriptions.first() else {
        return default_family(state, tenant_id).await;
    };
    let plan = state
        .store
        .get_plan_by_version_id(subscription.plan_version_id, tenant_id)
        .await?;
    Ok(plan.plan.product_family_id.as_base62())
}

/// The customer's current subscriptions, newest first.
async fn current_subscriptions(
    state: &AppState,
    tenant_id: TenantId,
    auth: &AuthorizedAsCustomer,
) -> Result<Vec<Subscription>, Problem> {
    Ok(state
        .store
        .list_subscriptions_after(
            tenant_id,
            SubscriptionPageFilter {
                customer_id: Some(auth.customer_id),
                status: Some(vec![
                    SubscriptionStatusEnum::PendingActivation,
                    SubscriptionStatusEnum::TrialActive,
                    SubscriptionStatusEnum::Active,
                    SubscriptionStatusEnum::TrialExpired,
                ]),
                newest_first: true,
                ..SubscriptionPageFilter::default()
            },
            None,
            100,
        )
        .await?
        .into_iter()
        .map(|item| item.subscription)
        .collect())
}

/// The customer's current subscription to a plan of the page, and each card against it.
fn place(subscriptions: &[Subscription], page: &PricingPage) -> PricingPageCustomer {
    let current = subscriptions.iter().find_map(|subscription| {
        page.cards
            .iter()
            .position(|card| card.plan.id == subscription.plan_id)
            .map(|rank| (rank, subscription))
    });
    match current {
        None => PricingPageCustomer {
            subscription: None,
            eligibility: BTreeMap::new(),
        },
        Some((rank, subscription)) => PricingPageCustomer {
            subscription: Some(SubscriptionRef {
                id: subscription.id,
                external_id: None,
            }),
            eligibility: eligibility(page, rank),
        },
    }
}

/// Each card against the one at `current` on the ladder.
fn eligibility(page: &PricingPage, current: usize) -> BTreeMap<String, CardEligibility> {
    page.cards
        .iter()
        .enumerate()
        .map(|(rank, card)| {
            let place = match rank.cmp(&current) {
                std::cmp::Ordering::Less => CardEligibility::Downgrade,
                std::cmp::Ordering::Equal => CardEligibility::Current,
                std::cmp::Ordering::Greater => CardEligibility::Upgrade,
            };
            (card.plan.code.clone(), place)
        })
        .collect()
}
