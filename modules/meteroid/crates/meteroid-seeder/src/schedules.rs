//! Schedules written as given, for seeded scenarios and test fixtures: a plan version's template
//! and default term as rows, a subscription's phases and term through the store's schedule
//! kernel, as billing reads them.
use common_domain::actor::Actor;
use common_domain::ids::{PlanVersionId, SubscriptionId, TenantId};
use diesel_models::trial_offers::{PlanVersionPhaseRow, PlanVersionTermRow};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscription_phases::{
    QuoteTerm, SubscriptionPhase, SubscriptionPhaseInput, SubscriptionTerm, SubscriptionTermInput,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_store::Services;
use meteroid_store::schedule_support::{self as kernel, ScheduleKernel};
use scoped_futures::ScopedFutureExt;

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

/// Replaces the version's template, checked as a subscription to it bills it.
pub async fn write_plan_version_phases(
    services: &Services,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    phases: Vec<PlanPhaseTemplate>,
) -> StoreResult<Vec<PlanPhaseTemplate>> {
    let store = ScheduleKernel::of(services).store().clone();
    store
        .transaction(|conn| {
            let store = &store;
            async move {
                let mut phases = phases;
                kernel::check_template_tx(store, conn, tenant_id, plan_version_id, &mut phases)
                    .await?;
                let now = common_clock::now().naive_utc();
                let mut rows = Vec::with_capacity(phases.len());
                for (seq, phase) in phases.iter().enumerate() {
                    rows.push(PlanVersionPhaseRow {
                        id: uuid::Uuid::now_v7(),
                        tenant_id,
                        plan_version_id,
                        seq: i32::try_from(seq).unwrap_or(i32::MAX),
                        offset_months: i32::try_from(phase.offset_months).unwrap_or(i32::MAX),
                        label: phase.label.clone(),
                        terms: serde_json::to_value(&phase.terms).map_err(|error| {
                            Report::new(StoreError::SerdeError("phase terms".into(), error))
                        })?,
                        created_at: now,
                    });
                }
                db(PlanVersionPhaseRow::replace_for_version(
                    conn,
                    &tenant_id,
                    plan_version_id,
                    &rows,
                )
                .await)?;
                Ok(phases)
            }
            .scope_boxed()
        })
        .await
}

/// Replaces the version's default term, or removes it.
pub async fn write_plan_version_term(
    services: &Services,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    term: Option<QuoteTerm>,
) -> StoreResult<Option<QuoteTerm>> {
    let mut conn = ScheduleKernel::of(services).store().get_conn().await?;
    let row = term.as_ref().map(|term| {
        let (cancellation, fee_subunit, fee_percent) = term.cancellation.columns();
        PlanVersionTermRow {
            plan_version_id,
            tenant_id,
            term_months: i32::try_from(term.term_months).unwrap_or(i32::MAX),
            auto_renew: term.auto_renew,
            renewal_months: i32::try_from(term.renewal_months).unwrap_or(i32::MAX),
            notice_days: i32::try_from(term.notice_days).unwrap_or(i32::MAX),
            uplift_percent: term.uplift_percent,
            cancellation,
            termination_fee_subunit: fee_subunit,
            termination_fee_percent: fee_percent,
            updated_at: common_clock::now().naive_utc(),
        }
    });
    db(PlanVersionTermRow::replace(&mut conn, tenant_id, plan_version_id, row.as_ref()).await)?;
    Ok(term)
}

pub async fn write_subscription_term(
    services: &Services,
    actor: Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    input: SubscriptionTermInput,
) -> StoreResult<SubscriptionTerm> {
    let actor = &actor;
    let input = &input;
    ScheduleKernel::of(services)
        .under_lock(
            actor,
            tenant_id,
            subscription_id,
            |kernel, conn, timezone_history| {
                async move {
                    kernel
                        .set_term_tx(
                            conn,
                            actor,
                            &timezone_history,
                            tenant_id,
                            subscription_id,
                            input,
                            None,
                        )
                        .await
                }
                .scope_boxed()
            },
        )
        .await
}

pub async fn write_subscription_phases(
    services: &Services,
    actor: Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    phases: Vec<SubscriptionPhaseInput>,
) -> StoreResult<Vec<SubscriptionPhase>> {
    let actor = &actor;
    let phases = &phases;
    ScheduleKernel::of(services)
        .under_lock(
            actor,
            tenant_id,
            subscription_id,
            |kernel, conn, timezone_history| {
                async move {
                    kernel
                        .set_phases_tx(
                            conn,
                            actor,
                            &timezone_history,
                            tenant_id,
                            subscription_id,
                            phases,
                        )
                        .await?;
                    kernel::list_phases_tx(conn, tenant_id, subscription_id).await
                }
                .scope_boxed()
            },
        )
        .await
}
