//! Reads of the tenant's credit unit catalog, for billing and showing what is stored.
use crate::store::{PgConn, Store};
use common_domain::ids::{BaseId, CreditUnitId, TenantId};
use diesel_models::credit_units::{CreditUnitPriceRow, CreditUnitRow};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_units::{CreditUnit, CreditUnitPrice, CreditUnitsById};
use meteroid_domain::errors::StoreError;

pub use crate::repositories::entitlements::ensure_unit_overage_priced_tx;

#[async_trait::async_trait]
pub trait CreditUnitsInterface {
    /// Ordered by code; archived units are included only when asked.
    async fn list_credit_units(
        &self,
        tenant_id: TenantId,
        include_archived: bool,
    ) -> StoreResult<Vec<CreditUnit>>;

    async fn get_credit_unit(
        &self,
        tenant_id: TenantId,
        id: CreditUnitId,
    ) -> StoreResult<CreditUnit>;

    /// A page of the tenant's units by keyset (API v2): after `after`, in id order, at most
    /// `limit`; archived ones only when asked.
    async fn list_credit_units_after(
        &self,
        tenant_id: TenantId,
        include_archived: bool,
        after: Option<CreditUnitId>,
        newest_first: bool,
        limit: usize,
    ) -> StoreResult<Vec<CreditUnit>>;

    /// The tenant's unit of `code` (trimmed, upper-cased), archived or not.
    async fn find_credit_unit_by_code(
        &self,
        tenant_id: TenantId,
        code: &str,
    ) -> StoreResult<CreditUnit>;

    /// The units fee resolution needs (`Price::credit_unit_ids`), archived ones included.
    async fn get_credit_units_by_ids(
        &self,
        tenant_id: TenantId,
        ids: Vec<CreditUnitId>,
    ) -> StoreResult<CreditUnitsById>;

    /// The single place that refuses an archived (or unknown) unit for anything newly priced or
    /// granted in it, called before accepting a `credit_unit_id` on a price or pack.
    /// Existing prices, packs and wallets keep resolving the unit through
    /// `repositories::credit::denomination::resolve_denomination`, archived or not.
    async fn ensure_credit_unit_active(
        &self,
        tenant_id: TenantId,
        id: CreditUnitId,
    ) -> StoreResult<CreditUnit>;

    /// Selling prices of the units, by unit then currency, newest first.
    async fn list_credit_unit_prices(
        &self,
        tenant_id: TenantId,
        unit_ids: Vec<CreditUnitId>,
        include_archived: bool,
    ) -> StoreResult<Vec<CreditUnitPrice>>;
}

#[async_trait::async_trait]
impl CreditUnitsInterface for Store {
    async fn list_credit_units(
        &self,
        tenant_id: TenantId,
        include_archived: bool,
    ) -> StoreResult<Vec<CreditUnit>> {
        let mut conn = self.get_conn().await?;

        CreditUnitRow::list_for_tenant(&mut conn, tenant_id, include_archived)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    async fn get_credit_unit(
        &self,
        tenant_id: TenantId,
        id: CreditUnitId,
    ) -> StoreResult<CreditUnit> {
        let mut conn = self.get_conn().await?;

        CreditUnitRow::find_by_id(&mut conn, tenant_id, id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?
            .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("credit unit {id}"))))?
            .try_into()
    }

    async fn list_credit_units_after(
        &self,
        tenant_id: TenantId,
        include_archived: bool,
        after: Option<CreditUnitId>,
        newest_first: bool,
        limit: usize,
    ) -> StoreResult<Vec<CreditUnit>> {
        let mut conn = self.get_conn().await?;
        CreditUnitRow::list_page(
            &mut conn,
            tenant_id,
            include_archived,
            after,
            newest_first,
            i64::try_from(limit).unwrap_or(i64::MAX),
        )
        .await
        .map_err(|err| StoreError::DatabaseError(err.error))?
        .into_iter()
        .map(TryInto::try_into)
        .collect()
    }

    async fn find_credit_unit_by_code(
        &self,
        tenant_id: TenantId,
        code: &str,
    ) -> StoreResult<CreditUnit> {
        let code = code.trim().to_ascii_uppercase();
        let mut conn = self.get_conn().await?;
        CreditUnitRow::find_by_code(&mut conn, tenant_id, &code)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?
            .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("credit unit {code}"))))?
            .try_into()
    }

    async fn get_credit_units_by_ids(
        &self,
        tenant_id: TenantId,
        ids: Vec<CreditUnitId>,
    ) -> StoreResult<CreditUnitsById> {
        let mut conn = self.get_conn().await?;
        load_credit_units(&mut conn, tenant_id, ids).await
    }

    async fn ensure_credit_unit_active(
        &self,
        tenant_id: TenantId,
        id: CreditUnitId,
    ) -> StoreResult<CreditUnit> {
        let unit = self.get_credit_unit(tenant_id, id).await?;
        unit.ensure_active_for_new_pricing()?;
        Ok(unit)
    }

    async fn list_credit_unit_prices(
        &self,
        tenant_id: TenantId,
        unit_ids: Vec<CreditUnitId>,
        include_archived: bool,
    ) -> StoreResult<Vec<CreditUnitPrice>> {
        let mut conn = self.get_conn().await?;
        Ok(
            CreditUnitPriceRow::list_by_units(&mut conn, tenant_id, &unit_ids, include_archived)
                .await?
                .into_iter()
                .map(CreditUnitPrice::from)
                .collect(),
        )
    }
}

/// See [`CreditUnitsInterface::get_credit_units_by_ids`].
pub(crate) async fn load_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: impl IntoIterator<Item = CreditUnitId>,
) -> StoreResult<CreditUnitsById> {
    let mut ids: Vec<CreditUnitId> = ids.into_iter().collect();
    ids.sort_unstable_by_key(|id| id.as_uuid());
    ids.dedup();
    if ids.is_empty() {
        return Ok(CreditUnitsById::new());
    }
    CreditUnitRow::list_by_ids(conn, tenant_id, &ids)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|row| CreditUnit::try_from(row).map(|unit| (unit.id, unit)))
        .collect()
}

/// The credit units add-on requests resolve against: their catalog prices' and their overrides'.
pub(crate) async fn load_add_on_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    prices_by_id: &std::collections::HashMap<common_domain::ids::PriceId, meteroid_domain::Price>,
    requests: &[meteroid_domain::subscription_add_ons::CreateSubscriptionAddOn],
) -> StoreResult<CreditUnitsById> {
    load_credit_units(
        conn,
        tenant_id,
        prices_by_id
            .values()
            .flat_map(meteroid_domain::Price::credit_unit_ids)
            .chain(
                requests
                    .iter()
                    .flat_map(|request| request.customization.new_credit_unit_ids()),
            )
            .collect::<Vec<_>>(),
    )
    .await
}
