use chrono::{DateTime, Utc};
use common_domain::ids::{PlanId, ProductFamilyId, TenantId};
use diesel::{Insertable, Queryable, Selectable};

use crate::enums::{CustomerTypeEnum, TaxIdCollectionEnum};

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::product_family_journey)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct ProductFamilyJourneyRow {
    pub product_family_id: ProductFamilyId,
    pub tenant_id: TenantId,
    pub signup_plan_id: Option<PlanId>,
    /// The option's alias, kept across versions.
    pub signup_option: Option<String>,
    /// No longer read: portal policies decide (dropped in a later release).
    pub period_switch: bool,
    pub self_serve_downgrade: bool,
    pub updated_at: DateTime<Utc>,
    /// `signup` or `checkout`.
    pub get_started: String,
    pub signup_url: Option<String>,
    pub checkout_token: Option<String>,
    pub checkout_allow_coupon_codes: bool,
    pub checkout_require_billing_address: bool,
    pub checkout_tax_id_collection: TaxIdCollectionEnum,
    pub checkout_only_buyer_type: Option<CustomerTypeEnum>,
    pub checkout_success_url: Option<String>,
    pub checkout_cancel_url: Option<String>,
    /// Since when a cancelled subscription returns its customer to the free sign-up plan; none:
    /// it does not.
    pub cancelled_return_since: Option<DateTime<Utc>>,
}

/// The pricing page's switches, kept in the journey's row and written apart from it.
#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::product_family_journey)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct PricingPageSwitchesRow {
    pub product_family_id: ProductFamilyId,
    pub tenant_id: TenantId,
    /// Option aliases, in order; none: those the plans sell.
    pub page_options: Option<Vec<Option<String>>>,
    /// Currency codes, in order; none: those the plans sell.
    pub page_currencies: Option<Vec<Option<String>>>,
}
