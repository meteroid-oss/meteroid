//! How far from today a subscription created through the API may start. A start in the past
//! bills every period since, so the window bounds that backfill; `skip_past_invoices` (or a
//! managed migration) brings older subscriptions in without billing their past.
use chrono::{Days, Months, NaiveDate};

/// No subscription starts before the Unix epoch, even one imported without its past.
pub const EARLIEST_START: NaiveDate = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap();
/// The furthest ahead a subscription may be scheduled to start.
pub const MAX_START_AHEAD: Months = Months::new(60);
/// How far back a start bills its past periods, unless the tenant's plan sets its own.
pub const DEFAULT_BACKDATE_DAYS: u32 = 366;

pub fn check_start(
    start_date: NaiveDate,
    billing_start_date: Option<NaiveDate>,
    skip_past_invoices: bool,
    today: NaiveDate,
    backdate_days: u32,
) -> Result<(), String> {
    let latest = today
        .checked_add_months(MAX_START_AHEAD)
        .unwrap_or(NaiveDate::MAX);
    for (field, date) in [
        ("start_date", Some(start_date)),
        ("billing_start_date", billing_start_date),
    ] {
        let Some(date) = date else { continue };
        if date < EARLIEST_START {
            return Err(format!("{field} must be on or after {EARLIEST_START}"));
        }
        if date > latest {
            return Err(format!(
                "{field} must be at most {} months ahead, on or before {latest}",
                MAX_START_AHEAD.as_u32()
            ));
        }
    }
    let billed_from = billing_start_date.unwrap_or(start_date);
    let earliest_billed = today
        .checked_sub_days(Days::new(u64::from(backdate_days)))
        .unwrap_or(NaiveDate::MIN);
    if !skip_past_invoices && billed_from < earliest_billed {
        return Err(format!(
            "A subscription billed from {billed_from} would invoice every period since: a start \
             more than {backdate_days} days back (before {earliest_billed}) must skip its past \
             invoices (`skip_past_invoices`), or come in through a managed migration"
        ));
    }
    Ok(())
}

/// A checkout bills from the day it is paid or later, never for periods behind it.
pub fn check_checkout_start(start_date: NaiveDate, today: NaiveDate) -> Result<(), String> {
    let latest = today
        .checked_add_months(MAX_START_AHEAD)
        .unwrap_or(NaiveDate::MAX);
    if start_date < today {
        return Err(format!(
            "A checkout starts today ({today}) or later: create the subscription itself to start it in the past"
        ));
    }
    if start_date > latest {
        return Err(format!(
            "A checkout starts at most {} months ahead, on or before {latest}",
            MAX_START_AHEAD.as_u32()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn today() -> NaiveDate {
        date(2026, 12, 2)
    }

    fn check(start: NaiveDate, skip: bool) -> Result<(), String> {
        check_start(start, None, skip, today(), DEFAULT_BACKDATE_DAYS)
    }

    #[test]
    fn a_start_inside_the_window_bills_its_past() {
        assert!(check(today(), false).is_ok());
        assert!(check(date(2026, 1, 1), false).is_ok());
        assert!(check(date(2025, 12, 1), false).is_ok());
    }

    #[test]
    fn a_start_past_the_window_must_skip_its_past() {
        assert!(check(date(2025, 11, 30), false).is_err());
        assert!(check(date(1930, 1, 1), false).is_err());
        assert!(check(date(1990, 1, 1), true).is_ok());
    }

    #[test]
    fn the_plan_widens_the_window() {
        let start = date(2023, 1, 1);
        assert!(check_start(start, None, false, today(), DEFAULT_BACKDATE_DAYS).is_err());
        assert!(check_start(start, None, false, today(), 5 * 366).is_ok());
    }

    #[test]
    fn the_billing_start_is_the_one_billed_from() {
        let err = check_start(today(), Some(date(2020, 1, 1)), false, today(), 366);
        assert!(err.unwrap_err().contains("2020-01-01"));
        assert!(check_start(date(2020, 1, 1), Some(today()), false, today(), 366).is_ok());
    }

    #[test]
    fn no_start_is_before_the_epoch_or_years_ahead() {
        assert!(check(date(1969, 12, 31), true).is_err());
        assert!(check(NaiveDate::MIN, true).is_err());
        assert!(check(date(2031, 12, 2), false).is_ok());
        assert!(check(date(2031, 12, 3), false).is_err());
        assert!(check(NaiveDate::MAX, false).is_err());
    }

    #[test]
    fn a_checkout_starts_today_or_ahead() {
        assert!(check_checkout_start(today(), today()).is_ok());
        assert!(check_checkout_start(date(2031, 12, 2), today()).is_ok());
        assert!(check_checkout_start(date(2026, 12, 1), today()).is_err());
        assert!(check_checkout_start(date(2031, 12, 3), today()).is_err());
    }
}
