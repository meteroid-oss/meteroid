//! An invoice's due date and the net terms it states, kept together so they always agree (R-218).

use crate::errors::StoreError;
use billing_core::payment_terms::{due_on, net_terms_until, overridden_net_terms};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::timezone::Timezone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentTerms {
    /// The terms it was created with, which it states again once no longer overridden.
    inherited_net_terms: u32,
    /// The terms it states: its inherited terms, or counted to an overridden due date.
    net_terms: u32,
    due_on: NaiveDate,
    overridden_at: Option<NaiveDateTime>,
}

impl PaymentTerms {
    /// Due `net_terms` days after `invoice_date`. Negative terms are due on receipt.
    pub fn following(invoice_date: NaiveDate, net_terms: impl TryInto<u32>) -> Self {
        let net_terms = net_terms.try_into().unwrap_or(0);
        Self {
            inherited_net_terms: net_terms,
            net_terms,
            due_on: due_on(invoice_date, net_terms),
            overridden_at: None,
        }
    }

    /// Due on `due`, overridden by an operator at `at`. Its terms count from `invoice_date`; a due
    /// date before `issued_on`, the day the invoice shows as issued, is refused.
    pub fn overridden_to(
        self,
        invoice_date: NaiveDate,
        issued_on: NaiveDate,
        due: NaiveDate,
        at: NaiveDateTime,
    ) -> Result<Self, StoreError> {
        overridden_net_terms(issued_on, due).map_err(|refused| {
            StoreError::InvalidArgument(format!(
                "An invoice is due on or after the day it is issued ({})",
                refused.issued_on
            ))
        })?;
        Ok(Self {
            inherited_net_terms: self.inherited_net_terms,
            net_terms: net_terms_until(invoice_date, due),
            due_on: due,
            overridden_at: Some(at),
        })
    }

    /// Its inherited terms again, due that many days after `invoice_date`.
    pub fn back_to_inherited(self, invoice_date: NaiveDate) -> Self {
        Self::following(invoice_date, self.inherited_net_terms)
    }

    /// As an invoice row stores them. A draft's `net_terms` are its inherited terms; an issued
    /// invoice's are the terms it states. An overridden due date states the terms counted to it,
    /// either way. A row without a due date, written before every invoice had one, is due its
    /// terms after its invoice date.
    pub fn from_columns(
        invoice_date: NaiveDate,
        net_terms: i32,
        due_at: Option<NaiveDateTime>,
        overridden_at: Option<NaiveDateTime>,
    ) -> Self {
        let inherited = Self::following(invoice_date, net_terms);
        match (due_at.map(Self::due_day_of), overridden_at) {
            (Some(due_on), Some(_)) => Self {
                net_terms: net_terms_until(invoice_date, due_on),
                due_on,
                overridden_at,
                ..inherited
            },
            (Some(due_on), None) => Self {
                due_on,
                ..inherited
            },
            (None, _) => inherited,
        }
    }

    /// The `net_terms` an invoice row stores: a draft's inherited terms, so it can go back to them,
    /// else the terms it states.
    pub fn stored_net_terms(&self, is_draft: bool) -> i32 {
        let terms = if is_draft {
            self.inherited_net_terms
        } else {
            self.net_terms
        };
        i32::try_from(terms).unwrap_or(i32::MAX)
    }

    /// The terms it carries once issued on `issued_on`: an overridden due date is kept, its terms
    /// counted to it (due on receipt once that date has passed); otherwise it is due its net
    /// terms after `issued_on`.
    pub fn issued_on(self, issued_on: NaiveDate) -> Self {
        match self.overridden_at {
            Some(_) => {
                let due = self.due_on.max(issued_on);
                Self {
                    inherited_net_terms: self.inherited_net_terms,
                    net_terms: net_terms_until(issued_on, due),
                    due_on: due,
                    overridden_at: self.overridden_at,
                }
            }
            None => Self::following(issued_on, self.net_terms),
        }
    }

    /// The days to pay it states, never negative.
    pub fn net_terms(&self) -> i32 {
        i32::try_from(self.net_terms).unwrap_or(i32::MAX)
    }

    pub fn due_on(&self) -> NaiveDate {
        self.due_on
    }

    pub fn overridden_at(&self) -> Option<NaiveDateTime> {
        self.overridden_at
    }

    /// The `due_at` column's value for the day it is due.
    pub fn due_at(&self) -> NaiveDateTime {
        Timezone::UTC.start_of(self.due_on).naive_utc()
    }

    /// The day a `due_at` column holds. The column stores the due day at UTC midnight: a date of
    /// the customer's calendar, not the instant it falls due, so it is never read in the
    /// customer's timezone. Compare it with the customer's day (`timezone_history.day_of(now)`),
    /// and in SQL compare `due_at::date` with
    /// `billing_day(customer_zone_at(customer.timezone, customer.timezone_history, now), now)`.
    pub fn due_day_of(due_at: NaiveDateTime) -> NaiveDate {
        Timezone::UTC.day_of(due_at.and_utc())
    }

    /// Whole days `today` (the customer's) is past the due day a `due_at` column holds: 0 on or
    /// before it.
    pub fn days_past_due(due_at: NaiveDateTime, today: NaiveDate) -> u32 {
        let days = (today - Self::due_day_of(due_at)).num_days();
        u32::try_from(days).unwrap_or(if days < 0 { 0 } else { u32::MAX })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn at(d: NaiveDate) -> NaiveDateTime {
        Timezone::UTC.start_of(d).naive_utc()
    }

    /// Rules: R-218
    #[test]
    fn issued_later_it_stays_due_its_net_terms_after_its_issue() {
        let terms = PaymentTerms::following(day(12, 1), 30).issued_on(day(12, 10));
        assert_eq!(terms.due_on(), NaiveDate::from_ymd_opt(2027, 1, 9).unwrap());
        assert_eq!(terms.net_terms(), 30);
    }

    /// Rules: R-218
    #[test]
    fn an_overridden_due_date_is_kept_and_its_terms_counted_to_it() {
        let terms = PaymentTerms::following(day(10, 1), 30)
            .overridden_to(day(10, 1), day(10, 11), day(12, 1), at(day(10, 1)))
            .unwrap();
        assert_eq!(terms.net_terms(), 61);

        let issued = terms.issued_on(day(10, 11));
        assert_eq!(issued.due_on(), day(12, 1));
        assert_eq!(issued.net_terms(), 51);

        let past_it = terms.issued_on(day(12, 5));
        assert_eq!(past_it.due_on(), day(12, 5));
        assert_eq!(past_it.net_terms(), 0);
    }

    /// Rules: R-218
    #[test]
    fn a_due_date_before_the_issue_day_is_refused() {
        let refused = PaymentTerms::following(day(10, 1), 30).overridden_to(
            day(10, 1),
            day(10, 1),
            day(9, 30),
            at(day(10, 1)),
        );
        assert!(refused.is_err());
    }

    /// Rules: R-218
    #[test]
    fn a_row_without_a_due_date_is_due_its_terms_after_its_invoice_date() {
        let terms = PaymentTerms::from_columns(day(10, 1), 30, None, None);
        assert_eq!(terms.due_on(), day(10, 31));
        assert_eq!(PaymentTerms::following(day(10, 1), -5).due_on(), day(10, 1));
    }

    /// An override keeps the terms it was created with, and they come back once it is cleared.
    /// A draft row stores its inherited terms, read back as the terms counted to its due date.
    /// Rules: R-218
    #[test]
    fn a_cleared_override_states_its_inherited_terms_again() {
        let overridden = PaymentTerms::following(day(10, 1), 30)
            .overridden_to(day(10, 1), day(10, 1), day(12, 1), at(day(10, 1)))
            .unwrap();
        assert_eq!(overridden.net_terms(), 61);
        assert_eq!(overridden.stored_net_terms(true), 30);
        assert_eq!(overridden.stored_net_terms(false), 61);

        let read_back = PaymentTerms::from_columns(
            day(10, 1),
            overridden.stored_net_terms(true),
            Some(overridden.due_at()),
            overridden.overridden_at(),
        );
        assert_eq!(read_back, overridden);

        let cleared = read_back
            .issued_on(day(10, 5))
            .back_to_inherited(day(10, 5));
        assert_eq!(cleared.net_terms(), 30);
        assert_eq!(cleared.due_on(), day(11, 4));
        assert_eq!(cleared.overridden_at(), None);
    }
}
