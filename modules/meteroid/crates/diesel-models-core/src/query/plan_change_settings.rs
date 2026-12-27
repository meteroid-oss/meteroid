use crate::run::RunQueryDsl;
use common_domain::ids::TenantId;
use diesel::prelude::*;
use error_stack::ResultExt;

use crate::errors::IntoDbResult;
use crate::plan_change_settings::PlanChangeSettingsRow;
use crate::{DbResult, PgConn};

pub async fn get_settings(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Option<PlanChangeSettingsRow>> {
    use crate::schema::plan_change_settings::dsl as s;
    s::plan_change_settings
        .filter(s::tenant_id.eq(tenant_id))
        .select(PlanChangeSettingsRow::as_select())
        .first(conn)
        .await
        .optional()
        .attach("Error while reading the plan change settings")
        .into_db_result()
}

pub async fn upsert_settings(
    conn: &mut PgConn,
    row: &PlanChangeSettingsRow,
) -> DbResult<PlanChangeSettingsRow> {
    use crate::schema::plan_change_settings::dsl as s;
    diesel::insert_into(s::plan_change_settings)
        .values(row)
        .on_conflict(s::tenant_id)
        .do_update()
        .set((
            s::period_change_alignment.eq(row.period_change_alignment),
            s::updated_at.eq(row.updated_at),
        ))
        .returning(PlanChangeSettingsRow::as_returning())
        .get_result(conn)
        .await
        .attach("Error while saving the plan change settings")
        .into_db_result()
}
