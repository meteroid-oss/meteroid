use chrono::NaiveDateTime;

use common_domain::country::CountryCode;
use common_domain::ids::{OrganizationId, UserId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};

#[derive(Debug, Queryable, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::organization)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct OrganizationRow {
    pub id: OrganizationId,
    pub trade_name: String,
    pub slug: String,
    pub created_at: NaiveDateTime,
    pub archived_at: Option<NaiveDateTime>,
    pub default_country: CountryCode,
    pub is_express: bool,
    pub mfa_required: bool,
    pub created_by: Option<UserId>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = crate::schema::organization)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct OrganizationRowNew {
    pub id: OrganizationId,
    pub slug: String,
    pub trade_name: String,
    pub default_country: CountryCode,
    pub is_express: bool,
    pub created_by: Option<UserId>,
}
