//! The codes of the catalog (plans, products, add-ons, product families, offers) and the external
//! ids of subscriptions: unique per tenant, the handles API v2 paths take beside ids (ADR-0013). A
//! row inserted without a code gets its name's from a trigger; an explicit one is set in the
//! inserting transaction with `set_*_code`. A metric's (its `catalog_code`) is inserted with it.
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use common_domain::ids::{
    AddOnId, BaseId, BillableMetricId, CouponId, CreditNoteId, CreditUnitId, CustomerId, FeatureId,
    InvoiceId, OfferId, PlanId, ProductFamilyId, ProductId, RateCardId, SubscriptionId, TenantId,
};
use common_domain::timezone::Timezone;
use diesel::NullableExpressionMethods;
use diesel::{BoolExpressionMethods, ExpressionMethods, OptionalExtension, QueryDsl};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

macro_rules! coded_table {
    ($table:ident, $id:ty, $find:ident, $set:ident, $what:literal) => {
        /// The id of the tenant's row of `code`, archived ones included.
        pub async fn $find(
            conn: &mut PgConn,
            tenant_id: TenantId,
            code: &str,
        ) -> DbResult<Option<$id>> {
            use crate::schema::$table::dsl as t;
            let query = t::$table
                .filter(t::tenant_id.eq(tenant_id))
                .filter(t::code.eq(code))
                .select(t::id);
            let query = crate::debug_sql(query);
            query
                .first::<$id>(conn)
                .await
                .optional()
                .attach(concat!("Error while finding a ", $what, " by code"))
                .into_db_result()
        }

        /// Sets the code of a row just inserted, in its transaction: a code the tenant already
        /// has is a unique violation.
        pub async fn $set(
            conn: &mut PgConn,
            tenant_id: TenantId,
            id: $id,
            code: &str,
        ) -> DbResult<usize> {
            use crate::schema::$table::dsl as t;
            let query = diesel::update(t::$table)
                .filter(t::tenant_id.eq(tenant_id))
                .filter(t::id.eq(id))
                .set(t::code.eq(code));
            let query = crate::debug_sql(query);
            query
                .execute(conn)
                .await
                .attach(concat!("Error while setting the code of a ", $what))
                .into_db_result()
        }
    };
}

coded_table!(plan, PlanId, plan_id_by_code, set_plan_code, "plan");
coded_table!(
    product,
    ProductId,
    product_id_by_code,
    set_product_code,
    "product"
);
coded_table!(
    add_on,
    AddOnId,
    add_on_id_by_code,
    set_add_on_code,
    "add-on"
);
coded_table!(
    product_family,
    ProductFamilyId,
    product_family_id_by_code,
    set_product_family_code,
    "product family"
);
coded_table!(
    trial_offer,
    OfferId,
    offer_id_by_code,
    set_offer_code,
    "offer"
);

/// The id of the tenant's subscription of `external_id`.
pub async fn subscription_id_by_external_id(
    conn: &mut PgConn,
    tenant_id: TenantId,
    external_id: &str,
) -> DbResult<Option<SubscriptionId>> {
    use crate::schema::subscription::dsl as s;
    let query = s::subscription
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::external_id.eq(external_id))
        .select(s::id);
    let query = crate::debug_sql(query);
    query
        .first::<SubscriptionId>(conn)
        .await
        .optional()
        .attach("Error while finding a subscription by external id")
        .into_db_result()
}

/// The tenant's subscription of `id`, else the one whose external id is `id` in its prefixed
/// form (another system's `sub_…`).
pub async fn subscription_id_by_id_or_external_id(
    conn: &mut PgConn,
    tenant_id: TenantId,
    id: SubscriptionId,
) -> DbResult<Option<SubscriptionId>> {
    use crate::schema::subscription::dsl as s;
    let query = s::subscription
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::id.eq(id).or(s::external_id.eq(id.as_base62())))
        .order(s::id.eq(id).desc())
        .select(s::id);
    let query = crate::debug_sql(query);
    query
        .first::<SubscriptionId>(conn)
        .await
        .optional()
        .attach("Error while finding a subscription by id or external id")
        .into_db_result()
}

/// Sets or clears a subscription's external id: one another subscription of the tenant has is a
/// unique violation.
pub async fn set_subscription_external_id(
    conn: &mut PgConn,
    tenant_id: TenantId,
    id: SubscriptionId,
    external_id: Option<&str>,
) -> DbResult<usize> {
    use crate::schema::subscription::dsl as s;
    let query = diesel::update(s::subscription)
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::id.eq(id))
        .set(s::external_id.eq(external_id));
    let query = crate::debug_sql(query);
    query
        .execute(conn)
        .await
        .attach("Error while setting a subscription's external id")
        .into_db_result()
}

/// The codes of the tenant's plans of `ids`.
pub async fn plan_codes(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[PlanId],
) -> DbResult<Vec<(PlanId, String)>> {
    use crate::schema::plan::dsl as p;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let query = p::plan
        .filter(p::tenant_id.eq(tenant_id))
        .filter(p::id.eq_any(ids))
        .select((p::id, p::code));
    let query = crate::debug_sql(query);
    query
        .load::<(PlanId, String)>(conn)
        .await
        .attach("Error while reading plan codes")
        .into_db_result()
}

macro_rules! keys_of {
    ($find:ident, $table:ident, $id:ty, $key:ident, $value:ty, $what:literal) => {
        /// The human keys of the tenant's rows of `ids`, as API v2 references name them; a row
        /// not the tenant's is absent.
        pub async fn $find(
            conn: &mut PgConn,
            tenant_id: TenantId,
            ids: &[$id],
        ) -> DbResult<Vec<($id, $value)>> {
            use crate::schema::$table::dsl as t;
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let query = t::$table
                .filter(t::tenant_id.eq(tenant_id))
                .filter(t::id.eq_any(ids))
                .select((t::id, t::$key));
            let query = crate::debug_sql(query);
            query
                .load::<($id, $value)>(conn)
                .await
                .attach(concat!("Error while reading the keys of ", $what))
                .into_db_result()
        }
    };
}

keys_of!(product_codes, product, ProductId, code, String, "products");
keys_of!(add_on_codes, add_on, AddOnId, code, String, "add-ons");
keys_of!(offer_codes, trial_offer, OfferId, code, String, "offers");
keys_of!(
    product_family_codes,
    product_family,
    ProductFamilyId,
    code,
    String,
    "product families"
);
keys_of!(
    rate_card_codes,
    rate_card,
    RateCardId,
    code,
    String,
    "rate cards"
);
keys_of!(
    rate_card_names,
    rate_card,
    RateCardId,
    name,
    String,
    "rate cards"
);
keys_of!(
    metric_codes,
    billable_metric,
    BillableMetricId,
    catalog_code,
    String,
    "metrics"
);
keys_of!(
    credit_unit_codes,
    credit_unit,
    CreditUnitId,
    code,
    String,
    "credit units"
);
/// The codes of `ids`: a coupon without a code (a grant's own) has none to name it by.
pub async fn coupon_codes(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[CouponId],
) -> DbResult<Vec<(CouponId, String)>> {
    use crate::schema::coupon::dsl as t;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let query = t::coupon
        .filter(t::tenant_id.eq(tenant_id))
        .filter(t::id.eq_any(ids))
        .filter(t::code.is_not_null())
        .select((t::id, t::code.assume_not_null()));
    let query = crate::debug_sql(query);
    query
        .load::<(CouponId, String)>(conn)
        .await
        .attach("Error while reading the keys of coupons")
        .into_db_result()
}
keys_of!(feature_codes, feature, FeatureId, code, String, "features");
keys_of!(
    subscription_external_ids,
    subscription,
    SubscriptionId,
    external_id,
    Option<String>,
    "subscriptions"
);
keys_of!(
    invoice_numbers,
    invoice,
    InvoiceId,
    invoice_number,
    String,
    "invoices"
);
keys_of!(
    credit_note_numbers,
    credit_note,
    CreditNoteId,
    credit_note_number,
    String,
    "credit notes"
);

/// The alias and the name of the tenant's customers of `ids`.
/// A customer as references name it, with the zones its days are read in.
#[derive(diesel::Queryable, Debug)]
pub struct CustomerKeysRow {
    pub id: CustomerId,
    pub alias: Option<String>,
    pub name: String,
    timezone: Timezone,
    timezone_history: Option<serde_json::Value>,
}

impl CustomerKeysRow {
    pub fn timezone_history(&self) -> DbResult<common_domain::timezone_history::TimezoneHistory> {
        diesel_models_core::customers::stored_history(self.timezone, self.timezone_history.clone())
    }
}

pub async fn customer_keys(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[CustomerId],
) -> DbResult<Vec<CustomerKeysRow>> {
    use crate::schema::customer::dsl as c;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let query = c::customer
        .filter(c::tenant_id.eq(tenant_id))
        .filter(c::id.eq_any(ids))
        .select((c::id, c::alias, c::name, c::timezone, c::timezone_history));
    let query = crate::debug_sql(query);
    query
        .load::<CustomerKeysRow>(conn)
        .await
        .attach("Error while reading the keys of customers")
        .into_db_result()
}

/// The ids of the tenant's credit units of `codes`, archived ones included.
pub async fn credit_unit_ids(
    conn: &mut PgConn,
    tenant_id: TenantId,
    codes: &[String],
) -> DbResult<Vec<(String, CreditUnitId)>> {
    use crate::schema::credit_unit::dsl as u;
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let query = u::credit_unit
        .filter(u::tenant_id.eq(tenant_id))
        .filter(u::code.eq_any(codes))
        .select((u::code, u::id));
    let query = crate::debug_sql(query);
    query
        .load::<(String, CreditUnitId)>(conn)
        .await
        .attach("Error while reading the ids of credit units")
        .into_db_result()
}
