//! What a tenant may newly write of a schedule, as the edition's module decides it: phases, a
//! contract term and what the term enforces. A plan version's stored template and default term,
//! and billing what is stored, never ask.
use std::sync::Arc;

use common_domain::ids::{OrganizationId, TenantId};
use tonic::Status;

use crate::features::{Entitlements, ensure_phase_minimums_allowed};
use meteroid_domain::subscription_phases::PhaseTerms;
use meteroid_domain::trial_offers::PlanPhaseTemplate;

pub const PHASES_UNAVAILABLE: &str = "Phases are not available.";
pub const TERMS_UNAVAILABLE: &str = "Contract terms are not available.";
pub const ENFORCED_TERMS_UNAVAILABLE: &str =
    "Lock-ins and early-termination fees are not available.";

/// What a write introduces: its own phases, its own term, a term binding past its dates.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScheduleAsk {
    pub phases: bool,
    pub term: bool,
    pub enforced: bool,
}

impl ScheduleAsk {
    pub fn of_term(term: Option<&meteroid_domain::subscription_phases::QuoteTerm>) -> Self {
        Self {
            phases: false,
            term: term.is_some(),
            enforced: term.is_some_and(|term| !term.cancellation.is_anytime()),
        }
    }

    pub fn of_quote(schedule: &meteroid_domain::quotes::QuoteSchedule) -> Self {
        Self {
            phases: !schedule.phases.is_empty(),
            ..Self::of_term(schedule.term.as_ref())
        }
    }

    pub fn any(self) -> bool {
        self.phases || self.term || self.enforced
    }
}

/// Refuses only a write that introduces what it asks. Core's refuses them all.
#[async_trait::async_trait]
pub trait ScheduleWrites: Send + Sync {
    async fn ensure_schedule(
        &self,
        _organization_id: OrganizationId,
        _tenant_id: TenantId,
        ask: ScheduleAsk,
    ) -> Result<(), Status> {
        refuse(ask)
    }
}

pub fn refuse(ask: ScheduleAsk) -> Result<(), Status> {
    let refused = if ask.phases {
        PHASES_UNAVAILABLE
    } else if ask.enforced {
        ENFORCED_TERMS_UNAVAILABLE
    } else if ask.term {
        TERMS_UNAVAILABLE
    } else {
        return Ok(());
    };
    Err(Status::permission_denied(refused))
}

pub struct CoreScheduleWrites;

impl ScheduleWrites for CoreScheduleWrites {}

pub fn core_schedule_writes() -> Arc<dyn ScheduleWrites> {
    Arc::new(CoreScheduleWrites)
}

/// A quote's schedule: what it introduces asked of `writes`, a phase minimum not in `stored`
/// of `minimum_commitments`.
pub async fn ensure_quote_schedule(
    writes: &dyn ScheduleWrites,
    resolver: &dyn Entitlements,
    organization_id: OrganizationId,
    tenant_id: TenantId,
    schedule: Option<&meteroid_domain::quotes::QuoteSchedule>,
    stored: &[PlanPhaseTemplate],
) -> Result<(), Status> {
    let Some(schedule) = schedule else {
        return Ok(());
    };
    let kept: Vec<&PhaseTerms> = stored.iter().map(|phase| &phase.terms).collect();
    ensure_phase_minimums_allowed(
        resolver,
        organization_id,
        tenant_id,
        &schedule
            .phases
            .iter()
            .map(|phase| &phase.terms)
            .collect::<Vec<_>>(),
        &kept,
    )
    .await?;
    writes
        .ensure_schedule(organization_id, tenant_id, ScheduleAsk::of_quote(schedule))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[tokio::test]
    async fn core_refuses_what_a_write_introduces_only() {
        let core = CoreScheduleWrites;
        let (org, tenant) = (OrganizationId::new(), TenantId::new());
        assert!(
            core.ensure_schedule(org, tenant, ScheduleAsk::default())
                .await
                .is_ok()
        );
        for (ask, message) in [
            (
                ScheduleAsk {
                    phases: true,
                    ..ScheduleAsk::default()
                },
                PHASES_UNAVAILABLE,
            ),
            (
                ScheduleAsk {
                    term: true,
                    ..ScheduleAsk::default()
                },
                TERMS_UNAVAILABLE,
            ),
            (
                ScheduleAsk {
                    term: true,
                    enforced: true,
                    ..ScheduleAsk::default()
                },
                ENFORCED_TERMS_UNAVAILABLE,
            ),
        ] {
            let refused = core.ensure_schedule(org, tenant, ask).await.unwrap_err();
            assert_eq!(refused.code(), tonic::Code::PermissionDenied);
            assert_eq!(refused.message(), message);
        }
    }
}
