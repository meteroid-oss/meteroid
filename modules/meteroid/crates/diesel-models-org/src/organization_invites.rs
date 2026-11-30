use chrono::DateTime;
use chrono::Utc;
use common_domain::ids::{OrganizationId, OrganizationInviteId, RoleId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use uuid::Uuid;

use crate::enums::OrganizationUserRole;

#[derive(Debug, Queryable, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::organization_invite)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct OrganizationInviteRow {
    pub id: OrganizationInviteId,
    pub organization_id: OrganizationId,
    pub invited_email: String,
    pub invited_by: Uuid,
    pub role: OrganizationUserRole,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    /// Custom role granted on accept; null keeps the built-in `role` tier.
    pub role_id: Option<RoleId>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = crate::schema::organization_invite)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct OrganizationInviteRowNew {
    pub id: OrganizationInviteId,
    pub organization_id: OrganizationId,
    pub invited_email: String,
    pub invited_by: Uuid,
    pub role: OrganizationUserRole,
    pub expires_at: DateTime<Utc>,
    pub role_id: Option<RoleId>,
}
