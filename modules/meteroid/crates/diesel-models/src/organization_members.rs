use crate::enums::OrganizationUserRole;
use common_domain::ids::{OrganizationId, RoleId, UserId};
use diesel::{Identifiable, Insertable, Queryable};

#[derive(Queryable, Debug, Identifiable, Insertable)]
#[diesel(primary_key(user_id, organization_id))]
#[diesel(table_name = crate::schema::organization_member)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct OrganizationMemberRow {
    pub user_id: UserId,
    pub organization_id: OrganizationId,
    pub role: OrganizationUserRole,
    pub role_id: Option<RoleId>,
}
