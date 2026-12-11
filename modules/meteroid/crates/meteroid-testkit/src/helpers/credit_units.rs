//! Credit units written directly, as the tenant's catalog holds them: core tests bill and show
//! them without creating them through an API.
use common_domain::ids::{CreditUnitId, ProductId, TenantId};
use meteroid_domain::credit_units::{CreditUnit, CreditUnitPrice};
use meteroid_seeder::credit_units::{self as rows, CreditUnitRows};
use meteroid_store::Store;
use rust_decimal::Decimal;

pub async fn credit_unit(
    store: &Store,
    tenant_id: TenantId,
    code: &str,
    name: &str,
    plural_name: &str,
    symbol: Option<&str>,
    precision: u8,
) -> CreditUnit {
    rows::insert_credit_unit(
        store,
        tenant_id,
        CreditUnitRows {
            code,
            name,
            plural_name,
            symbol,
            precision,
        },
    )
    .await
    .unwrap_or_else(|e| panic!("credit unit {code}: {e:?}"))
}

/// The product the unit's sales are booked under; `None` stops selling it.
pub async fn set_product(
    store: &Store,
    tenant_id: TenantId,
    unit: CreditUnitId,
    product_id: Option<ProductId>,
) -> CreditUnit {
    rows::update_credit_unit(store, tenant_id, unit, Some(product_id), None)
        .await
        .expect("the unit's product")
}

pub async fn archive(store: &Store, tenant_id: TenantId, unit: CreditUnitId) -> CreditUnit {
    rows::update_credit_unit(store, tenant_id, unit, None, Some(true))
        .await
        .expect("the unit archived")
}

pub async fn set_price(
    store: &Store,
    tenant_id: TenantId,
    unit: CreditUnitId,
    currency: &str,
    unit_price: Decimal,
) -> CreditUnitPrice {
    rows::set_credit_unit_price(store, tenant_id, unit, currency, unit_price)
        .await
        .expect("the unit's price")
}

pub async fn archive_price(store: &Store, tenant_id: TenantId, unit: CreditUnitId, currency: &str) {
    rows::archive_credit_unit_price(store, tenant_id, unit, currency)
        .await
        .expect("the unit's price archived");
}
