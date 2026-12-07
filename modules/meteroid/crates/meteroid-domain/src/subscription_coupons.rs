use crate::coupons::Coupon;
use crate::errors::{StoreError, StoreErrorReport};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{AddOnId, AppliedCouponId, CouponId, CustomerId, PlanId, SubscriptionId};
use diesel_models::applied_coupons::{
    AppliedCouponDetailedRow, AppliedCouponForDisplayRow, AppliedCouponRow,
};
use o2o::o2o;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct CreateSubscriptionCoupon {
    pub coupon_id: CouponId,
}

#[derive(Debug, Clone)]
pub struct CreateSubscriptionCoupons {
    pub coupons: Vec<CreateSubscriptionCoupon>,
}

#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[from_owned(AppliedCouponRow)]
#[owned_into(AppliedCouponRow)]
#[ghosts(
    fixed_amount: {None},
    fixed_currency: {None},
    add_on_ids: {None},
    duration_months: {None},
    off_plan_windows: {serde_json::json!([])},
    off_plan_add_on_ids: {None},
    charge_kinds: {None},
    charge_product_ids: {None},
    store_committed_at: {common_clock::now().naive_utc()}
)]
pub struct AppliedCoupon {
    pub id: AppliedCouponId,
    pub coupon_id: CouponId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub is_active: bool,
    pub applied_amount: Option<Decimal>,
    pub applied_count: Option<i32>,
    pub last_applied_at: Option<NaiveDateTime>,
    pub created_at: NaiveDateTime,
    /// The first period start it discounts, from which a coupon lasting months counts them: the
    /// first paid period's when redeemed with the subscription, the next period's when added to a
    /// running one.
    pub effective_from: NaiveDate,
    /// Added to a running subscription: the first service period it discounts, the lines of
    /// earlier periods billed in arrears after it keeping their price. `None`: every line.
    pub discounts_from: Option<NaiveDate>,
    /// The first service period it no longer discounts, besides its months: a phase's end
    /// (R-192). `None`: its months or invoices alone.
    pub discounts_until: Option<NaiveDate>,
    /// The windows its subscription spent off its coupon's plans, oldest first (B13); read from
    /// the row's `off_plan_windows` by the detailed conversion.
    #[ghost({Vec::new()})]
    #[serde(default)]
    pub off_plan: Vec<OffPlanWindow>,
}

/// A window a redemption's subscription spent off the plans its coupon is restricted to: from
/// the switch day until the day back on one (`None`: still off). The lines starting in it are
/// discounted only if they bill one of `add_on_ids`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffPlanWindow {
    pub from: NaiveDate,
    pub until: Option<NaiveDate>,
    #[serde(default)]
    pub add_on_ids: Vec<AddOnId>,
}

#[derive(Debug, Clone, o2o)]
#[from_owned(AppliedCouponForDisplayRow)]
pub struct AppliedCouponForDisplay {
    pub id: AppliedCouponId,
    pub coupon_id: CouponId,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub subscription_id: SubscriptionId,
    pub plan_id: PlanId,
    pub plan_version: i32,
    pub plan_name: String,
    pub is_active: bool,
    pub applied_amount: Option<Decimal>,
    pub applied_count: Option<i32>,
    pub last_applied_at: Option<NaiveDateTime>,
    pub created_at: NaiveDateTime,
}

#[derive(Debug, Clone)]
pub struct AppliedCouponDetailed {
    pub coupon: Coupon,
    pub applied_coupon: AppliedCoupon,
}

impl AppliedCouponDetailed {
    /// Credit coupons pay out through the customer's wallet, never as an invoice discount. A
    /// fixed coupon is limited by its invoices only, never by what it gave so far (R-089).
    pub fn is_invoice_applicable(&self) -> bool {
        self.coupon
            .discount
            .as_ref()
            .is_some_and(|d| !d.is_credit())
            && self.applied_coupon.is_active
            && !self.reached_recurring_limit()
    }

    /// Whether it discounts a line of the service period starting on `period_start`: from its first
    /// discounted period (a phase's promotion), until its months end for one lasting months (R-089).
    pub fn covers(&self, period_start: NaiveDate) -> bool {
        self.lasts_until().is_none_or(|end| period_start < end)
            && self
                .applied_coupon
                .discounts_from
                .is_none_or(|from| period_start >= from)
    }

    /// The day a coupon lasting months ends on this subscription: its first paid period's start
    /// plus the months it was redeemed for.
    pub fn lasts_until(&self) -> Option<NaiveDate> {
        let months = self.coupon.lasts_until(self.applied_coupon.effective_from);
        match (months, self.applied_coupon.discounts_until) {
            (Some(months), Some(until)) => Some(months.min(until)),
            (months, until) => months.or(until),
        }
    }

    /// The day it stops discounting anything: its months' end, or its subscription leaving its
    /// plans with no add-on of it to discount off them.
    pub fn discount_ends_on(&self) -> Option<NaiveDate> {
        let off_plan = self
            .applied_coupon
            .off_plan
            .last()
            .filter(|window| window.until.is_none() && window.add_on_ids.is_empty())
            .map(|window| window.from);
        match (self.lasts_until(), off_plan) {
            (Some(months), Some(off_plan)) => Some(months.min(off_plan)),
            (months, off_plan) => months.or(off_plan),
        }
    }

    /// Invoices are counted only by coupons made before durations in months.
    fn reached_recurring_limit(&self) -> bool {
        self.coupon
            .recurring_value
            .is_some_and(|x| x <= self.applied_coupon.applied_count.unwrap_or(0))
    }
}

impl TryInto<AppliedCouponDetailed> for AppliedCouponDetailedRow {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<AppliedCouponDetailed, Self::Error> {
        let row = &self.applied_coupon;
        let fixed = row.fixed_currency.clone().zip(row.fixed_amount);
        let add_on_ids = row
            .add_on_ids
            .clone()
            .map(|ids| ids.into_iter().flatten().collect());
        let duration_months = row.duration_months;
        let charges = crate::coupons::CouponCharges::from_columns(
            row.charge_kinds.clone(),
            row.charge_product_ids.clone(),
        )?;
        let off_plan: Vec<OffPlanWindow> = serde_json::from_value(row.off_plan_windows.clone())
            .map_err(|e| {
                error_stack::Report::new(StoreError::SerdeError(
                    "applied coupon off-plan windows".to_string(),
                    e,
                ))
            })?;
        let coupon = TryInto::<Coupon>::try_into(self.coupon)?;
        // I39: a code giving an offer is redeemed through its offer's grants.
        if coupon.discount.is_none() {
            return Err(error_stack::Report::new(StoreError::InvalidArgument(
                format!("coupon {} gives an offer and is never applied", coupon.id),
            )));
        }
        let mut coupon = coupon.as_redeemed(fixed, add_on_ids, charges);
        // The months it was redeemed for: an edit of the coupon reaches only later redemptions.
        coupon.duration_months = duration_months;
        let mut applied_coupon: AppliedCoupon = self.applied_coupon.into();
        applied_coupon.off_plan = off_plan;

        Ok(AppliedCouponDetailed {
            coupon,
            applied_coupon,
        })
    }
}
