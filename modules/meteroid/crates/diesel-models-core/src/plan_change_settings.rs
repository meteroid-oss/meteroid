//! The tenant's plan change defaults.
use chrono::{DateTime, Utc};
use common_domain::ids::TenantId;
use diesel::{Insertable, Queryable, Selectable};

use crate::enums::BillingCycleAlignmentEnum;

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::plan_change_settings)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PlanChangeSettingsRow {
    pub tenant_id: TenantId,
    pub period_change_alignment: BillingCycleAlignmentEnum,
    pub updated_at: DateTime<Utc>,
}
