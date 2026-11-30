use crate::store::PgConn;
use common_domain::ids::TenantId;
use diesel_models::api_idempotency::ApiIdempotencyKeyRowNew;
use diesel_models::query::api_idempotency::ApiIdempotencyClaim;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::credit::ApiIdempotency;
use meteroid_domain::errors::StoreError;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether this call is the one that claimed the key inside its own transaction, or a replay of
/// an earlier call whose transaction already committed.
pub(crate) enum ClaimOutcome {
    Fresh,
    Existing,
}

/// Claimed in the caller's transaction before any other lock: a committed claim proves the write
/// ran, so a replay skips it; a concurrent duplicate waits on the key's row.
pub(crate) async fn claim_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    identity: &ApiIdempotency,
) -> StoreResult<ClaimOutcome> {
    let claim = ApiIdempotencyKeyRowNew {
        tenant_id,
        operation: identity.operation.to_owned(),
        idempotency_key: identity.key.clone(),
        request_fingerprint: identity.fingerprint.to_vec(),
    };
    match claim.claim_in_tx(conn).await? {
        ApiIdempotencyClaim::Fresh => Ok(ClaimOutcome::Fresh),
        ApiIdempotencyClaim::Existing(existing) => {
            if existing.request_fingerprint != claim.request_fingerprint {
                return Err(key_reused());
            }
            Ok(ClaimOutcome::Existing)
        }
    }
}

/// The refusal of a key already used with another request: a conflict, marked so API v2 answers
/// it as `idempotency_key_reused`.
pub(crate) fn key_reused() -> Report<StoreError> {
    Report::new(StoreError::Conflict(
        "this Idempotency-Key was already used with a different request".to_owned(),
    ))
    .attach_opaque(meteroid_domain::errors::IdempotencyKeyReused)
}

/// The v2 middleware's operation: every v2 write of a tenant shares its key space.
pub const V2_OPERATION: &str = "v2";
/// The mark a v2 request's committed writes leave under its key, so a claim left without a
/// response is taken over only when nothing of its request committed.
pub const V2_WRITE_OPERATION: &str = "v2.write";
/// What the retention job forgets once a v2 key's replay window is over.
pub const V2_PURGED_OPERATIONS: [&str; 2] = [V2_OPERATION, V2_WRITE_OPERATION];

/// A v2 request's [`V2_WRITE_OPERATION`] mark, recorded at the commit of each of its store
/// transactions that wrote (`StoreInternal::transaction_with`), under a nonce of this run of the
/// key: meeting another run's mark aborts the write, that run having committed. Writes made
/// outside a store transaction, or in a task spawned from the request, leave no mark.
#[derive(Debug, Clone)]
pub struct WriteMark {
    tenant_id: TenantId,
    identity: ApiIdempotency,
    recorded: Arc<AtomicBool>,
}

tokio::task_local! {
    static WRITE_MARK: WriteMark;
}

/// Whether `conn` is in a transaction of its own rather than a savepoint of another, whose
/// commit is the one that counts.
fn is_top_level(conn: &mut PgConn) -> bool {
    use diesel_async::{AnsiTransactionManager, AsyncPgConnection, TransactionManager};
    <AnsiTransactionManager as TransactionManager<AsyncPgConnection>>::transaction_manager_status_mut(
        &mut **conn,
    )
    .transaction_depth()
    .is_ok_and(|depth| depth.is_some_and(|depth| depth.get() == 1))
}

/// The refusal of a write whose key another run of the request already wrote under: its write
/// is made, and never twice.
fn another_run_committed() -> Report<StoreError> {
    Report::new(StoreError::Conflict(
        "another request with this Idempotency-Key already made its write".to_owned(),
    ))
    .attach_opaque(meteroid_domain::errors::IdempotencyRunCommitted)
}

impl WriteMark {
    /// The mark of the v2 request claimed as `claimed`, for this run of it.
    pub fn new(tenant_id: TenantId, claimed: &ApiIdempotency) -> Self {
        Self {
            tenant_id,
            identity: ApiIdempotency {
                operation: V2_WRITE_OPERATION,
                key: claimed.key.clone(),
                fingerprint: rand::random(),
            },
            recorded: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Runs `fut` with its committed writes marked.
    pub async fn scope<F: Future>(self, fut: F) -> F::Output {
        WRITE_MARK.scope(self, fut).await
    }

    /// The mark of the v2 request this task runs, if any.
    pub(crate) fn current() -> Option<Self> {
        WRITE_MARK.try_with(Clone::clone).ok()
    }

    /// Whether a transaction of this run committed its mark: something of the request is written.
    pub fn recorded(&self) -> bool {
        self.recorded.load(Ordering::Acquire)
    }

    /// The last statement of the transaction of `conn` before its commit: records the mark if it
    /// is a top-level transaction that wrote (or, `writes_after`, is about to), unless this run
    /// already committed one. True when it recorded it, so [`Self::committed`] follows the
    /// commit.
    pub(crate) async fn record_at_commit(
        &self,
        conn: &mut PgConn,
        writes_after: bool,
    ) -> StoreResult<bool> {
        if self.recorded() || !is_top_level(conn) {
            return Ok(false);
        }
        if !writes_after
            && !diesel_models::query::api_idempotency::transaction_wrote(conn)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
        {
            return Ok(false);
        }
        let mark = ApiIdempotencyKeyRowNew {
            tenant_id: self.tenant_id,
            operation: self.identity.operation.to_owned(),
            idempotency_key: self.identity.key.clone(),
            request_fingerprint: self.identity.fingerprint.to_vec(),
        };
        match mark
            .claim_in_tx(conn)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        {
            ApiIdempotencyClaim::Fresh => Ok(true),
            ApiIdempotencyClaim::Existing(existing)
                if existing.request_fingerprint == mark.request_fingerprint =>
            {
                Ok(true)
            }
            ApiIdempotencyClaim::Existing(_) => Err(another_run_committed()),
        }
    }

    /// Once the transaction that recorded the mark committed.
    pub(crate) fn committed(&self) {
        self.recorded.store(true, Ordering::Release);
    }
}

/// What a v2 write finds under its Idempotency-Key (ADR-0013).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiResponseClaim {
    /// Nobody held the key: this call runs, then stores its response or releases the key.
    Fresh,
    /// The same request already ran: its response, replayed as it was answered (its content type
    /// absent on a response kept before it was).
    Replay {
        status: u16,
        content_type: Option<String>,
        body: Vec<u8>,
    },
    /// The same request is still running.
    InFlight,
    /// The key was used with another request.
    Mismatch,
    /// The first call committed a write and died before its response was kept: it never runs
    /// again, and what it did is read from the resource.
    ResponseLost,
}

/// How long a v2 claim stays unanswered before a retry takes it over: far past any request's run,
/// so only a claim whose process died (a crash, a killed pod) is taken.
pub const IN_FLIGHT_STALE_MINUTES: i64 = 10;

/// The responses of API v2 writes, kept under their Idempotency-Key in `api_idempotency_key`
/// (the claim and fingerprint v1 writes use), so a retry replays the first answer.
#[async_trait::async_trait]
pub trait ApiIdempotentResponsesInterface {
    /// Claims the key for this call, or says what holds it. The claim commits at once.
    async fn claim_api_response(
        &self,
        tenant_id: TenantId,
        identity: &ApiIdempotency,
    ) -> StoreResult<ApiResponseClaim>;

    async fn store_api_response(
        &self,
        tenant_id: TenantId,
        identity: &ApiIdempotency,
        status: u16,
        content_type: Option<&str>,
        body: &[u8],
    ) -> StoreResult<()>;

    /// Forgets a claim whose call failed having written nothing ([`WriteMark::recorded`]), so it
    /// can be retried.
    async fn release_api_response(
        &self,
        tenant_id: TenantId,
        identity: &ApiIdempotency,
    ) -> StoreResult<()>;

    /// Forgets at most `limit` keys of `operation` claimed before `cutoff`, oldest first, in one
    /// bounded DELETE; returns how many went. Only the v2 middleware's replay records are purged:
    /// the store's own keys (v1's, and the v2 writes that derive a payment's or a grant's id from
    /// their key) are kept, so a late retry replays rather than colliding on that id.
    async fn purge_api_idempotency_keys(
        &self,
        operation: &str,
        cutoff: chrono::DateTime<chrono::Utc>,
        limit: i64,
    ) -> StoreResult<usize>;
}

#[async_trait::async_trait]
impl ApiIdempotentResponsesInterface for crate::Store {
    async fn claim_api_response(
        &self,
        tenant_id: TenantId,
        identity: &ApiIdempotency,
    ) -> StoreResult<ApiResponseClaim> {
        use diesel_models::api_idempotency::ApiIdempotencyKeyRow;

        let mut conn = self.get_conn().await?;
        let claim = ApiIdempotencyKeyRowNew {
            tenant_id,
            operation: identity.operation.to_owned(),
            idempotency_key: identity.key.clone(),
            request_fingerprint: identity.fingerprint.to_vec(),
        };
        match claim
            .claim_in_tx(&mut conn)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        {
            ApiIdempotencyClaim::Fresh => Ok(ApiResponseClaim::Fresh),
            ApiIdempotencyClaim::Existing(existing) => {
                if existing.request_fingerprint != claim.request_fingerprint {
                    return Ok(ApiResponseClaim::Mismatch);
                }
                let stored = ApiIdempotencyKeyRow::stored_response(
                    &mut conn,
                    tenant_id,
                    identity.operation,
                    &identity.key,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
                match stored {
                    Some(response) => Ok(ApiResponseClaim::Replay {
                        status: u16::try_from(response.status).unwrap_or(200),
                        content_type: response.content_type,
                        body: response.body,
                    }),
                    None => {
                        // Claim times are real time, as the retention job reads them.
                        let now = common_clock::wall();
                        let stale_before = now - chrono::Duration::minutes(IN_FLIGHT_STALE_MINUTES);
                        // Unanswered long past any request's run: its process died. It runs again
                        // only when none of its transactions committed (its `WriteMark`).
                        if existing.created_at < stale_before
                            && ApiIdempotencyKeyRow::exists(
                                &mut conn,
                                tenant_id,
                                V2_WRITE_OPERATION,
                                &identity.key,
                            )
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?
                        {
                            return Ok(ApiResponseClaim::ResponseLost);
                        }
                        let taken = ApiIdempotencyKeyRow::take_over_stale(
                            &mut conn,
                            tenant_id,
                            identity.operation,
                            &identity.key,
                            &identity.fingerprint,
                            stale_before,
                            now,
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                        Ok(if taken {
                            ApiResponseClaim::Fresh
                        } else {
                            ApiResponseClaim::InFlight
                        })
                    }
                }
            }
        }
    }

    async fn store_api_response(
        &self,
        tenant_id: TenantId,
        identity: &ApiIdempotency,
        status: u16,
        content_type: Option<&str>,
        body: &[u8],
    ) -> StoreResult<()> {
        use diesel_models::api_idempotency::ApiIdempotencyKeyRow;

        let mut conn = self.get_conn().await?;
        ApiIdempotencyKeyRow::store_response(
            &mut conn,
            tenant_id,
            identity.operation,
            &identity.key,
            &identity.fingerprint,
            i32::from(status),
            content_type,
            body,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        Ok(())
    }

    async fn release_api_response(
        &self,
        tenant_id: TenantId,
        identity: &ApiIdempotency,
    ) -> StoreResult<()> {
        use diesel_models::api_idempotency::ApiIdempotencyKeyRow;

        let mut conn = self.get_conn().await?;
        ApiIdempotencyKeyRow::release(
            &mut conn,
            tenant_id,
            identity.operation,
            &identity.key,
            &identity.fingerprint,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        Ok(())
    }

    async fn purge_api_idempotency_keys(
        &self,
        operation: &str,
        cutoff: chrono::DateTime<chrono::Utc>,
        limit: i64,
    ) -> StoreResult<usize> {
        use diesel_models::api_idempotency::ApiIdempotencyKeyRow;

        let mut conn = self.get_conn().await?;
        ApiIdempotencyKeyRow::purge_older_than(&mut conn, operation, cutoff, limit.max(1))
            .await
            .map_err(Into::<Report<StoreError>>::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[tokio::test]
    async fn a_write_mark_is_this_runs_own() {
        assert!(WriteMark::current().is_none(), "none outside a v2 request");
        let claimed = ApiIdempotency::new(V2_OPERATION, "key-1", [7; 32]).unwrap();
        let mark = WriteMark::new(TenantId::new(), &claimed);
        assert_eq!(mark.identity.operation, V2_WRITE_OPERATION);
        assert_eq!(mark.identity.key, "key-1");
        let retry = WriteMark::new(TenantId::new(), &claimed);
        assert_ne!(mark.identity.fingerprint, retry.identity.fingerprint);
        mark.scope(async {
            let current = WriteMark::current().expect("the request's mark");
            assert!(!current.recorded());
            current.committed();
            assert!(
                WriteMark::current().unwrap().recorded(),
                "shared by its transactions"
            );
        })
        .await;
    }
}
