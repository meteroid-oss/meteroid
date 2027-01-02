//! Every time derived from one of a customer's days, recomputed when its zones change
//! (ADR-0029, changing a timezone, point 3). Each stored instant's day is read with the history
//! it was written under, and its new instant is that day's same time in the new history. An
//! instant that starts no day (an operator's exact expiry, a promotion's term in hours) stays.

use chrono::{DateTime, NaiveDateTime, Utc};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::customer_credit::CustomerCreditGrantRow;
use diesel_models::entitlements::EntitlementRow;
use diesel_models::lock::CustomerLock;
use diesel_models::offers::OfferApplicationItemRow;
use diesel_models::payment_reminders::InvoicePaymentReminderRow;
use diesel_models::query::customer_credit::GrantTimes;
use diesel_models::query::invoices::DraftFinalization;
use diesel_models::query::subscription_facts::SubscriptionActivation;
use diesel_models::quotes::QuoteRow;
use diesel_models::slot_transactions::SlotTransactionRow;
use diesel_models::subscription_changes::SubscriptionChangeRow;
use diesel_models::subscription_facts::{SubscriptionEndingRow, SubscriptionStartSettledRow};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;

/// The customer's zones changing from `before` to `after`: what lies ahead of `from` moves.
struct ZoneChange<'a> {
    before: &'a TimezoneHistory,
    after: &'a TimezoneHistory,
    from: DateTime<Utc>,
}

impl ZoneChange<'_> {
    /// The new instant of `at` when it starts one of the customer's days.
    fn day_start(&self, at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if at < self.from {
            return None;
        }
        self.before.moved_day_start(self.after, at)
    }

    /// The new instant of `at`, set by the customer's clock on one of its days.
    fn wall_clock(&self, at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if at < self.from {
            return None;
        }
        self.before.moved_wall_clock(self.after, at)
    }

    fn day_start_utc(&self, at: NaiveDateTime) -> Option<NaiveDateTime> {
        self.day_start(at.and_utc()).map(|moved| moved.naive_utc())
    }

    fn wall_clock_utc(&self, at: NaiveDateTime) -> Option<NaiveDateTime> {
        self.wall_clock(at.and_utc()).map(|moved| moved.naive_utc())
    }
}

/// Moves the customer's stored times from `before` to `after`, both its full histories, then
/// hands what caches them to the workers: its subscriptions step again, its controller runs.
pub(crate) async fn recompute_tx(
    conn: &mut PgConn,
    hooks: &[std::sync::Arc<dyn crate::hooks::TimezoneHooks>],
    lock: &CustomerLock,
    before: &TimezoneHistory,
    after: &TimezoneHistory,
    now: DateTime<Utc>,
) -> StoreResult<()> {
    let Some(differs_from) = before.first_difference(after) else {
        return Ok(());
    };
    let change = ZoneChange {
        before,
        after,
        // What happened already stays: only times still ahead move.
        from: differs_from.max(now),
    };
    move_endings(conn, lock, &change).await?;
    move_pending_changes(conn, lock, &change).await?;
    move_settled_starts(conn, lock, &change).await?;
    move_activations(conn, lock, &change).await?;
    move_seat_changes(conn, lock, &change).await?;
    move_credit_grants(conn, lock, &change).await?;
    move_entitlement_windows(conn, lock, &change).await?;
    move_offer_item_ends(conn, lock, &change).await?;
    move_reminder_slots(conn, lock, &change).await?;
    move_draft_finalizations(conn, lock, &change).await?;
    move_draft_quote_expiries(conn, lock, &change).await?;
    for hook in hooks {
        hook.timezone_changed_tx(conn, lock, before, after, change.from)
            .await?;
    }
    db(SubscriptionRow::wake_customer_now(conn, lock.customer_id(), now).await)?;
    db(diesel_models::query::credit_inputs::bump_customer(conn, lock).await)
}

/// A draft's expiry day moves with the customer's calendar. Sent quotes are not moved: a change
/// that would move one is refused (`timezone_change::SentQuotes`).
async fn move_draft_quote_expiries(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    let open =
        db(QuoteRow::open_expiries_from(conn, lock.tenant_id(), lock.customer_id(), from).await)?;
    for quote in open {
        if quote.status != diesel_models::enums::QuoteStatusEnum::Draft {
            continue;
        }
        if let Some(at) = change.day_start_utc(quote.expires_at) {
            db(QuoteRow::move_draft_expiry(conn, lock, quote.id, at).await)?;
        }
    }
    Ok(())
}

async fn move_endings(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    for ending in db(SubscriptionEndingRow::of_customer_from(conn, lock.customer_id(), from).await)?
    {
        if let Some(at) = change.day_start_utc(ending.at) {
            db(
                SubscriptionEndingRow::move_to(conn, ending.subscription_id, &ending.kind, at)
                    .await,
            )?;
        }
    }
    Ok(())
}

async fn move_pending_changes(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    let pending =
        db(SubscriptionChangeRow::pending_of_customer_from(conn, lock.customer_id(), from).await)?;
    for scheduled in pending {
        if let Some(at) = change.day_start_utc(scheduled.effective_at) {
            db(SubscriptionChangeRow::move_to(conn, &scheduled.id, at).await)?;
        }
    }
    Ok(())
}

async fn move_settled_starts(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    let starts =
        db(SubscriptionStartSettledRow::of_customer_from(conn, lock.customer_id(), from).await)?;
    for start in starts {
        if let Some(at) = change.day_start_utc(start.at) {
            db(SubscriptionStartSettledRow::move_to(conn, start.subscription_id, at).await)?;
        }
    }
    Ok(())
}

async fn move_activations(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    let activations =
        db(SubscriptionActivation::of_customer_from(conn, lock.customer_id(), from).await)?;
    for activation in activations {
        if let Some(at) = change.day_start_utc(activation.activated_at) {
            db(SubscriptionActivation::move_to(conn, activation.subscription_id, at).await)?;
        }
    }
    Ok(())
}

/// A seat seed's transaction is dated at its effect, and moves with it.
async fn move_seat_changes(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    for seats in db(SlotTransactionRow::of_customer_from(conn, lock.customer_id(), from).await)? {
        let Some(effective_at) = change.day_start_utc(seats.effective_at) else {
            continue;
        };
        let transaction_at = if seats.transaction_at == seats.effective_at {
            effective_at
        } else {
            seats.transaction_at
        };
        db(SlotTransactionRow::move_to(conn, seats.id, effective_at, transaction_at).await)?;
    }
    Ok(())
}

async fn move_credit_grants(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let grants = db(CustomerCreditGrantRow::with_times_of_customer_from(
        conn,
        lock.customer_id(),
        change.from,
    )
    .await)?;
    for grant in grants {
        let held = GrantTimes::of(&grant);
        let moved_or_held = |at: DateTime<Utc>| change.day_start(at).unwrap_or(at);
        let moved = GrantTimes {
            effective_at: moved_or_held(held.effective_at),
            expires_at: held.expires_at.map(moved_or_held),
            ends_at: held.ends_at.map(moved_or_held),
            pays_usage_from: held.pays_usage_from.map(moved_or_held),
        };
        if moved != held {
            db(CustomerCreditGrantRow::move_times(conn, grant.id, moved).await)?;
        }
    }
    Ok(())
}

async fn move_entitlement_windows(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let windowed =
        db(EntitlementRow::windowed_of_customer_from(conn, lock.customer_id(), change.from).await)?;
    for entitlement in windowed {
        let moved_or_held = |at: DateTime<Utc>| change.day_start(at).unwrap_or(at);
        let valid_from = entitlement.valid_from.map(moved_or_held);
        let valid_until = entitlement.valid_until.map(moved_or_held);
        if valid_from != entitlement.valid_from || valid_until != entitlement.valid_until {
            db(EntitlementRow::move_window(conn, entitlement.id, valid_from, valid_until).await)?;
        }
    }
    Ok(())
}

async fn move_offer_item_ends(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    let ending =
        db(OfferApplicationItemRow::ending_of_customer_from(conn, lock.customer_id(), from).await)?;
    for item in ending {
        let Some(ends_at) = item.ends_at.and_then(|at| change.day_start_utc(at)) else {
            continue;
        };
        db(OfferApplicationItemRow::move_end(conn, &item.kind, item.target_id, ends_at).await)?;
    }
    Ok(())
}

/// A reminder's next send and the end of its pause are send slots: the send hour of a day.
async fn move_reminder_slots(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    let scheduled =
        db(
            InvoicePaymentReminderRow::scheduled_of_customer_from(conn, lock.customer_id(), from)
                .await,
        )?;
    for reminder in scheduled {
        let moved_or_held = |at: NaiveDateTime| change.wall_clock_utc(at).unwrap_or(at);
        let next_reminder_at = reminder.next_reminder_at.map(moved_or_held);
        let paused_until = reminder.paused_until.map(moved_or_held);
        if next_reminder_at != reminder.next_reminder_at || paused_until != reminder.paused_until {
            db(InvoicePaymentReminderRow::move_slots(
                conn,
                reminder.invoice_id,
                next_reminder_at,
                paused_until,
            )
            .await)?;
        }
    }
    Ok(())
}

/// A draft finalizes its grace after its invoice day starts: the same clock time, moved.
async fn move_draft_finalizations(
    conn: &mut PgConn,
    lock: &CustomerLock,
    change: &ZoneChange<'_>,
) -> StoreResult<()> {
    let from = change.from.naive_utc();
    for draft in db(DraftFinalization::of_customer_from(conn, lock.customer_id(), from).await)? {
        if let Some(at) = change.wall_clock_utc(draft.finalize_after) {
            db(DraftFinalization::move_to(conn, draft.invoice_id, at).await)?;
        }
    }
    Ok(())
}

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::<Report<StoreError>>::into)
}
