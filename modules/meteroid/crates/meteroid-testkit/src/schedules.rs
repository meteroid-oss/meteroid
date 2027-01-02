//! Schedules written as test fixtures through the store's schedule kernel, on a draft quote, a
//! plan version or a subscription under its lock.
use common_domain::actor::Actor;
use common_domain::ids::{PlanVersionId, QuoteId, SubscriptionId, TenantId};
use diesel_models::trial_offers::QuoteTermRow;
use meteroid_domain::StoreResult;
use meteroid_domain::quotes::QuoteSchedule;
use meteroid_domain::renewals::NoticeWaiver;
use meteroid_domain::subscription_phases::{
    DatedDiscount, DatedDiscountInput, QuoteMilestone, QuoteTerm, SubscriptionPhase,
    SubscriptionPhaseInput, SubscriptionTerm, SubscriptionTermInput, TimelineItem,
    TimelineItemInput,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_seeder::schedules;
use meteroid_store::Services;
use meteroid_store::schedule_support::{self as kernel, ScheduleKernel};
use scoped_futures::ScopedFutureExt;

#[async_trait::async_trait]
pub trait ScheduleFixtures {
    async fn set_subscription_phases(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        phases: Vec<SubscriptionPhaseInput>,
    ) -> StoreResult<Vec<SubscriptionPhase>>;

    async fn set_subscription_term(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: SubscriptionTermInput,
    ) -> StoreResult<SubscriptionTerm>;

    async fn set_subscription_term_waiving_notice(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: SubscriptionTermInput,
        waiver: NoticeWaiver,
    ) -> StoreResult<SubscriptionTerm>;

    async fn add_timeline_item(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: TimelineItemInput,
    ) -> StoreResult<TimelineItem>;

    async fn add_dated_discount(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: DatedDiscountInput,
    ) -> StoreResult<DatedDiscount>;

    async fn remove_timeline_item(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        item_id: uuid::Uuid,
    ) -> StoreResult<()>;

    async fn set_plan_version_phases(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        phases: Vec<PlanPhaseTemplate>,
    ) -> StoreResult<Vec<PlanPhaseTemplate>>;

    async fn set_plan_version_term(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        term: Option<QuoteTerm>,
    ) -> StoreResult<Option<QuoteTerm>>;

    async fn set_quote_phases(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        phases: Vec<PlanPhaseTemplate>,
    ) -> StoreResult<Vec<PlanPhaseTemplate>>;

    async fn set_quote_term(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        term: Option<QuoteTerm>,
    ) -> StoreResult<Option<QuoteTerm>>;

    async fn set_quote_milestones(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        milestones: Vec<QuoteMilestone>,
    ) -> StoreResult<Vec<QuoteMilestone>>;
}

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

async fn write_quote(
    services: &Services,
    tenant_id: TenantId,
    quote_id: QuoteId,
    phases: Option<Vec<PlanPhaseTemplate>>,
    term: Option<Option<QuoteTerm>>,
) -> StoreResult<QuoteSchedule> {
    let store = ScheduleKernel::of(services).store().clone();
    let written = store
        .transaction(|conn| {
            async move {
                let what = if phases.is_some() {
                    "phases are"
                } else {
                    "term is"
                };
                kernel::lock_draft_quote_tx(conn, tenant_id, quote_id, what).await?;
                let phases = match phases {
                    Some(phases) => phases,
                    None => kernel::quote_phases_tx(conn, tenant_id, quote_id).await?,
                };
                let term = match term {
                    Some(term) => term,
                    None => db(QuoteTermRow::find(conn, tenant_id, quote_id).await)?
                        .as_ref()
                        .map(QuoteTerm::from_row),
                };
                let written = kernel::write_quote_schedule_tx(
                    conn,
                    tenant_id,
                    quote_id,
                    QuoteSchedule { phases, term },
                )
                .await?;
                kernel::refresh_quote_document_tx(conn, tenant_id, quote_id).await?;
                Ok(written)
            }
            .scope_boxed()
        })
        .await?;
    services
        .refresh_quote_contract_value(tenant_id, quote_id)
        .await?;
    Ok(written)
}

#[async_trait::async_trait]
impl ScheduleFixtures for Services {
    async fn set_subscription_phases(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        phases: Vec<SubscriptionPhaseInput>,
    ) -> StoreResult<Vec<SubscriptionPhase>> {
        schedules::write_subscription_phases(self, actor, tenant_id, subscription_id, phases).await
    }

    async fn set_subscription_term(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: SubscriptionTermInput,
    ) -> StoreResult<SubscriptionTerm> {
        schedules::write_subscription_term(self, actor, tenant_id, subscription_id, input).await
    }

    async fn set_subscription_term_waiving_notice(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: SubscriptionTermInput,
        waiver: NoticeWaiver,
    ) -> StoreResult<SubscriptionTerm> {
        let (actor, input, waiver) = (&actor, &input, &waiver);
        ScheduleKernel::of(self)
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
                                Some(waiver),
                            )
                            .await
                    }
                    .scope_boxed()
                },
            )
            .await
    }

    async fn add_timeline_item(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: TimelineItemInput,
    ) -> StoreResult<TimelineItem> {
        let (actor, input) = (&actor, &input);
        ScheduleKernel::of(self)
            .under_lock(
                actor,
                tenant_id,
                subscription_id,
                |kernel, conn, timezone_history| {
                    async move {
                        kernel
                            .write_item_tx(
                                conn,
                                actor,
                                &timezone_history,
                                tenant_id,
                                subscription_id,
                                input,
                            )
                            .await
                    }
                    .scope_boxed()
                },
            )
            .await
    }

    async fn add_dated_discount(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        input: DatedDiscountInput,
    ) -> StoreResult<DatedDiscount> {
        let (actor, input) = (&actor, &input);
        ScheduleKernel::of(self)
            .under_lock(
                actor,
                tenant_id,
                subscription_id,
                |kernel, conn, timezone_history| {
                    async move {
                        kernel
                            .write_discount_tx(
                                conn,
                                actor,
                                &timezone_history,
                                tenant_id,
                                subscription_id,
                                input,
                            )
                            .await
                    }
                    .scope_boxed()
                },
            )
            .await
    }

    async fn remove_timeline_item(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        item_id: uuid::Uuid,
    ) -> StoreResult<()> {
        let actor = &actor;
        ScheduleKernel::of(self)
            .under_lock(
                actor,
                tenant_id,
                subscription_id,
                |kernel, conn, timezone_history| {
                    async move {
                        kernel
                            .remove_item_tx(
                                conn,
                                actor,
                                &timezone_history,
                                tenant_id,
                                subscription_id,
                                item_id,
                            )
                            .await
                    }
                    .scope_boxed()
                },
            )
            .await
    }

    async fn set_plan_version_phases(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        phases: Vec<PlanPhaseTemplate>,
    ) -> StoreResult<Vec<PlanPhaseTemplate>> {
        schedules::write_plan_version_phases(self, tenant_id, plan_version_id, phases).await
    }

    async fn set_plan_version_term(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        term: Option<QuoteTerm>,
    ) -> StoreResult<Option<QuoteTerm>> {
        schedules::write_plan_version_term(self, tenant_id, plan_version_id, term).await
    }

    async fn set_quote_phases(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        phases: Vec<PlanPhaseTemplate>,
    ) -> StoreResult<Vec<PlanPhaseTemplate>> {
        Ok(write_quote(self, tenant_id, quote_id, Some(phases), None)
            .await?
            .phases)
    }

    async fn set_quote_term(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        term: Option<QuoteTerm>,
    ) -> StoreResult<Option<QuoteTerm>> {
        Ok(write_quote(self, tenant_id, quote_id, None, Some(term))
            .await?
            .term)
    }

    async fn set_quote_milestones(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        milestones: Vec<QuoteMilestone>,
    ) -> StoreResult<Vec<QuoteMilestone>> {
        let store = ScheduleKernel::of(self).store().clone();
        let milestones = store
            .transaction(|conn| {
                async move {
                    kernel::lock_draft_quote_tx(conn, tenant_id, quote_id, "payment schedule is")
                        .await?;
                    kernel::replace_quote_milestones_tx(conn, tenant_id, quote_id, &milestones)
                        .await?;
                    kernel::refresh_quote_document_tx(conn, tenant_id, quote_id).await?;
                    kernel::quote_milestones_tx(conn, tenant_id, quote_id).await
                }
                .scope_boxed()
            })
            .await?;
        self.refresh_quote_contract_value(tenant_id, quote_id)
            .await?;
        Ok(milestones)
    }
}
