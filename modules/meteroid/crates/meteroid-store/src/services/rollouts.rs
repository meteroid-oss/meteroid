//! The rollout engine (ADR-0026): what a rollout proposes for one subscription, read on its live
//! facts, and its write under the subscription's lock, verified against what was planned.
//! The rollouts module orchestrates; billing decisions are made here, next to the phases.
use std::sync::Arc;

use chrono::{Datelike, Months, NaiveDate, NaiveTime};
use common_domain::actor::Actor;
use common_domain::ids::{PlanVersionId, SubscriptionId, SubscriptionPhaseId, TenantId};
use diesel_models::PgConn;
use diesel_models::plans::PlanRow;
use diesel_models::subscription_components::SubscriptionComponentRow;
use diesel_models::subscription_phases::{SubscriptionPhaseRow, SubscriptionTermRow};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use rust_decimal::Decimal;
use scoped_futures::{ScopedBoxFuture, ScopedFutureExt};

use crate::Store;
use crate::repositories::SubscriptionInterface;
use crate::services::subscriptions::phases::{self, RowFees, list_phases_tx};
use crate::services::subscriptions::plan_change::{
    ListedFee, fixed_fee_cadence, listed_fees_tx, sells_in_currency,
};
use crate::services::subscriptions::terms;
use crate::services::timeline::project_tx;
use crate::services::{Services, ServicesEdge};
use meteroid_domain::StoreResult;
use meteroid_domain::enums::{BillingPeriodEnum, ScheduledEventTypeEnum, SubscriptionStatusEnum};
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::OptionChoice;
use meteroid_domain::rollouts::{
    Adjustment, ChangeState, ContractCap, LineChange, Outcome, Prepared, PriceBasis, PriceLine,
    Proposal, ProposedPhase, RolloutChange, RolloutSettings, SaleFacts, Segment, Track, any_rise,
    capped, indexed, midpoint, negotiated_price, segment_of, self_serve_track, uplifted,
};
use meteroid_domain::subscription_components::{SubscriptionComponent, SubscriptionFee};
use meteroid_domain::subscription_phases::{
    PhaseComponent, PhasePlan, PhaseTerms, SubscriptionPhaseInput, precision_of, price_of,
};
use meteroid_domain::timeline::Projection;

/// What a rollout asks of one subscription.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    pub rollout_id: uuid::Uuid,
    pub change: &'a RolloutChange,
    pub settings: &'a RolloutSettings,
    /// The plan it moves the subscriptions of.
    pub source_plan_id: common_domain::ids::PlanId,
    /// The versions it moves from; empty: any of the source plan's but the target.
    pub sources: &'a [PlanVersionId],
    /// The segment set by hand.
    pub segment: Option<Segment>,
    /// The owner's prices and date.
    pub adjustment: Option<&'a Adjustment>,
}

#[derive(Debug, Clone)]
pub enum WriteOutcome {
    Written(Box<Proposal>),
    /// Prepared again, it differs from what was planned: nothing written.
    Changed(String),
    LeftOut(String),
    Blocked(String),
}

/// The rollout engine over the store's services.
#[derive(Clone)]
pub struct RolloutEngine(Services);

impl RolloutEngine {
    pub fn of(services: &ServicesEdge) -> Self {
        Self(services.services.clone())
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.0.store
    }

    /// What `ask` proposes for the subscription, read on its live facts; nothing is written.
    pub async fn prepare(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        ask: Ask<'_>,
    ) -> StoreResult<Prepared> {
        let today = common_clock::now().date_naive();
        let mut conn = self.0.store.get_conn().await?;
        let context =
            match load_context(&self.0, &mut conn, tenant_id, subscription_id, ask, today).await? {
                Loaded::Skip(prepared) => return Ok(prepared),
                Loaded::Context(context) => context,
            };
        let context = *context;
        let first = match plan(&mut conn, &self.0, &context, ask, today, None).await? {
            Ok(draft) => draft,
            Err(outcome) => return Ok(context.prepared(outcome)),
        };
        let before = project_tx(&mut conn, tenant_id, subscription_id, first.horizon).await?;
        let first = match self
            .measured(tenant_id, subscription_id, &before, first)
            .await?
        {
            Ok(proposal) => proposal,
            Err(refusal) => return Ok(context.prepared(Outcome::Blocked(refusal))),
        };
        let track = match (
            &context.contract,
            context.protected(ask),
            first.before,
            first.after,
        ) {
            (None, true, Some(b), Some(a)) => self_serve_track(
                b,
                a,
                any_rise(&first.proposal.lines),
                ask.settings,
                first.can_ramp,
            ),
            _ => first.proposal.track,
        };
        if track == first.proposal.track {
            return Ok(context.ready(first.proposal));
        }
        let second = match plan(&mut conn, &self.0, &context, ask, today, Some(track)).await? {
            Ok(draft) => draft,
            Err(outcome) => return Ok(context.prepared(outcome)),
        };
        let before = project_tx(&mut conn, tenant_id, subscription_id, second.horizon).await?;
        match self
            .measured(tenant_id, subscription_id, &before, second)
            .await?
        {
            Ok(proposal) => Ok(context.ready(proposal.proposal)),
            Err(refusal) => Ok(context.prepared(Outcome::Blocked(refusal))),
        }
    }

    /// The draft's writes applied in a transaction rolled back, and its amounts read from the
    /// projections without and with them.
    async fn measured(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        before: &Projection,
        mut draft: Draft,
    ) -> StoreResult<Result<Draft, String>> {
        let mut after = None;
        let horizon = draft.horizon;
        let rolled_back = self
            .0
            .store
            .transaction(|conn| {
                let draft = &draft;
                let after = &mut after;
                async move {
                    SubscriptionRow::lock_subscription_for_update(conn, subscription_id).await?;
                    apply_tx(
                        &self.0,
                        conn,
                        &Actor::System,
                        tenant_id,
                        subscription_id,
                        draft,
                        None,
                    )
                    .await?;
                    *after = Some(project_tx(conn, tenant_id, subscription_id, horizon).await?);
                    Err::<(), _>(Report::new(StoreError::FailedPrecondition(
                        "a rollout preview is rolled back".into(),
                    )))
                }
                .scope_boxed()
            })
            .await;
        let Some(after) = after else {
            return match rolled_back {
                Err(error) => match error.current_context() {
                    StoreError::InvalidArgument(message)
                    | StoreError::Conflict(message)
                    | StoreError::FailedPrecondition(message) => Ok(Err(message.clone())),
                    _ => Err(error),
                },
                Ok(()) => Err(Report::new(StoreError::FailedPrecondition(
                    "a rollout preview was not rolled back".into(),
                ))),
            };
        };
        let months = draft.proposal.period_months;
        draft.before = period_amount(before, draft.proposal.effective, months);
        draft.after = period_amount(&after, draft.proposal.effective, months);
        draft.proposal.before = draft.before;
        draft.proposal.after = draft.after;
        draft.proposal.after_first_step = draft
            .proposal
            .ramp_from
            .and_then(|from| period_amount(&after, from, months));
        Ok(Ok(draft))
    }

    /// Prepares the subscription again under its lock and writes it when it holds `planned` (on
    /// its dates, or later ones its notice still reaches), then runs `then` with what is written
    /// in the same transaction: the caller's record commits with the write or not.
    pub async fn write<'a, F>(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        ask: Ask<'a>,
        planned: &'a Proposal,
        then: F,
    ) -> StoreResult<WriteOutcome>
    where
        F: for<'r> FnOnce(&'r mut PgConn, &'r Proposal) -> ScopedBoxFuture<'a, 'r, StoreResult<()>>
            + Send
            + 'a,
    {
        let services = &self.0;
        self.0
            .store
            .transaction(|conn| {
                async move {
                    let lock = SubscriptionRow::lock_subscription_for_update(conn, subscription_id)
                        .await?;
                    let today = common_clock::now().date_naive();
                    let context =
                        match load_context(services, conn, tenant_id, subscription_id, ask, today)
                            .await?
                        {
                            Loaded::Skip(prepared) => return Ok(skipped(prepared.outcome)),
                            Loaded::Context(context) => context,
                        };
                    let draft =
                        match plan(conn, services, &context, ask, today, Some(planned.track))
                            .await?
                        {
                            Ok(draft) => draft,
                            Err(outcome) => return Ok(skipped(outcome)),
                        };
                    let mut proposal = draft.proposal.clone();
                    proposal.segment = Some(context.segment);
                    if !proposal.holds_planned(planned) {
                        return Ok(WriteOutcome::Changed(proposal.difference(planned)));
                    }
                    diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
                    apply_tx(
                        services,
                        conn,
                        &actor,
                        tenant_id,
                        subscription_id,
                        &draft,
                        Some(ask.rollout_id),
                    )
                    .await?;
                    services
                        .derive_state_tx(
                            conn,
                            &actor,
                            tenant_id,
                            subscription_id,
                            common_clock::now(),
                        )
                        .await?;
                    then(conn, &proposal).await?;
                    Ok(WriteOutcome::Written(Box::new(proposal)))
                }
                .scope_boxed()
            })
            .await
    }

    /// Withdraws what the rollout wrote on the subscription and has not applied yet; `then` is
    /// told what was: all of it, a ramp's second step, or nothing as all of it applied.
    pub async fn withdraw<'a, F>(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        rollout_id: uuid::Uuid,
        then: F,
    ) -> StoreResult<()>
    where
        F: for<'r> FnOnce(&'r mut PgConn, Withdrawal) -> ScopedBoxFuture<'a, 'r, StoreResult<()>>
            + Send
            + 'a,
    {
        let services = &self.0;
        self.0
            .store
            .transaction(|conn| {
                async move {
                    let lock = SubscriptionRow::lock_subscription_for_update(conn, subscription_id)
                        .await?;
                    diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
                    let withdrawal = withdraw_tx(
                        services,
                        conn,
                        &actor,
                        tenant_id,
                        subscription_id,
                        rollout_id,
                    )
                    .await?;
                    services
                        .derive_state_tx(
                            conn,
                            &actor,
                            tenant_id,
                            subscription_id,
                            common_clock::now(),
                        )
                        .await?;
                    then(conn, withdrawal).await
                }
                .scope_boxed()
            })
            .await
    }

    /// Where what the rollout wrote stands on the subscription.
    pub async fn change_state(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        rollout_id: uuid::Uuid,
    ) -> StoreResult<ChangeState> {
        change_state_tx(conn, tenant_id, subscription_id, rollout_id).await
    }
}

fn skipped(outcome: Outcome) -> WriteOutcome {
    match outcome {
        Outcome::Ready(proposal) => WriteOutcome::Written(proposal),
        Outcome::LeftOut(reason) => WriteOutcome::LeftOut(reason),
        Outcome::Blocked(reason) => WriteOutcome::Blocked(reason),
    }
}

/// Where a subscription's rollout change stands: its live phases still ahead, or applied; a
/// contract's renewal still set by it.
pub async fn change_state_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    rollout_id: uuid::Uuid,
) -> StoreResult<ChangeState> {
    let today = common_clock::now().date_naive();
    let owned: Vec<_> = list_phases_tx(conn, tenant_id, subscription_id)
        .await?
        .into_iter()
        .filter(|phase| phase.rollout_id == Some(rollout_id))
        .collect();
    if owned.iter().any(|phase| phase.start_date > today) {
        return Ok(ChangeState::Pending);
    }
    if !owned.is_empty() {
        return Ok(ChangeState::Applied);
    }
    let term = db(SubscriptionTermRow::find(conn, &tenant_id, subscription_id).await)?;
    if term.is_some_and(|term| term.renewal_rollout_id == Some(rollout_id)) {
        return Ok(ChangeState::Pending);
    }
    Ok(ChangeState::Gone)
}

/// The phases still ahead that a rollout wrote on the subscription: the portal reads them as a
/// price change.
pub async fn pending_rollout_phases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<meteroid_domain::subscription_phases::SubscriptionPhase>> {
    let today = common_clock::now().date_naive();
    Ok(list_phases_tx(conn, tenant_id, subscription_id)
        .await?
        .into_iter()
        .filter(|phase| phase.rollout_id.is_some() && phase.start_date > today)
        .collect())
}

/// What withdrawing a rollout's change from a subscription did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withdrawal {
    /// None of it had applied: all of it withdrawn.
    Whole,
    /// A ramp's first step applied: its second withdrawn.
    SecondStep,
    /// All of it applied: nothing withdrawn.
    Applied,
}

async fn withdraw_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    rollout_id: uuid::Uuid,
) -> StoreResult<Withdrawal> {
    let today = common_clock::now().date_naive();
    let (future, past): (Vec<_>, Vec<_>) = list_phases_tx(conn, tenant_id, subscription_id)
        .await?
        .into_iter()
        .partition(|phase| phase.start_date > today);
    let applied = past
        .iter()
        .any(|phase| phase.rollout_id == Some(rollout_id));
    let partly = if applied {
        Withdrawal::SecondStep
    } else {
        Withdrawal::Whole
    };
    let term = db(SubscriptionTermRow::find(conn, &tenant_id, subscription_id).await)?;
    if term
        .as_ref()
        .is_some_and(|term| term.renewal_rollout_id == Some(rollout_id))
    {
        terms::set_renewal_terms_tx(
            services,
            conn,
            actor,
            tenant_id,
            subscription_id,
            None,
            None,
        )
        .await?;
        return Ok(partly);
    }
    if !future
        .iter()
        .any(|phase| phase.rollout_id == Some(rollout_id))
    {
        return Ok(if applied {
            Withdrawal::Applied
        } else {
            Withdrawal::Whole
        });
    }
    let kept: Vec<SubscriptionPhaseInput> = future
        .into_iter()
        .filter(|phase| phase.rollout_id != Some(rollout_id))
        .map(|phase| SubscriptionPhaseInput {
            start_date: phase.start_date,
            label: phase.label,
            terms: phase.terms,
        })
        .collect();
    phases::set_phases_tx(services, conn, actor, tenant_id, subscription_id, &kept).await?;
    Ok(partly)
}

/// What a proposal writes: its phases after those ahead, or the contract's renewal terms.
async fn apply_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    draft: &Draft,
    rollout_id: Option<uuid::Uuid>,
) -> StoreResult<()> {
    if let Some(renewal) = &draft.proposal.renewal_terms {
        terms::set_renewal_terms_tx(
            services,
            conn,
            actor,
            tenant_id,
            subscription_id,
            Some(renewal),
            rollout_id,
        )
        .await?;
        return Ok(());
    }
    let mut inputs = draft.ahead.clone();
    inputs.extend(
        draft
            .proposal
            .phases
            .iter()
            .map(|phase| SubscriptionPhaseInput {
                start_date: phase.start_date,
                label: Some(phase.label.clone()),
                terms: phase.terms.clone(),
            }),
    );
    phases::set_phases_tx(services, conn, actor, tenant_id, subscription_id, &inputs).await?;
    if let Some(rollout_id) = rollout_id {
        let starts: Vec<NaiveDate> = draft.proposal.phases.iter().map(|p| p.start_date).collect();
        let ids: Vec<SubscriptionPhaseId> = list_phases_tx(conn, tenant_id, subscription_id)
            .await?
            .into_iter()
            .filter(|phase| starts.contains(&phase.start_date) && phase.rollout_id.is_none())
            .map(|phase| phase.id)
            .collect();
        db(SubscriptionPhaseRow::stamp_rollout(conn, &ids, Some(rollout_id)).await)?;
    }
    Ok(())
}

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

/// The contract term in force on the subscription.
struct Contract {
    end: NaiveDate,
    uplift: Option<Decimal>,
    /// Its opt-out notice: the price change is told a month before that deadline at least.
    notice_days: u32,
}

struct Context {
    details: meteroid_domain::SubscriptionDetails,
    segment: Segment,
    reasons: Vec<meteroid_domain::rollouts::SegmentReason>,
    contract: Option<Contract>,
    notice_days: u32,
    plan_name: String,
}

impl Context {
    fn currency(&self) -> String {
        self.details.subscription.currency.clone()
    }

    fn prepared(&self, outcome: Outcome) -> Prepared {
        Prepared {
            segment: self.segment,
            reasons: self.reasons.clone(),
            owner: self.details.customer.owner_user_id,
            currency: self.currency(),
            outcome,
        }
    }

    fn ready(&self, mut proposal: Proposal) -> Prepared {
        proposal.segment = Some(self.segment);
        self.prepared(Outcome::Ready(Box::new(proposal)))
    }

    /// Whether the self-serve protections (pay less, ramp, delay) decide its date.
    fn protected(&self, ask: Ask<'_>) -> bool {
        self.segment == Segment::SelfServe && ask.adjustment.is_none()
    }
}

enum Loaded {
    Context(Box<Context>),
    Skip(Prepared),
}

async fn load_context(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    ask: Ask<'_>,
    today: NaiveDate,
) -> StoreResult<Loaded> {
    let details = services
        .store
        .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
        .await?;
    let plan =
        db(PlanRow::get_with_version(conn, details.subscription.plan_version_id, tenant_id).await)?;
    let term = db(SubscriptionTermRow::find(conn, &tenant_id, subscription_id).await)?;
    let anchor = terms::anchor_of(conn, tenant_id, subscription_id).await?;
    let term_in_force = term
        .as_ref()
        .map(|row| (row, terms::current_end(row, today, anchor)))
        .filter(|(_, end)| *end > today);
    let sub = &details.subscription;
    let sale = SaleFacts {
        sold_on_quote: sub.quote_id.is_some() || sub.sold_via.as_deref() == Some("QUOTE"),
        sold_by_operator: sub.sold_via.as_deref() == Some("APP"),
        sales_led_plan: plan.plan.pricing_sales_led
            || plan.plan.plan_type == diesel_models::enums::PlanTypeEnum::Custom,
        under_term: term_in_force.is_some(),
        negotiated: details.price_components.iter().any(negotiated)
            || details.minimum.as_ref().is_some_and(|m| m.is_override),
        has_owner: details.customer.owner_user_id.is_some(),
    };
    let (mut segment, reasons) = segment_of(&sale);
    if let Some(forced) = ask.segment {
        segment = forced;
    }
    let contract = term_in_force.map(|(row, end)| Contract {
        end,
        uplift: row.uplift_percent.filter(|p| !p.is_zero()),
        notice_days: u32::try_from(row.notice_days).unwrap_or_default(),
    });
    let context = Context {
        notice_days: ask.settings.notice_days,
        plan_name: plan.plan.name.clone(),
        details,
        segment,
        reasons,
        contract,
    };
    let leave = |reason: String| Ok(Loaded::Skip(context.prepared(Outcome::LeftOut(reason))));
    let sub = &context.details.subscription;
    match &sub.status {
        SubscriptionStatusEnum::Active | SubscriptionStatusEnum::TrialActive => {}
        status => {
            return leave(format!(
                "it is {}",
                status
                    .as_screaming_snake_case()
                    .to_lowercase()
                    .replace('_', " ")
            ));
        }
    }
    let version = sub.plan_version_id;
    match ask.change {
        RolloutChange::MoveTo { plan_version_id } if *plan_version_id == version => {
            return leave("it is on the target version already".into());
        }
        _ if plan.plan.id != ask.source_plan_id => {
            return leave(format!(
                "it moved to another plan since: {}",
                plan.plan.name
            ));
        }
        _ if !ask.sources.is_empty() && !ask.sources.contains(&version) => {
            return leave("it moved to another version since".into());
        }
        _ => {}
    }
    for event in &context.details.pending_events {
        let reason = match event.event_type {
            ScheduledEventTypeEnum::CancelSubscription => {
                Some(format!("it cancels on {}", day(event.scheduled_date)))
            }
            ScheduledEventTypeEnum::ApplyPlanChange if !event.timeline => Some(format!(
                "a plan change is scheduled on {}",
                day(event.scheduled_date)
            )),
            _ => None,
        };
        if let Some(reason) = reason {
            return leave(reason);
        }
    }
    if let (Some(term), Some(row)) = (&context.contract, term.as_ref()) {
        if !row.auto_renew {
            return leave(format!("it ends with its term on {}", day(term.end)));
        }
        if let Some(other) = row.renewal_rollout_id.filter(|r| *r != ask.rollout_id) {
            return leave(format!("its renewal is set by another rollout ({other})"));
        }
        if let (RolloutChange::Index { .. }, Some(uplift)) = (ask.change, term.uplift) {
            return leave(format!("its contract escalates {uplift} % at renewal"));
        }
    }
    Ok(Loaded::Context(Box::new(context)))
}

/// A fee priced by its own amount, no catalog price behind it (ADR-0022 §4).
fn negotiated(component: &SubscriptionComponent) -> bool {
    component.price_id.is_none()
        && !matches!(
            component.fee,
            SubscriptionFee::OneTime { .. } | SubscriptionFee::Credit { .. }
        )
}

fn usage(fee: &SubscriptionFee) -> bool {
    matches!(fee, SubscriptionFee::Usage { .. })
}

/// The amount a line shows: the one amount a phase prices, or a usage fee's rate per unit.
fn shown_price(fee: &SubscriptionFee) -> Option<Decimal> {
    price_of(fee).or(match fee {
        SubscriptionFee::Usage {
            model: meteroid_domain::UsagePricingModel::PerUnit { rate },
            ..
        } => Some(*rate),
        _ => None,
    })
}

/// A proposal not measured yet, and what it is written over.
struct Draft {
    proposal: Proposal,
    /// The phases ahead, written again before the proposal's.
    ahead: Vec<SubscriptionPhaseInput>,
    can_ramp: bool,
    horizon: u32,
    before: Option<i64>,
    after: Option<i64>,
}

/// A date as a reason states it to a person: "Nov 11, 2026".
pub fn day(date: NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

fn add_months(date: NaiveDate, months: u32) -> NaiveDate {
    date.checked_add_months(Months::new(months)).unwrap_or(date)
}

fn months_between(from: NaiveDate, to: NaiveDate) -> u32 {
    let months = (to.year() - from.year()) * 12 + to.month() as i32 - from.month() as i32;
    u32::try_from(months.max(0)).unwrap_or(0)
}

fn period_adverb(period: BillingPeriodEnum) -> &'static str {
    match period {
        BillingPeriodEnum::Monthly => "monthly",
        BillingPeriodEnum::Quarterly => "quarterly",
        BillingPeriodEnum::Semiannual => "every 6 months",
        BillingPeriodEnum::Annual => "yearly",
    }
}

fn cycle_months(period: BillingPeriodEnum) -> u32 {
    match period {
        BillingPeriodEnum::Monthly => 1,
        BillingPeriodEnum::Quarterly => 3,
        BillingPeriodEnum::Semiannual => 6,
        BillingPeriodEnum::Annual => 12,
    }
}

/// The plan of a proposal for `track` (or the first one the rules give): its dates on renewals,
/// its prices and what it writes. Read only.
async fn plan(
    conn: &mut PgConn,
    services: &Services,
    context: &Context,
    ask: Ask<'_>,
    today: NaiveDate,
    track: Option<Track>,
) -> StoreResult<Result<Draft, Outcome>> {
    let tenant_id = context.details.subscription.tenant_id;
    let subscription_id = context.details.subscription.id;
    let currency = context.currency();
    let precision = precision_of(&currency);
    let period_months = cycle_months(context.details.subscription.period);
    // A contract is told a month before its own opt-out deadline at least, so it can opt out; a
    // price cut needs no notice to wait for.
    let notice = i64::from(match &context.contract {
        Some(contract) => context.notice_days.max(contract.notice_days + 30),
        None => context.notice_days,
    });
    let waits = if track == Some(Track::PayLess) {
        0
    } else {
        notice
    };
    let earliest = (today + chrono::Duration::days(waits))
        .max(ask.settings.start_after.unwrap_or(today))
        .max(today + chrono::Duration::days(1));

    let loaded = phases::facts_through_ending(conn, tenant_id, subscription_id, false).await?;
    let now = today.and_time(NaiveTime::MIN).and_utc();
    let renewal_from =
        |day: NaiveDate| billing_core::evaluate::renewal_on_or_after(&loaded.facts, day, now);

    // The dates, on renewals: a contract's term end, else the first renewal after the notice.
    let (track, effective, ramp_from) = if let Some(contract) = &context.contract {
        if let Some(asked) = ask.adjustment.and_then(|a| a.effective)
            && asked != contract.end
        {
            return Ok(Err(Outcome::Blocked(format!(
                "a contract moves on its term end, {}",
                day(contract.end)
            ))));
        }
        if contract.end < earliest {
            return Ok(Err(Outcome::LeftOut(format!(
                "it renews on {}, inside the {notice}-day notice its contract needs: include it after that renewal",
                contract.end
            ))));
        }
        (Track::TermEnd, contract.end, None)
    } else {
        let asked = ask.adjustment.and_then(|a| a.effective);
        let first = match asked {
            Some(asked) => {
                if asked < earliest {
                    return Ok(Err(Outcome::Blocked(format!(
                        "{} is inside the {notice}-day notice: the first date is {}",
                        day(asked),
                        day(earliest)
                    ))));
                }
                if renewal_from(asked) != Some(asked) {
                    return Ok(Err(Outcome::Blocked(format!(
                        "{} is not a renewal of the subscription{}",
                        day(asked),
                        renewal_from(asked)
                            .map_or(String::new(), |next| format!(" (next: {})", day(next)))
                    ))));
                }
                Some(asked)
            }
            None => renewal_from(earliest),
        };
        let Some(first) = first else {
            return Ok(Err(Outcome::LeftOut(
                "it ends before its next renewal".into(),
            )));
        };
        let track = track.unwrap_or(Track::AtRenewal);
        match track {
            Track::Delayed => match renewal_from(add_months(first, ask.settings.delay_months)) {
                Some(date) => (track, date, None),
                None => {
                    return Ok(Err(Outcome::LeftOut(
                        "it ends before the delay is over".into(),
                    )));
                }
            },
            Track::Ramp => match renewal_from(first + chrono::Duration::days(1)) {
                Some(full) => (track, full, Some(first)),
                None => (Track::AtRenewal, first, None),
            },
            Track::TermEnd => (Track::AtRenewal, first, None),
            other => (other, first, None),
        }
    };
    let notice_on = (ramp_from.unwrap_or(effective) - chrono::Duration::days(notice)).max(today);

    // The fees in force on the date, as the switch maps them; a contract's, the day before its
    // renewal, whose own rows (an uplift's) the rollout's renewal replaces.
    let priced_on = match &context.contract {
        Some(_) => effective.pred_opt().unwrap_or(effective),
        None => effective,
    };
    let rows = db(SubscriptionComponentRow::list_fact_rows(conn, subscription_id).await)?;
    let in_force: Vec<SubscriptionComponentRow> = rows
        .iter()
        .filter(|row| {
            row.effective_from <= priced_on && row.effective_to.is_none_or(|to| to > priced_on)
        })
        .cloned()
        .collect();
    let fees = RowFees::on(conn, tenant_id, &in_force, priced_on).await?;
    let mut components: Vec<SubscriptionComponent> = Vec::with_capacity(in_force.len());
    for row in &in_force {
        components.push(fees.component(row)?.clone());
    }

    let cap_of = |contract: &Option<Contract>| match contract {
        Some(contract) => match ask.settings.contract_cap {
            ContractCap::ContractUplift => Some(contract.uplift.unwrap_or(Decimal::ZERO)),
            ContractCap::RolloutCap => ask.settings.cap_percent,
        },
        None => ask.settings.cap_percent,
    };
    let cap = cap_of(&context.contract);
    let as_renewal =
        context.contract.is_some() && ask.settings.contract_cap == ContractCap::ContractUplift;
    let uplift = context
        .contract
        .as_ref()
        .and_then(|contract| contract.uplift);
    let adjusted = |line: &PriceLine| {
        ask.adjustment
            .and_then(|a| a.prices.iter().find(|price| price.names(line)))
            .map(|price| price.price)
    };

    let mut lines = Vec::new();
    let mut notes = Vec::new();
    let mut ended_add_ons = Vec::new();
    let mut priced: Vec<PhaseComponent> = Vec::new();
    let mut target_plan = None;
    let mut moves_to = None;
    let mut billed_every_months = None;
    let mut list_prices: Vec<(common_domain::ids::PriceComponentId, Option<Decimal>)> = Vec::new();

    match ask.change {
        RolloutChange::MoveTo { plan_version_id } => {
            let currency = &context.details.subscription.currency;
            if !sells_in_currency(conn, &services.store, tenant_id, *plan_version_id, currency)
                .await?
            {
                return Ok(Err(Outcome::LeftOut(format!(
                    "the new version is not sold in {currency}, and a subscription never changes currency"
                ))));
            }
            let (target, offered, chosen) = match listed_fees_tx(
                conn,
                &services.store,
                tenant_id,
                &context.details,
                &components,
                *plan_version_id,
            )
            .await
            {
                Ok(listed) => listed,
                Err(error) => return Ok(Err(Outcome::Blocked(message_of(&error)))),
            };
            let source = listed_fees_tx(
                conn,
                &services.store,
                tenant_id,
                &context.details,
                &components,
                context.details.subscription.plan_version_id,
            )
            .await
            .map(|(fees, ..)| fees)
            .unwrap_or_default();
            let moved_to = chosen.as_ref().map(|chosen| chosen.option.alias.clone());
            let held = fixed_fee_cadence(&components, context.details.subscription.period);
            if let Some(period) = chosen
                .as_ref()
                .and_then(|chosen| chosen.period)
                .filter(|period| *period != held)
            {
                billed_every_months = Some(cycle_months(period));
                notes.push(format!(
                    "Bills {} instead of {}: the customer's notice says so.",
                    period_adverb(period),
                    period_adverb(held)
                ));
            }
            if let Some(note) = chosen.as_ref().and_then(|chosen| {
                option_note(
                    context
                        .details
                        .plan_option
                        .as_ref()
                        .map(|o| o.name.as_str()),
                    &chosen.option.name,
                    &chosen.choice,
                    currency,
                )
            }) {
                notes.push(note);
            }
            let target_row =
                db(PlanRow::get_with_version(conn, *plan_version_id, tenant_id).await)?;
            for fee in &target {
                let current = fee
                    .continues
                    .and_then(|id| components.iter().find(|c| c.id == id));
                let line = move_line(
                    fee,
                    current,
                    &source,
                    ask,
                    (cap, as_renewal),
                    uplift,
                    precision,
                );
                let line = match adjusted(&line) {
                    Some(price) if line.new.is_some() => PriceLine {
                        new: Some(price),
                        basis: PriceBasis::Adjusted,
                        change: if line.current == Some(price) {
                            LineChange::Kept
                        } else {
                            line.change
                        },
                        ..line
                    },
                    _ => line,
                };
                let list = price_of(&fee.fee);
                list_prices.push((fee.plan_component_id, list));
                // A negotiated price by tiers or usage cannot be carried: never reset to list.
                if price_of(&fee.fee).is_none()
                    && line.change == LineChange::Repriced
                    && ask.settings.negotiated != meteroid_domain::rollouts::NegotiatedPrices::List
                    && fee
                        .continues
                        .and_then(|id| components.iter().find(|c| c.id == id))
                        .is_some_and(negotiated)
                {
                    return Ok(Err(Outcome::LeftOut(format!(
                        "its negotiated {} is priced by tiers or usage: the move would reset it to the list price; move it by hand, or choose list prices",
                        fee.name
                    ))));
                }
                if let Some(new) = line.new
                    && list.is_some()
                    && Some(new) != list
                {
                    priced.push(PhaseComponent {
                        lineage: None,
                        plan_component: Some(fee.plan_component_id),
                        price: Some(new),
                        name: Some(fee.name.clone()),
                        ..PhaseComponent::default()
                    });
                }
                lines.push(line);
            }
            for current in components.iter().filter(|c| {
                !target.iter().any(|fee| fee.continues == Some(c.id))
                    && !matches!(c.fee, SubscriptionFee::OneTime { .. })
            }) {
                lines.push(PriceLine {
                    name: current.name.clone(),
                    plan_component_id: None,
                    lineage: Some(current.lineage()),
                    usage: usage(&current.fee),
                    current: price_of(&current.fee),
                    new: None,
                    basis: PriceBasis::Unchanged,
                    change: LineChange::Removed,
                });
            }
            ended_add_ons = context
                .details
                .add_ons
                .iter()
                .filter(|add_on| !offered.contains(&add_on.add_on_id))
                .map(|add_on| add_on.name.clone())
                .collect();
            if lines.iter().any(|line| line.usage) {
                notes.push(
                    "Usage is priced as the target lists it; the amounts leave usage aside.".into(),
                );
            }
            moves_to = Some(match &target_row.version {
                Some(version) if target_row.plan.id == context.details.subscription.plan_id => {
                    format!("v{}", version.version)
                }
                _ => target_row.plan.name.clone(),
            });
            // Named, so the move applies in the option it was priced, planned and announced in.
            target_plan = Some(PhasePlan {
                plan_version_id: *plan_version_id,
                option: moved_to,
                component_params: Vec::new(),
                name: Some(target_row.plan.name.clone()),
            });
        }
        RolloutChange::Index { percent } => {
            for component in &components {
                if matches!(
                    component.fee,
                    SubscriptionFee::OneTime { .. } | SubscriptionFee::Credit { .. }
                ) {
                    continue;
                }
                let current = price_of(&component.fee);
                let mut line = PriceLine {
                    name: component.name.clone(),
                    plan_component_id: None,
                    lineage: Some(component.lineage()),
                    usage: usage(&component.fee),
                    current,
                    new: current,
                    basis: PriceBasis::Unchanged,
                    change: LineChange::Kept,
                };
                if let Some(current) = current {
                    let (new, basis) = indexed(
                        &component.fee,
                        current,
                        *percent,
                        (cap, as_renewal),
                        precision,
                    );
                    let (new, basis) = match adjusted(&line) {
                        Some(price) => (price, PriceBasis::Adjusted),
                        None => (new, basis),
                    };
                    line.new = Some(new);
                    line.basis = basis;
                    line.change = if new == current {
                        LineChange::Kept
                    } else {
                        LineChange::Repriced
                    };
                }
                lines.push(line);
            }
            if lines.iter().any(|line| line.current.is_none()) {
                notes.push("Fees billed by usage or by tiers keep their prices.".into());
            }
        }
    }

    if target_plan.is_none() && lines.iter().all(|line| line.change != LineChange::Repriced) {
        return Ok(Err(Outcome::LeftOut(match (&context.contract, cap) {
            (Some(_), Some(cap)) if cap.is_zero() => {
                "nothing changes: its contract has no uplift to raise its prices by".into()
            }
            _ => "nothing changes: it is at these prices already".into(),
        })));
    }
    let can_ramp = lines
        .iter()
        .filter(|line| line.change == LineChange::Repriced)
        .all(|line| !line.usage && line.current.is_some() && line.new.is_some())
        && !lines
            .iter()
            .any(|line| matches!(line.change, LineChange::Added | LineChange::Removed));

    if matches!(ask.change, RolloutChange::Index { .. }) {
        priced = lines
            .iter()
            .filter_map(|line| {
                Some(PhaseComponent {
                    lineage: line.lineage,
                    plan_component: None,
                    price: Some(line.new?),
                    name: Some(line.name.clone()),
                    ..PhaseComponent::default()
                })
            })
            .collect();
    }

    let today_phases = list_phases_tx(conn, tenant_id, subscription_id).await?;
    let ahead: Vec<SubscriptionPhaseInput> = today_phases
        .iter()
        .filter(|phase| phase.start_date > today && phase.rollout_id != Some(ask.rollout_id))
        .map(|phase| SubscriptionPhaseInput {
            start_date: phase.start_date,
            label: phase.label.clone(),
            terms: phase.terms.clone(),
        })
        .collect();
    let first_date = ramp_from.unwrap_or(effective);
    if let Some(switch) = today_phases.iter().find(|phase| {
        phase.start_date > today && phase.start_date < first_date && phase.terms.plan.is_some()
    }) {
        return Ok(Err(Outcome::LeftOut(format!(
            "a phase switches its plan on {}: plan it after that",
            switch.start_date
        ))));
    }

    let label = match ask.change {
        RolloutChange::MoveTo { .. } => format!(
            "Move to {}",
            moves_to.unwrap_or_else(|| context.plan_name.clone())
        ),
        RolloutChange::Index { percent } if percent.is_sign_negative() => {
            format!("Indexation {percent} %")
        }
        RolloutChange::Index { percent } => format!("Indexation +{percent} %"),
    };
    let (phases_out, renewal_terms) = if context.contract.is_some() {
        // Terms are absolute: the renewal restates the seat floors in force, as an uplift's.
        let base =
            match terms::renewal_terms(conn, tenant_id, subscription_id, effective, Decimal::ZERO)
                .await
            {
                Ok(base) => base,
                Err(error) => return Ok(Err(Outcome::Blocked(message_of(&error)))),
            };
        let terms = PhaseTerms {
            plan: target_plan.clone(),
            components: priced.clone(),
            min_seats: base.min_seats,
            ..PhaseTerms::default()
        };
        (Vec::new(), Some(terms))
    } else {
        if let Some(late) = ahead.iter().find(|phase| phase.start_date >= first_date) {
            return Ok(Err(Outcome::LeftOut(format!(
                "it has a phase from {}: its timeline is set by hand",
                late.start_date
            ))));
        }
        let full = PhaseTerms {
            plan: target_plan.clone(),
            components: priced.clone(),
            ..PhaseTerms::default()
        };
        match ramp_from {
            Some(from) => {
                let list_of = |line: &PriceLine| match line.plan_component_id {
                    Some(id) => list_prices
                        .iter()
                        .find(|(component, _)| *component == id)
                        .and_then(|(_, list)| *list),
                    None => line.current,
                };
                let named = |line: &PriceLine, price: Decimal| PhaseComponent {
                    lineage: if target_plan.is_some() {
                        None
                    } else {
                        line.lineage
                    },
                    plan_component: line.plan_component_id,
                    price: Some(price),
                    name: Some(line.name.clone()),
                    ..PhaseComponent::default()
                };
                // The first step: half of each change, the fees off their list price stated.
                let first: Vec<PhaseComponent> = lines
                    .iter()
                    .filter(|line| !line.usage)
                    .filter_map(|line| {
                        let (current, new) = (line.current?, line.new?);
                        let price = if line.change == LineChange::Repriced {
                            midpoint(current, new, precision)
                        } else {
                            new
                        };
                        (Some(price) != list_of(line)).then(|| named(line, price))
                    })
                    .collect();
                // The second states every fee the first moved, and those off their list price:
                // a fee it left out would keep the first step's price.
                let second: Vec<PhaseComponent> = lines
                    .iter()
                    .filter(|line| !line.usage)
                    .filter_map(|line| {
                        let new = line.new?;
                        (line.change == LineChange::Repriced || Some(new) != list_of(line))
                            .then(|| named(line, new))
                    })
                    .collect();
                (
                    vec![
                        ProposedPhase {
                            start_date: from,
                            label: format!("{label} (first step)"),
                            terms: PhaseTerms {
                                plan: target_plan.clone(),
                                components: first,
                                ..PhaseTerms::default()
                            },
                        },
                        ProposedPhase {
                            start_date: effective,
                            label,
                            terms: PhaseTerms {
                                components: second,
                                ..PhaseTerms::default()
                            },
                        },
                    ],
                    None,
                )
            }
            None => (
                vec![ProposedPhase {
                    start_date: effective,
                    label,
                    terms: full,
                }],
                None,
            ),
        }
    };

    let horizon = (months_between(today, effective) + period_months + 1).clamp(1, 120);
    Ok(Ok(Draft {
        proposal: Proposal {
            track,
            effective,
            ramp_from,
            notice_on,
            lines,
            ended_add_ons,
            phases: phases_out,
            renewal_terms,
            currency,
            period_months,
            billed_every_months,
            before: None,
            after: None,
            after_first_step: None,
            notes,
            segment: None,
        },
        ahead,
        can_ramp,
        horizon,
        before: None,
        after: None,
    }))
}

/// A target's fee as the move prices it.
fn move_line(
    fee: &ListedFee,
    current: Option<&SubscriptionComponent>,
    source: &[ListedFee],
    ask: Ask<'_>,
    (cap, as_renewal): (Option<Decimal>, bool),
    uplift: Option<Decimal>,
    precision: u32,
) -> PriceLine {
    let list = price_of(&fee.fee);
    let base = PriceLine {
        name: fee.name.clone(),
        plan_component_id: Some(fee.plan_component_id),
        lineage: current.map(SubscriptionComponent::lineage),
        usage: usage(&fee.fee),
        current: current.and_then(|c| shown_price(&c.fee)),
        new: shown_price(&fee.fee),
        basis: PriceBasis::List,
        change: LineChange::Repriced,
    };
    let Some(current) = current else {
        return PriceLine {
            change: LineChange::Added,
            ..base
        };
    };
    let Some(list) = list else {
        // Priced by tiers, packages or usage: the target's structure, unchanged when the same.
        let same = serde_json::to_value(&current.fee).ok() == serde_json::to_value(&fee.fee).ok();
        return PriceLine {
            basis: match (same, usage(&fee.fee)) {
                (true, _) => PriceBasis::Unchanged,
                (false, true) => PriceBasis::List,
                (false, false) => PriceBasis::Tiered,
            },
            change: if same {
                LineChange::Kept
            } else {
                LineChange::Repriced
            },
            ..base
        };
    };
    let Some(held) = price_of(&current.fee) else {
        return base;
    };
    let (new, basis) = if negotiated(current) {
        let current_list = source
            .iter()
            .find(|listed| listed.continues == Some(current.id))
            .and_then(|listed| price_of(&listed.fee));
        negotiated_price(ask.settings.negotiated, held, current_list, list, precision)
    } else {
        (list, PriceBasis::List)
    };
    let (new, basis) = match capped(&current.fee, held, new, cap, precision, as_renewal) {
        Some(ceiling) => (ceiling, PriceBasis::Capped),
        None => (new, basis),
    };
    // A contract renews by the uplift it signed: the move raises no fee it keeps by less.
    let renewed = uplift
        .filter(|_| new >= held)
        .map(|u| uplifted(&current.fee, held, u, precision));
    let (new, basis) = match renewed {
        Some(renewed) if renewed > new => (renewed, PriceBasis::Uplifted),
        _ => (new, basis),
    };
    PriceLine {
        new: Some(new),
        basis,
        change: if new == held {
            LineChange::Kept
        } else {
            LineChange::Repriced
        },
        ..base
    }
}

fn message_of(error: &Report<StoreError>) -> String {
    match error.current_context() {
        StoreError::InvalidArgument(message)
        | StoreError::Conflict(message)
        | StoreError::FailedPrecondition(message)
        | StoreError::ValueNotFound(message) => message.clone(),
        other => other.to_string(),
    }
}

/// Last billed period's metered usage, a month: as billed, and on the proposal's rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageEstimate {
    pub before_monthly: i64,
    pub after_monthly: i64,
    pub period_start: NaiveDate,
}

#[derive(diesel::QueryableByName)]
struct LastUsage {
    #[diesel(sql_type = diesel::sql_types::Jsonb)]
    line_items: serde_json::Value,
    #[diesel(sql_type = diesel::sql_types::Text)]
    currency: String,
}

#[derive(diesel::QueryableByName)]
struct ComponentLineage {
    #[diesel(sql_type = diesel::sql_types::Uuid)]
    id: common_domain::ids::SubscriptionPriceComponentId,
    #[diesel(sql_type = diesel::sql_types::Uuid)]
    lineage: common_domain::ids::SubscriptionPriceComponentId,
}

impl RolloutEngine {
    /// The usage of its last finalized recurring invoice billed on the proposal's rates; none
    /// without usage billed, or when a rate it changes is not one amount (tiers, packages).
    pub async fn usage_estimate(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        proposal: &Proposal,
    ) -> StoreResult<Option<UsageEstimate>> {
        use diesel::OptionalExtension;
        use diesel_models::run::RunQueryDsl;
        if !proposal.lines.iter().any(|l| l.usage) {
            return Ok(None);
        }
        let mut conn = self.0.store.get_conn().await?;
        let last: Option<LastUsage> = diesel::sql_query(
            "SELECT line_items, currency FROM invoice \
             WHERE tenant_id = $1 AND subscription_id = $2 \
               AND status = 'FINALIZED' AND invoice_type = 'RECURRING' \
             ORDER BY billing_period_start DESC, invoice_date DESC LIMIT 1",
        )
        .bind::<diesel::sql_types::Uuid, _>(tenant_id)
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .get_result(&mut conn)
        .await
        .optional()
        .map_err(|e| {
            Report::<StoreError>::from(diesel_models::errors::DatabaseErrorContainer::from(e))
        })?;
        let Some(last) = last else {
            return Ok(None);
        };
        if last.currency != proposal.currency {
            return Ok(None);
        }
        let lines: Vec<meteroid_domain::invoice_lines::LineItem> =
            serde_json::from_value(last.line_items)
                .map_err(|e| Report::new(StoreError::SerdeError("invoice lines".into(), e)))?;
        // Every component it billed by, ended ones too: an invoice names the one of its time.
        let lineages: std::collections::HashMap<_, _> = diesel::sql_query(
            "SELECT id, COALESCE(lineage_id, id) AS lineage FROM subscription_component \
             WHERE subscription_id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .load::<ComponentLineage>(&mut conn)
        .await
        .map_err(|e| {
            Report::<StoreError>::from(diesel_models::errors::DatabaseErrorContainer::from(e))
        })?
        .into_iter()
        .map(|c| (c.id, c.lineage))
        .collect();
        let precision =
            meteroid_domain::constants::Currencies::resolve_currency_precision(&last.currency)
                .unwrap_or(2);
        Ok(usage_rebilled(&lines, &lineages, proposal, precision))
    }
}

/// Each usage line billed again: as it was when its rate is kept, nothing when its fee ends,
/// its quantity at the new rate when priced by one; a month of the lines' span.
fn usage_rebilled(
    lines: &[meteroid_domain::invoice_lines::LineItem],
    lineages: &std::collections::HashMap<
        common_domain::ids::SubscriptionPriceComponentId,
        common_domain::ids::SubscriptionPriceComponentId,
    >,
    proposal: &Proposal,
    precision: u8,
) -> Option<UsageEstimate> {
    let usage: Vec<_> = lines.iter().filter(|l| l.metric_id.is_some()).collect();
    let first = usage.iter().map(|l| l.start_date).min()?;
    let last = usage.iter().map(|l| l.end_date).max()?;
    let (mut before, mut after) = (0i64, 0i64);
    let scale = Decimal::from(10i64.pow(u32::from(precision)));
    for line in &usage {
        before += line.amount_subtotal;
        let priced = line
            .sub_component_id
            .and_then(|id| lineages.get(&id))
            .and_then(|lineage| {
                proposal
                    .lines
                    .iter()
                    .find(|p| p.usage && p.lineage == Some(*lineage))
            });
        after += match priced.map(|p| (p.change, p.current, p.new)) {
            None | Some((LineChange::Kept | LineChange::Added, _, _)) => line.amount_subtotal,
            Some((LineChange::Removed, _, _)) => 0,
            Some((LineChange::Repriced, Some(current), Some(new))) => {
                match (line.quantity, line.sub_lines.is_empty()) {
                    (Some(quantity), true) => {
                        i64::try_from((quantity * new * scale).round_dp_with_strategy(
                            0,
                            rust_decimal::RoundingStrategy::MidpointAwayFromZero,
                        ))
                        .ok()?
                    }
                    _ if !current.is_zero() => i64::try_from(
                        (Decimal::from(line.amount_subtotal) * new / current)
                            .round_dp_with_strategy(
                                0,
                                rust_decimal::RoundingStrategy::MidpointAwayFromZero,
                            ),
                    )
                    .ok()?,
                    _ => return None,
                }
            }
            Some((LineChange::Repriced, _, _)) => return None,
        };
    }
    let days = (last - first).num_days() + 1;
    let months = i64::max(
        1,
        (Decimal::from(days) / Decimal::new(304375, 4))
            .round()
            .try_into()
            .ok()?,
    );
    Some(UsageEstimate {
        before_monthly: before / months,
        after_monthly: after / months,
        period_start: first,
    })
}

/// The recurring amount billed for the period starting `from`, coupons taken off: each line of
/// a period starting in `[from, from + months)` net of its invoice's discount share.
fn period_amount(projection: &Projection, from: NaiveDate, months: u32) -> Option<i64> {
    if projection.until < add_months(from, months) {
        return None;
    }
    let until = add_months(from, months.max(1));
    let mut total = Decimal::ZERO;
    for invoice in &projection.invoices {
        let gross: i64 = invoice
            .lines
            .iter()
            .filter(|line| !line.commitment)
            .map(|line| line.amount)
            .sum();
        let in_period: i64 = invoice
            .lines
            .iter()
            .filter(|line| !line.commitment && line.from >= from && line.from < until)
            .map(|line| line.amount)
            .sum();
        if in_period == 0 {
            continue;
        }
        let net = if gross > 0 {
            Decimal::from(in_period) * Decimal::from(invoice.total) / Decimal::from(gross)
        } else {
            Decimal::from(in_period)
        };
        total += net;
    }
    i64::try_from(
        total.round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero),
    )
    .ok()
}

/// Why a version move changes the subscription's option, when it does: what it held is not sold
/// in its currency on the new version, so it moves to the option billing on the same period, else
/// to the new version's first.
fn option_note(
    from: Option<&str>,
    to: &str,
    choice: &OptionChoice,
    currency: &str,
) -> Option<String> {
    let moves = match from {
        Some(from) => {
            format!("Moves from {from} to {to}: the new version does not sell {from} in {currency}")
        }
        None => format!("Moves to {to}"),
    };
    match choice {
        OptionChoice::Named | OptionChoice::Kept => None,
        OptionChoice::SamePeriod => Some(format!("{moves}; {to} bills on the same period.")),
        OptionChoice::First => Some(format!(
            "{moves}; no option bills on the same period, {to} is its first in {currency}."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_says_why_its_option_changes() {
        let note = |from, choice| option_note(from, "Monthly", &choice, "EUR");
        assert_eq!(note(Some("Annual"), OptionChoice::Kept), None);
        assert_eq!(note(Some("Annual"), OptionChoice::Named), None);
        assert_eq!(
            note(Some("Quarterly"), OptionChoice::SamePeriod).as_deref(),
            Some(
                "Moves from Quarterly to Monthly: the new version does not sell Quarterly in EUR; \
                 Monthly bills on the same period."
            )
        );
        assert_eq!(
            note(Some("Quarterly"), OptionChoice::First).as_deref(),
            Some(
                "Moves from Quarterly to Monthly: the new version does not sell Quarterly in EUR; \
                 no option bills on the same period, Monthly is its first in EUR."
            )
        );
    }

    fn usage_line(
        component: common_domain::ids::SubscriptionPriceComponentId,
        quantity: Decimal,
        amount: i64,
        tiered: bool,
    ) -> meteroid_domain::invoice_lines::LineItem {
        serde_json::from_value(serde_json::json!({
            "local_id": "l",
            "name": "Tokens",
            "amount_subtotal": amount,
            "amount_total": amount,
            "quantity": quantity,
            "unit_price": null,
            "start_date": "2026-10-01",
            "end_date": "2026-10-31",
            "sub_lines": if tiered {
                serde_json::json!([{"local_id": "t", "name": "tier", "total": amount, "quantity": quantity, "unit_price": "0.001", "attributes": null}])
            } else {
                serde_json::json!([])
            },
            "is_prorated": false,
            "price_component_id": null,
            "sub_component_id": component,
            "sub_add_on_id": null,
            "product_id": null,
            "metric_id": uuid::Uuid::now_v7(),
            "description": null,
        }))
        .unwrap()
    }

    fn usage_proposal(
        lineage: common_domain::ids::SubscriptionPriceComponentId,
        change: LineChange,
        current: Option<Decimal>,
        new: Option<Decimal>,
    ) -> Proposal {
        Proposal {
            track: Track::AtRenewal,
            effective: d(2027, 1, 1),
            ramp_from: None,
            notice_on: d(2026, 12, 1),
            lines: vec![PriceLine {
                name: "Tokens".into(),
                plan_component_id: None,
                lineage: Some(lineage),
                usage: true,
                current,
                new,
                basis: PriceBasis::List,
                change,
            }],
            ended_add_ons: vec![],
            phases: vec![],
            renewal_terms: None,
            currency: "EUR".into(),
            period_months: 1,
            billed_every_months: None,
            before: None,
            after: None,
            after_first_step: None,
            notes: vec![],
            segment: None,
        }
    }

    #[test]
    fn last_months_usage_is_billed_again_on_the_new_rate() {
        use common_domain::ids::{BaseId, SubscriptionPriceComponentId};
        let (id, lineage) = (
            SubscriptionPriceComponentId::new(),
            SubscriptionPriceComponentId::new(),
        );
        let lineages = [(id, lineage)].into_iter().collect();
        let lines = vec![usage_line(id, Decimal::from(1_000_000), 100_000, false)];
        let p = usage_proposal(
            lineage,
            LineChange::Repriced,
            Some(Decimal::new(1, 3)),
            Some(Decimal::new(12, 4)),
        );
        let estimate = usage_rebilled(&lines, &lineages, &p, 2).unwrap();
        assert_eq!(
            (estimate.before_monthly, estimate.after_monthly),
            (100_000, 120_000)
        );

        // Tiers scale by the shown rate; a kept rate bills as it did; an ended fee nothing.
        let tiered = vec![usage_line(id, Decimal::from(1_000_000), 100_000, true)];
        assert_eq!(
            usage_rebilled(&tiered, &lineages, &p, 2)
                .unwrap()
                .after_monthly,
            120_000
        );
        let kept = usage_proposal(lineage, LineChange::Kept, None, None);
        assert_eq!(
            usage_rebilled(&lines, &lineages, &kept, 2)
                .unwrap()
                .after_monthly,
            100_000
        );
        let removed = usage_proposal(lineage, LineChange::Removed, None, None);
        assert_eq!(
            usage_rebilled(&lines, &lineages, &removed, 2)
                .unwrap()
                .after_monthly,
            0
        );
        // A repriced tier table has no one rate: no estimate rather than a wrong one.
        let unknown = usage_proposal(lineage, LineChange::Repriced, None, None);
        assert_eq!(usage_rebilled(&lines, &lineages, &unknown, 2), None);
    }
    use meteroid_domain::timeline::{ProjectedInvoice, ProjectedLine};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn line(from: NaiveDate, amount: i64) -> ProjectedLine {
        ProjectedLine {
            name: "Platform".into(),
            from,
            until: add_months(from, 1),
            amount,
            commitment: false,
        }
    }

    #[test]
    fn a_period_s_amount_is_net_of_its_invoice_s_discount() {
        let projection = Projection {
            until: d(2027, 4, 1),
            invoices: vec![
                ProjectedInvoice {
                    on: d(2027, 1, 1),
                    lines: vec![line(d(2026, 12, 1), 3000), line(d(2027, 1, 1), 10000)],
                    discount: 6500,
                    total: 6500,
                    committed_total: 6500,
                },
                ProjectedInvoice {
                    on: d(2027, 2, 1),
                    lines: vec![line(d(2027, 2, 1), 10000)],
                    discount: 0,
                    total: 10000,
                    committed_total: 10000,
                },
            ],
            total: 16500,
            committed_total: 16500,
        };
        assert_eq!(period_amount(&projection, d(2027, 1, 1), 1), Some(5000));
        assert_eq!(period_amount(&projection, d(2027, 2, 1), 1), Some(10000));
        assert_eq!(
            period_amount(&projection, d(2027, 4, 1), 1),
            None,
            "past the projection"
        );
    }

    #[test]
    fn months_are_counted_by_calendar_month() {
        assert_eq!(months_between(d(2026, 11, 28), d(2027, 1, 1)), 2);
        assert_eq!(months_between(d(2026, 11, 28), d(2026, 11, 30)), 0);
    }
}

/// A rollout's change still ahead of a subscription, as its customer is told it.
#[derive(Debug, Clone)]
pub struct PendingPriceChange {
    pub rollout_id: common_domain::ids::RolloutId,
    /// The changes its phases are written as: a portal reads them as this price change.
    pub change_ids: Vec<common_domain::ids::ScheduledEventId>,
    pub on: NaiveDate,
    pub plan_name: Option<String>,
    pub lines: Vec<meteroid_domain::customer_emails::NoticeLine>,
    /// What the rollout wrote, its amounts with it.
    pub proposal: Option<Proposal>,
}

/// The price changes rollouts wrote on the subscription and still ahead, soonest first, each as
/// its proposal states it. A contract's is its stamped renewal phase.
pub async fn pending_price_changes(
    store: &Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<PendingPriceChange>> {
    use diesel::prelude::{ExpressionMethods, OptionalExtension, QueryDsl};
    use diesel_models::errors::IntoDbResult;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::rollout_subscription as rs;
    use error_stack::ResultExt;

    let mut conn = store.get_conn().await?;
    let phases = pending_rollout_phases_tx(&mut conn, tenant_id, subscription_id).await?;
    let mut out: Vec<PendingPriceChange> = Vec::new();
    let mut rollouts: Vec<uuid::Uuid> = phases.iter().filter_map(|p| p.rollout_id).collect();
    rollouts.sort();
    rollouts.dedup();
    for rollout in rollouts {
        let owned: Vec<_> = phases
            .iter()
            .filter(|p| p.rollout_id == Some(rollout))
            .collect();
        let proposal: Option<serde_json::Value> = rs::table
            .filter(rs::rollout_id.eq(rollout))
            .filter(rs::subscription_id.eq(subscription_id))
            .select(rs::proposal)
            .first::<Option<serde_json::Value>>(&mut conn)
            .await
            .optional()
            .attach("Error while reading a rollout's proposal")
            .into_db_result()
            .map_err(Report::<StoreError>::from)?
            .flatten();
        let proposal: Option<Proposal> = proposal.and_then(|p| serde_json::from_value(p).ok());
        let lines = proposal
            .as_ref()
            .map(|p| {
                p.lines
                    .iter()
                    .filter(|line| line.change != LineChange::Kept)
                    .map(|line| meteroid_domain::customer_emails::NoticeLine {
                        name: line.name.clone(),
                        current: (line.change != LineChange::Added)
                            .then_some(line.current)
                            .flatten(),
                        new: (line.change != LineChange::Removed)
                            .then_some(line.new)
                            .flatten(),
                        usage: line.usage,
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(PendingPriceChange {
            rollout_id: rollout.into(),
            change_ids: owned.iter().map(|p| p.change_id).collect(),
            on: owned.iter().map(|p| p.start_date).min().unwrap_or_default(),
            plan_name: owned
                .iter()
                .find_map(|p| p.terms.plan.as_ref()?.name.clone()),
            lines,
            proposal,
        });
    }
    out.sort_by_key(|change| (change.on, change.rollout_id));
    Ok(out)
}
