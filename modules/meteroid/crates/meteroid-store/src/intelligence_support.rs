//! Store internals the intelligence module is built on: the billing internals its projection
//! derives revenue from, and what its alerts, signals and targets read and write. Internal to the
//! intelligence module; nothing else may depend on this module.

use std::collections::HashMap;

use common_domain::ids::{CreditUnitId, CustomerId, PriceId, SubscriptionId, TenantId, UserId};
use error_stack::Report;
use scoped_futures::ScopedBoxFuture;

use crate::Store;
use crate::store::PgConn;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_units::CreditUnitsById;
use meteroid_domain::errors::StoreError;
use meteroid_domain::filters::Filter;
use meteroid_domain::usage_attribution::SubscriptionUsageScopes;
use meteroid_domain::{LineItem, Price, SubscriptionFee, SubscriptionFeeBillingPeriod};

pub use crate::repositories::credit::customer_credit::give_back_source;
pub use crate::services::credit::scope::{LineOwners, line_subscription};
pub use crate::services::intelligence_support::{
    LimitedUsage, MrrLine, PreparedPlanChange, SignalServices, SubscriptionCycle,
    USAGE_FETCH_CONCURRENCY, calculate_mrr, enqueue_customer_email_on_tx, floor_subscription_mrr,
    load_period_true_up, monthly_share, stop_reason_of, upcoming_invoice_details,
};
pub use crate::services::invoice_lines::minimum::{
    UpFrontShortfall, is_up_front, load_up_front_shortfalls,
};

/// The lines a note crediting `credits` (line, subtotal) of `line_items` carries, with nothing
/// credited or returned before it.
#[doc(hidden)]
pub fn credited_lines(
    line_items: &[LineItem],
    credits: &[(String, i64)],
    precision: u8,
) -> Vec<LineItem> {
    crate::repositories::credit_notes::credited_lines(
        line_items,
        credits,
        &HashMap::new(),
        &HashMap::new(),
        precision,
    )
}

/// `store`'s transaction on a connection the caller already holds.
pub async fn transaction_with<'a, R, F>(
    store: &Store,
    conn: &mut PgConn,
    callback: F,
) -> StoreResult<R>
where
    F: for<'r> FnOnce(&'r mut PgConn) -> ScopedBoxFuture<'a, 'r, Result<R, Report<StoreError>>>
        + Send
        + 'a,
    R: Send + 'a,
{
    store.transaction_with(conn, callback).await
}

/// The customers the customers list's `filters` match; `None` when there is no filter.
pub async fn resolve_customer_filter_ids(
    store: &Store,
    conn: &mut PgConn,
    tenant_id: TenantId,
    filters: Vec<Filter>,
) -> StoreResult<Option<Vec<CustomerId>>> {
    crate::repositories::customers::resolve_customer_filter_ids(
        &store.internal,
        conn,
        tenant_id,
        filters,
    )
    .await
}

/// The customers matching a customer-list filter, the tenant's custom property definitions given:
/// what a segment's property rule reads.
pub async fn customers_matching_filter(
    conn: &mut PgConn,
    tenant_id: TenantId,
    definitions: &[meteroid_domain::custom_property_definitions::CustomPropertyDefinition],
    filter: Filter,
) -> StoreResult<Vec<CustomerId>> {
    let resolved = crate::repositories::filter_resolution::resolve_list_filters(
        crate::repositories::filter_resolution::ListEntity::Customer,
        definitions,
        vec![filter],
    )?;
    diesel_models::customers::CustomerRow::list_matching_ids(conn, tenant_id, resolved)
        .await
        .map_err(Into::into)
}

/// Inside the caller's write transaction: see `repositories::organizations::ensure_org_member`.
pub async fn ensure_org_member(
    conn: &mut PgConn,
    tenant_id: TenantId,
    user_id: UserId,
) -> StoreResult<()> {
    crate::repositories::organizations::ensure_org_member(conn, tenant_id, user_id).await
}

pub async fn usage_scopes_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<SubscriptionUsageScopes> {
    crate::repositories::subscriptions::usage_attribution::usage_scopes_of(
        conn,
        tenant_id,
        subscription_id,
    )
    .await
}

pub async fn load_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: impl IntoIterator<Item = CreditUnitId>,
) -> StoreResult<CreditUnitsById> {
    crate::repositories::credit_units::load_credit_units(conn, tenant_id, ids).await
}

/// Each price of `price_ids` as in force on `on`, a customer's billing day.
pub async fn fetch_prices_on(
    conn: &mut PgConn,
    tenant_id: TenantId,
    price_ids: impl Iterator<Item = PriceId>,
    on: chrono::NaiveDate,
) -> StoreResult<HashMap<PriceId, Price>> {
    crate::repositories::subscriptions::fetch_prices_on(conn, tenant_id, price_ids, on).await
}

pub use crate::repositories::subscriptions::ChargeShapes;

/// The structures the rows' fees are priced in: each row's charge's (`ChargeShapes`).
pub async fn charge_shapes(
    conn: &mut PgConn,
    tenant_id: TenantId,
    components: &[diesel_models::subscription_components::SubscriptionComponentRow],
    add_ons: &[diesel_models::subscription_add_ons::SubscriptionAddOnRow],
) -> StoreResult<ChargeShapes> {
    ChargeShapes::load(conn, tenant_id, components, add_ons).await
}

pub async fn fetch_price_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    prices_by_id: &HashMap<PriceId, Price>,
) -> StoreResult<CreditUnitsById> {
    crate::repositories::subscriptions::fetch_price_credit_units(conn, tenant_id, prices_by_id)
        .await
}

pub fn resolve_fee_from_maps(
    price_id: Option<PriceId>,
    fee_structure: Option<&meteroid_domain::prices::FeeStructure>,
    prices_by_id: &HashMap<PriceId, Price>,
    units: &CreditUnitsById,
) -> Option<(SubscriptionFeeBillingPeriod, SubscriptionFee)> {
    crate::repositories::subscriptions::resolve_fee_from_maps(
        price_id,
        fee_structure,
        prices_by_id,
        units,
    )
}

pub async fn restore_stored_fee_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    fees: Vec<(Option<PriceId>, &mut SubscriptionFee)>,
) -> StoreResult<()> {
    crate::repositories::subscriptions::restore_stored_fee_credit_units(conn, tenant_id, fees).await
}
