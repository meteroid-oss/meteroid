//! Reads of Home's "needs attention": receivables at risk, blocked drafts, failing webhook
//! endpoints, quotes awaiting signature, trials ending and scheduled cancellations.

use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};

use chrono::NaiveDateTime;
use common_domain::ids::{TenantId, WebhookEndpointId};
use diesel::{QueryableByName, sql_types};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;
use rust_decimal::Decimal;

const LIVE_SQL: &str = "('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'TRIAL_EXPIRED', 'ACTIVE')";

/// Per currency: the invoices in payment recovery, the overdue ones by age, and their union.
#[derive(QueryableByName, Debug, Clone)]
pub struct ReceivablesAtRiskRow {
    #[diesel(sql_type = sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = sql_types::BigInt)]
    pub recovery_invoices: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub recovery_amount: i64,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamp>)]
    pub next_retry_at: Option<NaiveDateTime>,
    #[diesel(sql_type = sql_types::BigInt)]
    pub overdue_1_invoices: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub overdue_1_amount: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub overdue_2_invoices: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub overdue_2_amount: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub overdue_3_invoices: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub overdue_3_amount: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub at_stake: i64,
}

/// In recovery: a payment failed and a retry is scheduled. Overdue: as the invoice list's
/// `overdue` filter, due before today; aged by whole days of `now - due_at`, the first bucket
/// up to `second_bucket_from_days` excluded, the second up to `third_bucket_from_days` excluded.
pub async fn receivables_at_risk(
    conn: &mut PgConn,
    tenant_id: TenantId,
    now: NaiveDateTime,
    second_bucket_from_days: i32,
    third_bucket_from_days: i32,
) -> DbResult<Vec<ReceivablesAtRiskRow>> {
    diesel::sql_query(
        r#"
        WITH at_risk AS (
            SELECT i.currency,
                   i.amount_due,
                   i.next_payment_attempt_at,
                   i.next_payment_attempt_at IS NOT NULL AS in_recovery,
                   CASE
                       WHEN i.due_at >= date_trunc('day', $2) OR i.due_at IS NULL THEN NULL
                       WHEN $2 - i.due_at < make_interval(days => $3) THEN 1
                       WHEN $2 - i.due_at < make_interval(days => $4) THEN 2
                       ELSE 3
                   END AS age_bucket
            FROM invoice i
            WHERE i.tenant_id = $1
              AND i.status = 'FINALIZED'
              AND i.payment_status IN ('UNPAID', 'PARTIALLY_PAID', 'ERRORED')
              AND i.amount_due > 0
              AND i.voided_at IS NULL
              AND i.marked_as_uncollectible_at IS NULL
              AND i.consolidated_into_invoice_id IS NULL
              AND (i.next_payment_attempt_at IS NOT NULL OR i.due_at < date_trunc('day', $2))
        )
        SELECT currency,
               COUNT(*) FILTER (WHERE in_recovery)::bigint                        AS recovery_invoices,
               COALESCE(SUM(amount_due) FILTER (WHERE in_recovery), 0)::bigint    AS recovery_amount,
               MIN(next_payment_attempt_at) FILTER (WHERE next_payment_attempt_at > $2)
                                                                                  AS next_retry_at,
               COUNT(*) FILTER (WHERE age_bucket = 1)::bigint                     AS overdue_1_invoices,
               COALESCE(SUM(amount_due) FILTER (WHERE age_bucket = 1), 0)::bigint AS overdue_1_amount,
               COUNT(*) FILTER (WHERE age_bucket = 2)::bigint                     AS overdue_2_invoices,
               COALESCE(SUM(amount_due) FILTER (WHERE age_bucket = 2), 0)::bigint AS overdue_2_amount,
               COUNT(*) FILTER (WHERE age_bucket = 3)::bigint                     AS overdue_3_invoices,
               COALESCE(SUM(amount_due) FILTER (WHERE age_bucket = 3), 0)::bigint AS overdue_3_amount,
               COALESCE(SUM(amount_due), 0)::bigint                               AS at_stake
        FROM at_risk
        GROUP BY currency
        ORDER BY currency
        "#,
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Timestamp, _>(now)
    .bind::<sql_types::Integer, _>(second_bucket_from_days)
    .bind::<sql_types::Integer, _>(third_bucket_from_days)
    .get_results(conn)
    .await
    .attach("Error while reading the receivables at risk")
    .into_db_result()
}

#[derive(QueryableByName, Debug, Clone)]
pub struct BlockedDraftsRow {
    #[diesel(sql_type = sql_types::Text)]
    pub reason: String,
    #[diesel(sql_type = sql_types::BigInt)]
    pub invoices: i64,
}

/// The drafts that could not be issued, by reason, most frequent first.
pub async fn blocked_drafts_by_reason(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Vec<BlockedDraftsRow>> {
    diesel::sql_query(
        r#"
        SELECT f.reason, COUNT(*)::bigint AS invoices
        FROM invoice_finalize_failure f
        JOIN invoice i ON i.id = f.invoice_id AND i.tenant_id = $1
        WHERE f.tenant_id = $1
          AND i.status = 'DRAFT'
          AND i.consolidated_into_invoice_id IS NULL
        GROUP BY f.reason
        ORDER BY invoices DESC, f.reason
        "#,
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .get_results(conn)
    .await
    .attach("Error while reading the blocked drafts")
    .into_db_result()
}

/// The failing endpoint failing the longest, with the count of all failing ones.
#[derive(QueryableByName, Debug, Clone)]
pub struct FailingWebhooksRow {
    #[diesel(sql_type = sql_types::BigInt)]
    pub endpoints: i64,
    #[diesel(sql_type = sql_types::Uuid)]
    pub id: WebhookEndpointId,
    #[diesel(sql_type = sql_types::Text)]
    pub url: String,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamp>)]
    pub failing_since: Option<NaiveDateTime>,
}

/// Failing: enabled with a failure not yet followed by a success, or disabled by its failures
/// (not by an operator). A failure stamps `failing_since` even when it pauses the endpoint.
pub async fn failing_webhooks(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Option<FailingWebhooksRow>> {
    use diesel::OptionalExtension;

    diesel::sql_query(
        r#"
        SELECT COUNT(*) OVER ()                         AS endpoints,
               e.id,
               e.url,
               COALESCE(e.failing_since, e.disabled_at) AS failing_since
        FROM webhook_out_endpoint e
        WHERE e.tenant_id = $1
          AND e.archived_at IS NULL
          AND ((NOT e.disabled AND e.failing_since IS NOT NULL)
            OR (e.disabled AND e.disabled_reason IN ('AUTO_FAILURES', 'GONE')))
        ORDER BY COALESCE(e.failing_since, e.disabled_at) ASC NULLS LAST, e.id
        LIMIT 1
        "#,
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .get_result::<FailingWebhooksRow>(conn)
    .await
    .optional()
    .attach("Error while reading the failing webhook endpoints")
    .into_db_result()
}

#[derive(QueryableByName, Debug, Clone)]
pub struct QuotesAwaitingSignatureRow {
    #[diesel(sql_type = sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = sql_types::BigInt)]
    pub quotes: i64,
    /// Sum of the quotes' annual contract value, in the currency's major units; quotes without
    /// a stored value add nothing.
    #[diesel(sql_type = sql_types::Nullable<sql_types::Numeric>)]
    pub annual: Option<Decimal>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamp>)]
    pub oldest_sent_at: Option<NaiveDateTime>,
}

/// Sent quotes not yet accepted, declined or past their expiry, per currency.
pub async fn quotes_awaiting_signature(
    conn: &mut PgConn,
    tenant_id: TenantId,
    now: NaiveDateTime,
) -> DbResult<Vec<QuotesAwaitingSignatureRow>> {
    diesel::sql_query(
        r#"
        SELECT q.currency::text                                                     AS currency,
               COUNT(*)::bigint                                                     AS quotes,
               SUM((v.value ->> 'annual')::numeric)                                 AS annual,
               MIN(COALESCE(q.last_sent_at, q.published_at)) AT TIME ZONE 'UTC'     AS oldest_sent_at
        FROM quote q
        LEFT JOIN quote_contract_value v ON v.quote_id = q.id AND v.tenant_id = $1
        WHERE q.tenant_id = $1
          AND q.status = 'PENDING'
          AND (q.expires_at IS NULL OR q.expires_at >= ($2 AT TIME ZONE 'UTC'))
        GROUP BY q.currency
        ORDER BY q.currency
        "#,
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Timestamp, _>(now)
    .get_results(conn)
    .await
    .attach("Error while reading the quotes awaiting signature")
    .into_db_result()
}

#[derive(QueryableByName, Debug, Clone)]
pub struct SubscriptionsAheadRow {
    #[diesel(sql_type = sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = sql_types::BigInt)]
    pub trials_ending: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub trials_without_payment_method: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub cancelling: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub cancelling_mrr: i64,
}

/// Per currency: running trials ending within `within_days` of their customer's today at `now`
/// (as the subscription states count them), those resolving no payment method (as the subscription list's trial
/// does), and live subscriptions with a cancellation after `now`, with their MRR.
pub async fn subscriptions_ahead(
    conn: &mut PgConn,
    tenant_id: TenantId,
    now: NaiveDateTime,
    within_days: i32,
) -> DbResult<Vec<SubscriptionsAheadRow>> {
    diesel::sql_query(format!(
        r#"
        WITH ending_trial AS (
            SELECT s.id, s.customer_id, s.payment_methods_config, d.today
            FROM subscription s
            JOIN subscription_trial t ON t.subscription_id = s.id AND t.tenant_id = $1
            JOIN customer c ON c.id = s.customer_id AND c.tenant_id = $1
            CROSS JOIN LATERAL (
                SELECT billing_day(customer_zone_at(c.timezone, c.timezone_history, $2), $2) AS today
            ) d
            WHERE s.tenant_id = $1
              AND s.status = 'TRIAL_ACTIVE'
              AND t.until_date BETWEEN d.today AND d.today + $3
        ),
        trial_context AS (
            SELECT et.id,
                   et.customer_id,
                   et.today,
                   COALESCE(et.payment_methods_config ->> 'type', 'online')                AS kind,
                   et.payment_methods_config ->> 'account_id'                             AS account_id,
                   COALESCE((et.payment_methods_config -> 'config' -> 'card' ->> 'enabled')::boolean,
                            true)                                                          AS card_enabled,
                   COALESCE((et.payment_methods_config -> 'config' -> 'direct_debit' ->> 'enabled')::boolean,
                            true)                                                          AS direct_debit_enabled,
                   ie.bank_account_id,
                   card.id                                                                 AS card_connector_id,
                   dd.id                                                                   AS direct_debit_connector_id
            FROM ending_trial et
            JOIN customer c ON c.id = et.customer_id AND c.tenant_id = $1
            JOIN invoicing_entity ie ON ie.id = c.invoicing_entity_id
            LEFT JOIN connector card
                   ON card.id = ie.card_provider_id AND card.tenant_id = $1 AND card.status = 'ACTIVE'
            LEFT JOIN connector dd
                   ON dd.id = ie.direct_debit_provider_id AND dd.tenant_id = $1 AND dd.status = 'ACTIVE'
        ),
        with_method AS (
            SELECT tc.id AS subscription_id
            FROM trial_context tc
            JOIN customer_payment_method m
              ON m.customer_id = tc.customer_id AND m.tenant_id = $1 AND m.archived_at IS NULL
            JOIN customer_connection cc ON cc.id = m.connection_id
            WHERE tc.kind = 'online'
              AND ((m.payment_method_type = 'CARD'
                    AND tc.card_enabled
                    AND cc.connector_id = tc.card_connector_id
                    AND (m.card_exp_year IS NULL OR m.card_exp_month IS NULL
                         OR (m.card_exp_year, m.card_exp_month)
                            >= (EXTRACT(YEAR FROM tc.today)::int, EXTRACT(MONTH FROM tc.today)::int)))
                OR (m.payment_method_type IN ('DIRECT_DEBIT_SEPA', 'DIRECT_DEBIT_ACH', 'DIRECT_DEBIT_BACS')
                    AND tc.direct_debit_enabled
                    AND cc.connector_id = tc.direct_debit_connector_id))
            UNION
            SELECT tc.id
            FROM trial_context tc
            WHERE tc.kind = 'bank_transfer'
              AND (tc.account_id IS NOT NULL OR tc.bank_account_id IS NOT NULL)
        ),
        cancelling AS (
            SELECT e.subscription_id
            FROM subscription_ending e
            JOIN subscription s ON s.id = e.subscription_id AND s.tenant_id = $1
            WHERE e.tenant_id = $1
              AND e.kind = 'CANCEL'
              AND e.at > $2
              AND s.status IN {LIVE_SQL}
        ),
        candidate AS (
            SELECT id FROM ending_trial
            UNION
            SELECT subscription_id FROM cancelling
        )
        SELECT s.currency::text                                                        AS currency,
               COUNT(et.id)::bigint                                                    AS trials_ending,
               COUNT(et.id) FILTER (WHERE wm.subscription_id IS NULL)::bigint          AS trials_without_payment_method,
               COUNT(ce.subscription_id)::bigint                                       AS cancelling,
               COALESCE(SUM(s.mrr_cents) FILTER (WHERE ce.subscription_id IS NOT NULL), 0)::bigint
                                                                                       AS cancelling_mrr
        FROM candidate cd
        JOIN subscription s ON s.id = cd.id AND s.tenant_id = $1
        LEFT JOIN ending_trial et ON et.id = cd.id
        LEFT JOIN with_method wm ON wm.subscription_id = cd.id
        LEFT JOIN cancelling ce ON ce.subscription_id = cd.id
        GROUP BY s.currency
        ORDER BY s.currency
        "#
    ))
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Timestamp, _>(now)
    .bind::<sql_types::Integer, _>(within_days)
    .get_results(conn)
    .await
    .attach("Error while reading the trials ending and the cancellations ahead")
    .into_db_result()
}
