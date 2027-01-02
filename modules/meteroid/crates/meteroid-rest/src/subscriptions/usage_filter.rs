//! v1's usage filter, carried by the subscription's resource (as the release converted them): a
//! filter on `property` is the customer's resource of the type keyed by that property alone, its
//! key value the filter's value.
use crate::subscriptions::model::{Subscription, SubscriptionDetails, UsageFilter};
use chrono::NaiveDate;
use common_domain::ids::{AliasOr, CustomerId, ResourceId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use meteroid_app::errors::RestApiError;
use meteroid_domain::CreateSubscription;
use meteroid_domain::SubscriptionStatusEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::resources::ResourceType;
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::ResourcesInterface;
use meteroid_store::repositories::resources::ResourceUpsert;
use meteroid_store::{Services, Store};
use std::collections::HashMap;

const MAX_USAGE_FILTER_LEN: usize = 256;

fn single_key(resource_type: &ResourceType) -> Option<&str> {
    match resource_type.keys.as_slice() {
        [key] => Some(key.as_str()),
        _ => None,
    }
}

/// The filters these resources read as; a resource whose type has several keys has none.
pub async fn filters_of(
    store: &Store,
    tenant_id: TenantId,
    resource_ids: &[ResourceId],
) -> Result<HashMap<ResourceId, UsageFilter>, RestApiError> {
    if resource_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let resources = store.get_resources_by_ids(tenant_id, resource_ids).await?;
    let types: HashMap<_, _> = store
        .list_resource_types(tenant_id, true)
        .await?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    Ok(resources
        .into_iter()
        .filter_map(|resource| {
            let key = single_key(types.get(&resource.resource_type_id)?)?;
            Some((
                resource.id,
                UsageFilter {
                    property: key.to_string(),
                    value: resource.key_value,
                },
            ))
        })
        .collect())
}

/// v1 dated a filter set at creation from the start date (the release converted only those).
fn effective_from(timezone_history: &TimezoneHistory, start_date: NaiveDate) -> ApiDateTime {
    ApiDateTime::utc(timezone_history.start_of(start_date))
}

/// `calendar` is the subscription's customer's.
pub fn with_filter(
    subscription: Subscription,
    filters: &HashMap<ResourceId, UsageFilter>,
    timezone_history: &TimezoneHistory,
) -> Subscription {
    let usage_filter = subscription
        .resource_id
        .and_then(|id| filters.get(&id).cloned());
    let usage_filter_effective_from = usage_filter
        .as_ref()
        .map(|_| effective_from(timezone_history, subscription.start_date));
    Subscription {
        usage_filter,
        usage_filter_effective_from,
        ..subscription
    }
}

/// `calendar` is the subscription's customer's.
pub fn details_with_filter(
    details: SubscriptionDetails,
    filters: &HashMap<ResourceId, UsageFilter>,
    timezone_history: &TimezoneHistory,
) -> SubscriptionDetails {
    let usage_filter = details.resource_id.and_then(|id| filters.get(&id).cloned());
    let usage_filter_effective_from = usage_filter
        .as_ref()
        .map(|_| effective_from(timezone_history, details.start_date));
    SubscriptionDetails {
        usage_filter,
        usage_filter_effective_from,
        ..details
    }
}

/// v2.3.3's checks, with its messages.
fn validate(filter: &UsageFilter) -> Result<(), RestApiError> {
    for (name, field) in [("property", &filter.property), ("value", &filter.value)] {
        let refusal = if field.trim().is_empty() {
            "must not be empty".to_string()
        } else if field.trim() != field {
            "must not start or end with whitespace".to_string()
        } else if field.len() > MAX_USAGE_FILTER_LEN {
            format!("must be at most {MAX_USAGE_FILTER_LEN} bytes")
        } else {
            continue;
        };
        return Err(RestApiError::InvalidInput(format!(
            "the usage filter {name} {refusal}"
        )));
    }
    Ok(())
}

/// The resource type a filter on `filter.property` is a resource of: the one keyed by it alone.
async fn type_for(
    store: &Store,
    tenant_id: TenantId,
    filter: &UsageFilter,
) -> Result<ResourceType, RestApiError> {
    validate(filter)?;
    let types = store.list_resource_types(tenant_id, true).await?;
    let Some(resource_type) = types
        .into_iter()
        .find(|t| t.keys.contains(&filter.property))
    else {
        return Err(RestApiError::InvalidInput(format!(
            "`usage_filter`: no resource type is keyed by `{}`. Usage filters are resources now: \
             create a resource type with that key and attribute its metrics to it, or subscribe \
             with `resource_id`",
            filter.property
        )));
    };
    if single_key(&resource_type).is_none() {
        return Err(RestApiError::InvalidInput(format!(
            "`usage_filter`: `{}` is one of several keys of resource type `{}`, which matches its \
             value under any of them: subscribe with `resource_id`",
            filter.property, resource_type.code
        )));
    }
    Ok(resource_type)
}

/// The customer's resource of `resource_type` that `filter` names, if stored.
async fn stored(
    store: &Store,
    tenant_id: TenantId,
    customer_id: CustomerId,
    resource_type: &ResourceType,
    filter: &UsageFilter,
) -> Result<Option<ResourceId>, RestApiError> {
    match store
        .find_resource(
            tenant_id,
            customer_id,
            AliasOr::Id(resource_type.id),
            &filter.value,
        )
        .await
    {
        Ok(resource) => Ok(Some(resource.id)),
        Err(error) if matches!(error.current_context(), StoreError::ValueNotFound(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The customer's resource of `resource_type` that `filter` names, created when missing.
async fn stored_or_created(
    store: &Store,
    tenant_id: TenantId,
    customer_id: CustomerId,
    resource_type: &ResourceType,
    filter: &UsageFilter,
) -> Result<ResourceId, RestApiError> {
    if let Some(id) = stored(store, tenant_id, customer_id, resource_type, filter).await? {
        return Ok(id);
    }
    let created = store
        .upsert_resource(ResourceUpsert {
            tenant_id,
            customer_id,
            resource_type: AliasOr::Id(resource_type.id),
            key_value: filter.value.clone(),
            name: None,
            attributes: Default::default(),
            archived: false,
        })
        .await?;
    Ok(created.id)
}

/// The customer's resource `filter` names, created when missing.
pub async fn resource_for(
    store: &Store,
    tenant_id: TenantId,
    customer_id: CustomerId,
    filter: &UsageFilter,
) -> Result<ResourceId, RestApiError> {
    let resource_type = type_for(store, tenant_id, filter).await?;
    stored_or_created(store, tenant_id, customer_id, &resource_type, filter).await
}

/// The resource a create with `filter` is for, refused before anything is written when a metric
/// it prices is not attributed to the filter's type: v2.3.3 billed that usage filtered, a
/// resource of the type never bills it.
pub async fn create_filter_resource(
    services: &Services,
    store: &Store,
    tenant_id: TenantId,
    create: &CreateSubscription,
    filter: &UsageFilter,
    asked: Option<ResourceId>,
) -> Result<ResourceId, RestApiError> {
    let customer_id = create.subscription.customer_id;
    let resource_type = type_for(store, tenant_id, filter).await?;
    let unattributed = services
        .metrics_not_attributed_to(create, tenant_id, resource_type.id)
        .await?;
    if !unattributed.is_empty() {
        let codes = unattributed
            .iter()
            .map(|metric| format!("`{}`", metric.code))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(RestApiError::InvalidInput(format!(
            "`usage_filter`: the plan prices {codes}, not attributed to resource type `{}` (keyed \
             by `{}`), so a subscription for the filter's resource would never bill it: attribute \
             the metric to `{}`, or subscribe without `usage_filter`",
            resource_type.code, filter.property, resource_type.code
        )));
    }
    match asked {
        Some(asked) => match stored(store, tenant_id, customer_id, &resource_type, filter).await? {
            Some(filtered) if filtered == asked => Ok(asked),
            _ => Err(conflicting()),
        },
        None => stored_or_created(store, tenant_id, customer_id, &resource_type, filter).await,
    }
}

fn conflicting() -> RestApiError {
    RestApiError::InvalidInput(
        "`usage_filter` and `resource_id` name different resources: send one of them".to_string(),
    )
}

/// The `resource_id` patch a v1 update's `usage_filter` asks for. A filter sent back as read, or
/// `null` on a resource v1 cannot show (it read `null`), leaves the resource as it is.
pub async fn update_resource(
    store: &Store,
    tenant_id: TenantId,
    current: &meteroid_domain::Subscription,
    filter: Option<&UsageFilter>,
    asked: Option<Option<ResourceId>>,
) -> Result<Option<Option<ResourceId>>, RestApiError> {
    let current_filter = match current.resource_id {
        Some(id) => filters_of(store, tenant_id, &[id]).await?.remove(&id),
        None => None,
    };
    let unchanged = match filter {
        Some(filter) => current_filter.as_ref() == Some(filter),
        None => current_filter.is_none(),
    };
    let target = if unchanged {
        current.resource_id
    } else {
        if current.status != SubscriptionStatusEnum::PendingActivation {
            return Err(RestApiError::InvalidInput(
                "`usage_filter`: the filter of a subscription is its resource (`resource_id`), \
                 fixed once it is active; cancel it and subscribe for the other resource instead"
                    .to_string(),
            ));
        }
        match filter {
            None => None,
            Some(filter) => {
                Some(resource_for(store, tenant_id, current.customer_id, filter).await?)
            }
        }
    };
    match asked {
        None if target == current.resource_id => Ok(None),
        None => Ok(Some(target)),
        Some(asked) if asked == target => Ok(Some(asked)),
        Some(None) if filter.is_none() => Ok(Some(None)),
        Some(_) => Err(conflicting()),
    }
}
