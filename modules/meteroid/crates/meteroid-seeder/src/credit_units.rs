//! Credit units written as given, for seeded scenarios and test fixtures: no check beyond the
//! database's.
use common_domain::ids::{BaseId, CreditUnitId, CreditUnitPriceId, ProductId, TenantId};
use diesel_models::credit_units::{
    CreditUnitPriceRow, CreditUnitPriceRowNew, CreditUnitRow, CreditUnitRowNew, CreditUnitRowPatch,
};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_units::{CreditUnit, CreditUnitPrice};
use meteroid_domain::errors::StoreError;
use meteroid_store::Store;
use rust_decimal::Decimal;

pub struct CreditUnitRows<'a> {
    pub code: &'a str,
    pub name: &'a str,
    pub plural_name: &'a str,
    pub symbol: Option<&'a str>,
    pub precision: u8,
}

pub async fn insert_credit_unit(
    store: &Store,
    tenant_id: TenantId,
    unit: CreditUnitRows<'_>,
) -> StoreResult<CreditUnit> {
    let mut conn = store.get_conn().await?;
    CreditUnitRowNew {
        id: CreditUnitId::new(),
        tenant_id,
        code: unit.code.to_owned(),
        name: unit.name.to_owned(),
        plural_name: unit.plural_name.to_owned(),
        symbol: unit.symbol.map(str::to_owned),
        precision: i16::from(unit.precision),
    }
    .insert(&mut conn)
    .await?
    .try_into()
}

/// `product_id` and `archived`, each left as it is when `None`.
pub async fn update_credit_unit(
    store: &Store,
    tenant_id: TenantId,
    id: CreditUnitId,
    product_id: Option<Option<ProductId>>,
    archived: Option<bool>,
) -> StoreResult<CreditUnit> {
    let mut conn = store.get_conn().await?;
    let patch = CreditUnitRowPatch {
        name: None,
        plural_name: None,
        symbol: None,
        archived_at: archived.map(|archived| archived.then(common_clock::now)),
        product_id,
    };
    CreditUnitRow::update(&mut conn, tenant_id, id, &patch)
        .await
        .map_err(|err| Report::new(StoreError::DatabaseError(err.error)))?
        .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("credit unit {id}"))))?
        .try_into()
}

/// The unit's price in `currency`, the previous one archived.
pub async fn set_credit_unit_price(
    store: &Store,
    tenant_id: TenantId,
    credit_unit_id: CreditUnitId,
    currency: &str,
    unit_price: Decimal,
) -> StoreResult<CreditUnitPrice> {
    let mut conn = store.get_conn().await?;
    CreditUnitPriceRow::archive_active(&mut conn, tenant_id, credit_unit_id, currency).await?;
    Ok(CreditUnitPrice::from(
        CreditUnitPriceRowNew {
            id: CreditUnitPriceId::new(),
            tenant_id,
            credit_unit_id,
            currency: currency.to_owned(),
            unit_price,
        }
        .insert(&mut conn)
        .await?,
    ))
}

/// The unit stops selling in `currency`.
pub async fn archive_credit_unit_price(
    store: &Store,
    tenant_id: TenantId,
    credit_unit_id: CreditUnitId,
    currency: &str,
) -> StoreResult<Option<CreditUnitPrice>> {
    let mut conn = store.get_conn().await?;
    Ok(
        CreditUnitPriceRow::archive_active(&mut conn, tenant_id, credit_unit_id, currency)
            .await?
            .map(CreditUnitPrice::from),
    )
}
