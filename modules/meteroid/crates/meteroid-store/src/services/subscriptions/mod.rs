pub(in crate::services) mod activate;
pub(in crate::services) mod amendment;
pub(crate) mod cadence;
pub(in crate::services) mod cancel;
pub(crate) mod charge_sources;
pub(crate) mod currency;
pub(crate) mod cycle_reset;
pub(crate) mod effective_plan;
pub(in crate::services) mod end_date;
mod minimum;
mod mrr;

pub(in crate::services) mod insert;
mod late_pack;
pub(in crate::services) mod levels;
pub(crate) mod lock_in;
pub mod payment_resolution;
pub(crate) mod phases;
pub(in crate::services) mod plan_change;
pub(in crate::services) mod plan_change_credit;
pub mod proration;
pub(crate) mod provisional;
pub(crate) mod slots;
pub(crate) mod start;
pub(in crate::services) mod terminate;
pub(crate) mod terms;
pub(crate) mod timeline_items;
pub(crate) mod timeline_rewrite;
pub mod utils;

pub use activate::PaymentActivationParams;

/// Where the subscription's fees start billing (R-084): its billing start, or the end of its free
/// trial as its fact records it (a plan change ending it earlier moved it).
pub(crate) async fn billing_from_tx(
    conn: &mut crate::store::PgConn,
    subscription: &meteroid_domain::Subscription,
) -> meteroid_domain::StoreResult<chrono::NaiveDate> {
    let billing_start = subscription
        .billing_start_date
        .unwrap_or(subscription.current_period_start);
    Ok(
        match crate::services::trials::trial_of_tx(conn, subscription.id).await? {
            Some(trial) if trial.free => trial.until.max(billing_start),
            _ => billing_start,
        },
    )
}

/// The day a code or an offer applied at `at` to the running subscription starts discounting: the
/// next period's start, today when none is in force (R-184).
pub(crate) async fn coupon_start(
    conn: &mut crate::store::PgConn,
    details: &meteroid_domain::SubscriptionDetails,
    at: chrono::DateTime<chrono::Utc>,
) -> meteroid_domain::StoreResult<chrono::NaiveDate> {
    Ok(cancel::period_end_in_force(conn, details, at)
        .await?
        .unwrap_or_else(|| details.subscription.timezone_history.day_of(at)))
}

/// The first paid period's start of a subscription billing from `billing_from` (a free trial's
/// end, else its billing start), in `current_period_start` now: a coupon lasting months redeemed
/// now counts them from it, so one redeemed once billing counts from the period it is in (R-089).
/// A first period starting off the billing day counts as one of them when it lasts half a month
/// or more: its months then end on a billing day, never one period more than they last.
pub(crate) fn coupon_months_from(
    billing_from: chrono::NaiveDate,
    current_period_start: chrono::NaiveDate,
    billing_day: u32,
) -> chrono::NaiveDate {
    use common_utils::date::NaiveDateExt;
    let from = billing_from.max(current_period_start);
    let on_or_before = |months_back| {
        meteroid_domain::utils::periods::subtract_months_at_billing_day(
            from,
            months_back,
            billing_day,
        )
    };
    let billing_day_before = match on_or_before(0) {
        Some(day) if day <= from => Some(day),
        _ => on_or_before(1),
    };
    match billing_day_before {
        Some(day) if (from - day).num_days() * 2 < i64::from(day.days_in_month()) => day,
        _ => from,
    }
}

/// [`coupon_months_from`] of a stored subscription: what a redemption on it records, and the
/// checkout preview prices with.
pub(crate) async fn coupon_months_from_tx(
    conn: &mut crate::store::PgConn,
    subscription: &meteroid_domain::Subscription,
) -> meteroid_domain::StoreResult<chrono::NaiveDate> {
    let billing_from = billing_from_tx(conn, subscription).await?;
    Ok(coupon_months_from(
        billing_from,
        subscription.current_period_start,
        u32::from(subscription.billing_day_anchor),
    ))
}

/// Whether the subscription's trial is free as its trial fact records it at its start (R-100).
pub(crate) async fn recorded_trial_free_tx(
    conn: &mut crate::store::PgConn,
    subscription_id: common_domain::ids::SubscriptionId,
) -> meteroid_domain::StoreResult<Option<bool>> {
    Ok(
        diesel_models::subscription_facts::SubscriptionTrialRow::find(conn, subscription_id)
            .await?
            .map(|trial| trial.free),
    )
}

/// Whether the subscription's current period is its free trial: the invoice ending it opens the
/// first billed period, so the trial's usage is never billed.
pub(crate) async fn in_free_trial_period_tx(
    conn: &mut crate::store::PgConn,
    subscription: &meteroid_domain::Subscription,
) -> meteroid_domain::StoreResult<bool> {
    Ok(
        diesel_models::subscription_facts::SubscriptionTrialRow::find(conn, subscription.id)
            .await?
            .is_some_and(|trial| {
                trial.free && subscription.current_period_end == Some(trial.until_date)
            }),
    )
}

/// Whether the subscription's trial is free, as its trial fact records it (I29).
pub(crate) async fn trial_is_free_tx(
    conn: &mut crate::store::PgConn,
    subscription: &meteroid_domain::Subscription,
) -> meteroid_domain::StoreResult<bool> {
    Ok(recorded_trial_free_tx(conn, subscription.id)
        .await?
        .unwrap_or(false))
}

#[cfg(test)]
mod coupon_months_from_tests {
    use super::coupon_months_from;
    use chrono::NaiveDate;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    #[test]
    fn a_long_first_period_off_the_billing_day_counts_as_a_month() {
        assert_eq!(coupon_months_from(d(5, 15), d(5, 15), 6), d(5, 6));
    }

    #[test]
    fn a_short_first_period_off_the_billing_day_is_counted_over() {
        assert_eq!(coupon_months_from(d(5, 3), d(5, 3), 6), d(5, 3));
    }

    #[test]
    fn a_first_period_on_the_billing_day_is_unchanged() {
        assert_eq!(coupon_months_from(d(5, 6), d(5, 6), 6), d(5, 6));
        assert_eq!(coupon_months_from(d(5, 15), d(6, 6), 6), d(6, 6));
    }

    #[test]
    fn a_billing_day_past_the_month_end_falls_on_its_last_day() {
        assert_eq!(coupon_months_from(d(3, 2), d(3, 2), 31), d(2, 28));
        assert_eq!(coupon_months_from(d(5, 1), d(5, 1), 31), d(4, 30));
    }
}
