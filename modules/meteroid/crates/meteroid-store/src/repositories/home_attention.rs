use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::ids::TenantId;
use common_utils::decimals::ToSubunit;
use diesel_models::query::home_attention::{
    self as q, BlockedDraftsRow, FailingWebhooksRow, QuotesAwaitingSignatureRow,
    ReceivablesAtRiskRow, SubscriptionsAheadRow,
};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::errors::StoreError;
use meteroid_domain::fx::FxTable;
use meteroid_domain::home_attention::{
    AttentionRow, BlockedDrafts, Cancelling, FailedPayments, FailingEndpoint, FailingWebhooks,
    HomeAttention, OVERDUE_AGE_BUCKETS, Overdue, QuotesAwaitingSignature,
    TRIALS_ENDING_WITHIN_DAYS, TrialsEnding,
};
use meteroid_domain::home_rows::HomeRows;
use meteroid_domain::invoice_finalize_failures::InvoiceFinalizeFailureReason;

use crate::Store;
use crate::services::fx::reporting_fx;

#[async_trait::async_trait]
pub trait HomeAttentionInterface {
    /// The `rows` but the rejected usage events, which metering holds; the others are not read.
    async fn home_attention(
        &self,
        tenant_id: TenantId,
        now: DateTime<Utc>,
        rows: &HomeRows<AttentionRow>,
    ) -> StoreResult<HomeAttention>;
}

#[async_trait::async_trait]
impl HomeAttentionInterface for Store {
    async fn home_attention(
        &self,
        tenant_id: TenantId,
        now: DateTime<Utc>,
        rows: &HomeRows<AttentionRow>,
    ) -> StoreResult<HomeAttention> {
        let at = now.naive_utc();
        let today = now.date_naive();
        let reads_receivables = rows.any(&[
            AttentionRow::AtStake,
            AttentionRow::FailedPayments,
            AttentionRow::Overdue,
        ]);
        let reads_quotes = rows.contains(AttentionRow::QuotesAwaitingSignature);
        let reads_subscriptions = rows.any(&[AttentionRow::TrialsEnding, AttentionRow::Cancelling]);
        let (fx, receivables, blocked, webhooks, quotes, subscriptions) = tokio::try_join!(
            read_if(
                reads_receivables || reads_quotes || reads_subscriptions,
                reporting_fx(self, tenant_id, today)
            ),
            read_if(reads_receivables, receivables_at_risk(self, tenant_id, at)),
            read_if(
                rows.contains(AttentionRow::BlockedDrafts),
                blocked_drafts(self, tenant_id)
            ),
            read_if(
                rows.contains(AttentionRow::FailingWebhooks),
                failing_webhooks(self, tenant_id)
            ),
            read_if(reads_quotes, quotes_awaiting_signature(self, tenant_id, at)),
            read_if(
                reads_subscriptions,
                subscriptions_ahead(self, tenant_id, at, today)
            ),
        )?;

        let mut home = HomeAttention {
            blocked_drafts: blocked.map(fold_blocked_drafts),
            failing_webhooks: webhooks.map(fold_failing_webhooks),
            ..HomeAttention::default()
        };
        if let Some(fx) = &fx {
            if let Some(receivables) = &receivables {
                let (at_stake, failed_payments, overdue) = fold_receivables(receivables, fx);
                home.at_stake = rows.contains(AttentionRow::AtStake).then_some(at_stake);
                home.failed_payments = rows
                    .contains(AttentionRow::FailedPayments)
                    .then_some(failed_payments);
                home.overdue = rows.contains(AttentionRow::Overdue).then_some(overdue);
            }
            home.quotes_awaiting_signature = quotes.map(|quotes| fold_quotes(&quotes, fx));
            if let Some(subscriptions) = &subscriptions {
                let (trials_ending, cancelling) = fold_subscriptions(subscriptions, fx);
                home.trials_ending = rows
                    .contains(AttentionRow::TrialsEnding)
                    .then_some(trials_ending);
                home.cancelling = rows
                    .contains(AttentionRow::Cancelling)
                    .then_some(cancelling);
            }
        }
        Ok(home)
    }
}

async fn read_if<T>(
    read: bool,
    query: impl Future<Output = StoreResult<T>>,
) -> StoreResult<Option<T>> {
    if read {
        query.await.map(Some)
    } else {
        Ok(None)
    }
}

async fn receivables_at_risk(
    store: &Store,
    tenant_id: TenantId,
    now: NaiveDateTime,
) -> StoreResult<Vec<ReceivablesAtRiskRow>> {
    let mut conn = store.get_conn().await?;
    q::receivables_at_risk(
        &mut conn,
        tenant_id,
        now,
        days_param(OVERDUE_AGE_BUCKETS[1].min_days),
        days_param(OVERDUE_AGE_BUCKETS[2].min_days),
    )
    .await
    .map_err(Into::<Report<StoreError>>::into)
}

async fn blocked_drafts(store: &Store, tenant_id: TenantId) -> StoreResult<Vec<BlockedDraftsRow>> {
    let mut conn = store.get_conn().await?;
    q::blocked_drafts_by_reason(&mut conn, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

async fn failing_webhooks(
    store: &Store,
    tenant_id: TenantId,
) -> StoreResult<Option<FailingWebhooksRow>> {
    let mut conn = store.get_conn().await?;
    q::failing_webhooks(&mut conn, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

async fn quotes_awaiting_signature(
    store: &Store,
    tenant_id: TenantId,
    now: NaiveDateTime,
) -> StoreResult<Vec<QuotesAwaitingSignatureRow>> {
    let mut conn = store.get_conn().await?;
    q::quotes_awaiting_signature(&mut conn, tenant_id, now)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

async fn subscriptions_ahead(
    store: &Store,
    tenant_id: TenantId,
    now: NaiveDateTime,
    today: NaiveDate,
) -> StoreResult<Vec<SubscriptionsAheadRow>> {
    let mut conn = store.get_conn().await?;
    q::subscriptions_ahead(
        &mut conn,
        tenant_id,
        now,
        today,
        days_param(TRIALS_ENDING_WITHIN_DAYS),
    )
    .await
    .map_err(Into::<Report<StoreError>>::into)
}

fn days_param(days: u32) -> i32 {
    i32::try_from(days).unwrap_or(i32::MAX)
}

/// `amount` in the reporting currency; 0 (logged) for a currency without a rate.
fn reporting(fx: &FxTable, amount: i64, currency: &str, what: &str) -> i64 {
    fx.convert(amount, currency).unwrap_or_else(|| {
        log::warn!(
            "no FX rate from {currency} to {}: {what} left out of Home",
            fx.target()
        );
        0
    })
}

fn fold_receivables(rows: &[ReceivablesAtRiskRow], fx: &FxTable) -> (i64, FailedPayments, Overdue) {
    let mut at_stake = 0;
    let mut failed = FailedPayments::default();
    let mut overdue = Overdue::default();
    for row in rows {
        let currency = row.currency.as_str();
        at_stake += reporting(fx, row.at_stake, currency, "unpaid at stake");

        failed.invoices += row.recovery_invoices;
        failed.amount += reporting(fx, row.recovery_amount, currency, "payments in recovery");
        failed.next_retry_at = match (failed.next_retry_at, row.next_retry_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };

        let by_bucket = [
            (row.overdue_1_invoices, row.overdue_1_amount),
            (row.overdue_2_invoices, row.overdue_2_amount),
            (row.overdue_3_invoices, row.overdue_3_amount),
        ];
        for (bucket, (invoices, amount)) in overdue.buckets.iter_mut().zip(by_bucket) {
            let amount = reporting(fx, amount, currency, "overdue invoices");
            bucket.invoices += invoices;
            bucket.amount += amount;
            overdue.invoices += invoices;
            overdue.amount += amount;
        }
    }
    (at_stake, failed, overdue)
}

fn fold_blocked_drafts(rows: Vec<BlockedDraftsRow>) -> BlockedDrafts {
    let mut reasons: Vec<(InvoiceFinalizeFailureReason, i64)> = Vec::new();
    for row in rows {
        let reason = InvoiceFinalizeFailureReason::parse(&row.reason)
            .unwrap_or(InvoiceFinalizeFailureReason::Other);
        match reasons.iter_mut().find(|(r, _)| *r == reason) {
            Some((_, count)) => *count += row.invoices,
            None => reasons.push((reason, row.invoices)),
        }
    }
    reasons.sort_by(|(ra, a), (rb, b)| b.cmp(a).then(ra.cmp(rb)));
    BlockedDrafts {
        invoices: reasons.iter().map(|(_, count)| count).sum(),
        reasons,
    }
}

fn fold_failing_webhooks(row: Option<FailingWebhooksRow>) -> FailingWebhooks {
    match row {
        Some(row) => FailingWebhooks {
            endpoints: row.endpoints,
            oldest: Some(FailingEndpoint {
                id: row.id,
                url: row.url,
                failing_since: row.failing_since,
            }),
        },
        None => FailingWebhooks::default(),
    }
}

fn fold_quotes(rows: &[QuotesAwaitingSignatureRow], fx: &FxTable) -> QuotesAwaitingSignature {
    let mut quotes = QuotesAwaitingSignature::default();
    for row in rows {
        quotes.quotes += row.quotes;
        quotes.oldest_sent_at = match (quotes.oldest_sent_at, row.oldest_sent_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let Some(annual) = row.annual else {
            continue;
        };
        let minor = Currencies::resolve_currency_precision(&row.currency)
            .and_then(|precision| annual.to_subunit_opt(precision));
        match minor {
            Some(minor) => {
                quotes.arr += reporting(fx, minor, &row.currency, "quotes awaiting signature")
            }
            None => log::warn!(
                "annual value {annual} of {} quotes has no minor-unit amount: left out of Home",
                row.currency
            ),
        }
    }
    quotes
}

fn fold_subscriptions(rows: &[SubscriptionsAheadRow], fx: &FxTable) -> (TrialsEnding, Cancelling) {
    let mut trials = TrialsEnding {
        within_days: TRIALS_ENDING_WITHIN_DAYS,
        ..TrialsEnding::default()
    };
    let mut cancelling = Cancelling::default();
    for row in rows {
        trials.subscriptions += row.trials_ending;
        trials.without_payment_method += row.trials_without_payment_method;
        cancelling.subscriptions += row.cancelling;
        cancelling.mrr += reporting(fx, row.cancelling_mrr, &row.currency, "cancelling MRR");
    }
    (trials, cancelling)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn receivables(currency: &str) -> ReceivablesAtRiskRow {
        ReceivablesAtRiskRow {
            currency: currency.to_string(),
            recovery_invoices: 1,
            recovery_amount: 1_000,
            next_retry_at: None,
            overdue_1_invoices: 1,
            overdue_1_amount: 500,
            overdue_2_invoices: 0,
            overdue_2_amount: 0,
            overdue_3_invoices: 2,
            overdue_3_amount: 2_000,
            at_stake: 3_000,
        }
    }

    #[test]
    fn a_currency_without_a_rate_counts_its_invoices_but_not_its_amounts() {
        let fx = FxTable::identity("EUR");
        let (at_stake, failed, overdue) =
            fold_receivables(&[receivables("EUR"), receivables("JPY")], &fx);
        assert_eq!(at_stake, 3_000);
        assert_eq!((failed.invoices, failed.amount), (2, 1_000));
        assert_eq!((overdue.invoices, overdue.amount), (6, 2_500));
        let buckets: Vec<_> = overdue
            .buckets
            .iter()
            .map(|b| (b.bound.min_days, b.invoices, b.amount))
            .collect();
        assert_eq!(buckets, vec![(1, 2, 500), (31, 0, 0), (61, 4, 2_000)]);
    }

    #[test]
    fn blocked_reasons_read_most_frequent_first() {
        let row = |reason: &str, invoices| BlockedDraftsRow {
            reason: reason.to_string(),
            invoices,
        };
        let blocked = fold_blocked_drafts(vec![row("TAX", 1), row("USAGE", 3), row("CREDIT", 1)]);
        assert_eq!(blocked.invoices, 5);
        assert_eq!(
            blocked.reasons,
            vec![
                (InvoiceFinalizeFailureReason::Usage, 3),
                (InvoiceFinalizeFailureReason::Tax, 1),
                (InvoiceFinalizeFailureReason::Credit, 1),
            ]
        );
    }

    #[test]
    fn a_quote_s_annual_value_converts_to_minor_units() {
        let fx = FxTable::identity("EUR");
        let quotes = fold_quotes(
            &[QuotesAwaitingSignatureRow {
                currency: "EUR".to_string(),
                quotes: 2,
                annual: Some(dec!(1200.50)),
                oldest_sent_at: None,
            }],
            &fx,
        );
        assert_eq!((quotes.quotes, quotes.arr), (2, 120_050));
    }
}
