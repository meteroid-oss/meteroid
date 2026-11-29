//! Fixed advisory-lock keys for singleton leader election. `#[repr(i64)]` with
//! explicit discriminants makes a duplicate key a compile error, and
//! `PgLeaderElection` only accepts this enum, so no worker can pick its own number.

use crate::store::{PgConn, PgPool};
use diesel_models::query::advisory_lock;
use distributed_lock::{LeaderElection, LeaderError, LeaderGuard};

#[repr(i64)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LeaderLock {
    /// Analytics projection worker.
    AnalyticsProjection = 92_000_001,
    /// Alert evaluation worker.
    AlertEvaluation = 92_000_002,
    /// Weekly tenant-deletion cleanup worker.
    TenantDeletionCleanup = 92_000_003,
    /// Daily tenant-lifecycle worker.
    TenantLifecycle = 92_000_004,
    /// Daily VAT revalidation enqueuer.
    VatRevalidation = 92_000_005,
    /// Organization activation-milestones derivation worker.
    DogfoodingMilestones = 92_000_006,
    /// Payment reconciliation worker (provider polling).
    Reconciliation = 92_000_008,
    /// Hosted-checkout pending-intent sweeper (provider polling).
    HostedPaymentSweep = 92_000_009,
    /// Customer activation milestone derivation worker.
    CustomerActivation = 92_000_010,
    /// One-shot webhook subscription resync at startup.
    WebhookSubscriptionSync = 92_000_011,
    /// Payment reminder sweeper (due scan + enrolment).
    PaymentReminderSweep = 92_000_012,
    /// Daily target snapshot worker.
    TargetSnapshot = 92_000_013,
    /// Live credit and usage-monitor recompute worker.
    CreditRecompute = 92_000_015,
    /// Credit input change feed partition maintenance.
    CreditInputFeed = 92_000_016,
    /// Hourly online license refresh.
    LicenseRefresh = 92_000_017,
    /// Serializes license token rotations across replicas.
    LicenseRotation = 92_000_018,
    /// Issues subscription licenses and revokes those of ended subscriptions.
    LicenseReconcile = 92_000_019,
    /// Hourly cleanup of abandoned purchase-link purchases.
    AbandonedPurchaseCleanup = 92_000_020,
    /// Hourly check whether the daily anonymous instance report is due.
    TelemetryReport = 92_000_021,
    /// Daily recompute of every customer's billing controller wake.
    BillingControllerSweep = 92_000_022,
    /// Periodic DNS re-check of verified organization domains.
    DomainRecheck = 92_000_024,
    /// One-shot re-encryption of secrets sealed under the legacy nonce, at startup.
    SecretsReencryption = 92_000_025,
    /// One-shot upgrade of the plan versions still priced by `legacy_fee`, at startup.
    LegacyPlanUpgrade = 92_000_026,
    /// Marks customers whose entitlement rows cross a validity bound.
    EntitlementValidityScan = 92_000_031,
    /// Subscription migration: source syncs, shadow comparisons and cutovers.
    SubscriptionMigration = 92_000_033,
    /// Hourly renewal notices sweep.
    RenewalNotices = 92_000_047,
    /// Hourly override, trial and grant-window notices sweep.
    LifecycleNotices = 92_000_048,
    /// Retention of the v2 idempotency replay records.
    IdempotencyKeyCleanup = 92_000_049,
    /// Daily expiring-card notices.
    CardExpirySweep = 92_000_040,
    /// One-shot reopening, at startup, of the carried debts no live subscription takes (B12).
    StrandedDebtsReopen = 92_000_050,
    // Retired keys, never reused: a replica of an earlier version may still hold one.
    // 92_000_007 (stale-draft refresh), 92_000_023 (pending changes start-up migration),
    // 92_000_032 (usage claim reconcile).
}

impl LeaderLock {
    pub const fn key(self) -> i64 {
        self as i64
    }
}

/// Postgres leader election via session-scoped `pg_try_advisory_lock`; the guard owns the locking connection.
pub struct PgLeaderElection {
    pool: PgPool,
    key: i64,
}

impl PgLeaderElection {
    pub fn new(pool: PgPool, lock: LeaderLock) -> Self {
        Self {
            pool,
            key: lock.key(),
        }
    }

    /// A module's own lock: keys from 93_000_000 up are the modules', each module owning its own.
    pub fn for_module(pool: PgPool, key: i64) -> Self {
        assert!(
            key >= 93_000_000,
            "module leader lock keys start at 93_000_000"
        );
        Self { pool, key }
    }
}

struct PgLeaderGuard {
    conn: Option<PgConn>,
    key: i64,
}

impl Drop for PgLeaderGuard {
    /// A guard dropped without `release` must not hand its still-locked session back to the pool:
    /// closing the connection ends the session, and Postgres frees the lock with it.
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            drop(PgConn::take(conn));
        }
    }
}

#[async_trait::async_trait]
impl LeaderElection for PgLeaderElection {
    async fn try_acquire(&self) -> Result<Option<Box<dyn LeaderGuard>>, LeaderError> {
        let mut conn = self
            .pool
            .get()
            .await
            .map_err(|e| LeaderError::Election(format!("{e:?}")))?;
        let acquired = advisory_lock::try_advisory_lock(&mut conn, self.key)
            .await
            .map_err(|e| LeaderError::Election(format!("{e:?}")))?;
        if acquired {
            Ok(Some(Box::new(PgLeaderGuard {
                conn: Some(conn),
                key: self.key,
            })))
        } else {
            Ok(None)
        }
    }
}

#[async_trait::async_trait]
impl LeaderGuard for PgLeaderGuard {
    async fn is_held(&mut self) -> bool {
        match self.conn.as_mut() {
            Some(conn) => advisory_lock::connection_alive(conn).await,
            None => false,
        }
    }

    async fn release(mut self: Box<Self>) {
        if let Some(mut conn) = self.conn.take()
            && !matches!(
                advisory_lock::advisory_unlock(&mut conn, self.key).await,
                Ok(true)
            )
        {
            drop(PgConn::take(conn));
        }
    }
}
