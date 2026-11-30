//! Usage priced in a credit unit is billed past zero at its price's overage price, else at the
//! unit's value in the currency (ADR 0011 §3.15). Every write that could leave such usage billed
//! at no money is refused, under the unit's lock: a feature's choice, a unit value removal, a
//! version's publish, an add-on's prices, a subscription's prices and a wallet's usage at zero.
use crate::store::PgConn;
use common_domain::ids::{
    AddOnId, BaseId, CreditUnitId, CustomerId, PlanVersionId, PriceId, SubscriptionId, TenantId,
};
use diesel_models::enums::UsageAtZeroEnum;
use diesel_models::prices::PriceRow;
use diesel_models::query::credit_rules::{UnpricedOverageRow, share_unit_locks};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_exhausted::UsageAtZero;
use meteroid_domain::errors::{EntitlementRefusal, StoreError};
use meteroid_domain::prices::Price;
use rust_decimal::Decimal;

/// What bills the unpriced usage of `row`, as users read it.
fn billed_by(row: &UnpricedOverageRow) -> String {
    let plan = format!("{} (version {})", row.plan_name, row.version);
    match (&row.customer_name, &row.add_on_name) {
        (Some(customer), Some(add_on)) => format!("{customer}'s {add_on} add-on on {plan}"),
        (Some(customer), None) => format!("{customer}'s subscription to {plan}"),
        (None, Some(add_on)) => format!("The {add_on} add-on on {plan}"),
        (None, None) => plan,
    }
}

/// The refusal of a write that would bill `row`'s usage past zero at no money.
pub(crate) fn unpriced_overage(row: &UnpricedOverageRow) -> Report<StoreError> {
    EntitlementRefusal::CreditOverageUnpriced.report(format!(
        "{} would bill {} past zero at no price: set an overage price on it, or give {} a value \
         in {}",
        billed_by(row),
        row.unit_name,
        row.unit_name,
        row.currency
    ))
}

/// The refusal of removing the unit's value in a currency that `row` bills past zero by.
pub(crate) fn value_still_needed(row: &UnpricedOverageRow) -> Report<StoreError> {
    EntitlementRefusal::CreditOverageUnpriced.report(format!(
        "{} need a value in {}: {} bills them past zero with no overage price. Set an overage \
         price there first",
        row.unit_name,
        row.currency,
        billed_by(row)
    ))
}

fn first_refused(unpriced: &[UnpricedOverageRow]) -> StoreResult<()> {
    match unpriced.first() {
        Some(row) => Err(unpriced_overage(row)),
        None => Ok(()),
    }
}

/// The units of `prices` with no overage price, sorted and distinct.
fn units_at_zero_rate(
    prices: impl IntoIterator<Item = (Option<CreditUnitId>, Option<Decimal>)>,
) -> Vec<CreditUnitId> {
    let mut units: Vec<CreditUnitId> = prices
        .into_iter()
        .filter_map(|(unit, rate)| unit.filter(|_| rate.is_some_and(|rate| rate.is_zero())))
        .collect();
    units.sort_by_key(|id| id.as_uuid());
    units.dedup();
    units
}

/// After the add-on's prices are written: refuses them when one would bill usage past zero at no
/// money under a published version selling its currency.
pub(crate) async fn ensure_add_on_overage_priced_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    add_on_id: AddOnId,
    prices: &[Price],
) -> StoreResult<()> {
    let units = units_at_zero_rate(prices.iter().map(|price| {
        (
            price.credit_unit.as_ref().map(|unit| unit.unit_id),
            price.credit_unit.as_ref().map(|unit| unit.rate),
        )
    }));
    if units.is_empty() {
        return Ok(());
    }
    share_unit_locks(conn, tenant_id, &units).await?;
    first_refused(&UnpricedOverageRow::of_add_on(conn, tenant_id, add_on_id).await?)
}

/// After a subscription write inserted `priced` (each subscription with a price it now bills),
/// on `version` when it moves them to it: refuses the write when one of these prices would bill
/// usage past zero at no money for its customer.
pub(crate) async fn ensure_subscription_overage_priced_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version: Option<PlanVersionId>,
    priced: impl IntoIterator<Item = (SubscriptionId, Option<PriceId>)>,
) -> StoreResult<()> {
    let mut subscription_ids = Vec::new();
    let mut price_ids = Vec::new();
    for (subscription_id, price_id) in priced {
        if let Some(price_id) = price_id {
            subscription_ids.push(subscription_id);
            price_ids.push(price_id);
        }
    }
    if price_ids.is_empty() {
        return Ok(());
    }
    price_ids.sort_by_key(|id| id.as_uuid());
    price_ids.dedup();
    let rows = PriceRow::list_by_ids(conn, &price_ids, tenant_id).await?;
    let units = units_at_zero_rate(
        rows.iter()
            .map(|row| (row.credit_unit_id, row.credit_unit_rate)),
    );
    if units.is_empty() {
        return Ok(());
    }
    let at_zero_rate: Vec<PriceId> = rows
        .iter()
        .filter(|row| row.credit_unit_rate.is_some_and(|rate| rate.is_zero()))
        .map(|row| row.id)
        .collect();
    subscription_ids.sort_by_key(|id| id.as_uuid());
    subscription_ids.dedup();
    share_unit_locks(conn, tenant_id, &units).await?;
    first_refused(
        &UnpricedOverageRow::of_subscription_prices(
            conn,
            tenant_id,
            &subscription_ids,
            &at_zero_rate,
            version,
        )
        .await?,
    )
}

/// Before the customer's wallet of `unit_id` says `usage_at_zero`: refuses it when the
/// customer's subscriptions would then bill usage past zero in the unit at no money.
pub async fn ensure_wallet_overage_priced_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    unit_id: CreditUnitId,
    usage_at_zero: UsageAtZero,
) -> StoreResult<()> {
    let say = match UsageAtZeroEnum::from(usage_at_zero) {
        UsageAtZeroEnum::AlwaysPause => return Ok(()),
        UsageAtZeroEnum::FollowPlan => "FOLLOW_PLAN",
        UsageAtZeroEnum::NeverPause => "NEVER_PAUSE",
    };
    share_unit_locks(conn, tenant_id, &[unit_id]).await?;
    let unpriced =
        UnpricedOverageRow::of_wallet_under(conn, tenant_id, customer_id, unit_id, say).await?;
    match unpriced.first() {
        Some(row) => Err(EntitlementRefusal::CreditOverageUnpriced.report(format!(
            "Usage past zero can't be billed for this wallet: {} prices {} with no overage price \
             and {} have no value in {}. Set an overage price or a value first",
            billed_by(row),
            row.unit_name,
            row.unit_name,
            row.currency
        ))),
        None => Ok(()),
    }
}
