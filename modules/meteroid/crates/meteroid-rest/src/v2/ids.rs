//! `{id_or_code}`: every catalog path and reference takes an id (`plan_…`, `prd_…`) or a code
//! (ADR-0013 §3). An id is its prefixed form only: a string starting with the resource's prefix
//! is read as one when it parses, anything else (a UUID too) as a code, which never starts so
//! (`validate_code`).
//!
//! An id is checked to be the tenant's, as a code is found in the tenant only: another tenant's
//! id reads as not found.
//!
//! A customer or a subscription path takes `{id_or_external_id}`: the integrator's own id for it,
//! which a customer stores as its alias. An external id may start like an id (Stripe's `cus_…`,
//! `sub_…`): a string naming no id of the tenant is read as one.
use crate::AppState;
use crate::v2::Reader;
use crate::v2::problem::Problem;
use common_domain::ids::{
    AddOnId, AliasOr, BaseId, BillableMetricId, CreditUnitId, CustomerId, FeatureId,
    ManagedQuantityId, OfferId, PlanId, ProductFamilyId, ProductId, RateCardId, ResourceTypeId,
    SubscriptionId, TenantId,
};
use meteroid_domain::BillableMetric;
use meteroid_domain::catalog_codes::validate_code;
use meteroid_domain::credit_units::CreditUnit;
use meteroid_domain::entitlements::Feature;
use meteroid_domain::errors::StoreError;
use meteroid_domain::managed_quantities::ManagedQuantity;
use meteroid_domain::resources::ResourceType;
use meteroid_store::Store;
use meteroid_store::repositories::CreditUnitsInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use meteroid_store::repositories::products::ProductInterface;
use meteroid_store::repositories::{
    CatalogCodesInterface, CustomersInterface, ManagedQuantitiesInterface, ProductFamilyInterface,
    RateCardsInterface, ResourcesInterface,
};
use std::str::FromStr;

/// Refuses a code that is not one, at `/code`, before anything is written.
pub fn check_code(code: Option<&str>, id_prefix: &str) -> Result<(), Problem> {
    match code {
        None => Ok(()),
        Some(code) => validate_code(code, id_prefix).map_err(|error| {
            Problem::field(
                "/code",
                "invalid",
                crate::v2::problem::store_message(&error),
            )
        }),
    }
}

fn parse<ID: BaseId<IdType = ID> + FromStr>(raw: &str) -> AliasOr<ID> {
    let raw = raw.trim();
    AliasOr::from_str(raw).unwrap_or_else(|_| AliasOr::Alias(raw.to_owned()))
}

/// The plan, checked to be the tenant's.
pub async fn plan_id(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<PlanId, Problem> {
    plan_id_in(state.store(), tenant_id, raw).await
}

/// [`plan_id`] for a module's handler, which holds the store but not core's state.
pub async fn plan_id_in(store: &Store, tenant_id: TenantId, raw: &str) -> Result<PlanId, Problem> {
    match parse::<PlanId>(raw) {
        AliasOr::Id(id) => {
            if store.plan_codes(tenant_id, &[id]).await?.contains_key(&id) {
                Ok(id)
            } else {
                Err(Problem::not_found(format!("plan {}", raw.trim())))
            }
        }
        AliasOr::Alias(code) => Ok(store.find_plan_id_by_code(tenant_id, &code).await?),
    }
}

/// The product, checked to be the tenant's.
pub async fn product_id(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<ProductId, Problem> {
    product_id_in(state.store(), tenant_id, raw).await
}

/// [`product_id`] for a module's handler, which holds the store but not core's state.
pub async fn product_id_in(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<ProductId, Problem> {
    match parse::<ProductId>(raw) {
        AliasOr::Id(id) => Ok(store.find_product_by_id(id, tenant_id).await?.id),
        AliasOr::Alias(code) => Ok(store.find_product_id_by_code(tenant_id, &code).await?),
    }
}

/// The add-on, checked to be the tenant's.
pub async fn add_on_id(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<AddOnId, Problem> {
    match parse::<AddOnId>(raw) {
        AliasOr::Id(id) => Ok(state.store().get_add_on_by_id(tenant_id, id).await?.id),
        AliasOr::Alias(code) => Ok(state
            .store()
            .find_add_on_id_by_code(tenant_id, &code)
            .await?),
    }
}

/// The offer of an id or a code, checked to be the tenant's: a catalog offer, a plan's own or a
/// coupon's, archived ones included. None when the tenant has no such offer.
async fn find_offer(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<Option<OfferId>, Problem> {
    match parse::<OfferId>(raw) {
        AliasOr::Id(id) => Ok(store
            .offer_codes(tenant_id, &[id])
            .await?
            .contains_key(&id)
            .then_some(id)),
        AliasOr::Alias(code) => match store.find_offer_id_by_code(tenant_id, &code).await {
            Ok(id) => Ok(Some(id)),
            Err(error) if matches!(error.current_context(), StoreError::ValueNotFound(_)) => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        },
    }
}

/// The offer a path names, by id or code.
pub async fn offer_id(store: &Store, tenant_id: TenantId, raw: &str) -> Result<OfferId, Problem> {
    let raw = raw.trim();
    find_offer(store, tenant_id, raw)
        .await?
        .ok_or_else(|| Problem::not_found(format!("offer {raw}")))
}

/// The offer a body names at `pointer`, by id or code; refused there when the tenant has none.
pub async fn offer_in(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
    pointer: &str,
) -> Result<OfferId, Problem> {
    let raw = raw.trim();
    find_offer(store, tenant_id, raw)
        .await?
        .ok_or_else(|| Problem::field(pointer, "not_found", format!("offer {raw} not found")))
}

/// The product family, checked to be the tenant's.
pub async fn product_family_id(
    state: &AppState,
    tenant_id: TenantId,
    raw: &str,
) -> Result<ProductFamilyId, Problem> {
    match parse::<ProductFamilyId>(raw) {
        AliasOr::Id(id) => Ok(state
            .store
            .find_product_family_by_id(id, tenant_id)
            .await?
            .id),
        AliasOr::Alias(code) => Ok(state
            .store
            .find_product_family_id_by_code(tenant_id, &code)
            .await?),
    }
}

/// The rate card, checked to be the tenant's.
pub async fn rate_card_id(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<RateCardId, Problem> {
    match parse::<RateCardId>(raw) {
        AliasOr::Id(id) => Ok(store.find_rate_card(tenant_id, id).await?.id),
        AliasOr::Alias(code) => Ok(store.find_rate_card_id_by_code(tenant_id, &code).await?),
    }
}

/// The metric of an id or a code: its own code, not the event code its usage events carry
/// (several metrics may read one).
pub async fn metric(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<BillableMetric, Problem> {
    match parse::<BillableMetricId>(raw) {
        AliasOr::Id(id) => Ok(store.find_billable_metric_by_id(id, tenant_id).await?),
        AliasOr::Alias(code) => Ok(store
            .find_billable_metric_by_catalog_code(tenant_id, &code)
            .await?),
    }
}

/// The managed quantity of an id or a code.
pub async fn quantity(
    state: &impl crate::v2::Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<ManagedQuantity, Problem> {
    let quantities = state.store().list_managed_quantities(tenant_id).await?;
    let found = match parse::<ManagedQuantityId>(raw) {
        AliasOr::Id(id) => quantities.into_iter().find(|q| q.id == id),
        AliasOr::Alias(code) => quantities.into_iter().find(|q| q.code == code),
    };
    found.ok_or_else(|| Problem::not_found(format!("managed quantity {}", raw.trim())))
}

/// An id or a code as a path or a body names a resource of `ID`.
/// The tenant's credit unit of an id or a code.
pub async fn credit_unit(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<CreditUnit, Problem> {
    let raw = raw.trim();
    Ok(match parse_id::<CreditUnitId>(raw) {
        Some(id) => store.get_credit_unit(tenant_id, id).await?,
        None => store.find_credit_unit_by_code(tenant_id, raw).await?,
    })
}

pub fn id_or_code<ID: BaseId<IdType = ID> + FromStr>(raw: &str) -> AliasOr<ID> {
    parse(raw)
}

/// The feature of an id or a code; a code names the live feature.
pub async fn feature(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<Feature, Problem> {
    feature_in(state.store(), tenant_id, raw).await
}

/// [`feature`] for a module's handler.
pub async fn feature_in(store: &Store, tenant_id: TenantId, raw: &str) -> Result<Feature, Problem> {
    Ok(store
        .get_feature_by_id_or_code(parse::<FeatureId>(raw), tenant_id)
        .await?)
}

/// The resource type of an id or a code, archived ones included.
pub async fn resource_type(
    state: &AppState,
    tenant_id: TenantId,
    raw: &str,
) -> Result<ResourceType, Problem> {
    Ok(state
        .store
        .get_resource_type(tenant_id, parse::<ResourceTypeId>(raw))
        .await?)
}

/// The subscription of an id or an external id. An id naming none of the tenant's subscriptions
/// is read as an external id when one holds it, else returned as is: every read and change of it
/// is scoped by tenant.
pub async fn subscription_id(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<SubscriptionId, Problem> {
    subscription_id_in(state.store(), tenant_id, raw).await
}

/// [`subscription_id`] for a module's handler.
pub async fn subscription_id_in(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<SubscriptionId, Problem> {
    match parse::<SubscriptionId>(raw) {
        AliasOr::Id(id) => Ok(store
            .find_subscription_id_by_id_or_external_id(tenant_id, id)
            .await?
            .unwrap_or(id)),
        AliasOr::Alias(external_id) => Ok(store
            .find_subscription_id_by_external_id(tenant_id, &external_id)
            .await?),
    }
}

/// The id `raw` reads as, in its prefixed form; none when it reads as none.
pub fn parse_id<ID: BaseId<IdType = ID> + FromStr>(raw: &str) -> Option<ID> {
    match parse::<ID>(raw) {
        AliasOr::Id(id) => Some(id),
        AliasOr::Alias(_) => None,
    }
}

/// The customer of an id or an external id (its alias), checked to be the tenant's. A `cus_…`
/// naming none of the tenant's customers is read as an external id: Stripe's ids start so too.
pub async fn customer(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<meteroid_domain::Customer, Problem> {
    customer_in(state.store(), tenant_id, raw).await
}

/// [`customer`] for a module's handler.
pub async fn customer_in(
    store: &Store,
    tenant_id: TenantId,
    raw: &str,
) -> Result<meteroid_domain::Customer, Problem> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(Problem::not_found(format!("customer {raw}")));
    }
    store
        .find_customer_by_id_or_alias(parse::<CustomerId>(raw), tenant_id)
        .await
        .map_err(|error| match Problem::from(error) {
            problem if problem.status == 404 => Problem::not_found(format!(
                "customer {raw}: no customer has this id or external id"
            )),
            problem => problem,
        })
}

fn external_id_is_an_id(what: &str) -> Problem {
    Problem::field(
        "/external_id",
        "invalid",
        format!("An external id is never the id of one of your {what}: the id would win"),
    )
}

/// Refuses at `/external_id` the id of one of the tenant's customers, which a path would read as
/// that customer. Another system's `cus_…` (Stripe's) is an external id like any other.
pub async fn check_customer_external_id(
    store: &Store,
    tenant_id: TenantId,
    external_id: &str,
) -> Result<(), Problem> {
    match parse_id::<CustomerId>(external_id) {
        Some(id)
            if !store
                .list_customers_by_ids(tenant_id, vec![id])
                .await?
                .is_empty() =>
        {
            Err(external_id_is_an_id("customers"))
        }
        _ => Ok(()),
    }
}

/// [`check_customer_external_id`] for a subscription's.
pub async fn check_subscription_external_id(
    store: &Store,
    tenant_id: TenantId,
    external_id: &str,
) -> Result<(), Problem> {
    match parse_id::<SubscriptionId>(external_id) {
        Some(id)
            if store
                .find_subscription_id_by_id_or_external_id(tenant_id, id)
                .await?
                == Some(id) =>
        {
            Err(external_id_is_an_id("subscriptions"))
        }
        _ => Ok(()),
    }
}

/// The id of a resource that has no code nor external id (an invoice, a credit note), in its
/// prefixed form. Not checked to be the tenant's here: every read of it is scoped by tenant.
pub fn plain_id<ID: BaseId<IdType = ID> + FromStr>(raw: &str, what: &str) -> Result<ID, Problem> {
    let raw = raw.trim();
    parse_id(raw).ok_or_else(|| Problem::not_found(format!("{what} {raw}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_its_prefixed_form_only() {
        let id = CustomerId::new();
        assert!(
            matches!(id_or_code::<CustomerId>(&id.as_base62()), AliasOr::Id(read) if read == id)
        );
        let uuid = id.as_uuid().to_string();
        assert!(matches!(id_or_code::<CustomerId>(&uuid), AliasOr::Alias(alias) if alias == uuid));
        assert!(matches!(
            id_or_code::<CustomerId>("cus_!"),
            AliasOr::Alias(_)
        ));
        assert!(parse_id::<CustomerId>(&uuid).is_none());
        assert!(plain_id::<CustomerId>(&uuid, "customer").is_err());
    }
}
