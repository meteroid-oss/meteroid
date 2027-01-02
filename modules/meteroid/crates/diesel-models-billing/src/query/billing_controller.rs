use crate::billing_controller::BillingControllerRow;
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use chrono::{DateTime, Utc};
use common_domain::ids::{BaseId, CustomerId, SubscriptionId, TenantId};
use diesel::{OptionalExtension, QueryableByName, sql_types};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl BillingControllerRow {
    /// Leases up to `limit` customers whose wake is due or whose inputs changed, skipping those
    /// another replica leased: tenants paused or seeding a sandbox wait. Tenants take turns,
    /// oldest first within each, so one tenant's backlog never holds the others back.
    pub async fn claim_due(
        conn: &mut PgConn,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
        limit: i64,
    ) -> DbResult<Vec<BillingControllerRow>> {
        diesel::sql_query(
            "WITH due AS (
                 SELECT c.tenant_id, c.customer_id,
                        LEAST(c.next_wake_at, c.dirty_since) AS due_at,
                        row_number() OVER (
                            PARTITION BY c.tenant_id ORDER BY LEAST(c.next_wake_at, c.dirty_since)
                        ) AS turn
                 FROM billing_controller c
                 JOIN tenant t ON t.id = c.tenant_id AND t.status = 'ACTIVE'
                 LEFT JOIN sandbox_seed sd ON sd.tenant_id = c.tenant_id AND sd.status = 'IN_PROGRESS'
                 WHERE sd.tenant_id IS NULL
                   -- A failed run waits for its retry, dirty or not.
                   AND (c.next_wake_at <= $1 OR (c.dirty_since IS NOT NULL AND c.attempts = 0))
                   AND (c.lease_until IS NULL OR c.lease_until < $1)
             )
             UPDATE billing_controller bc
             SET lease_until = $2, updated_at = $1
             FROM (
                 SELECT c.tenant_id, c.customer_id
                 FROM billing_controller c
                 JOIN (SELECT * FROM due ORDER BY turn, due_at LIMIT $3 * 4) d
                   ON d.tenant_id = c.tenant_id AND d.customer_id = c.customer_id
                 WHERE c.lease_until IS NULL OR c.lease_until < $1
                 ORDER BY d.turn, d.due_at
                 LIMIT $3
                 FOR UPDATE OF c SKIP LOCKED
             ) picked
             WHERE bc.tenant_id = picked.tenant_id AND bc.customer_id = picked.customer_id
             RETURNING bc.*",
        )
        .bind::<sql_types::Timestamptz, _>(now)
        .bind::<sql_types::Timestamptz, _>(lease_until)
        .bind::<sql_types::BigInt, _>(limit)
        .get_results(conn)
        .await
        .attach("Error while claiming due billing controllers")
        .into_db_result()
    }

    /// Renews the lease the run holds (`held`) until `until` as it starts the customer: the
    /// stored lease, None when another replica took the customer over.
    pub async fn renew_lease(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        held: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> DbResult<Option<DateTime<Utc>>> {
        #[derive(QueryableByName)]
        struct Lease {
            #[diesel(sql_type = sql_types::Timestamptz)]
            lease_until: DateTime<Utc>,
        }
        diesel::sql_query(
            "UPDATE billing_controller SET lease_until = $4
             WHERE tenant_id = $1 AND customer_id = $2 AND lease_until = $3
             RETURNING lease_until",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Timestamptz, _>(held)
        .bind::<sql_types::Timestamptz, _>(until)
        .get_result::<Lease>(conn)
        .await
        .optional()
        .map(|lease| lease.map(|lease| lease.lease_until))
        .attach("Error while renewing a billing controller lease")
        .into_db_result()
    }

    /// Ends a run holding `lease` that claimed the customer dirty as of `claimed_dirty`: wakes at
    /// `next_wake_at`; an input that changed since the claim (a newer mark, whatever the clocks)
    /// keeps it dirty. False when the run no longer holds the customer: it writes nothing.
    #[allow(clippy::too_many_arguments)]
    pub async fn complete(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        lease: DateTime<Utc>,
        claimed_dirty: Option<DateTime<Utc>>,
        next_wake_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> DbResult<bool> {
        diesel::sql_query(
            "UPDATE billing_controller
             SET next_wake_at = $3,
                 dirty_since = CASE WHEN dirty_since IS NOT DISTINCT FROM $4 THEN NULL
                                    ELSE dirty_since END,
                 lease_until = NULL, attempts = 0, last_error = NULL, first_failed_at = NULL,
                 last_failed_at = NULL,
                 updated_at = $5
             WHERE tenant_id = $1 AND customer_id = $2 AND lease_until = $6",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Nullable<sql_types::Timestamptz>, _>(next_wake_at)
        .bind::<sql_types::Nullable<sql_types::Timestamptz>, _>(claimed_dirty)
        .bind::<sql_types::Timestamptz, _>(now)
        .bind::<sql_types::Timestamptz, _>(lease)
        .execute(conn)
        .await
        .map(|updated| updated > 0)
        .attach("Error while completing a billing controller run")
        .into_db_result()
    }

    /// A run holding `lease` that failed: retried at `retry_at`, its error kept. False when the
    /// run no longer holds the customer.
    pub async fn fail(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        lease: DateTime<Utc>,
        error: &str,
        retry_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> DbResult<bool> {
        diesel::sql_query(
            "UPDATE billing_controller
             SET next_wake_at = $4, lease_until = NULL, attempts = attempts + 1,
                 last_error = $3, first_failed_at = COALESCE(first_failed_at, $5),
                 last_failed_at = $5, updated_at = $5
             WHERE tenant_id = $1 AND customer_id = $2 AND lease_until = $6",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Text, _>(error)
        .bind::<sql_types::Timestamptz, _>(retry_at)
        .bind::<sql_types::Timestamptz, _>(now)
        .bind::<sql_types::Timestamptz, _>(lease)
        .execute(conn)
        .await
        .map(|updated| updated > 0)
        .attach("Error while recording a failed billing controller run")
        .into_db_result()
    }

    /// The sweep's recomputed wake of a customer not leased; returns the wake it replaced, whether
    /// it was dirty and whether the customer had no row yet (never enrolled), None when the
    /// customer is leased (its run sets the wake itself).
    pub async fn rewake(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        next_wake_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> DbResult<Option<Rewoken>> {
        #[derive(QueryableByName)]
        struct Previous {
            #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
            previous: Option<DateTime<Utc>>,
            #[diesel(sql_type = sql_types::Bool)]
            dirty: bool,
            #[diesel(sql_type = sql_types::Bool)]
            enrolled: bool,
        }
        diesel::sql_query(
            "INSERT INTO billing_controller (tenant_id, customer_id, next_wake_at, updated_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (tenant_id, customer_id) DO UPDATE
             SET next_wake_at = excluded.next_wake_at, updated_at = excluded.updated_at
             WHERE billing_controller.lease_until IS NULL OR billing_controller.lease_until < $4
             RETURNING (SELECT b.next_wake_at FROM billing_controller b
                        WHERE b.tenant_id = $1 AND b.customer_id = $2) AS previous,
                       billing_controller.dirty_since IS NOT NULL AS dirty,
                       billing_controller.xmax = 0 AS enrolled",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Nullable<sql_types::Timestamptz>, _>(next_wake_at)
        .bind::<sql_types::Timestamptz, _>(now)
        .get_result::<Previous>(conn)
        .await
        .optional()
        .map(|row| {
            row.map(|row| Rewoken {
                previous: row.previous,
                dirty: row.dirty,
                enrolled: row.enrolled,
            })
        })
        .attach("Error while recomputing a billing controller's wake")
        .into_db_result()
    }

    /// The customers the controller runs (with a subscription, credit still holding value, or a
    /// row already), `limit` after `after`, for the sweep.
    pub async fn list_customers(
        conn: &mut PgConn,
        after: Option<(TenantId, CustomerId)>,
        limit: i64,
    ) -> DbResult<Vec<(TenantId, CustomerId)>> {
        Self::list_keys(conn, after, limit, false).await
    }

    /// As [`Self::list_customers`], those a run may take as `claim_due` does: tenants paused or
    /// seeding a sandbox wait.
    pub async fn list_runnable_customers(
        conn: &mut PgConn,
        after: Option<(TenantId, CustomerId)>,
        limit: i64,
    ) -> DbResult<Vec<(TenantId, CustomerId)>> {
        Self::list_keys(conn, after, limit, true).await
    }

    async fn list_keys(
        conn: &mut PgConn,
        after: Option<(TenantId, CustomerId)>,
        limit: i64,
        runnable: bool,
    ) -> DbResult<Vec<(TenantId, CustomerId)>> {
        #[derive(QueryableByName)]
        struct Key {
            #[diesel(sql_type = sql_types::Uuid)]
            tenant_id: TenantId,
            #[diesel(sql_type = sql_types::Uuid)]
            customer_id: CustomerId,
        }
        let (tenant, customer) = after
            .map(|(t, c)| (t.as_uuid(), c.as_uuid()))
            .unwrap_or((uuid::Uuid::nil(), uuid::Uuid::nil()));
        let runnable = if runnable {
            "JOIN tenant t ON t.id = k.tenant_id AND t.status = 'ACTIVE'
             LEFT JOIN sandbox_seed sd
               ON sd.tenant_id = k.tenant_id AND sd.status = 'IN_PROGRESS'
             WHERE sd.tenant_id IS NULL AND"
        } else {
            "WHERE"
        };
        diesel::sql_query(format!(
            "SELECT k.tenant_id, k.customer_id FROM (
                 SELECT tenant_id, customer_id FROM subscription
                 UNION
                 SELECT tenant_id, customer_id FROM customer_credit_grant WHERE remaining > 0
                 UNION
                 SELECT tenant_id, customer_id FROM billing_controller
             ) k
             {runnable} (k.tenant_id, k.customer_id) > ($1, $2)
             ORDER BY k.tenant_id, k.customer_id
             LIMIT $3"
        ))
        .bind::<sql_types::Uuid, _>(tenant)
        .bind::<sql_types::Uuid, _>(customer)
        .bind::<sql_types::BigInt, _>(limit)
        .get_results::<Key>(conn)
        .await
        .map(|keys| {
            keys.into_iter()
                .map(|key| (key.tenant_id, key.customer_id))
                .collect()
        })
        .attach("Error while listing customers for the billing controller sweep")
        .into_db_result()
    }
}

/// What the sweep's rewake replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rewoken {
    pub previous: Option<DateTime<Utc>>,
    pub dirty: bool,
    /// The customer had no row: nothing ran its billing until this sweep.
    pub enrolled: bool,
}

/// The live statuses: a subscription the controller steps.
const LIVE_SQL: &str = "('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'TRIAL_EXPIRED', 'ACTIVE')";

impl BillingControllerRow {
    /// The customer's live subscriptions to evaluate by `now`: those whose wake is due, and those
    /// with none (never evaluated, or awaiting their checkout); each once per run.
    pub async fn due_subscriptions_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        now: DateTime<Utc>,
        limit: i64,
    ) -> DbResult<Vec<SubscriptionId>> {
        #[derive(QueryableByName)]
        struct Due {
            #[diesel(sql_type = sql_types::Uuid)]
            id: SubscriptionId,
        }
        diesel::sql_query(format!(
            "SELECT s.id FROM subscription s
             WHERE s.tenant_id = $1 AND s.customer_id = $2
               AND s.status IN {LIVE_SQL}
               AND NOT s.lifecycle_suspended
               AND (s.next_wake_at IS NULL OR s.next_wake_at <= $3)
             ORDER BY s.next_wake_at ASC NULLS FIRST, s.id
             LIMIT $4"
        ))
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Timestamptz, _>(now)
        .bind::<sql_types::BigInt, _>(limit)
        .get_results::<Due>(conn)
        .await
        .map(|rows| rows.into_iter().map(|row| row.id).collect())
        .attach("Error while listing the subscriptions due for the billing controller")
        .into_db_result()
    }

    /// Retries the tenant's failing customers and held subscriptions and drafts now: what held
    /// them may be fixed (a rate added). A failing subscription keeps its backoff.
    pub async fn retry_failing(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<()> {
        diesel::sql_query(
            "WITH retried AS (
                 UPDATE subscription SET next_wake_at = $2, billing_retry_at = $2
                 WHERE tenant_id = $1 AND billing_failures = 0 AND billing_last_error IS NOT NULL
                 RETURNING customer_id),
             unrated AS (
                 UPDATE invoice i SET finalize_after = ($2 AT TIME ZONE 'UTC')
                 FROM invoice_finalize_failure f
                 WHERE f.invoice_id = i.id AND f.tenant_id = $1 AND f.reason = 'UNRATED'
                   AND i.status = 'DRAFT' AND i.finalize_after IS NOT NULL
                 RETURNING i.customer_id)
             UPDATE billing_controller SET next_wake_at = $2, updated_at = $2
             WHERE tenant_id = $1
               AND (attempts > 0
                    OR customer_id IN (SELECT customer_id FROM retried)
                    OR customer_id IN (SELECT customer_id FROM unrated))",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Timestamptz, _>(common_clock::now())
        .execute(conn)
        .await
        .attach("Error while retrying failing billing controllers")
        .into_db_result()
        .map(|_| ())
    }

    /// Wakes the customer by `at` at the latest: a deadline written outside a run, marked as an
    /// input too, so a run ending meanwhile (its wake read before it) runs once more.
    pub async fn wake_by(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        at: DateTime<Utc>,
    ) -> DbResult<()> {
        diesel::sql_query(
            "INSERT INTO billing_controller (tenant_id, customer_id, next_wake_at, dirty_since,
                                             updated_at)
             VALUES ($1, $2, $3, $4, $4)
             ON CONFLICT (tenant_id, customer_id) DO UPDATE
             SET next_wake_at = LEAST(COALESCE(billing_controller.next_wake_at, excluded.next_wake_at),
                                      excluded.next_wake_at),
                 dirty_since = excluded.dirty_since,
                 updated_at = excluded.updated_at",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Timestamptz, _>(at)
        .bind::<sql_types::Timestamptz, _>(common_clock::now())
        .execute(conn)
        .await
        .attach("Error while waking a billing controller")
        .into_db_result()
        .map(|_| ())
    }
}

/// What the customer's credit makes due: the lapses of credit still holding value, and the
/// settlement grace (OQ15) of its invoicing entity.
#[derive(Debug, Clone, Default)]
pub struct CreditLapses {
    pub lapses: Vec<DateTime<Utc>>,
    pub grace_period_hours: Option<i32>,
    pub consolidate_recurring_invoices: Option<bool>,
}

impl CreditLapses {
    pub async fn of_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<CreditLapses> {
        #[derive(QueryableByName)]
        struct Lapse {
            #[diesel(sql_type = sql_types::Timestamptz)]
            lapses_at: DateTime<Utc>,
        }
        #[derive(QueryableByName)]
        struct Terms {
            #[diesel(sql_type = sql_types::Nullable<sql_types::Integer>)]
            grace_period_hours: Option<i32>,
            #[diesel(sql_type = sql_types::Nullable<sql_types::Bool>)]
            consolidate_recurring_invoices: Option<bool>,
        }
        let lapses = diesel::sql_query(
            "SELECT DISTINCT g.lapses_at FROM customer_credit_grant g
             WHERE g.tenant_id = $1 AND g.customer_id = $2 AND g.remaining > 0
               AND g.lapses_at IS NOT NULL",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .get_results::<Lapse>(conn)
        .await
        .attach("Error while reading a customer's credit lapses")
        .into_db_result()?;
        let terms = diesel::sql_query(
            "SELECT ie.grace_period_hours, ie.consolidate_recurring_invoices FROM customer c
             JOIN invoicing_entity ie ON ie.id = c.invoicing_entity_id
             WHERE c.tenant_id = $1 AND c.id = $2",
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .get_result::<Terms>(conn)
        .await
        .optional()
        .attach("Error while reading a customer's settlement grace")
        .into_db_result()?;
        Ok(CreditLapses {
            lapses: lapses.into_iter().map(|lapse| lapse.lapses_at).collect(),
            grace_period_hours: terms.as_ref().and_then(|terms| terms.grace_period_hours),
            consolidate_recurring_invoices: terms
                .as_ref()
                .and_then(|terms| terms.consolidate_recurring_invoices),
        })
    }
}

/// What makes a customer's billing steps due, the earliest of each kind (see the controller).
#[derive(Debug, Clone, Default, QueryableByName)]
pub struct DueTimes {
    /// A live subscription to evaluate: its wake (`next_wake_at`), at once when never evaluated;
    /// none for one past its start awaiting its checkout or activation, or for a trial awaiting a
    /// decision: what ends the wait marks the customer.
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
    pub derive: Option<DateTime<Utc>>,
    /// A draft's finalization once its grace ends.
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
    pub finalize: Option<DateTime<Utc>>,
    /// An invoice's next payment attempt.
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
    pub attempt: Option<DateTime<Utc>>,
    /// The earliest lapse of credit still holding value.
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
    pub lapse: Option<DateTime<Utc>>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Integer>)]
    pub grace_period_hours: Option<i32>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Bool>)]
    pub consolidate_recurring_invoices: Option<bool>,
    /// An ending's settlement still to complete (its next check).
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
    pub ending: Option<DateTime<Utc>>,
    /// A refreshable draft's next hourly refresh.
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamptz>)]
    pub draft: Option<DateTime<Utc>>,
}

impl DueTimes {
    pub async fn of_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        now: DateTime<Utc>,
    ) -> DbResult<DueTimes> {
        diesel::sql_query(format!(
            "WITH customer_zones AS (SELECT c.timezone, c.timezone_history FROM customer c
                              WHERE c.tenant_id = $1 AND c.id = $2)
             SELECT
               -- A paused tenant's wakes are kept: the claim holds them until it is active.
               (SELECT MIN(COALESCE(s.next_wake_at, $3)) FROM subscription s
                WHERE s.tenant_id = $1 AND s.customer_id = $2
                  AND s.status IN {LIVE_SQL}
                  -- Past its start, awaiting its checkout or activation: none is no wake.
                  AND NOT (s.next_wake_at IS NULL AND s.status = 'PENDING_ACTIVATION'
                           AND s.activation_condition IN ('ON_CHECKOUT', 'MANUAL')
                           AND s.current_period_end IS NULL
                           AND s.start_date <= billing_day((SELECT customer_zone_at(z.timezone, z.timezone_history, $3) FROM customer_zones z), $3))
                  -- A trial awaiting a decision (R-167): only the decision, which marks the
                  -- customer, wakes it.
                  AND NOT (s.next_wake_at IS NULL AND s.status = 'TRIAL_ACTIVE'
                           AND s.current_period_end IS NULL
                           AND EXISTS (SELECT 1 FROM subscription_trial t
                                       WHERE t.subscription_id = s.id
                                         AND t.outcome = 'AWAITING_DECISION'))) AS derive,
               (SELECT MIN(i.finalize_after AT TIME ZONE 'UTC') FROM invoice i
                WHERE i.tenant_id = $1 AND i.customer_id = $2
                  AND i.status = 'DRAFT' AND i.finalize_after IS NOT NULL) AS finalize,
               (SELECT MIN(due AT TIME ZONE 'UTC') FROM (
                    SELECT i.next_payment_attempt_at AS due FROM invoice i
                    WHERE i.tenant_id = $1 AND i.customer_id = $2
                      AND i.next_payment_attempt_at IS NOT NULL
                    UNION ALL
                    SELECT d.cancel_at FROM invoice_dunning_cancel d
                    WHERE d.tenant_id = $1 AND d.customer_id = $2) due) AS attempt,
               (SELECT MIN(g.lapses_at) FROM customer_credit_grant g
                WHERE g.tenant_id = $1 AND g.customer_id = $2 AND g.remaining > 0
                  AND g.lapses_at IS NOT NULL) AS lapse,
               (SELECT ie.grace_period_hours FROM customer c
                JOIN invoicing_entity ie ON ie.id = c.invoicing_entity_id
                WHERE c.id = $2) AS grace_period_hours,
               (SELECT ie.consolidate_recurring_invoices FROM customer c
                JOIN invoicing_entity ie ON ie.id = c.invoicing_entity_id
                WHERE c.id = $2) AS consolidate_recurring_invoices,
               (SELECT MIN(COALESCE(ev.outgoing_next_check_at AT TIME ZONE 'UTC', $3))
                FROM subscription_event ev
                JOIN subscription s ON s.id = ev.subscription_id
                WHERE s.tenant_id = $1 AND s.customer_id = $2
                  AND ev.event_type IN ('SWITCH', 'CANCELLED')
                  AND ev.details ->> 'outgoing' = 'settled'
                  AND NOT (ev.details ? 'outgoing_complete')) AS ending,
               (SELECT MIN(COALESCE(i.data_updated_at AT TIME ZONE 'UTC' + interval '1 hour', $3))
                FROM invoice i
                -- As `refreshable_drafts_filter`, which lists the drafts the run refreshes.
                WHERE i.tenant_id = $1 AND i.customer_id = $2
                  AND i.status = 'DRAFT' AND i.invoice_type IN ('RECURRING', 'FINAL')
                  AND i.subscription_id IS NOT NULL
                  AND i.consolidated_into_invoice_id IS NULL
                  AND i.manually_edited_at IS NULL
                  AND NOT EXISTS (SELECT 1 FROM payment_transaction pt
                                  WHERE pt.invoice_id = i.id
                                    AND pt.payment_type IN ('PAYMENT', 'TOP_UP', 'AUTO_TOPUP')
                                    AND pt.status IN ('PENDING', 'READY'))
                  -- The period started at the customer's midnight: inside the grace while that
                  -- day is after the one holding `now - grace`.
                  AND (i.billing_period_start > billing_day((SELECT customer_zone_at(z.timezone, z.timezone_history, $3) FROM customer_zones z), $3) - 7
                       OR i.billing_period_start > billing_day((SELECT customer_zone_at(z.timezone, z.timezone_history, $3 - COALESCE((SELECT ie.grace_period_hours FROM invoicing_entity ie
                                             WHERE ie.id = i.invoicing_entity_id), 0)
                                   * interval '1 hour') FROM customer_zones z), $3 - COALESCE((SELECT ie.grace_period_hours FROM invoicing_entity ie
                                             WHERE ie.id = i.invoicing_entity_id), 0)
                                   * interval '1 hour'))) AS draft"
        ))
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(customer_id)
        .bind::<sql_types::Timestamptz, _>(now)
        .get_result(conn)
        .await
        .attach("Error while reading a customer's due billing times")
        .into_db_result()
    }
}

impl crate::subscriptions::SubscriptionRow {
    /// The failures in a row of the subscription's billing step.
    pub async fn billing_failures(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
    ) -> DbResult<i32> {
        use crate::schema::subscription::dsl as s;
        use diesel::{ExpressionMethods, QueryDsl};
        s::subscription
            .filter(s::id.eq(subscription_id))
            .select(s::billing_failures)
            .first(conn)
            .await
            .attach("Error while reading a subscription's billing failures")
            .into_db_result()
    }

    /// One more failure of the subscription's billing step: retried at `retry_at`, its error kept.
    pub async fn record_billing_failure(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        error: &str,
        retry_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> DbResult<()> {
        diesel::sql_query(
            "UPDATE subscription
             SET billing_failures = billing_failures + 1,
                 billing_first_failed_at = COALESCE(billing_first_failed_at, $4),
                 billing_last_failed_at = $4, billing_last_error = $2, billing_retry_at = $3,
                 next_wake_at = $3
             WHERE id = $1",
        )
        .bind::<sql_types::Uuid, _>(subscription_id)
        .bind::<sql_types::Text, _>(error)
        .bind::<sql_types::Timestamptz, _>(retry_at)
        .bind::<sql_types::Timestamptz, _>(now)
        .execute(conn)
        .await
        .attach("Error while recording a subscription's billing failure")
        .into_db_result()
        .map(|_| ())
    }

    /// The subscription's billing waits on something only the user can fix (usage no rate
    /// prices): its reason kept, with no failure counted, so it neither backs off nor alerts.
    pub async fn record_billing_hold(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        reason: &str,
        retry_at: DateTime<Utc>,
    ) -> DbResult<()> {
        diesel::sql_query(
            "UPDATE subscription
             SET billing_failures = 0, billing_first_failed_at = NULL,
                 billing_last_failed_at = NULL, billing_last_error = $2, billing_retry_at = $3,
                 next_wake_at = $3
             WHERE id = $1",
        )
        .bind::<sql_types::Uuid, _>(subscription_id)
        .bind::<sql_types::Text, _>(reason)
        .bind::<sql_types::Timestamptz, _>(retry_at)
        .execute(conn)
        .await
        .attach("Error while recording a subscription's billing hold")
        .into_db_result()
        .map(|_| ())
    }

    /// The subscription's billing step took: its failures or hold cleared. True when it had some.
    pub async fn clear_billing_failures(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
    ) -> DbResult<bool> {
        diesel::sql_query(
            "UPDATE subscription
             SET billing_failures = 0, billing_first_failed_at = NULL,
                 billing_last_failed_at = NULL, billing_last_error = NULL, billing_retry_at = NULL
             WHERE id = $1 AND (billing_failures > 0 OR billing_last_error IS NOT NULL)",
        )
        .bind::<sql_types::Uuid, _>(subscription_id)
        .execute(conn)
        .await
        .map(|cleared| cleared > 0)
        .attach("Error while clearing a subscription's billing failures")
        .into_db_result()
    }
}

/// What is failing, `at_least` times in a row or more.
#[derive(Debug, Clone, Copy, Default, QueryableByName)]
pub struct Failing {
    #[diesel(sql_type = sql_types::BigInt)]
    pub subscriptions: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub customers: i64,
}

impl Failing {
    pub async fn count(conn: &mut PgConn, at_least: i32) -> DbResult<Failing> {
        diesel::sql_query(
            "SELECT (SELECT count(*) FROM subscription WHERE billing_failures >= $1) AS subscriptions,
                    (SELECT count(*) FROM billing_controller WHERE attempts >= $1) AS customers",
        )
        .bind::<sql_types::Integer, _>(at_least)
        .get_result(conn)
        .await
        .attach("Error while counting the billing failures")
        .into_db_result()
    }
}
