//! An invoice's due date and the net terms it states (R-218): it is due its net terms after the
//! day it is issued, unless its due date was overridden: it then keeps that date and counts its
//! net terms to it.

use chrono::{Days, NaiveDate};

/// The due date of a document issued on `issued_on` with `net_terms` days to pay, the last day
/// a date can hold when the terms reach past it.
pub fn due_on(issued_on: NaiveDate, net_terms: u32) -> NaiveDate {
    issued_on
        .checked_add_days(Days::new(u64::from(net_terms)))
        .unwrap_or(NaiveDate::MAX)
}

/// The net terms a due date leaves from `issued_on`. A due date before the issue date is due on
/// receipt.
pub fn net_terms_until(issued_on: NaiveDate, due_on: NaiveDate) -> u32 {
    u32::try_from((due_on - issued_on).num_days()).unwrap_or(0)
}

/// An overridden due date before the day the document shows as issued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DueBeforeIssue {
    pub issued_on: NaiveDate,
}

/// The net terms an overridden due date leaves from `issued_on`; one before it is refused.
pub fn overridden_net_terms(
    issued_on: NaiveDate,
    due_on: NaiveDate,
) -> Result<u32, DueBeforeIssue> {
    if due_on < issued_on {
        return Err(DueBeforeIssue { issued_on });
    }
    Ok(net_terms_until(issued_on, due_on))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, month, day).unwrap()
    }

    /// Rules: R-218
    #[test]
    fn the_due_date_and_the_net_terms_follow_each_other() {
        assert_eq!(
            due_on(day(12, 21), 60),
            NaiveDate::from_ymd_opt(2027, 2, 19).unwrap()
        );
        assert_eq!(
            net_terms_until(day(12, 21), NaiveDate::from_ymd_opt(2027, 2, 19).unwrap()),
            60
        );
        assert_eq!(net_terms_until(day(12, 21), day(12, 21)), 0);
        assert_eq!(net_terms_until(day(12, 21), day(12, 18)), 0);
        assert_eq!(due_on(NaiveDate::MAX, 1), NaiveDate::MAX);
    }

    /// Rules: R-218
    #[test]
    fn an_overridden_due_date_is_on_or_after_the_issue_day() {
        assert_eq!(overridden_net_terms(day(12, 21), day(12, 21)), Ok(0));
        assert_eq!(
            overridden_net_terms(day(12, 21), day(12, 18)),
            Err(DueBeforeIssue {
                issued_on: day(12, 21)
            })
        );
    }
}
