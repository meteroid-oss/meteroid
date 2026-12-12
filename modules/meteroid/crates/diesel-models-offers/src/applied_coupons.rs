use crate::coupons::CouponRow;
use common_domain::ids::{
    AddOnId, AppliedCouponId, CouponId, CustomerId, PlanId, ProductId, SubscriptionId,
};
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use rust_decimal::Decimal;

#[derive(Debug, Queryable, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::applied_coupon)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct AppliedCouponRow {
    pub id: AppliedCouponId,
    pub coupon_id: CouponId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub is_active: bool,
    pub applied_amount: Option<Decimal>,
    pub applied_count: Option<i32>,
    pub last_applied_at: Option<chrono::NaiveDateTime>,
    pub created_at: chrono::NaiveDateTime,
    /// The first paid period's start when redeemed: a coupon lasting months counts them from it.
    pub effective_from: chrono::NaiveDate,
    /// A fixed discount's amount in the subscription's currency when redeemed, billed since.
    pub fixed_amount: Option<Decimal>,
    pub fixed_currency: Option<String>,
    /// The add-ons whose lines alone it discounts, as its scope read when redeemed; NULL: all.
    pub add_on_ids: Option<Vec<Option<AddOnId>>>,
    /// The months it lasts, as the coupon read when redeemed; NULL: not a number of months.
    pub duration_months: Option<i32>,
    /// The first service period it discounts when added to a running subscription; NULL: all.
    pub discounts_from: Option<chrono::NaiveDate>,
    /// The windows spent off the coupon's plans (plan switches), oldest first: a JSON array of
    /// `{from, until, add_on_ids}`, read by the store's `OffPlanWindow`.
    pub off_plan_windows: serde_json::Value,
    /// The add-ons it discounts off its coupon's plans, as the coupon read when redeemed; NULL:
    /// redeemed before they were recorded, read from the coupon.
    pub off_plan_add_on_ids: Option<Vec<Option<AddOnId>>>,
    /// Trigger-maintained analytics ingestion marker; never written by app code.
    pub store_committed_at: chrono::NaiveDateTime,
    /// The day it discounts no service period from, besides its months; NULL: none (R-192).
    pub discounts_until: Option<chrono::NaiveDate>,
    /// The coupon's charge scope as it read when redeemed (R-214); NULL: every charge.
    pub charge_kinds: Option<Vec<Option<String>>>,
    pub charge_product_ids: Option<Vec<Option<ProductId>>>,
}

#[derive(Debug, Queryable, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::applied_coupon)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct AppliedCouponForDisplayRow {
    pub id: AppliedCouponId,
    pub coupon_id: CouponId,
    pub customer_id: CustomerId,
    #[diesel(select_expression = crate::schema::customer::name)]
    #[diesel(select_expression_type = crate::schema::customer::name)]
    pub customer_name: String,
    pub subscription_id: SubscriptionId,
    #[diesel(select_expression = crate::schema::plan::id)]
    #[diesel(select_expression_type = crate::schema::plan::id)]
    pub plan_id: PlanId,
    #[diesel(select_expression = crate::schema::plan_version::version)]
    #[diesel(select_expression_type = crate::schema::plan_version::version)]
    pub plan_version: i32,
    #[diesel(select_expression = crate::schema::plan::name)]
    #[diesel(select_expression_type = crate::schema::plan::name)]
    pub plan_name: String,
    pub is_active: bool,
    pub applied_amount: Option<Decimal>,
    pub applied_count: Option<i32>,
    pub last_applied_at: Option<chrono::NaiveDateTime>,
    pub created_at: chrono::NaiveDateTime,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = crate::schema::applied_coupon)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct AppliedCouponRowNew {
    pub id: AppliedCouponId,
    pub coupon_id: CouponId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub is_active: bool,
    pub applied_amount: Option<Decimal>,
    pub applied_count: Option<i32>,
    pub last_applied_at: Option<chrono::NaiveDateTime>,
    pub effective_from: chrono::NaiveDate,
    pub discounts_from: Option<chrono::NaiveDate>,
    pub discounts_until: Option<chrono::NaiveDate>,
}

#[derive(Debug, Queryable, Selectable)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct AppliedCouponDetailedRow {
    #[diesel(embed)]
    pub coupon: CouponRow,
    #[diesel(embed)]
    pub applied_coupon: AppliedCouponRow,
}
