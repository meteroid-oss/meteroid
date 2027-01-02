//! A subscription's credit ends with it. The terminal transition sets `ends_at` on its grants; the
//! expiry sweep then settles its usage up to that instant from them and lapses the rest. A missed
//! hook (an older release, a new terminal path) is healed by the sweep.
use crate::Store;
use crate::hooks::CreditControlHooks;
use crate::repositories::credit::customer_credit::{
    balance_changed_tx, lock_customer_tx, lock_grants_tx, normalized_currency,
};
use crate::services::credit::metrics;
use crate::services::credit::scope::credit_ended_at;
use crate::store::PgConn;
use chrono::{DateTime, Utc};
use common_domain::ids::{BaseId, CreditGrantId, SubscriptionId, TenantId, WalletId};
use diesel_models::customer_credit::{CustomerCreditAccountRow, CustomerCreditGrantRow};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use scoped_futures::ScopedFutureExt;

/// Sets `ends_at` on every grant of `subscription_id` that had not expired by `ended_at`, under
/// the customer and grant locks. Idempotent; returns the wallets whose credit ended.
pub(crate) async fn end_subscription_credit_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    ended_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StoreResult<Vec<WalletId>> {
    let customer_id = SubscriptionRow::get_customer_id(conn, &tenant_id, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let mut denominations: Vec<String> =
        CustomerCreditGrantRow::unended_denominations_of_subscription(
            conn,
            tenant_id,
            subscription_id,
        )
        .await?
        .iter()
        .map(|currency| normalized_currency(currency))
        .collect();
    denominations.sort();
    denominations.dedup();
    let lock = lock_customer_tx(conn, tenant_id, customer_id).await?;
    for denomination in &denominations {
        lock_grants_tx(conn, &lock, denomination).await?;
    }
    // An abandoned subscription's period may start later: its credit ends when it was abandoned.
    let ended_at = ended_at.min(now);
    let ended =
        CustomerCreditGrantRow::end_for_subscription(conn, tenant_id, subscription_id, ended_at)
            .await?;
    if !ended.is_empty() {
        // Ending credit moves no value but changes what it can pay: a movement for readers.
        CustomerCreditAccountRow::bump_ledger_version(conn, &lock).await?;
    }
    let mut wallets: Vec<WalletId> = ended.iter().map(|grant| grant.account_id).collect();
    wallets.sort_by_key(|wallet| wallet.as_uuid());
    wallets.dedup();
    balance_changed_tx(conn, controls, tenant_id, &wallets, now).await?;
    Ok(wallets)
}

/// Ends `ids` at `ended_at` (never later than `now`), ahead of their expiry, under the customer and
/// grant locks: what is left lapses through the expiry sweep, what they paid stays paid (R-185).
/// Idempotent; returns the wallets whose credit ended.
pub(crate) async fn end_credit_grants_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    tenant_id: TenantId,
    ids: &[CreditGrantId],
    ended_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> StoreResult<Vec<WalletId>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut customers: Vec<_> = CustomerCreditGrantRow::list_by_ids_scoped(conn, tenant_id, ids)
        .await?
        .into_iter()
        .map(|row| row.grant.customer_id)
        .collect();
    customers.sort_by_key(|customer| customer.as_uuid());
    customers.dedup();
    let ended_at = ended_at.min(now);
    let mut wallets: Vec<WalletId> = Vec::new();
    for customer_id in customers {
        let lock = lock_customer_tx(conn, tenant_id, customer_id).await?;
        let locked: Vec<CreditGrantId> = CustomerCreditGrantRow::lock_by_ids(conn, &lock, ids)
            .await?
            .into_iter()
            .map(|grant| grant.id)
            .collect();
        let ended = CustomerCreditGrantRow::end_by_ids(conn, tenant_id, &locked, ended_at).await?;
        if !ended.is_empty() {
            CustomerCreditAccountRow::bump_ledger_version(conn, &lock).await?;
        }
        wallets.extend(ended.iter().map(|grant| grant.account_id));
    }
    wallets.sort_by_key(|wallet| wallet.as_uuid());
    wallets.dedup();
    balance_changed_tx(conn, controls, tenant_id, &wallets, now).await?;
    Ok(wallets)
}

/// Ends the credit of terminal subscriptions whose transition did not, `page` at a time; returns
/// how many subscriptions it repaired. Each runs in its own transaction; one failing is logged.
pub(crate) async fn end_credit_of_ended_subscriptions(
    store: &Store,
    page: i64,
) -> StoreResult<usize> {
    end_credit_of_ended_subscriptions_of(store, page, None).await
}

/// `customer`: only that customer's (its billing controller's run).
pub(crate) async fn end_credit_of_ended_subscriptions_of(
    store: &Store,
    page: i64,
    customer: Option<common_domain::ids::CustomerId>,
) -> StoreResult<usize> {
    let page = page.max(1);
    let mut repaired = 0_usize;
    let mut after = None;
    loop {
        let mut conn = store.get_conn().await?;
        let unended = CustomerCreditGrantRow::list_unended_of_ended_subscriptions(
            &mut conn, after, page, customer,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        drop(conn);
        let full_page = i64::try_from(unended.len()).is_ok_and(|len| len == page);
        after = unended
            .last()
            .map(|row| (row.tenant_id, row.subscription_id));
        for row in unended {
            let outcome = store
                .transaction(|conn| {
                    async move {
                        SubscriptionRow::lock_customer_of(conn, row.subscription_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                        let subscription = SubscriptionRow::get_subscription_by_id(
                            conn,
                            &row.tenant_id,
                            row.subscription_id,
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                        let Some(ended_at) = credit_ended_at(
                            &subscription.subscription,
                            &subscription.timezone_history()?,
                        ) else {
                            return Ok(Vec::new());
                        };
                        end_subscription_credit_tx(
                            conn,
                            &*store.hooks.credit,
                            row.tenant_id,
                            row.subscription_id,
                            ended_at,
                            common_clock::now(),
                        )
                        .await
                    }
                    .scope_boxed()
                })
                .await;
            match outcome {
                Ok(wallets) if !wallets.is_empty() => {
                    log::warn!(
                        "credit of ended subscription {} was not ended with it; repaired",
                        row.subscription_id
                    );
                    repaired += 1;
                }
                Ok(_) => {}
                Err(error) => log::error!(
                    "credit of ended subscription {} was not ended: {error:?}",
                    row.subscription_id
                ),
            }
        }
        if !full_page {
            break;
        }
    }
    metrics::subscription_end_repaired(repaired);
    Ok(repaired)
}
