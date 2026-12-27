//! An immediate plan change restarting the billing cycle: where its first full billing period
//! starts, as its request or the tenant's default for a change to another billing period asks.
use chrono::{Datelike, Months, NaiveDate};
use diesel_models::subscription_phases::SubscriptionTermRow;
use error_stack::Report;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscription_changes::{BillingCycle, BillingCycleAlignment};
use meteroid_domain::{StoreResult, SubscriptionDetails, SubscriptionStatusEnum};

use crate::services::plan_change_settings;
use crate::store::PgConn;

/// A change restarting the billing cycle: the grid of the new plan starts on
/// `first_period_start`, on its day, with a stub from the change up to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleReset {
    /// The first day of the first full billing period, on or after the change's day.
    pub first_period_start: NaiveDate,
    /// The start of the period the change cuts short; None when the change starts billing.
    pub cut_period_start: Option<NaiveDate>,
}

/// What an immediate change does to the billing cycle: the choice it applied, and the reset it
/// makes, none when it keeps the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CycleDecision {
    pub billing_cycle: BillingCycle,
    pub reset: Option<CycleReset>,
}

impl CycleDecision {
    pub(crate) const KEPT: CycleDecision = CycleDecision {
        billing_cycle: BillingCycle::Unchanged,
        reset: None,
    };
}

/// The change a decision is taken for: its subscription, the period it lands in, its day, the
/// billing period it moves to, and whether it starts billing (a free trial's end, a free plan
/// left).
pub(crate) struct CycleSubject<'a> {
    pub details: &'a SubscriptionDetails,
    pub period: (NaiveDate, NaiveDate),
    pub on: NaiveDate,
    pub cadence: BillingPeriodEnum,
    pub starts_billing: bool,
}

/// Who chose the cycle a change applies: a choice asked by the change is refused where the cycle
/// can't restart, a default is then left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Request,
    Default,
}

/// The decision for `subject`, as `choice` asks or, with none, as the tenant's current default
/// does. A default applies to a change to another billing period alone.
pub(crate) async fn decide(
    conn: &mut PgConn,
    subject: &CycleSubject<'_>,
    requested: Option<BillingCycle>,
) -> StoreResult<CycleDecision> {
    let sub = &subject.details.subscription;
    let (period_start, period_end) = subject.period;
    // On the period's end the change is the renewal's: it keeps the grid.
    if !(period_start <= subject.on && subject.on < period_end) {
        return Ok(CycleDecision::KEPT);
    }
    let changes_period = subject.cadence != sub.period;
    let default = |alignment: BillingCycleAlignment| {
        if changes_period {
            BillingCycle::from(alignment)
        } else {
            BillingCycle::Unchanged
        }
    };
    let (billing_cycle, source) = match requested {
        Some(cycle) => (cycle, Source::Request),
        None if changes_period => (
            default(
                plan_change_settings::settings_on(conn, sub.tenant_id)
                    .await?
                    .period_change_alignment,
            ),
            Source::Default,
        ),
        None => (BillingCycle::Unchanged, Source::Default),
    };
    let Some(first_period_start) =
        first_period_start(billing_cycle, subject.on, subject.cadence)
            .map_err(|message| Report::new(StoreError::InvalidArgument(message)))?
    else {
        return Ok(CycleDecision::KEPT);
    };
    if subject.starts_billing {
        // Billing starts on the change's day anyway: only a later start is a choice of its own.
        return Ok(CycleDecision {
            billing_cycle,
            reset: (first_period_start > subject.on).then_some(CycleReset {
                first_period_start,
                cut_period_start: None,
            }),
        });
    }
    let refusal = if sub.status != SubscriptionStatusEnum::Active {
        Some("only an active subscription can restart its billing cycle")
    } else if SubscriptionTermRow::find(conn, &sub.tenant_id, sub.id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .is_some()
    {
        // A term's dates follow the billing day: a new one would move them.
        Some("a subscription under a contract term keeps its billing cycle")
    } else {
        None
    };
    match (refusal, source) {
        (Some(message), Source::Request) => Err(Report::new(StoreError::InvalidArgument(
            message.to_string(),
        ))),
        (Some(_), Source::Default) => Ok(CycleDecision::KEPT),
        (None, _) => Ok(CycleDecision {
            billing_cycle,
            reset: Some(CycleReset {
                first_period_start,
                cut_period_start: Some(period_start),
            }),
        }),
    }
}

/// Where `cycle` starts the first full billing period of a change on `on` to `cadence`; None
/// when it keeps the grid. A date must fall after `on`, at most one billing period after it.
pub(crate) fn first_period_start(
    cycle: BillingCycle,
    on: NaiveDate,
    cadence: BillingPeriodEnum,
) -> Result<Option<NaiveDate>, String> {
    match cycle {
        BillingCycle::Unchanged => Ok(None),
        BillingCycle::PlanChangeDate => Ok(Some(on)),
        BillingCycle::StartOfMonth => Ok(Some(start_of_month_on_or_after(on))),
        BillingCycle::Date(date) => {
            let latest = on
                .checked_add_months(Months::new(cadence.as_months()))
                .ok_or_else(|| format!("{on} is out of range"))?;
            if date <= on || date > latest {
                return Err(format!(
                    "the billing cycle date {date} must be after {on} and at most {latest}"
                ));
            }
            Ok(Some(date))
        }
    }
}

fn start_of_month_on_or_after(on: NaiveDate) -> NaiveDate {
    if on.day() == 1 {
        return on;
    }
    on.with_day(1)
        .and_then(|first| first.checked_add_months(Months::new(1)))
        .unwrap_or(on)
}

/// Keeps on a plan-change checkout the billing cycle its payment is quoted with, so its
/// settlement applies what was paid for; a cycle its request names, or one quoted before, stays.
pub(crate) async fn record_quoted(
    conn: &mut PgConn,
    session: &meteroid_domain::checkout_sessions::CheckoutSession,
    billing_cycle: BillingCycle,
) -> StoreResult<()> {
    let alignment = BillingCycleAlignment::try_from(billing_cycle)
        .map_err(|message| Report::new(StoreError::InvalidArgument(message)))?;
    diesel_models::checkout_sessions::CheckoutSessionRow::record_billing_cycle(
        conn,
        session.tenant_id,
        session.id,
        alignment.into(),
    )
    .await
    .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn unchanged_keeps_the_grid() {
        let start = first_period_start(
            BillingCycle::Unchanged,
            day(2024, 3, 24),
            BillingPeriodEnum::Annual,
        );
        assert_eq!(start, Ok(None));
    }

    #[test]
    fn plan_change_date_starts_on_the_change() {
        let start = first_period_start(
            BillingCycle::PlanChangeDate,
            day(2024, 3, 24),
            BillingPeriodEnum::Annual,
        );
        assert_eq!(start, Ok(Some(day(2024, 3, 24))));
    }

    #[test]
    fn start_of_month_is_the_next_first_or_the_day_itself() {
        let monthly = BillingPeriodEnum::Monthly;
        assert_eq!(
            first_period_start(BillingCycle::StartOfMonth, day(2024, 12, 24), monthly),
            Ok(Some(day(2025, 1, 1)))
        );
        assert_eq!(
            first_period_start(BillingCycle::StartOfMonth, day(2024, 3, 1), monthly),
            Ok(Some(day(2024, 3, 1)))
        );
    }

    #[test]
    fn a_date_falls_after_the_change_within_one_new_period() {
        let on = day(2024, 1, 31);
        let monthly = BillingPeriodEnum::Monthly;
        assert_eq!(
            first_period_start(BillingCycle::Date(day(2024, 2, 29)), on, monthly),
            Ok(Some(day(2024, 2, 29)))
        );
        assert!(first_period_start(BillingCycle::Date(on), on, monthly).is_err());
        assert!(first_period_start(BillingCycle::Date(day(2024, 3, 1)), on, monthly).is_err());
        assert_eq!(
            first_period_start(
                BillingCycle::Date(day(2025, 1, 31)),
                on,
                BillingPeriodEnum::Annual
            ),
            Ok(Some(day(2025, 1, 31)))
        );
    }
}
