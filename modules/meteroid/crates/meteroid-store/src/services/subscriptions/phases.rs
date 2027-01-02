//! Phases: dated stretches of a subscription with their own terms. Each boundary is written as a
//! change of kind Phase whose facts are the rows billing reads; billing never reads a phase
//! (ADR 0015, R-146).
use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, SubscriptionId, SubscriptionPhaseId, SubscriptionPriceComponentId, TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::enums::SubscriptionChangeKindEnum;
use diesel_models::subscription_changes::SubscriptionChangeRow;
use diesel_models::subscription_components::SubscriptionComponentRow;
use diesel_models::subscription_phases::SubscriptionPhaseRow;
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use scoped_futures::ScopedFutureExt;

use crate::services::Services;
use crate::services::subscriptions::timeline_rewrite;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::scheduled_events::{
    ComponentMapping, ResolvedComponentInsert, ScheduledEventData, ScheduledEventNew,
};
use meteroid_domain::subscription_components::SubscriptionFee;
use meteroid_domain::subscription_phases::{
    PhasePricing, SubscriptionPhase, SubscriptionPhaseInput, chain, repriced,
};

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

impl Services {
    pub(in crate::services) async fn list_subscription_phases(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Vec<SubscriptionPhase>> {
        let mut conn = self.store.get_conn().await?;
        list_phases_tx(&mut conn, tenant_id, subscription_id).await
    }
}

impl Services {
    /// Writes `phases` on a subscription with none starting after today, then runs `then` in the
    /// same transaction: the caller's record of the write commits with it or not at all.
    pub(in crate::services) async fn schedule_subscription_phases<'a, F>(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        phases: Vec<SubscriptionPhaseInput>,
        then: F,
    ) -> StoreResult<()>
    where
        F: for<'r> FnOnce(
                &'r mut PgConn,
            ) -> scoped_futures::ScopedBoxFuture<'a, 'r, StoreResult<()>>
            + Send
            + 'a,
    {
        self.store
            .transaction(|conn| {
                async move {
                    let lock = SubscriptionRow::lock_subscription_for_update(conn, subscription_id)
                        .await?;
                    let today = lock.timezone_history().day_of(common_clock::now());
                    if list_phases_tx(conn, tenant_id, subscription_id)
                        .await?
                        .iter()
                        .any(|p| p.start_date > today)
                    {
                        return Err(invalid("The subscription has changes scheduled already."));
                    }
                    diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
                    set_phases_tx(
                        self,
                        conn,
                        &actor,
                        lock.timezone_history(),
                        tenant_id,
                        subscription_id,
                        &phases,
                    )
                    .await?;
                    self.derive_state_tx(
                        conn,
                        &actor,
                        tenant_id,
                        subscription_id,
                        common_clock::now(),
                    )
                    .await?;
                    then(conn).await
                }
                .scope_boxed()
            })
            .await
    }
}

/// Sets the phases starting after today inside the caller's transaction, under its lock: those
/// unchanged are kept, the first changed one and every later one withdrawn newest first and
/// written again (R-146). The subscription's state is derived by the caller.
#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn set_phases_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    phases: &[SubscriptionPhaseInput],
) -> StoreResult<()> {
    let today = timezone_history.day_of(common_clock::now());

    phases.iter().try_for_each(validate_terms)?;
    let term = crate::services::subscriptions::terms::detach_renewal_tx(
        conn,
        tenant_id,
        subscription_id,
        phases,
    )
    .await?;
    let phases = &normalized(conn, tenant_id, subscription_id, phases).await?;
    let live = list_phases_tx(conn, tenant_id, subscription_id).await?;
    let (started, future): (Vec<_>, Vec<_>) = live
        .into_iter()
        .partition(|phase| phase.start_date <= today);
    validate_dates(phases, today, started.last())?;

    let kept = future
        .iter()
        .zip(phases.iter())
        .take_while(|(stored, input)| same_phase(stored, input))
        .count();
    let from = future
        .get(kept)
        .map(|phase| phase.start_date)
        .into_iter()
        .chain(phases.get(kept).map(|phase| phase.start_date))
        .min();
    let Some(from) = from else {
        if let Some(term) = term {
            crate::services::subscriptions::terms::attach_renewal_tx(
                services,
                conn,
                actor,
                timezone_history,
                term,
            )
            .await?;
        }
        return Ok(());
    };
    // The dated items after the first changed phase are written again with the new phases, in
    // date order (R-162).
    let mut lifted =
        timeline_rewrite::lift_tx(conn, timezone_history, tenant_id, subscription_id, from).await?;
    lifted.take_phases();
    lifted.set_term(term);
    // A rollout's phase written again as it was stays the rollout's; edited, it is no longer.
    let owned: Vec<_> = future[kept..]
        .iter()
        .filter_map(|phase| Some((phase.rollout_id?, phase)))
        .filter_map(|(rollout, phase)| {
            let terms = serde_json::to_value(&phase.terms).ok()?;
            Some((rollout, phase.start_date, phase.label.clone(), terms))
        })
        .collect();
    for phase in future[kept..].iter().rev() {
        withdraw_phase_tx(
            conn,
            timezone_history,
            tenant_id,
            phase,
            "Replaced by new phases",
        )
        .await?;
    }
    let first_seq = started.len() + kept;
    let authored: Vec<(u32, SubscriptionPhaseInput)> = phases
        .iter()
        .enumerate()
        .skip(kept)
        .map(|(i, input)| {
            (
                u32::try_from(first_seq + i - kept).unwrap_or(u32::MAX),
                input.clone(),
            )
        })
        .collect();
    timeline_rewrite::replay_with_tx(services, conn, actor, lifted, authored).await?;
    if !owned.is_empty() {
        let written = list_phases_tx(conn, tenant_id, subscription_id).await?;
        for (rollout, start, label, terms) in owned {
            let same: Vec<SubscriptionPhaseId> = written
                .iter()
                .filter(|phase| {
                    phase.start_date == start
                        && phase.label == label
                        && serde_json::to_value(&phase.terms).ok().as_ref() == Some(&terms)
                })
                .map(|phase| phase.id)
                .collect();
            db(SubscriptionPhaseRow::stamp_rollout(conn, &same, Some(rollout)).await)?;
        }
    }
    crate::services::volume_agreements::recheck_memberships_tx(
        conn,
        timezone_history,
        tenant_id,
        subscription_id,
    )
    .await
}

pub(crate) async fn list_phases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<SubscriptionPhase>> {
    let rows = db(SubscriptionPhaseRow::list_live(conn, &tenant_id, subscription_id).await)?;
    let phases = rows
        .into_iter()
        .map(SubscriptionPhase::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(chain(phases))
}

/// A timeline change prices a fee from the start of one of that fee's own periods, so it needs
/// no adjustment: an annual fee of a monthly subscription is repriced on its anniversary (R-084).
pub(crate) fn on_fee_period(
    facts: &billing_core::facts::Facts<crate::services::evaluate::pricer::StoreFee>,
    day: NaiveDate,
    name: &str,
    period: meteroid_domain::enums::SubscriptionFeeBillingPeriod,
) -> StoreResult<()> {
    let Some(months) = period
        .as_billing_period_opt()
        .map(|period| period.as_months())
    else {
        return Ok(());
    };
    if billing_core::evaluate::starts_fee_period(facts, day, months) {
        return Ok(());
    }
    Err(invalid(format!(
        "{name} is billed every {months} months: {day} does not start one of its periods"
    )))
}

/// The subscription's phases still to start withdrawn newest first, as its termination does.
pub(crate) async fn withdraw_future_phases_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    after: NaiveDate,
    reason: &str,
) -> StoreResult<()> {
    let phases = list_phases_tx(conn, tenant_id, subscription_id).await?;
    for phase in phases.iter().rev().filter(|phase| phase.start_date > after) {
        // One already applied (an ending backdated before it) is history: its owner goes alone.
        let change = db(SubscriptionChangeRow::get_by_id(conn, phase.change_id, &tenant_id).await)?;
        if change.withdrawn_at.is_none() {
            crate::services::facts::pending::withdraw_pending_tx(
                conn,
                timezone_history,
                &change,
                reason,
            )
            .await?;
        }
        db(SubscriptionPhaseRow::withdraw(conn, phase.id).await)?;
    }
    Ok(())
}

/// The writers of timeline changes: phases (their switches included), dated items and discounts.
pub(crate) const TIMELINE_SOURCES: [&str; 2] = ["phase", "timeline_item"];

/// Whether `change` belongs to the timeline, whatever it does: it goes with its owner (I33).
pub(crate) fn is_timeline_change(change: &SubscriptionChangeRow) -> bool {
    change.kind == SubscriptionChangeKindEnum::Phase
        || TIMELINE_SOURCES.contains(&change.source.as_str())
}

/// The pending changes of `kinds` no timeline owns: a plan change or amendment made alone.
pub(crate) async fn pending_one_offs_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    kinds: &[SubscriptionChangeKindEnum],
) -> StoreResult<Vec<SubscriptionChangeRow>> {
    Ok(
        db(SubscriptionChangeRow::list_pending(conn, &tenant_id, subscription_id, kinds).await)?
            .into_iter()
            .filter(|change| !is_timeline_change(change))
            .collect(),
    )
}

/// [`pending_one_offs_tx`] withdrawn, newest first. Returns how many.
pub(crate) async fn withdraw_one_offs_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    kinds: &[SubscriptionChangeKindEnum],
    reason: &str,
) -> StoreResult<usize> {
    let mut changes = pending_one_offs_tx(conn, tenant_id, subscription_id, kinds).await?;
    changes.sort_by_key(|change| std::cmp::Reverse((change.effective_at, change.created_at)));
    let mut withdrawn = 0;
    for change in &changes {
        if crate::services::facts::pending::withdraw_pending_tx(
            conn,
            timezone_history,
            change,
            reason,
        )
        .await?
        {
            withdrawn += 1;
        }
    }
    Ok(withdrawn)
}

pub(crate) async fn withdraw_phase_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    phase: &SubscriptionPhase,
    reason: &str,
) -> StoreResult<()> {
    let change = db(SubscriptionChangeRow::get_by_id(conn, phase.change_id, &tenant_id).await)?;
    if change.withdrawn_at.is_none()
        && !crate::services::facts::pending::withdraw_pending_tx(
            conn,
            timezone_history,
            &change,
            reason,
        )
        .await?
    {
        return Err(invalid(format!(
            "the phase starting {} has started and cannot be withdrawn",
            phase.start_date
        )));
    }
    db(SubscriptionPhaseRow::withdraw(conn, phase.id).await)?;
    Ok(())
}

/// A price is at least zero, to at most 8 decimals, as the catalog's.
pub(crate) fn validate_price(price: rust_decimal::Decimal) -> StoreResult<()> {
    if price.is_sign_negative() || price.normalize().scale() > 8 {
        return Err(invalid(format!(
            "{price} is not a price: at least zero, to at most 8 decimals"
        )));
    }
    Ok(())
}

fn validate_terms(phase: &SubscriptionPhaseInput) -> StoreResult<()> {
    if phase.terms.prorated
        && (phase.terms.plan.is_some()
            || phase.terms.minimum != meteroid_domain::subscription_phases::PhaseMinimum::Kept)
    {
        return Err(invalid(
            "a phase inside a period prices fees and seats: plans and minimums change on renewals",
        ));
    }
    let share = || {
        invalid(
            "a subscription's phase prices by amounts in its currency: a share of the list price is a template's",
        )
    };
    for component in &phase.terms.components {
        if component.list_rate.is_some() || !component.cells.is_empty() {
            return Err(share());
        }
        let pricing = component.pricing().map_err(Report::new)?;
        if component.product.is_some() && matches!(pricing, PhasePricing::Kept) {
            return Err(invalid(
                "a charge a phase adds is priced in every phase stating it: it has no price before",
            ));
        }
        component.price.map(validate_price).transpose()?;
    }
    let mut add_ons = std::collections::HashSet::new();
    for add_on in &phase.terms.add_ons {
        if add_on.list_rate.is_some() {
            return Err(share());
        }
        add_on.pricing().map_err(Report::new)?;
        add_on.price.map(validate_price).transpose()?;
        if add_on.quantity == 0 || !add_ons.insert(add_on.add_on_id) {
            return Err(invalid(
                "a phase names each add-on once, with a quantity of at least one",
            ));
        }
    }
    for promotion in &phase.terms.promotions {
        crate::services::phase_offers::validate(promotion)?;
    }
    if let meteroid_domain::subscription_phases::PhaseMinimum::Amount { amount_subunit, .. } =
        &phase.terms.minimum
        && *amount_subunit <= 0
    {
        return Err(invalid("a phase's minimum is more than zero"));
    }
    Ok(())
}

fn validate_dates(
    phases: &[SubscriptionPhaseInput],
    today: NaiveDate,
    last_started: Option<&SubscriptionPhase>,
) -> StoreResult<()> {
    let floor = last_started.map_or(today, |phase| phase.start_date.max(today));
    let mut previous = floor;
    for phase in phases {
        if phase.start_date <= previous {
            return Err(invalid(format!(
                "phases start after today and after one another: {} is not after {previous}",
                phase.start_date
            )));
        }
        previous = phase.start_date;
    }
    Ok(())
}

/// A phase starts on one of the subscription's renewals, so its boundary bills with that
/// renewal and needs no adjustment of its own (R-146). Read with the phases written before it,
/// whose switches set the cadence (R-150). The plan version in force on its start.
pub(crate) async fn check_on_renewal(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    start: NaiveDate,
    prorated: bool,
) -> StoreResult<(common_domain::ids::PlanVersionId, bool)> {
    check_on_renewal_as(
        conn,
        timezone_history,
        tenant_id,
        subscription_id,
        start,
        prorated,
        false,
    )
    .await
}

/// [`check_on_renewal`]; `through_ending`: on the renewals the subscription has without its
/// ending still to come, which cuts a timeline written again only when it happens (R-162).
async fn check_on_renewal_as(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    start: NaiveDate,
    prorated: bool,
    through_ending: bool,
) -> StoreResult<(common_domain::ids::PlanVersionId, bool)> {
    let loaded = facts_through_ending(
        conn,
        timezone_history,
        tenant_id,
        subscription_id,
        through_ending,
    )
    .await?;
    let at = loaded.facts.timezone_history.start_of(start);
    let renewal = billing_core::evaluate::renewal_on_or_after(&loaded.facts, start, at);
    let on_renewal = renewal == Some(start);
    if !on_renewal && (!prorated || renewal.is_none()) {
        return Err(invalid(format!(
            "a phase starts on a renewal of the subscription: {start} is not one{}",
            renewal.map_or(String::new(), |next| format!(" (next: {next})"))
        )));
    }
    let plan = loaded
        .facts
        .plan_on(start)
        .map(|window| window.plan_version)
        .ok_or_else(|| invalid(format!("the subscription has no plan on {start}")))?;
    Ok((plan, on_renewal))
}

/// The subscription's facts, without its ending still to come when `through_ending`.
pub(in crate::services) async fn facts_through_ending(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    through_ending: bool,
) -> StoreResult<crate::services::evaluate::load::LoadedFacts> {
    let today = timezone_history.day_of(common_clock::now());
    let mut loaded =
        crate::services::evaluate::load::load_facts(conn, tenant_id, subscription_id, today, None)
            .await?;
    if through_ending
        && loaded
            .facts
            .ending
            .is_some_and(|ending| ending.on() > today)
    {
        loaded.facts.ending = None;
    }
    Ok(loaded)
}

/// An end date moved (R-140) is refused while the subscription has a term, whose end is its own
/// (R-152), or a timeline change on or after it, which would never apply (R-146).
pub(crate) async fn refuse_end_date_over_timeline_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    end_date: Option<NaiveDate>,
) -> StoreResult<()> {
    if db(
        diesel_models::subscription_phases::SubscriptionTermRow::find(
            conn,
            &tenant_id,
            subscription_id,
        )
        .await,
    )?
    .is_some()
    {
        return Err(invalid(
            "This subscription has a contract term: its end is the term's, edit the term instead",
        ));
    }
    let Some(end) = end_date else {
        return Ok(());
    };
    let pending = db(SubscriptionChangeRow::list_pending(
        conn,
        &tenant_id,
        subscription_id,
        &[SubscriptionChangeKindEnum::Phase],
    )
    .await)?;
    if pending.is_empty() {
        return Ok(());
    }
    if let Some(on) = pending
        .iter()
        .map(|change| timezone_history.day_of(change.effective_at.and_utc()))
        .find(|on| *on >= end)
    {
        return Err(invalid(format!(
            "A phase, dated item or discount changes the subscription on {on}: an end date on {end} \
             would leave it unapplied, edit the timeline first"
        )));
    }
    Ok(())
}

/// The option the subscription holds on `on`: the one the last switch written ahead before it
/// names, else its own. Every switch a phase writes names its option.
async fn option_in_force_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    on: NaiveDate,
) -> StoreResult<Option<common_domain::ids::PlanOptionId>> {
    let switch = db(SubscriptionChangeRow::list_in_force_unapplied(
        conn,
        &tenant_id,
        subscription_id,
        &[
            SubscriptionChangeKindEnum::Phase,
            SubscriptionChangeKindEnum::PlanChange,
        ],
        timezone_history.start_of(on).naive_utc(),
    )
    .await)?
    .into_iter()
    .filter(|change| change.change.pointer("/ApplyPlanChange").is_some())
    .max_by_key(|change| change.effective_at);
    if let Some(switch) = switch {
        return Ok(switch
            .change
            .pointer("/ApplyPlanChange/new_plan_option_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|id| id.parse().ok()));
    }
    Ok(
        db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?
            .subscription
            .plan_option_id,
    )
}

/// The products the terms name to make, made in `plan_version_id`'s family outside the catalog
/// (as an amendment's), their ids stored in the terms from then on (R-190).
pub(crate) async fn make_new_products_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: common_domain::ids::PlanVersionId,
    terms: &mut meteroid_domain::subscription_phases::PhaseTerms,
) -> StoreResult<()> {
    let mut family = None;
    for component in &mut terms.components {
        let label = component.name.clone();
        let Some(product) = &mut component.product else {
            continue;
        };
        if product.product_id.is_some() {
            product.new_product_name = None;
            continue;
        }
        let name = product
            .new_product_name
            .take()
            .filter(|name| !name.trim().is_empty())
            .or(label)
            .ok_or_else(|| invalid("a charge a phase adds names its product, or a new one"))?;
        let family_id = match family {
            Some(family_id) => family_id,
            None => {
                let family_id = db(diesel_models::plans::PlanRow::get_with_version(
                    conn,
                    plan_version_id,
                    tenant_id,
                )
                .await)?
                .plan
                .product_family_id;
                family = Some(family_id);
                family_id
            }
        };
        let row = db(diesel_models::products::ProductRowNew {
            id: common_domain::ids::ProductId::new(),
            name: name.trim().to_string(),
            description: None,
            tenant_id,
            product_family_id: family_id,
            catalog: false,
            tax_category_id: None,
            icon: None,
            color: None,
        }
        .insert(conn)
        .await)?;
        product.product_id = Some(row.id);
    }
    Ok(())
}

/// Each priced fee named by its lineage's root and its name, whichever of its rows the caller
/// named, so the same terms compare equal however they were written.
async fn normalized(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    phases: &[SubscriptionPhaseInput],
) -> StoreResult<Vec<SubscriptionPhaseInput>> {
    let rows = db(SubscriptionComponentRow::list_fact_rows(conn, subscription_id).await)?;
    let plan_version_id =
        db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?
            .subscription
            .plan_version_id;
    let mut out = phases.to_vec();
    for phase in &mut out {
        name_seats_tx(conn, tenant_id, &mut phase.terms.min_seats).await?;
        make_new_products_tx(conn, tenant_id, plan_version_id, &mut phase.terms).await?;
        for component in &mut phase.terms.components {
            match (
                component.lineage,
                component.plan_component,
                &component.product,
            ) {
                (Some(named), None, None) => {
                    let row = rows.iter().find(|row| row.id == named).ok_or_else(|| {
                        invalid(format!("no component {named} on the subscription"))
                    })?;
                    component.lineage = Some(lineage_of(row));
                    component.name = Some(row.name.clone());
                }
                (None, Some(_), None) | (None, None, Some(_)) => {}
                _ => {
                    return Err(invalid(
                        "a phase names each charge by its lineage, its plan component, or the product it adds",
                    ));
                }
            }
        }
    }
    Ok(out)
}

fn same_phase(stored: &SubscriptionPhase, input: &SubscriptionPhaseInput) -> bool {
    stored.start_date == input.start_date
        && stored.label == input.label
        && serde_json::to_value(&stored.terms).ok() == serde_json::to_value(&input.terms).ok()
}

/// The row a phase opens for a lineage: the same id whenever the same phase is written again.
fn phase_row_id(
    subscription_id: SubscriptionId,
    start: NaiveDate,
    lineage: SubscriptionPriceComponentId,
) -> SubscriptionPriceComponentId {
    SubscriptionPriceComponentId::from(uuid::Uuid::new_v5(
        &subscription_id.as_uuid(),
        format!("phase:{start}:{}", lineage.as_uuid()).as_bytes(),
    ))
}

pub(crate) fn lineage_of(row: &SubscriptionComponentRow) -> SubscriptionPriceComponentId {
    row.lineage_id.unwrap_or(row.id)
}

/// Component rows as they bill on a day, by row.
pub(crate) struct RowFees(
    std::collections::HashMap<SubscriptionPriceComponentId, meteroid_domain::SubscriptionComponent>,
);

impl RowFees {
    pub(crate) async fn on(
        conn: &mut PgConn,
        tenant_id: TenantId,
        rows: &[SubscriptionComponentRow],
        on: NaiveDate,
    ) -> StoreResult<Self> {
        let (components, _) = crate::repositories::subscriptions::resolve_rows_on(
            conn,
            tenant_id,
            rows.to_vec(),
            Vec::new(),
            on,
        )
        .await?;
        Ok(RowFees(components.into_iter().map(|c| (c.id, c)).collect()))
    }

    pub(crate) fn component(
        &self,
        row: &SubscriptionComponentRow,
    ) -> StoreResult<&meteroid_domain::SubscriptionComponent> {
        self.0
            .get(&row.id)
            .ok_or_else(|| invalid(format!("{} has no fee to price", row.name)))
    }

    pub(crate) fn fee_of(&self, row: &SubscriptionComponentRow) -> StoreResult<SubscriptionFee> {
        self.component(row).map(|c| c.fee.clone())
    }
}

/// `base` priced as a phase asks, its seats floored: one amount, a price of any model billing the
/// charge as it bills (R-191), a share of it, or kept.
#[allow(clippy::too_many_arguments)]
async fn priced_fee(
    conn: &mut PgConn,
    tenant_id: TenantId,
    currency: &str,
    name: &str,
    base: &SubscriptionFee,
    product_id: Option<common_domain::ids::ProductId>,
    pricing: PhasePricing<'_>,
    min_seats: Option<u32>,
) -> StoreResult<SubscriptionFee> {
    let priced = match pricing {
        PhasePricing::Kept | PhasePricing::Removed => base.clone(),
        PhasePricing::Amount(price) => repriced(base, price).ok_or_else(|| {
            invalid(format!(
                "{name} is not priced by one amount: give the phase a price of it"
            ))
        })?,
        PhasePricing::ListRate(rate) => base
            .share_of(rate, meteroid_domain::subscription_phases::precision_of(currency))
            .ok_or_else(|| invalid(format!("{name} is priced by its events: a phase prices it by an amount of its own, not a share")))?,
        PhasePricing::Fee(fee) => {
            if !fee.same_shape(base) {
                return Err(invalid(format!(
                    "{name}: a phase gives the charge another price, it bills it as before"
                )));
            }
            with_quantities_of(base, fee.clone())
        }
        PhasePricing::Entry(entry) => {
            let (fee, _) = crate::services::subscriptions::insert::context::resolve_fee_read_only(
                conn,
                &meteroid_domain::prices::FeeStructure::of_fee(base),
                entry,
                tenant_id,
                product_id,
                Some(currency),
            )
            .await?;
            if !fee.same_shape(base) {
                return Err(invalid(format!(
                    "{name}: a phase gives the charge another price, it bills it as before"
                )));
            }
            with_quantities_of(base, fee)
        }
    };
    floored(name, priced, min_seats)
}

fn with_slots(mut fee: SubscriptionFee, slots: u32) -> SubscriptionFee {
    if let SubscriptionFee::Slot { initial_slots, .. } = &mut fee {
        *initial_slots = slots;
    }
    fee
}

/// `fee` holding `base`'s quantities: a price never changes the seats or units bought.
fn with_quantities_of(base: &SubscriptionFee, mut fee: SubscriptionFee) -> SubscriptionFee {
    match (base, &mut fee) {
        (
            SubscriptionFee::Slot {
                initial_slots,
                min_slots,
                max_slots,
                ..
            },
            SubscriptionFee::Slot {
                initial_slots: new_initial,
                min_slots: new_min,
                max_slots: new_max,
                ..
            },
        ) => {
            *new_initial = *initial_slots;
            *new_min = new_min.or(*min_slots);
            *new_max = new_max.or(*max_slots);
        }
        (
            SubscriptionFee::Recurring { quantity, .. }
            | SubscriptionFee::OneTime { quantity, .. }
            | SubscriptionFee::Credit { quantity, .. },
            SubscriptionFee::Recurring {
                quantity: new_quantity,
                ..
            }
            | SubscriptionFee::OneTime {
                quantity: new_quantity,
                ..
            }
            | SubscriptionFee::Credit {
                quantity: new_quantity,
                ..
            },
        ) => *new_quantity = *quantity,
        _ => {}
    }
    fee
}

/// The lineage root of a charge phases add: the same row id in every phase adding it (R-190).
fn added_root(
    subscription_id: SubscriptionId,
    product_id: common_domain::ids::ProductId,
) -> SubscriptionPriceComponentId {
    SubscriptionPriceComponentId::from(uuid::Uuid::new_v5(
        &subscription_id.as_uuid(),
        format!("phase:added:{}", product_id.as_uuid()).as_bytes(),
    ))
}

/// The lineage root of an add-on phases add.
fn added_add_on_root(
    subscription_id: SubscriptionId,
    add_on_id: common_domain::ids::AddOnId,
) -> common_domain::ids::SubscriptionAddOnId {
    common_domain::ids::SubscriptionAddOnId::from(uuid::Uuid::new_v5(
        &subscription_id.as_uuid(),
        format!("phase:added-add-on:{}", add_on_id.as_uuid()).as_bytes(),
    ))
}

/// The row opening a charge `component` adds: its lineage's root the first time, a row of it when
/// an earlier phase added it already.
#[allow(clippy::too_many_arguments)]
async fn added_charge_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    currency: &str,
    subscription_id: SubscriptionId,
    rows: &[SubscriptionComponentRow],
    start: NaiveDate,
    component: &meteroid_domain::subscription_phases::PhaseComponent,
    product: &meteroid_domain::subscription_phases::PhaseProduct,
    pricing: PhasePricing<'_>,
    seats: impl Fn(&SubscriptionFee) -> Option<u32>,
) -> StoreResult<ResolvedComponentInsert> {
    let name = component
        .name
        .clone()
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| invalid("a charge a phase adds has a name"))?;
    let PhasePricing::Entry(entry) = pricing else {
        return Err(invalid(format!(
            "{name}: a charge a phase adds is priced by a catalog price of its product, or its own"
        )));
    };
    let product_id = product.id().map_err(Report::new)?;
    if rows.iter().any(|row| {
        row.effective_to.is_none()
            && row.product_id == Some(product_id)
            && !is_phase_row(subscription_id, row)
    }) {
        return Err(invalid(format!(
            "the subscription bills {name} already: a phase prices it rather than adding it"
        )));
    }
    let (fee, period) = crate::services::subscriptions::insert::context::resolve_fee_read_only(
        conn,
        &product.fee_structure,
        entry,
        tenant_id,
        Some(product_id),
        Some(currency),
    )
    .await?;
    let min_seats = seats(&fee);
    let root = added_root(subscription_id, product_id);
    let again = rows.iter().any(|row| row.id == root);
    Ok(ResolvedComponentInsert {
        price_component_id: None,
        product_id: Some(product_id),
        fee: floored(&name, fee, min_seats)?,
        name,
        period,
        is_override: true,
        price_id: None,
        lineage_id: again.then_some(root),
        subscription_component_id: Some(if again {
            phase_row_id(subscription_id, start, root)
        } else {
            root
        }),
    })
}

/// Whether `terms` remove the charge `row` is a row of.
fn removes_charge(
    terms: &meteroid_domain::subscription_phases::PhaseTerms,
    row: &SubscriptionComponentRow,
) -> bool {
    terms.components.iter().any(|component| {
        component.removed
            && (component.lineage == Some(lineage_of(row))
                || component
                    .plan_component
                    .is_some_and(|id| row.price_component_id == Some(id)))
    })
}

/// The live phase starting last before `start`, other than the one being written.
async fn previous_phase_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    start: NaiveDate,
    mode: PhaseWrite,
) -> StoreResult<Option<SubscriptionPhase>> {
    let written = match mode {
        PhaseWrite::Replay(id) => Some(id),
        PhaseWrite::Authoring => None,
    };
    Ok(list_phases_tx(conn, tenant_id, subscription_id)
        .await?
        .into_iter()
        .filter(|phase| phase.start_date < start && Some(phase.id) != written)
        .max_by_key(|phase| phase.start_date))
}

/// The currency and term a subscription is sold in.
struct SoldAs {
    currency: String,
    term: diesel_models::enums::BillingPeriodEnum,
}

async fn sold_as_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<SoldAs> {
    let subscription =
        db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?
            .subscription;
    Ok(SoldAs {
        currency: subscription.currency,
        term: subscription.period,
    })
}

/// `fee` with the phase's seat floor: a floor never lowers the fee's own.
fn floored(
    name: &str,
    fee: SubscriptionFee,
    min_seats: Option<u32>,
) -> StoreResult<SubscriptionFee> {
    let mut phased = fee;
    if let (
        Some(least),
        SubscriptionFee::Slot {
            min_slots,
            max_slots,
            ..
        },
    ) = (min_seats, &mut phased)
    {
        if max_slots.is_some_and(|max| max < least) {
            return Err(invalid(format!(
                "{name}: {least} seats is above the fee's maximum"
            )));
        }
        *min_slots = Some(min_slots.map_or(least, |min| min.max(least)));
    }
    Ok(phased)
}

fn same_fee(a: &SubscriptionFee, b: &SubscriptionFee) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

fn seats_of(input: &SubscriptionPhaseInput, fee: &SubscriptionFee) -> Option<u32> {
    input
        .terms
        .min_seats
        .iter()
        .find(|seats| seats.counts(fee))
        .map(|seats| seats.slots)
}

/// The phases' seat floors with the codes of the quantities they name, each of the tenant's.
pub(crate) async fn name_seats_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    seats: &mut [meteroid_domain::scheduled_events::PhaseSeats],
) -> StoreResult<()> {
    for floor in seats {
        floor.code = db(diesel_models::managed_quantities::ManagedQuantityRow::find(
            conn,
            tenant_id,
            floor.quantity_id,
        )
        .await)?
        .ok_or_else(|| invalid(format!("no quantity {}", floor.quantity_id)))?
        .code;
    }
    Ok(())
}

/// The row a phase opens to floor a seat add-on of `lineage`.
fn phase_add_on_row_id(
    subscription_id: SubscriptionId,
    start: NaiveDate,
    lineage: common_domain::ids::SubscriptionAddOnId,
) -> common_domain::ids::SubscriptionAddOnId {
    common_domain::ids::SubscriptionAddOnId::from(uuid::Uuid::new_v5(
        &subscription_id.as_uuid(),
        format!("phase:{start}:add_on:{}", lineage.as_uuid()).as_bytes(),
    ))
}

/// The add-on rows a phase closes and opens: its add-ons priced, added or removed, its seat floor
/// on seat add-ons, those an earlier phase priced or added back to their baseline or ended, and
/// those the phase before removed opened again (R-146, R-190).
#[derive(Default)]
struct FlooredAddOns {
    close: Vec<common_domain::ids::SubscriptionAddOnId>,
    insert: Vec<meteroid_domain::scheduled_events::ResolvedAddOnInsert>,
    /// The quantities a seat add-on in force counts.
    counted: Vec<common_domain::ids::ManagedQuantityId>,
}

fn add_on_lineage(
    row: &diesel_models::subscription_add_ons::SubscriptionAddOnRow,
) -> common_domain::ids::SubscriptionAddOnId {
    row.lineage_id.unwrap_or(row.id)
}

pub(crate) fn is_phase_add_on_row(
    subscription_id: SubscriptionId,
    row: &diesel_models::subscription_add_ons::SubscriptionAddOnRow,
) -> bool {
    row.id == phase_add_on_row_id(subscription_id, row.effective_from, add_on_lineage(row))
        || row.id == added_add_on_root(subscription_id, row.add_on_id)
}

fn removes_add_on(
    terms: &meteroid_domain::subscription_phases::PhaseTerms,
    add_on_id: common_domain::ids::AddOnId,
) -> bool {
    terms
        .add_ons
        .iter()
        .any(|add_on| add_on.removed && add_on.add_on_id == add_on_id)
}

/// The add-on rows of the phase starting `input.start_date`, on `plan`'s add-ons (the plan
/// switched to, or the one in force). A switch's add-ons not on the target are closed by the
/// switch itself.
#[allow(clippy::too_many_arguments)]
async fn phase_add_ons_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    input: &SubscriptionPhaseInput,
    previous: Option<&SubscriptionPhase>,
    sold: &SoldAs,
    plan: Option<common_domain::ids::PlanVersionId>,
    replay: bool,
    inactive: &mut Vec<String>,
) -> StoreResult<FlooredAddOns> {
    use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
    use meteroid_domain::scheduled_events::ResolvedAddOnInsert;
    use meteroid_domain::subscription_add_ons::SubscriptionAddOnCustomization;
    let start = input.start_date;
    let rows = db(SubscriptionAddOnRow::list_fact_rows(conn, subscription_id).await)?;
    let (_, resolved) = crate::repositories::subscriptions::resolve_rows_on(
        conn,
        tenant_id,
        Vec::new(),
        rows.clone(),
        start,
    )
    .await?;
    let fees: std::collections::HashMap<_, _> =
        resolved.into_iter().map(|a| (a.id, a.fee)).collect();
    let compatible: Option<std::collections::HashSet<common_domain::ids::AddOnId>> = match plan {
        Some(plan) => Some(
            db(
                diesel_models::plan_version_add_ons::PlanVersionAddOnRow::list_by_plan_version_id(
                    conn, plan, tenant_id,
                )
                .await,
            )?
            .into_iter()
            .map(|offered| offered.add_on_id)
            .collect(),
        ),
        None => None,
    };
    let sold_with = |add_on_id: &common_domain::ids::AddOnId| {
        compatible
            .as_ref()
            .is_none_or(|ids| ids.contains(add_on_id))
    };
    let baseline = |lineage: common_domain::ids::SubscriptionAddOnId| {
        rows.iter()
            .filter(|row| {
                add_on_lineage(row) == lineage && !is_phase_add_on_row(subscription_id, row)
            })
            .max_by_key(|row| row.effective_from)
    };
    let open: Vec<&SubscriptionAddOnRow> = rows
        .iter()
        .filter(|row| row.effective_to.is_none() && sold_with(&row.add_on_id))
        .collect();

    let mut out = FlooredAddOns::default();
    let mut targets: Vec<(
        &SubscriptionAddOnRow,
        PhasePricing<'_>,
        Option<&meteroid_domain::subscription_phases::PhaseAddOn>,
    )> = Vec::new();
    let mut reopened: Vec<(&SubscriptionAddOnRow, PhasePricing<'_>, Option<u32>)> = Vec::new();
    let mut added = Vec::new();
    let mut named = std::collections::HashSet::new();
    for add_on in &input.terms.add_ons {
        let pricing = add_on.pricing().map_err(Report::new)?;
        named.insert(add_on.add_on_id);
        let held: Vec<&SubscriptionAddOnRow> = open
            .iter()
            .copied()
            .filter(|row| row.add_on_id == add_on.add_on_id)
            .collect();
        // Added by an earlier phase: no baseline, so it is priced from the catalog again.
        let phase_added = !held.is_empty()
            && held.iter().all(|row| {
                is_phase_add_on_row(subscription_id, row) && baseline(add_on_lineage(row)).is_none()
            });
        if phase_added {
            if matches!(pricing, PhasePricing::Removed) {
                out.close.extend(held.iter().map(|row| row.id));
            } else {
                added.push((add_on, pricing, held));
            }
        } else if !held.is_empty() {
            targets.extend(held.into_iter().map(|row| (row, pricing, Some(add_on))));
        } else if let Some(row) = previous
            .filter(|phase| removes_add_on(&phase.terms, add_on.add_on_id))
            .and_then(|_| {
                rows.iter()
                    .filter(|row| {
                        row.add_on_id == add_on.add_on_id
                            && !is_phase_add_on_row(subscription_id, row)
                    })
                    .max_by_key(|row| row.effective_from)
            })
        {
            if !matches!(pricing, PhasePricing::Removed) {
                reopened.push((row, pricing, Some(add_on.quantity)));
            }
        } else if sold_with(&add_on.add_on_id) {
            if !matches!(pricing, PhasePricing::Removed) {
                added.push((add_on, pricing, Vec::new()));
            }
        } else {
            let name = add_on
                .name
                .clone()
                .unwrap_or_else(|| "An add-on".to_string());
            if replay {
                inactive.push(name);
            } else {
                return Err(invalid(format!(
                    "{name} is not sold with the plan in force on {start}"
                )));
            }
        }
    }

    if !added.is_empty() {
        let customization = |pricing: &PhasePricing<'_>| match pricing {
            PhasePricing::Entry(entry) => SubscriptionAddOnCustomization::PriceOverride {
                name: None,
                price_entry: (*entry).clone(),
                parameters: None,
            },
            _ => SubscriptionAddOnCustomization::None,
        };
        let customizations: Vec<SubscriptionAddOnCustomization> = added
            .iter()
            .map(|(_, pricing, _)| customization(pricing))
            .collect();
        let ids: Vec<common_domain::ids::AddOnId> = added
            .iter()
            .map(|(add_on, _, _)| add_on.add_on_id)
            .collect();
        let (catalog, prices, units) =
            crate::services::subscriptions::amendment::load_addon_catalog(
                conn,
                timezone_history,
                tenant_id,
                &ids,
                customizations.iter(),
            )
            .await?;
        let sold_in =
            crate::services::subscriptions::currency::SubscriptionCurrency::new(&sold.currency);
        for ((add_on, pricing, held), customization) in added.into_iter().zip(&customizations) {
            let definition = catalog
                .iter()
                .find(|a| a.id == add_on.add_on_id)
                .ok_or_else(|| invalid(format!("no add-on {}", add_on.add_on_id)))?;
            crate::services::subscriptions::utils::ensure_seat_add_on_instances(
                definition,
                i32::try_from(add_on.quantity).unwrap_or(i32::MAX),
            )?;
            let resolved = crate::services::subscriptions::utils::resolve_add_on_sold_in(
                definition,
                &prices,
                &units,
                customization,
                &sold_in,
                Some(sold.term.clone().into()),
            )?;
            let fee = match pricing {
                PhasePricing::Amount(price) => repriced(&resolved.fee, price).ok_or_else(|| {
                    invalid(format!(
                        "{} is not priced by one amount: give the phase a price of it",
                        resolved.name
                    ))
                })?,
                PhasePricing::ListRate(rate) => resolved
                    .fee
                    .share_of(
                        rate,
                        meteroid_domain::subscription_phases::precision_of(&sold.currency),
                    )
                    .ok_or_else(|| invalid(format!("{} is priced by its events: a phase prices it by an amount of its own, not a share", resolved.name)))?,
                _ => resolved.fee.clone(),
            };
            // A seat add-on bills the seats its quantity holds on the phase's start, as a creation
            // buys it with them; restated, those it holds. A price never changes the seats bought.
            let held_seats = match fee.seat_quantity() {
                Some(quantity) => {
                    use diesel_models::slot_transactions::SlotTransactionRow;
                    db(SlotTransactionRow::fetch_active_slots(
                        conn,
                        tenant_id,
                        subscription_id,
                        quantity,
                        timezone_history.start_of(start).naive_utc(),
                    )
                    .await)?
                    .and_then(|slots| u32::try_from(slots).ok())
                }
                None => None,
            };
            let fee = match (held_seats, held.first().and_then(|row| fees.get(&row.id))) {
                (Some(slots), _) => with_slots(fee, slots),
                (None, Some(held_fee)) => with_quantities_of(held_fee, fee),
                (None, None) => fee,
            };
            let fee = floored(&resolved.name, fee.clone(), seats_of(input, &fee))?;
            let quantity = i32::try_from(add_on.quantity).unwrap_or(i32::MAX);
            if let [row] = held.as_slice()
                && row.quantity == quantity
                && fees.get(&row.id).is_some_and(|held| same_fee(held, &fee))
            {
                continue;
            }
            for row in &held {
                if row.effective_from > start {
                    return Err(invalid(format!(
                        "{} changes on {}, after the phase's start",
                        row.name, row.effective_from
                    )));
                }
                out.close.push(row.id);
            }
            let root = added_add_on_root(subscription_id, add_on.add_on_id);
            let again = rows.iter().any(|row| row.id == root);
            out.insert.push(ResolvedAddOnInsert {
                add_on_id: add_on.add_on_id,
                name: resolved.name.clone(),
                period: resolved.period,
                price_id: matches!(pricing, PhasePricing::Kept)
                    .then_some(resolved.price_id)
                    .flatten(),
                fee,
                product_id: Some(definition.product_id),
                quantity,
                lineage_id: again.then_some(root),
                subscription_add_on_id: Some(if again {
                    phase_add_on_row_id(subscription_id, start, root)
                } else {
                    root
                }),
                sets_seats: None,
            });
        }
    }

    for row in &open {
        if targets.iter().any(|(target, _, _)| target.id == row.id) {
            continue;
        }
        let Some(fee) = fees.get(&row.id) else {
            continue;
        };
        let floors = matches!(fee, SubscriptionFee::Slot { .. });
        if let SubscriptionFee::Slot {
            quantity_id: Some(quantity),
            ..
        } = fee
        {
            out.counted.push(*quantity);
        }
        if is_phase_add_on_row(subscription_id, row) && baseline(add_on_lineage(row)).is_none() {
            // Added by an earlier phase and not restated: it ends here.
            if row.effective_from > start {
                return Err(invalid(format!(
                    "{} changes on {}, after the phase's start",
                    row.name, row.effective_from
                )));
            }
            out.close.push(row.id);
        } else if floors || is_phase_add_on_row(subscription_id, row) {
            targets.push((row, PhasePricing::Kept, None));
        }
    }
    if let Some(previous) = previous {
        for add_on in previous.terms.add_ons.iter().filter(|a| a.removed) {
            if named.contains(&add_on.add_on_id)
                || open.iter().any(|row| row.add_on_id == add_on.add_on_id)
            {
                continue;
            }
            if let Some(row) = rows
                .iter()
                .filter(|row| {
                    row.add_on_id == add_on.add_on_id
                        && !is_phase_add_on_row(subscription_id, row)
                        && sold_with(&row.add_on_id)
                })
                .max_by_key(|row| row.effective_from)
            {
                reopened.push((row, PhasePricing::Kept, None));
            }
        }
    }

    for (row, pricing, term) in targets {
        let lineage = add_on_lineage(row);
        let base = baseline(lineage).unwrap_or(row);
        let (Some(fee), Some(base_fee)) = (fees.get(&row.id), fees.get(&base.id)) else {
            continue;
        };
        if row.effective_from > start {
            return Err(invalid(format!(
                "{} changes on {}, after the phase's start",
                row.name, row.effective_from
            )));
        }
        if matches!(pricing, PhasePricing::Removed) {
            out.close.push(row.id);
            continue;
        }
        let target = priced_fee(
            conn,
            tenant_id,
            &sold.currency,
            &row.name,
            base_fee,
            base.product_id,
            pricing,
            seats_of(input, base_fee),
        )
        .await?;
        let quantity = term.map_or(base.quantity, |term| {
            i32::try_from(term.quantity).unwrap_or(i32::MAX)
        });
        if same_fee(&target, fee) && quantity == row.quantity {
            continue;
        }
        let restored = same_fee(&target, base_fee) && quantity == base.quantity;
        out.close.push(row.id);
        out.insert.push(ResolvedAddOnInsert {
            add_on_id: row.add_on_id,
            name: row.name.clone(),
            period: row.period.clone().into(),
            fee: target,
            product_id: row.product_id,
            price_id: restored.then_some(base.price_id).flatten(),
            quantity,
            lineage_id: Some(lineage),
            subscription_add_on_id: Some(phase_add_on_row_id(subscription_id, start, lineage)),
            sets_seats: None,
        });
    }
    for (base, pricing, quantity) in reopened {
        let lineage = add_on_lineage(base);
        let Some(base_fee) = fees.get(&base.id) else {
            continue;
        };
        let fee = priced_fee(
            conn,
            tenant_id,
            &sold.currency,
            &base.name,
            base_fee,
            base.product_id,
            pricing,
            seats_of(input, base_fee),
        )
        .await?;
        let quantity = quantity.map_or(base.quantity, |q| i32::try_from(q).unwrap_or(i32::MAX));
        out.insert.push(ResolvedAddOnInsert {
            add_on_id: base.add_on_id,
            name: base.name.clone(),
            period: base.period.clone().into(),
            price_id: (same_fee(&fee, base_fee) && quantity == base.quantity)
                .then_some(base.price_id)
                .flatten(),
            fee,
            product_id: base.product_id,
            quantity,
            lineage_id: Some(lineage),
            subscription_add_on_id: Some(phase_add_on_row_id(subscription_id, start, lineage)),
            sets_seats: None,
        });
    }
    Ok(out)
}

pub(crate) fn is_phase_row(
    subscription_id: SubscriptionId,
    row: &SubscriptionComponentRow,
) -> bool {
    row.id == phase_row_id(subscription_id, row.effective_from, lineage_of(row))
        || row
            .product_id
            .is_some_and(|product| row.id == added_root(subscription_id, product))
}

/// A lineage's fee before any phase priced it: its latest row no phase or dated discount wrote
/// (R-146). Terms are absolute over it, so a fee a phase leaves out bills it again.
fn baseline_of<'a>(
    subscription_id: SubscriptionId,
    rows: &'a [SubscriptionComponentRow],
    lineage: SubscriptionPriceComponentId,
    discounts: &crate::services::subscriptions::timeline_items::DiscountRows,
) -> Option<&'a SubscriptionComponentRow> {
    rows.iter()
        .filter(|row| {
            lineage_of(row) == lineage
                && !is_phase_row(subscription_id, row)
                && !discounts.contains(&row.id)
        })
        .max_by_key(|row| row.effective_from)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn write_phase_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    seq: u32,
    input: &SubscriptionPhaseInput,
) -> StoreResult<SubscriptionPhaseId> {
    refuse_before_one_offs_tx(
        conn,
        tenant_id,
        subscription_id,
        timezone_history,
        input.start_date,
    )
    .await?;
    write_phase_as_tx(
        services,
        conn,
        actor,
        tenant_id,
        subscription_id,
        seq,
        input,
        PhaseWrite::Authoring,
    )
    .await
    .map(|written| written.id)
}

/// How a phase is written: as asked (every term must name something), or replayed by a rewrite
/// of the timeline over a change before it, a term naming nothing left inactive (R-162).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PhaseWrite {
    Authoring,
    Replay(SubscriptionPhaseId),
}

/// A phase written: its terms naming nothing on its start (replays only), and whether a replay
/// wrote it inside a period, its start no longer a renewal.
#[derive(Debug, Default)]
pub(crate) struct WrittenPhase {
    pub id: SubscriptionPhaseId,
    pub inactive: Vec<String>,
    pub prorated: bool,
}

/// A timeline edit dated before a pending plan change or scheduled amendment is refused: that
/// change's rows are snapshots of the rows in force when it was written (R-162).
pub(crate) async fn refuse_before_one_offs_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    on: NaiveDate,
) -> StoreResult<()> {
    if let Some(scheduled) = pending_one_offs_tx(
        conn,
        tenant_id,
        subscription_id,
        crate::services::facts::pending::CHANGES,
    )
    .await?
    .iter()
    .map(|change| timezone_history.day_of(change.effective_at.and_utc()))
    .find(|scheduled| *scheduled > on)
    {
        return Err(invalid(format!(
            "A plan change or amendment is scheduled on {scheduled}, after {on}: cancel it before \
             editing the timeline before it"
        )));
    }
    Ok(())
}

/// The money a phase's terms bill of their own (ADR-0028): a positive price or list rate, a
/// price entry or fee that charges, an add-on not given free at a positive price, or a minimum.
/// A product without a price or a zero price is none.
async fn phase_money_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    terms: &meteroid_domain::subscription_phases::PhaseTerms,
) -> StoreResult<crate::services::subscriptions::provisional::Money> {
    use crate::services::subscriptions::provisional::{Money, add_on_money_tx, entry_money_tx};
    let positive = |amount: &Option<rust_decimal::Decimal>| {
        amount.is_some_and(|amount| amount > rust_decimal::Decimal::ZERO)
    };
    let mut money = Money::default();
    for c in terms.components.iter().filter(|c| !c.removed) {
        if positive(&c.price)
            || positive(&c.list_rate)
            || c.fee.as_ref().is_some_and(SubscriptionFee::charges)
        {
            money.add(None);
        }
        if let Some(entry) = &c.price_entry
            && let Some(currency) = entry_money_tx(conn, tenant_id, entry).await?
        {
            money.add(Some(currency));
        }
    }
    for a in terms.add_ons.iter().filter(|a| !a.removed && !a.free) {
        if positive(&a.price)
            || positive(&a.list_rate)
            || a.fee.as_ref().is_some_and(SubscriptionFee::charges)
        {
            money.add(None);
        }
        let priced_in = match &a.price_entry {
            Some(entry) => entry_money_tx(conn, tenant_id, entry).await?,
            None if a.price.is_none() && a.fee.is_none() && a.list_rate.is_none() => {
                add_on_money_tx(conn, tenant_id, a.add_on_id).await?
            }
            None => None,
        };
        if let Some(currency) = priced_in {
            money.add(Some(currency));
        }
    }
    if matches!(
        terms.minimum,
        meteroid_domain::subscription_phases::PhaseMinimum::Amount { amount_subunit, .. }
            if amount_subunit > 0
    ) {
        money.add(None);
    }
    Ok(money)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn write_phase_as_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    seq: u32,
    input: &SubscriptionPhaseInput,
    mode: PhaseWrite,
) -> StoreResult<WrittenPhase> {
    let replay = matches!(mode, PhaseWrite::Replay(_));
    let mut inactive: Vec<String> = Vec::new();
    let mut named = input.clone();
    name_seats_tx(conn, tenant_id, &mut named.terms.min_seats).await?;
    let mut prorated_by_replay = false;
    let held = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await?;
    let timezone_history = held.timezone_history()?;
    let provisional_row = held.subscription;
    let checked = check_on_renewal_as(
        conn,
        &timezone_history,
        tenant_id,
        subscription_id,
        named.start_date,
        named.terms.prorated,
        replay,
    )
    .await;
    let (in_force, on_renewal) = match checked {
        Ok(checked) => checked,
        Err(_)
            if replay
                && named.terms.plan.is_none()
                && named.terms.minimum
                    == meteroid_domain::subscription_phases::PhaseMinimum::Kept =>
        {
            named.terms.prorated = true;
            prorated_by_replay = true;
            check_on_renewal_as(
                conn,
                &timezone_history,
                tenant_id,
                subscription_id,
                named.start_date,
                true,
                true,
            )
            .await?
        }
        Err(error) => return Err(error),
    };
    let input = &named;
    let start = input.start_date;
    // ADR-0028: a provisional subscription a phase switches to a plan that bills is priced now
    // in the currency it bills in from the phase's day, and stays provisional until the switch
    // applies, which fixes it (`provisional::settle_on_step_tx`). Money of the phase's own fixes
    // it as the phase is written. Before its rows are read: moving it re-prices them.
    if provisional_row.currency_provisional {
        let leaving = match &input.terms.plan {
            Some(plan) => {
                crate::services::subscriptions::provisional::currency_on_leaving_tx(
                    conn,
                    tenant_id,
                    provisional_row.customer_id,
                    true,
                    plan.plan_version_id,
                    plan.option
                        .clone()
                        .map(meteroid_domain::plan_options::PlanOptionRef::Alias)
                        .as_ref(),
                )
                .await?
            }
            None => None,
        };
        match leaving {
            Some(currency) => {
                let lock = SubscriptionRow::lock_customer_of(conn, subscription_id).await?;
                crate::services::subscriptions::provisional::retarget_tx(
                    conn,
                    &lock,
                    subscription_id,
                    &currency,
                )
                .await?;
            }
            None => {
                let money = phase_money_tx(conn, tenant_id, &input.terms).await?;
                crate::services::subscriptions::provisional::bill_money_tx(
                    conn,
                    &*services.store.hooks.credit,
                    tenant_id,
                    subscription_id,
                    &money,
                )
                .await?;
            }
        }
    }

    let facts = crate::services::evaluate::load::load_facts(
        conn,
        tenant_id,
        subscription_id,
        timezone_history.day_of(common_clock::now()),
        None,
    )
    .await?
    .facts;
    let rows = db(SubscriptionComponentRow::list_fact_rows(conn, subscription_id).await)?;
    let fees = RowFees::on(conn, tenant_id, &rows, start).await?;
    let fee_of = |row: &SubscriptionComponentRow| fees.fee_of(row);
    let open: Vec<&SubscriptionComponentRow> = rows
        .iter()
        .filter(|row| row.effective_to.is_none())
        .collect();
    let refuse_later = |row: &SubscriptionComponentRow| {
        if row.effective_from > start {
            return Err(invalid(format!(
                "{} changes on {}, after the phase's start",
                row.name, row.effective_from
            )));
        }
        Ok(())
    };
    let discounted = crate::services::subscriptions::timeline_items::discounts_to_end_tx(
        conn,
        tenant_id,
        subscription_id,
        &timezone_history,
    )
    .await?;
    let discount_rows = crate::services::subscriptions::timeline_items::discount_rows_tx(
        conn,
        tenant_id,
        subscription_id,
    )
    .await?;
    let baseline = |lineage| baseline_of(subscription_id, &rows, lineage, &discount_rows);
    let refuse_discounted = |lineage: SubscriptionPriceComponentId, name: &str| match discounted
        .iter()
        .find(|d| d.lineage == lineage && d.until > start)
    {
        Some(discount) => Err(invalid(format!(
            "{name} is discounted until {}: a phase cannot price it before the discount ends",
            discount.until
        ))),
        None => Ok(()),
    };
    let phase_id = match mode {
        PhaseWrite::Replay(existing) => existing,
        PhaseWrite::Authoring => SubscriptionPhaseId::new(),
    };

    let event_data = match &input.terms.plan {
        Some(plan) => {
            if input.terms.minimum != meteroid_domain::subscription_phases::PhaseMinimum::Kept {
                return Err(invalid(
                    "a phase switching plan takes the new plan's minimum: set another in a later phase",
                ));
            }
            if input.terms.components.iter().any(|c| c.lineage.is_some()) {
                return Err(invalid(
                    "a phase switching plan prices the new plan's components, by plan component",
                ));
            }
            if input
                .terms
                .components
                .iter()
                .any(|c| c.product.is_some() || c.removed)
            {
                return Err(invalid(
                    "a phase switching plan bills the new plan's charges: add or remove charges in a later phase",
                ));
            }
            let sold = sold_as_tx(conn, tenant_id, subscription_id).await?;
            let previous = previous_phase_tx(conn, tenant_id, subscription_id, start, mode).await?;
            for row in &open {
                refuse_discounted(lineage_of(row), &row.name)?;
                refuse_later(row)?;
            }
            let components = open
                .iter()
                .map(|row| fees.component(row).cloned())
                .collect::<StoreResult<Vec<_>>>()?;
            let plan_option_id =
                option_in_force_tx(conn, tenant_id, subscription_id, &timezone_history, start)
                    .await?;
            let offered: std::collections::HashSet<common_domain::ids::PriceComponentId> = db(
                diesel_models::price_components::PriceComponentRow::list_by_plan_version_id(
                    conn,
                    tenant_id,
                    plan.plan_version_id,
                )
                .await,
            )?
            .into_iter()
            .map(|component| component.id)
            .collect();
            let mut prices = Vec::new();
            let mut entries = Vec::new();
            for component in &input.terms.components {
                match component.plan_component {
                    Some(id) if offered.contains(&id) => {
                        match component.pricing().map_err(Report::new)? {
                            PhasePricing::Amount(price) => {
                                prices.push(meteroid_domain::subscription_changes::TargetPrice {
                                    component_id: id,
                                    price,
                                });
                            }
                            PhasePricing::Entry(entry) => entries.push((id, entry)),
                            _ => {}
                        }
                    }
                    Some(id) if !replay => {
                        return Err(invalid(format!(
                            "the plan switched to has no component {id}"
                        )));
                    }
                    _ => inactive.push(component.label()),
                }
            }
            // Priced as a plan change prices its target (R-163), then floored.
            let (mut mappings, new_plan_option_id) =
                crate::services::subscriptions::plan_change::switch_mappings_tx(
                    conn,
                    &services.store,
                    tenant_id,
                    subscription_id,
                    meteroid_domain::subscription_changes::PlanTarget {
                        version: plan.plan_version_id,
                        option: plan
                            .option
                            .clone()
                            .map(meteroid_domain::plan_options::PlanOptionRef::Alias),
                        prices,
                        billing_cycle: None,
                    },
                    crate::services::subscriptions::plan_change::SwitchFrom {
                        plan_version_id: in_force,
                        plan_option_id,
                        components,
                    },
                    &plan.component_params,
                )
                .await?;
            for mapping in &mut mappings {
                let (name, fee, target, product_id) = match mapping {
                    ComponentMapping::Matched {
                        name,
                        fee,
                        target_component_id,
                        product_id,
                        ..
                    } => (name.clone(), fee, *target_component_id, Some(*product_id)),
                    ComponentMapping::Added {
                        name,
                        fee,
                        target_component_id,
                        product_id,
                        ..
                    } => (name.clone(), fee, *target_component_id, *product_id),
                    ComponentMapping::Removed { .. } => continue,
                };
                let before = fee.clone();
                let pricing = entries
                    .iter()
                    .find(|(id, _)| *id == target)
                    .map_or(PhasePricing::Kept, |(_, entry)| PhasePricing::Entry(entry));
                *fee = priced_fee(
                    conn,
                    tenant_id,
                    &sold.currency,
                    &name,
                    &before,
                    product_id,
                    pricing,
                    seats_of(input, &before),
                )
                .await?;
                if !same_fee(fee, &before) {
                    match mapping {
                        ComponentMapping::Matched { priced, .. } => *priced = true,
                        ComponentMapping::Added { price_id, .. } => *price_id = None,
                        ComponentMapping::Removed { .. } => {}
                    }
                }
            }
            let floored = phase_add_ons_tx(
                conn,
                tenant_id,
                subscription_id,
                &timezone_history,
                input,
                previous.as_ref(),
                &sold,
                Some(plan.plan_version_id),
                replay,
                &mut inactive,
            )
            .await?;
            ScheduledEventData::ApplyPlanChange {
                source_plan_version_id: None,
                new_plan_version_id: plan.plan_version_id,
                new_plan_option_id,
                component_mappings: mappings,
                addon_close: floored.close,
                addon_insert: floored.insert,
            }
        }
        None => {
            let sold = sold_as_tx(conn, tenant_id, subscription_id).await?;
            let previous = previous_phase_tx(conn, tenant_id, subscription_id, start, mode).await?;
            let removed_before = |row: &SubscriptionComponentRow| {
                previous
                    .as_ref()
                    .is_some_and(|phase| removes_charge(&phase.terms, row))
            };
            // The fees the phase prices, floors or removes, those an earlier phase left priced or
            // added, and those the phase before removed (R-146, R-190).
            let mut targets: Vec<(&SubscriptionComponentRow, PhasePricing<'_>)> = Vec::new();
            let mut reopened: Vec<(&SubscriptionComponentRow, PhasePricing<'_>)> = Vec::new();
            let mut stated: std::collections::HashSet<SubscriptionPriceComponentId> =
                std::collections::HashSet::new();
            let mut component_close = Vec::new();
            let mut component_insert = Vec::new();
            for component in &input.terms.components {
                let pricing = component.pricing().map_err(Report::new)?;
                if let Some(product) = &component.product {
                    let root = added_root(subscription_id, product.id().map_err(Report::new)?);
                    stated.insert(root);
                    if let Some(row) = open.iter().find(|row| lineage_of(row) == root) {
                        targets.push((row, pricing));
                    } else if !matches!(pricing, PhasePricing::Removed) {
                        let insert = added_charge_tx(
                            conn,
                            tenant_id,
                            &sold.currency,
                            subscription_id,
                            &rows,
                            start,
                            component,
                            product,
                            pricing,
                            |fee| seats_of(input, fee),
                        )
                        .await?;
                        if on_renewal {
                            on_fee_period(&facts, start, &insert.name, insert.period)?;
                        }
                        component_insert.push(insert);
                    }
                    continue;
                }
                let names = |row: &SubscriptionComponentRow| match (
                    component.lineage,
                    component.plan_component,
                ) {
                    (Some(lineage), _) => lineage_of(row) == lineage,
                    (None, Some(plan_component)) => row.price_component_id == Some(plan_component),
                    (None, None) => false,
                };
                if let Some(row) = open.iter().find(|row| names(row)) {
                    stated.insert(lineage_of(row));
                    targets.push((row, pricing));
                } else if let Some(row) = rows
                    .iter()
                    .filter(|row| names(row) && removed_before(row))
                    .max_by_key(|row| row.effective_from)
                {
                    let lineage = lineage_of(row);
                    stated.insert(lineage);
                    if !matches!(pricing, PhasePricing::Removed) {
                        reopened.push((baseline(lineage).unwrap_or(row), pricing));
                    }
                } else if replay {
                    inactive.push(component.label());
                } else {
                    return Err(invalid(format!(
                        "{} is not on the subscription",
                        component.label()
                    )));
                }
            }
            if let Some(previous) = &previous {
                let mut restored = std::collections::HashSet::new();
                for row in rows.iter().filter(|row| {
                    !is_phase_row(subscription_id, row) && removes_charge(&previous.terms, row)
                }) {
                    let lineage = lineage_of(row);
                    if stated.contains(&lineage)
                        || open.iter().any(|open| lineage_of(open) == lineage)
                        || !restored.insert(lineage)
                    {
                        continue;
                    }
                    let base = baseline(lineage).unwrap_or(row);
                    reopened.push((base, PhasePricing::Kept));
                }
            }
            let floored = phase_add_ons_tx(
                conn,
                tenant_id,
                subscription_id,
                &timezone_history,
                input,
                previous.as_ref(),
                &sold,
                None,
                replay,
                &mut inactive,
            )
            .await?;
            for seats in &input.terms.min_seats {
                let mut found = floored.counted.contains(&seats.quantity_id);
                for row in &open {
                    if seats.counts(&fee_of(row)?) {
                        found = true;
                        if !targets.iter().any(|(target, _)| target.id == row.id) {
                            targets.push((row, PhasePricing::Kept));
                        }
                    }
                }
                if !found && replay {
                    inactive.push(format!("the seat floor of {}", seats.code));
                } else if !found {
                    return Err(invalid(format!(
                        "no seat fee of the subscription counts {}",
                        seats.code
                    )));
                }
            }
            for row in &open {
                // A discount's end restores the row before it, a phase's or not: it bills its
                // baseline again unless this phase prices it.
                if (is_phase_row(subscription_id, row) || discount_rows.restored.contains(&row.id))
                    && !targets.iter().any(|(target, _)| target.id == row.id)
                {
                    if baseline(lineage_of(row)).is_some() {
                        targets.push((row, PhasePricing::Kept));
                    } else {
                        // Added by an earlier phase and not restated: it ends here.
                        refuse_later(row)?;
                        component_close.push(row.id);
                    }
                }
            }

            for (row, pricing) in targets {
                let lineage = lineage_of(row);
                let base = baseline(lineage).unwrap_or(row);
                let base_fee = fee_of(base)?;
                if matches!(pricing, PhasePricing::Removed) {
                    refuse_discounted(lineage, &row.name)?;
                    refuse_later(row)?;
                    if on_renewal {
                        on_fee_period(&facts, start, &row.name, row.period.clone().into())?;
                    }
                    component_close.push(row.id);
                    continue;
                }
                let fee = priced_fee(
                    conn,
                    tenant_id,
                    &sold.currency,
                    &row.name,
                    &base_fee,
                    base.product_id,
                    pricing,
                    seats_of(input, &base_fee),
                )
                .await?;
                if same_fee(&fee, &fee_of(row)?) {
                    continue;
                }
                refuse_discounted(lineage, &row.name)?;
                refuse_later(row)?;
                if on_renewal {
                    on_fee_period(&facts, start, &row.name, row.period.clone().into())?;
                }
                let restored = same_fee(&fee, &base_fee);
                component_close.push(row.id);
                component_insert.push(ResolvedComponentInsert {
                    price_component_id: row.price_component_id,
                    product_id: row.product_id,
                    name: row.name.clone(),
                    period: row.period.clone().into(),
                    fee,
                    is_override: true,
                    price_id: restored.then_some(base.price_id).flatten(),
                    lineage_id: Some(lineage),
                    subscription_component_id: Some(phase_row_id(subscription_id, start, lineage)),
                });
            }
            for (base, pricing) in reopened {
                let lineage = lineage_of(base);
                let base_fee = fee_of(base)?;
                let fee = priced_fee(
                    conn,
                    tenant_id,
                    &sold.currency,
                    &base.name,
                    &base_fee,
                    base.product_id,
                    pricing,
                    seats_of(input, &base_fee),
                )
                .await?;
                if on_renewal {
                    on_fee_period(&facts, start, &base.name, base.period.clone().into())?;
                }
                component_insert.push(ResolvedComponentInsert {
                    price_component_id: base.price_component_id,
                    product_id: base.product_id,
                    name: base.name.clone(),
                    period: base.period.clone().into(),
                    is_override: true,
                    price_id: same_fee(&fee, &base_fee).then_some(base.price_id).flatten(),
                    fee,
                    lineage_id: Some(lineage),
                    subscription_component_id: Some(phase_row_id(subscription_id, start, lineage)),
                });
            }
            if !on_renewal && mode == PhaseWrite::Authoring {
                let under_minimum = facts
                    .minimums
                    .iter()
                    .any(|minimum| minimum.from <= start && minimum.to.is_none_or(|to| start < to));
                refuse_lowering_inside_period(
                    conn,
                    tenant_id,
                    subscription_id,
                    start,
                    &sold.currency,
                    under_minimum,
                    &rows,
                    &fees,
                    (
                        &component_close,
                        &component_insert,
                        &floored.close,
                        &floored.insert,
                    ),
                )
                .await?;
            }
            ScheduledEventData::ApplyPhase {
                owner_id: phase_id.as_uuid(),
                component_close,
                component_insert,
                addon_close: floored.close,
                addon_insert: floored.insert,
                minimum: input.terms.minimum.clone(),
            }
        }
    };

    let change = ScheduledEventNew {
        subscription_id,
        tenant_id,
        scheduled_time: timezone_history.start_of(start).naive_utc(),
        event_data,
        source: crate::services::facts::pending::PHASE_SOURCE.to_string(),
        created_by: actor.clone(),
    };
    let event = if replay {
        crate::services::facts::pending::schedule_replayed_as_facts_tx(
            &services.store,
            conn,
            change,
        )
        .await?
    } else {
        crate::services::facts::pending::schedule_as_facts_tx(&services.store, conn, change).await?
    };
    if !on_renewal {
        db(SubscriptionChangeRow::mark_settlement_due_on(
            conn,
            tenant_id,
            subscription_id,
            start,
            SubscriptionChangeKindEnum::Phase,
        )
        .await)?;
    }
    let mut stored_terms = input.terms.clone();
    stored_terms.prorated = stored_terms.prorated && !prorated_by_replay;
    let terms = serde_json::to_value(&stored_terms)
        .map_err(|error| Report::new(StoreError::SerdeError("phase terms".into(), error)))?;
    let phase_id = match mode {
        PhaseWrite::Replay(existing) => {
            db(SubscriptionPhaseRow::rewritten(conn, existing, event.id, terms).await)?;
            existing
        }
        PhaseWrite::Authoring => {
            db(SubscriptionPhaseRow {
                id: phase_id,
                tenant_id,
                subscription_id,
                seq: i32::try_from(seq).unwrap_or(i32::MAX),
                start_date: start,
                label: input.label.clone(),
                terms,
                change_id: event.id,
                created_by: actor.as_uuid(),
                created_at: common_clock::now().naive_utc(),
                withdrawn_at: None,
                rollout_id: None,
            }
            .insert(conn)
            .await)?;
            phase_id
        }
    };
    Ok(WrittenPhase {
        id: phase_id,
        inactive,
        prorated: prorated_by_replay,
    })
}

/// Inside a period, a phase is held to an immediate amendment's limits: under a minimum
/// commitment it only adds or raises (R-151), and a usage-levels charge moves to a lower level
/// on a renewal only (R-135).
#[allow(clippy::too_many_arguments)]
async fn refuse_lowering_inside_period(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    start: NaiveDate,
    currency: &str,
    under_minimum: bool,
    rows: &[SubscriptionComponentRow],
    fees: &RowFees,
    written: (
        &[SubscriptionPriceComponentId],
        &[ResolvedComponentInsert],
        &[common_domain::ids::SubscriptionAddOnId],
        &[meteroid_domain::scheduled_events::ResolvedAddOnInsert],
    ),
) -> StoreResult<()> {
    use meteroid_domain::subscription_changes::{AddedComponent, RemovedComponent};
    let (component_close, component_insert, addon_close, addon_insert) = written;
    let removed_of = |name: &str, fee: SubscriptionFee, period, key: uuid::Uuid| RemovedComponent {
        name: name.to_string(),
        current_fee: fee,
        current_period: period,
        net_key: Some(key.to_string()),
    };
    let added_of = |name: &str, fee: SubscriptionFee, period, key: uuid::Uuid| AddedComponent {
        name: name.to_string(),
        fee,
        period,
        net_key: Some(key.to_string()),
        billed_component_id: None,
        billed_add_on_id: None,
        instance_quantity: None,
        price_component_id: None,
    };
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for id in component_close {
        if let Some(row) = rows.iter().find(|row| row.id == *id) {
            removed.push(removed_of(
                &row.name,
                fees.fee_of(row)?,
                row.period.clone().into(),
                lineage_of(row).as_uuid(),
            ));
        }
    }
    for insert in component_insert {
        let key = insert
            .lineage_id
            .or(insert.subscription_component_id)
            .map_or_else(uuid::Uuid::new_v4, |id| id.as_uuid());
        added.push(added_of(
            &insert.name,
            insert.fee.clone(),
            insert.period,
            key,
        ));
    }
    if !addon_close.is_empty() {
        let add_ons = db(
            diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_fact_rows(
                conn,
                subscription_id,
            )
            .await,
        )?;
        let (_, resolved) = crate::repositories::subscriptions::resolve_rows_on(
            conn,
            tenant_id,
            Vec::new(),
            add_ons.clone(),
            start,
        )
        .await?;
        for id in addon_close {
            if let (Some(row), Some(fee)) = (
                add_ons.iter().find(|row| row.id == *id),
                resolved.iter().find(|a| a.id == *id),
            ) {
                removed.push(removed_of(
                    &row.name,
                    fee.fee.clone(),
                    row.period.clone().into(),
                    add_on_lineage(row).as_uuid(),
                ));
            }
        }
    }
    for insert in addon_insert {
        let key = insert
            .lineage_id
            .or(insert.subscription_add_on_id)
            .map_or_else(uuid::Uuid::new_v4, |id| id.as_uuid());
        added.push(added_of(
            &insert.name,
            insert.fee.clone(),
            insert.period,
            key,
        ));
    }
    // A row closed and opened again at the same fee changes nothing.
    let unchanged: Vec<Option<String>> = removed
        .iter()
        .filter(|old| {
            added
                .iter()
                .any(|new| new.net_key == old.net_key && same_fee(&new.fee, &old.current_fee))
        })
        .map(|old| old.net_key.clone())
        .collect();
    removed.retain(|old| !unchanged.contains(&old.net_key));
    added.retain(|new| !unchanged.contains(&new.net_key));
    if removed.is_empty() && added.is_empty() {
        return Ok(());
    }
    for old in &removed {
        let lowered = added.iter().any(|new| {
            new.net_key == old.net_key
                && matches!(
                    (&old.current_fee, &new.fee),
                    (
                        SubscriptionFee::Capacity { included: before, .. },
                        SubscriptionFee::Capacity { included: after, .. },
                    ) if after < before
                )
        });
        if lowered {
            return Err(Report::new(StoreError::FailedPrecondition(format!(
                "{}: {}",
                old.name,
                crate::services::subscriptions::levels::LOWER_LEVEL_AT_PERIOD_END
            ))));
        }
    }
    let precision =
        meteroid_domain::constants::Currencies::resolve_currency_precision(currency).unwrap_or(2);
    if under_minimum
        && !crate::services::subscriptions::amendment::only_raises(&added, &removed, precision)
    {
        return Err(Report::new(StoreError::FailedPrecondition(format!(
            "A phase from {start}, inside a period of a subscription with a minimum commitment, \
             only adds or raises: lower or remove charges from a renewal"
        ))));
    }
    Ok(())
}

/// An operator's minimum would overwrite the dated minimums a phase still to start writes.
pub(crate) async fn refuse_minimum_edit_while_phased_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    for change in db(SubscriptionChangeRow::list_pending(
        conn,
        &tenant_id,
        subscription_id,
        &[SubscriptionChangeKindEnum::Phase],
    )
    .await)?
    {
        let event = meteroid_domain::scheduled_events::ScheduledEvent::try_from(change)?;
        if let ScheduledEventData::ApplyPhase { minimum, .. } = event.event_data
            && minimum != meteroid_domain::subscription_phases::PhaseMinimum::Kept
        {
            return Err(invalid(
                "A phase still to start sets the minimum commitment: edit the subscription's phases",
            ));
        }
    }
    Ok(())
}
