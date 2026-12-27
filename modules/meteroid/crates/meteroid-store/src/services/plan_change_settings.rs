//! The tenant's plan change defaults: what an immediate change does to the billing cycle when
//! its request names none.
use common_domain::ids::TenantId;
use diesel_models::PgConn;
use diesel_models::plan_change_settings::PlanChangeSettingsRow;
use diesel_models::query::plan_change_settings as query;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscription_changes::{BillingCycleAlignment, PlanChangeSettings};

use crate::Store;

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::<Report<StoreError>>::into)
}

fn settings_of(row: Option<PlanChangeSettingsRow>) -> PlanChangeSettings {
    row.map(|row| PlanChangeSettings {
        period_change_alignment: row.period_change_alignment.into(),
    })
    .unwrap_or_default()
}

/// The settings on a connection already held, as a plan change reads them in its transaction.
pub async fn settings_on(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> StoreResult<PlanChangeSettings> {
    Ok(settings_of(db(query::get_settings(conn, tenant_id).await)?))
}

pub async fn get_settings(store: &Store, tenant_id: TenantId) -> StoreResult<PlanChangeSettings> {
    let mut conn = store.get_conn().await?;
    settings_on(&mut conn, tenant_id).await
}

pub async fn update_settings(
    store: &Store,
    tenant_id: TenantId,
    period_change_alignment: Option<BillingCycleAlignment>,
) -> StoreResult<PlanChangeSettings> {
    let mut conn = store.get_conn().await?;
    let current = settings_on(&mut conn, tenant_id).await?;
    let row = PlanChangeSettingsRow {
        tenant_id,
        period_change_alignment: period_change_alignment
            .unwrap_or(current.period_change_alignment)
            .into(),
        updated_at: common_clock::now(),
    };
    Ok(settings_of(Some(db(query::upsert_settings(
        &mut conn, &row,
    )
    .await)?)))
}
