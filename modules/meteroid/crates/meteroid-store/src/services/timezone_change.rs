//! A customer's timezone change (ADR-0029, changing a timezone): written under the customer
//! lock, with every time derived from one of its days recomputed in the same transaction.

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use common_domain::ids::{CustomerId, TenantId};
use common_domain::timezone::Timezone;
use common_domain::timezone_history::{TimezoneHistory, TimezoneSwitch};
use diesel_models::PgConn;
use diesel_models::customers::CustomerRow;
use diesel_models::enums::QuoteStatusEnum;
use diesel_models::lock::CustomerLock;
use diesel_models::quotes::{QuoteExpiryRow, QuoteRow};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::customers::TimezoneChangeRequest;
use meteroid_domain::errors::StoreError;

/// Schedules `request` for the locked customer, or cancels its scheduled change when `None` or
/// when it asks for the zone in effect. Returns its zones from now on.
pub(crate) async fn change_timezone_tx(
    conn: &mut PgConn,
    hooks: &[std::sync::Arc<dyn crate::hooks::TimezoneHooks>],
    lock: &CustomerLock,
    request: Option<TimezoneChangeRequest>,
    now: DateTime<Utc>,
) -> StoreResult<TimezoneHistory> {
    let held = lock.timezone_history();
    let sent = SentQuotes::of(conn, lock.tenant_id(), lock.customer_id(), now).await?;
    // The zone in effect asked for again keeps it: the pending move, if any, is cancelled.
    let request =
        request.filter(|asked| asked.timezone != held.without_scheduled_switch(now).latest());
    let changed = match request {
        None => {
            let changed = held.without_scheduled_switch(now);
            if let Some(quote) = sent.first_moved(held, &changed) {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "Quote {} is out for signature until it expires on {}. The scheduled timezone \
                     change can be cancelled once the quote is signed, declined or expired.",
                    quote.quote_number,
                    held.day_of(quote.expires_at.and_utc()),
                ))));
            }
            changed
        }
        Some(request) => next_history(conn, lock, &sent, request, now).await?,
    };
    if &changed == held {
        return Ok(changed);
    }
    CustomerRow::store_timezone_history(conn, lock, &changed).await?;
    super::timezone_recompute::recompute_tx(conn, hooks, lock, held, &changed, now).await?;
    Ok(changed)
}

async fn next_history(
    conn: &mut PgConn,
    lock: &CustomerLock,
    sent: &SentQuotes,
    request: TimezoneChangeRequest,
    now: DateTime<Utc>,
) -> StoreResult<TimezoneHistory> {
    let held = lock.timezone_history();
    let earliest = EarliestChange::of(
        conn,
        lock.tenant_id(),
        lock.customer_id(),
        held,
        sent,
        request.timezone,
        now,
    )
    .await?;
    let effective_on = request.effective_on.unwrap_or(earliest.day());
    let changed = match earliest {
        EarliestChange::AtOnce { today } if effective_on <= today => {
            TimezoneHistory::from(request.timezone)
        }
        _ => held
            .schedule(
                now,
                TimezoneSwitch {
                    timezone: request.timezone,
                    effective_on,
                },
            )
            .map_err(|refused| Report::new(StoreError::InvalidArgument(refused.to_string())))?,
    };
    if let Some(quote) = sent.first_moved(held, &changed) {
        return Err(Report::new(StoreError::InvalidArgument(format!(
            "Quote {} is out for signature until it expires on {}. The new timezone can take \
             effect on {} at the earliest.",
            quote.quote_number,
            held.day_of(quote.expires_at.and_utc()),
            earliest.day(),
        ))));
    }
    Ok(changed)
}

/// The customer's sent quotes still open. Each keeps the expiry its signer was shown: a change
/// of zones that would read one in another offset waits until the quote closes, rather than
/// moving a sent document (ADR-0029, changing a timezone).
pub(crate) struct SentQuotes(Vec<QuoteExpiryRow>);

impl SentQuotes {
    pub(crate) async fn of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        now: DateTime<Utc>,
    ) -> StoreResult<Self> {
        let open = QuoteRow::open_expiries_from(conn, tenant_id, customer_id, now.naive_utc())
            .await?
            .into_iter()
            .filter(|quote| quote.status == QuoteStatusEnum::Pending)
            .collect();
        Ok(Self(open))
    }

    /// The first quote whose expiry `changed` reads in another offset than `held`.
    fn first_moved(
        &self,
        held: &TimezoneHistory,
        changed: &TimezoneHistory,
    ) -> Option<&QuoteExpiryRow> {
        self.0.iter().find(|quote| {
            let at = quote.expires_at.and_utc();
            held.local(at).offset() != changed.local(at).offset()
        })
    }

    /// The first day from `day` a switch to `to` reads every quote as `held` does: each quote
    /// it would move pushes it past that quote's expiry in `to`.
    fn first_keeping(
        &self,
        held: &TimezoneHistory,
        to: Timezone,
        mut day: NaiveDate,
        now: DateTime<Utc>,
    ) -> NaiveDate {
        loop {
            let switch = TimezoneSwitch {
                timezone: to,
                effective_on: day,
            };
            let Ok(changed) = held.schedule(now, switch) else {
                return day;
            };
            let Some(quote) = self.first_moved(held, &changed) else {
                return day;
            };
            let after = to.day_of(quote.expires_at.and_utc()) + TimeDelta::days(1);
            // A quote sent under a switch this one replaces moves whatever the day.
            if after <= day {
                return day;
            }
            day = after;
        }
    }
}

/// The first day a change of the customer's zone can take effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EarliestChange {
    /// Nothing has counted one of its days yet, so none moves: it takes the zone today.
    AtOnce { today: NaiveDate },
    /// Tomorrow in both its zone and the new one, so no day already begun anywhere moves, and
    /// past the expiry of every sent quote the switch would otherwise move.
    From(NaiveDate),
}

impl EarliestChange {
    pub(crate) async fn of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        held: &TimezoneHistory,
        sent: &SentQuotes,
        to: Timezone,
        now: DateTime<Utc>,
    ) -> StoreResult<Self> {
        if !CustomerRow::has_counted_days(conn, tenant_id, customer_id).await?
            && sent.first_moved(held, &TimezoneHistory::from(to)).is_none()
        {
            return Ok(Self::AtOnce {
                today: held.day_of(now),
            });
        }
        let tomorrow = held
            .without_scheduled_switch(now)
            .earliest_switch_day(now, to);
        Ok(Self::From(sent.first_keeping(held, to, tomorrow, now)))
    }

    pub(crate) fn day(self) -> NaiveDate {
        match self {
            Self::AtOnce { today } => today,
            Self::From(day) => day,
        }
    }
}
