//! The schedule kernel, re-exported by `crate::schedule_support` for writers outside the store.
//! Billing, renewals, plan changes and quote conversion write schedules through the same
//! functions, inside the store.
use common_domain::timezone_history::TimezoneHistory;
use std::sync::Arc;

use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{PlanVersionId, QuoteId, SubscriptionId, TenantId};
use diesel_models::contract_milestones::SubscriptionMilestoneRow;
use meteroid_domain::quotes::QuoteSchedule;
use meteroid_domain::renewals::NoticeWaiver;
use meteroid_domain::subscription_changes::CancellationOutcome;
use meteroid_domain::subscription_phases::{
    DatedDiscount, DatedDiscountInput, LockInOverride, QuoteMilestone, QuoteTerm,
    SubscriptionMilestone, SubscriptionPhase, SubscriptionPhaseInput, SubscriptionTerm,
    TimelineItem, TimelineItemInput,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_domain::{CreateSubscription, CreatedSubscription, StoreResult, SubscriptionDetails};

use crate::Store;
use crate::repositories::subscriptions::CancellationEffectiveAt;
use crate::services::subscriptions::{phases, terms, timeline_items};
use crate::services::{Services, ServicesEdge, contract_milestones, plan_phases};
use crate::store::PgConn;
use scoped_futures::ScopedFutureExt;

/// The services schedules are written through.
#[derive(Clone)]
pub struct ScheduleKernel(Services);

impl ScheduleKernel {
    pub fn of(services: &ServicesEdge) -> Self {
        Self(services.services.clone())
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.0.store
    }

    /// `write` under the subscription's lock in one transaction, its state derived after it.
    pub async fn under_lock<'a, T, F>(
        &self,
        actor: &'a Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        write: F,
    ) -> StoreResult<T>
    where
        T: Send + 'a,
        F: for<'r> FnOnce(
                &'r ScheduleKernel,
                &'r mut PgConn,
                TimezoneHistory,
            ) -> scoped_futures::ScopedBoxFuture<'a, 'r, StoreResult<T>>
            + Send
            + 'a,
    {
        self.0
            .store
            .transaction(|conn| {
                async move {
                    let lock = diesel_models::subscriptions::SubscriptionRow::lock_subscription_for_update(
                        conn,
                        subscription_id,
                    )
                    .await?;
                    diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
                    let written = write(self, conn, lock.timezone_history().clone()).await?;
                    self.derive_state_tx(conn, actor, tenant_id, subscription_id)
                        .await?;
                    Ok(written)
                }
                .scope_boxed()
            })
            .await
    }

    /// Sets the phases starting after today, under the caller's lock (R-146); `calendar` is the
    /// customer's, as the lock reads it.
    pub async fn set_phases_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        timezone_history: &TimezoneHistory,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: &[SubscriptionPhaseInput],
    ) -> StoreResult<()> {
        phases::set_phases_tx(
            &self.0,
            conn,
            actor,
            timezone_history,
            tenant_id,
            subscription_id,
            input,
        )
        .await
    }

    pub async fn write_item_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        timezone_history: &TimezoneHistory,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: &TimelineItemInput,
    ) -> StoreResult<TimelineItem> {
        timeline_items::write_item_tx(
            &self.0,
            conn,
            actor,
            timezone_history,
            tenant_id,
            subscription_id,
            input,
        )
        .await
    }

    pub async fn write_discount_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        timezone_history: &TimezoneHistory,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: &DatedDiscountInput,
    ) -> StoreResult<DatedDiscount> {
        timeline_items::write_discount_tx(
            &self.0,
            conn,
            actor,
            timezone_history,
            tenant_id,
            subscription_id,
            input,
        )
        .await
    }

    pub async fn remove_item_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        timezone_history: &TimezoneHistory,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        item_id: uuid::Uuid,
    ) -> StoreResult<()> {
        timeline_items::remove_item_tx(
            &self.0,
            conn,
            actor,
            timezone_history,
            tenant_id,
            subscription_id,
            item_id,
        )
        .await
    }

    /// Writes the term as its facts; a late opt-out takes the operator's `waiver` (R-152).
    #[allow(clippy::too_many_arguments)]
    pub async fn set_term_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        timezone_history: &TimezoneHistory,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: &meteroid_domain::subscription_phases::SubscriptionTermInput,
        waiver: Option<&NoticeWaiver>,
    ) -> StoreResult<SubscriptionTerm> {
        let row = terms::set_term_waiving_tx(
            &self.0,
            conn,
            actor,
            tenant_id,
            subscription_id,
            input,
            waiver,
        )
        .await?;
        let anchor = terms::anchor_of(conn, tenant_id, subscription_id).await?;
        Ok(terms::to_domain(
            &row,
            timezone_history.day_of(common_clock::now()),
            anchor,
        ))
    }

    pub async fn derive_state_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<()> {
        self.0
            .derive_state_tx(conn, actor, tenant_id, subscription_id, common_clock::now())
            .await
            .map(drop)
    }

    /// A milestone still pending, under its customer's lock: `write`, then the milestone read.
    pub async fn with_pending_milestone<'s, W>(
        &'s self,
        tenant_id: TenantId,
        milestone_id: uuid::Uuid,
        write: W,
    ) -> StoreResult<SubscriptionMilestone>
    where
        W: for<'c> FnOnce(
                ScheduleKernel,
                &'c mut PgConn,
                SubscriptionDetails,
                SubscriptionMilestoneRow,
            ) -> scoped_futures::ScopedBoxFuture<'c, 'c, StoreResult<()>>
            + Send
            + 's,
    {
        self.0
            .with_pending_milestone(tenant_id, milestone_id, |services, conn, details, row| {
                write(ScheduleKernel(services.clone()), conn, details, row)
            })
            .await
    }

    /// Bills the milestone now, as its date has come.
    pub async fn bill_milestone_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        details: &SubscriptionDetails,
        milestone: &SubscriptionMilestoneRow,
    ) -> StoreResult<()> {
        contract_milestones::bill_milestone_tx(&self.0, conn, actor, details, milestone).await
    }

    pub async fn audit_milestone_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        details: &SubscriptionDetails,
        milestone: &SubscriptionMilestoneRow,
        metadata: serde_json::Value,
    ) -> StoreResult<()> {
        contract_milestones::audit_tx(&self.0, conn, actor, details, milestone, metadata).await
    }

    /// An operator's cancellation of a subscription its term locks, or waiving what ending it
    /// early costs (R-195).
    pub async fn cancel_overriding_lock_in(
        &self,
        actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        reason: Option<String>,
        effective_at: CancellationEffectiveAt,
        over: LockInOverride,
    ) -> StoreResult<CancellationOutcome> {
        self.0
            .cancel_subscription_overriding_lock_in(
                actor,
                subscription_id,
                tenant_id,
                reason,
                effective_at,
                over,
            )
            .await
    }
}

/// Creates the subscriptions in the caller's transaction, as a dry run: nothing is billed.
pub async fn insert_dry_run_tx(
    services: &ServicesEdge,
    conn: &mut PgConn,
    batch: Vec<CreateSubscription>,
    tenant_id: TenantId,
) -> StoreResult<Vec<CreatedSubscription>> {
    services
        .insert_subscription_batch_as_tx(Actor::System, conn, batch, tenant_id, true)
        .await
}

pub async fn list_phases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<SubscriptionPhase>> {
    phases::list_phases_tx(conn, tenant_id, subscription_id).await
}

pub async fn project_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    months: u32,
) -> StoreResult<meteroid_domain::timeline::Projection> {
    crate::services::timeline::project_tx(conn, tenant_id, subscription_id, months).await
}

pub async fn value_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    from: NaiveDate,
    until: NaiveDate,
) -> StoreResult<meteroid_domain::timeline::Projection> {
    crate::services::timeline::value_tx(conn, tenant_id, subscription_id, from, until).await
}

/// A version's template checked as a subscription to it would bill it, seat names resolved and
/// products to make made (R-154).
pub async fn check_template_tx(
    store: &Store,
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    template: &mut [PlanPhaseTemplate],
) -> StoreResult<()> {
    plan_phases::check_template_tx(store, conn, tenant_id, plan_version_id, template).await
}

/// A term checked against the version's fees: its length and renewal on each of their periods.
pub async fn check_version_term_tx(
    store: &Store,
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    term: &QuoteTerm,
) -> StoreResult<()> {
    plan_phases::check_version_term_tx(store, conn, tenant_id, plan_version_id, term).await
}

pub async fn lock_draft_quote_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    what: &str,
) -> StoreResult<()> {
    plan_phases::lock_draft_tx(conn, tenant_id, quote_id, what).await
}

pub async fn quote_phases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Vec<PlanPhaseTemplate>> {
    plan_phases::quote_phases_tx(conn, tenant_id, quote_id).await
}

/// Writes a quote's phases and term as the subscription it converts to bills them (R-155).
pub async fn write_quote_schedule_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    schedule: QuoteSchedule,
) -> StoreResult<QuoteSchedule> {
    plan_phases::write_quote_schedule_tx(conn, tenant_id, quote_id, schedule).await
}

pub async fn quote_milestones_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Vec<QuoteMilestone>> {
    contract_milestones::quote_milestones_tx(conn, tenant_id, quote_id).await
}

pub async fn replace_quote_milestones_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    milestones: &[QuoteMilestone],
) -> StoreResult<()> {
    contract_milestones::replace_quote_milestones_tx(conn, tenant_id, quote_id, milestones).await
}

/// The quote's document written again: what a recipient signs states its schedule.
pub async fn refresh_quote_document_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<()> {
    crate::repositories::quote_signing::refresh_quote_document_tx(conn, tenant_id, quote_id)
        .await
        .map(drop)
}

pub fn milestone_of(row: SubscriptionMilestoneRow) -> SubscriptionMilestone {
    contract_milestones::milestone_of(row)
}
