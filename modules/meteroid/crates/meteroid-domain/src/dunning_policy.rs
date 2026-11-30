//! A tenant's automatic payment retries. Written by the EE dunning module; without one, core
//! retries after 3, 5 and 7 days and leaves the invoice in collection.
use crate::StoreResult;
use crate::errors::StoreError;
use chrono::{DateTime, Utc};
use common_domain::ids::TenantId;
use diesel_models::dunning_policy::DunningPolicyRow;
use diesel_models::enums::DunningExhaustedActionEnum;
use error_stack::Report;

pub const DEFAULT_RETRY_DAYS: [u32; 3] = [3, 5, 7];
pub const MAX_RETRIES: usize = 8;
pub const MAX_RETRY_DELAY_DAYS: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExhaustedAction {
    /// The invoice stays due, for a human or the customer to collect.
    #[default]
    None,
    /// The subscription is cancelled at once; the invoice stays due.
    CancelSubscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DunningPolicy {
    /// Days to wait before each successive retry; its length is the retry budget.
    pub retry_days: Vec<u32>,
    pub exhausted_action: ExhaustedAction,
}

impl Default for DunningPolicy {
    fn default() -> Self {
        Self {
            retry_days: DEFAULT_RETRY_DAYS.to_vec(),
            exhausted_action: ExhaustedAction::None,
        }
    }
}

impl From<DunningPolicyRow> for DunningPolicy {
    fn from(row: DunningPolicyRow) -> Self {
        Self {
            retry_days: row
                .retry_days
                .into_iter()
                .flatten()
                .filter_map(|days| u32::try_from(days).ok())
                .collect(),
            // A tenant that lost the dunning module keeps its retries, not its cancellations.
            exhausted_action: match row.exhausted_action {
                DunningExhaustedActionEnum::CancelSubscription if row.gate_open => {
                    ExhaustedAction::CancelSubscription
                }
                DunningExhaustedActionEnum::None
                | DunningExhaustedActionEnum::CancelSubscription => ExhaustedAction::None,
            },
        }
    }
}

impl DunningPolicy {
    /// The tenant's policy: the default without a row.
    pub async fn of_tenant(
        conn: &mut diesel_models::PgConn,
        tenant_id: TenantId,
    ) -> StoreResult<Self> {
        Ok(Self::of_tenant_held(conn, tenant_id).await?.0)
    }

    /// The tenant's policy, and whether the cancellation it saved waits for its gate to reopen.
    pub async fn of_tenant_held(
        conn: &mut diesel_models::PgConn,
        tenant_id: TenantId,
    ) -> StoreResult<(Self, bool)> {
        let row = DunningPolicyRow::find(conn, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let held = row.as_ref().is_some_and(|row| {
            row.exhausted_action == DunningExhaustedActionEnum::CancelSubscription && !row.gate_open
        });
        Ok((row.map(Into::into).unwrap_or_default(), held))
    }

    /// The policy as the tenant saved it, a cancellation its closed gate holds included: what its
    /// settings show and save back.
    pub fn as_saved(row: DunningPolicyRow) -> Self {
        Self::from(DunningPolicyRow {
            gate_open: true,
            ..row
        })
    }

    /// How long a hard-declined invoice waits for a new card before the cancel policy applies:
    /// as long as the retries would have taken. `None` when the policy keeps the subscription.
    pub fn hard_decline_grace_days(&self) -> Option<u32> {
        (self.exhausted_action == ExhaustedAction::CancelSubscription
            && !self.retry_days.is_empty())
        .then(|| self.retry_days.iter().sum())
    }

    /// The delay before retry `attempt` (1-based), or `None` once the budget is spent.
    pub fn delay_before(&self, attempt: u32) -> Option<u32> {
        self.retry_days
            .get(attempt.saturating_sub(1) as usize)
            .copied()
    }
}

impl DunningPolicy {
    /// The retries still to come once `failed` automatic attempts failed, the next one due at
    /// `next_at`: each further one waits its delay after the one before fails.
    pub fn retries_from(&self, failed: u32, next_at: DateTime<Utc>) -> Vec<DateTime<Utc>> {
        let mut planned = vec![next_at];
        let mut at = next_at;
        let mut attempt = failed + 1;
        while let Some(days) = self.delay_before(attempt) {
            at += chrono::Duration::days(i64::from(days));
            planned.push(at);
            attempt += 1;
        }
        planned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn day(d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, d, 9, 0, 0).unwrap()
    }

    #[test]
    fn a_closed_gate_keeps_the_retries_and_drops_the_cancellation() {
        use common_domain::ids::BaseId;
        let row = |gate_open| DunningPolicyRow {
            tenant_id: TenantId::new(),
            retry_days: vec![Some(1), Some(2)],
            exhausted_action: DunningExhaustedActionEnum::CancelSubscription,
            updated_at: DateTime::default(),
            gate_open,
        };
        let open: DunningPolicy = row(true).into();
        assert_eq!(open.exhausted_action, ExhaustedAction::CancelSubscription);
        let closed: DunningPolicy = row(false).into();
        assert_eq!(closed.exhausted_action, ExhaustedAction::None);
        assert_eq!(closed.retry_days, vec![1, 2]);
        assert_eq!(closed.hard_decline_grace_days(), None);
    }

    #[test]
    fn the_retries_left_follow_the_ladder_from_the_next_one() {
        let policy = DunningPolicy::default();
        assert_eq!(
            policy.retries_from(1, day(4)),
            vec![day(4), day(9), day(16)]
        );
        assert_eq!(policy.retries_from(2, day(9)), vec![day(9), day(16)]);
        assert_eq!(policy.retries_from(3, day(16)), vec![day(16)]);
    }
}
