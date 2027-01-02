//! A trial's end decided once it is reached (R-179, R-167): its outcome recorded as a fact the
//! billing core reads, with what a converting end without a payment method writes.
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, PlanVersionId, SubscriptionId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::subscription_facts::{
    SubscriptionEndingRow, SubscriptionPlanWindowRow, SubscriptionTrialRow,
};
use diesel_models::subscriptions::SubscriptionRow;
use scoped_futures::ScopedFutureExt;

use super::db;
use crate::services::Services;
use meteroid_domain::StoreResult;
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_domain::subscription_phases::{PhasePlan, PhaseTerms, SubscriptionPhaseInput};
use meteroid_domain::trials::{TrialEnd, TrialEndPreview, TrialOutcome, TrialWithoutCard};
use meteroid_domain::usage_alert_events::TrialEndedEvent;

/// The plan switch a trial's end writes: a phase on `on`, its first renewal (R-150), in `option`
/// when the trial names one, else as a plan change naming none picks it.
#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn write_switch_phase_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    on: NaiveDate,
    plan_version_id: PlanVersionId,
    option: Option<String>,
) -> StoreResult<()> {
    let seq =
        crate::services::subscriptions::phases::list_phases_tx(conn, tenant_id, subscription_id)
            .await?
            .len();
    crate::services::subscriptions::phases::write_phase_tx(
        services,
        conn,
        actor,
        timezone_history,
        tenant_id,
        subscription_id,
        u32::try_from(seq).unwrap_or(u32::MAX),
        &SubscriptionPhaseInput {
            start_date: on,
            label: Some("After the trial".to_string()),
            terms: PhaseTerms {
                plan: Some(PhasePlan {
                    plan_version_id,
                    option,
                    component_params: vec![],
                    name: None,
                }),
                ..PhaseTerms::default()
            },
        },
    )
    .await
    .map(|_| ())
}

/// Records the outcome of the subscription's trial once its end or an ending is reached by `now`,
/// in the caller's transaction under the customer's lock; run again, it writes nothing. An ending
/// on or before the trial's end, or while it awaits a payment or a decision, cancels it.
pub(in crate::services) async fn decide_trial_end_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    row: &SubscriptionRow,
    now: DateTime<Utc>,
) -> StoreResult<Option<TrialOutcome>> {
    let Some(trial) = db(SubscriptionTrialRow::find(conn, row.id).await)? else {
        return Ok(None);
    };
    let recorded = trial.outcome.as_deref().and_then(TrialOutcome::parse);
    if recorded.is_some_and(|outcome| !outcome.is_awaiting()) {
        return Ok(None);
    }
    let now = now.naive_utc();
    let until = timezone_history.start_of(trial.until_date).naive_utc();
    let ended_by = db(SubscriptionEndingRow::list_of(conn, row.tenant_id, row.id).await)?
        .iter()
        .map(|ending| ending.at)
        .min()
        .filter(|at| *at <= now);
    let decided = match recorded {
        Some(outcome) if outcome.is_awaiting() => {
            ended_by.map(|at| (TrialOutcome::Cancelled, at.max(until)))
        }
        Some(_) => None,
        None => match ended_by.filter(|at| *at <= until) {
            Some(at) => Some((TrialOutcome::Cancelled, at)),
            None if until <= now => Some((
                at_end_tx(services, conn, actor, timezone_history, row, &trial).await?,
                until,
            )),
            None => None,
        },
    };
    let Some((outcome, at)) = decided else {
        return Ok(None);
    };
    record_tx(conn, timezone_history, row, &trial, outcome, at).await?;
    Ok(Some(outcome))
}

/// A trial awaiting its opening invoice's payment converts once its start settles (R-179): the
/// payment, or a checkout, activating it.
pub(in crate::services) async fn convert_awaiting_payment_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    at: NaiveDateTime,
) -> StoreResult<()> {
    let Some(trial) = db(SubscriptionTrialRow::find(conn, subscription_id).await)? else {
        return Ok(());
    };
    if trial.outcome.as_deref().and_then(TrialOutcome::parse) != Some(TrialOutcome::AwaitingPayment)
    {
        return Ok(());
    }
    let row = db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?;
    record_tx(
        conn,
        &row.timezone_history()?,
        &row.subscription,
        &trial,
        TrialOutcome::Converted,
        at,
    )
    .await
}

/// The trial's outcome recorded at `at`, with its `subscription.trial_ended`.
pub(in crate::services) async fn record_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    row: &SubscriptionRow,
    trial: &SubscriptionTrialRow,
    outcome: TrialOutcome,
    at: NaiveDateTime,
) -> StoreResult<()> {
    crate::services::facts::record_trial_outcome_tx(
        conn,
        timezone_history,
        row.id,
        Some((outcome, at)),
    )
    .await?;
    crate::repositories::outbox::publish_outbox_events_tx(
        conn,
        vec![OutboxEvent::SubscriptionTrialEnded(Box::new(
            TrialEndedEvent {
                id: TrialEndedEvent::event_id(row.id, trial.until_date, outcome),
                tenant_id: row.tenant_id,
                customer_id: row.customer_id,
                subscription_id: row.id,
                trial_end: trial.until_date,
                outcome,
                ended_at: at,
                trial_offer_id: trial.trial_offer_id.map(|id| id.as_uuid()),
            },
        ))],
    )
    .await?;
    crate::services::customer_emails::trials::enqueue_trial_ended_email_tx(
        conn,
        row.tenant_id,
        row.customer_id,
        row.id,
        timezone_history.day_of(at.and_utc()),
        outcome,
    )
    .await
}

/// The plan version a switch phase written on `on` moves the subscription to.
async fn switch_on_tx(
    conn: &mut PgConn,
    row: &SubscriptionRow,
    on: NaiveDate,
) -> StoreResult<Option<(PlanVersionId, Option<String>)>> {
    Ok(
        crate::services::subscriptions::phases::list_phases_tx(conn, row.tenant_id, row.id)
            .await?
            .iter()
            .filter(|phase| phase.start_date == on)
            .find_map(|phase| {
                phase
                    .terms
                    .plan
                    .as_ref()
                    .map(|plan| (plan.plan_version_id, plan.option.clone()))
            }),
    )
}

/// What a converting trial ending on `until` takes instead: its `without_card`, for a free trial
/// on a plan billing something, charged automatically with no payment method, and no plan change
/// that day. None: it converts.
async fn without_card_on_tx(
    services: &Services,
    conn: &mut PgConn,
    row: &SubscriptionRow,
    trial: &SubscriptionTrialRow,
    until: NaiveDate,
) -> StoreResult<Option<TrialWithoutCard>> {
    if !trial.free {
        return Ok(None);
    }
    let mut windows = db(SubscriptionPlanWindowRow::list_by_subscription(conn, row.id).await)?;
    windows.sort_by_key(|window| window.from_date);
    // A plan change ended the trial: the customer chose the plan it bills.
    if windows
        .iter()
        .skip(1)
        .any(|window| window.from_date == until)
    {
        return Ok(None);
    }
    let Some(version) = windows
        .iter()
        .rev()
        .find(|window| window.from_date <= until)
        .or(windows.first())
        .map(|window| window.plan_version_id)
    else {
        return Ok(None);
    };
    if crate::services::lifecycle::derived::plan_is_free_tx(conn, version, row.tenant_id).await?
        || !services
            .store
            .lacks_payment_method_tx(conn, row.tenant_id, row.id, row.charge_automatically)
            .await?
    {
        return Ok(None);
    }
    // A trial running at the upgrade converts as it did then (B1).
    Ok(Some(
        TrialWithoutCard::parse(
            &trial.without_card,
            trial.without_card_plan_version_id,
            trial.without_card_option.clone(),
        )
        .unwrap_or_default(),
    )
    .filter(|without_card| *without_card != TrialWithoutCard::Convert))
}

/// What ending the running trial `today` (the customer's) does (R-153), nothing written: the
/// outcome `move_trial` to today then the end decided on it record, and the plan a switch moves to.
pub(in crate::services) async fn preview_end_now_tx(
    services: &Services,
    conn: &mut PgConn,
    row: &SubscriptionRow,
    trial: &SubscriptionTrialRow,
    today: NaiveDate,
) -> StoreResult<TrialEndPreview> {
    let effective_date = today.max(trial.from_date);
    let (outcome, switch) = match TrialEnd::parse(&trial.end_action) {
        TrialEnd::Manual => (TrialOutcome::Converted, None),
        TrialEnd::Cancel => (TrialOutcome::Cancelled, None),
        TrialEnd::Fallback => match switch_on_tx(conn, row, trial.until_date).await? {
            Some(plan) => (TrialOutcome::Switched, Some(plan)),
            None => (TrialOutcome::Converted, None),
        },
        TrialEnd::Convert => {
            match without_card_on_tx(services, conn, row, trial, effective_date).await? {
                None | Some(TrialWithoutCard::Convert) => (TrialOutcome::Converted, None),
                Some(TrialWithoutCard::AwaitPayment) => (TrialOutcome::AwaitingPayment, None),
                Some(TrialWithoutCard::Cancel) => (TrialOutcome::Cancelled, None),
                Some(TrialWithoutCard::Switch {
                    plan_version_id,
                    option,
                }) => (TrialOutcome::Switched, Some((plan_version_id, option))),
            }
        }
    };
    let (switch_to, switch_option) = switch.unzip();
    Ok(TrialEndPreview {
        effective_date,
        outcome,
        switch_to,
        switch_option: switch_option.flatten(),
    })
}

/// What the trial's recorded end makes of its end: a converting one takes [`without_card_on_tx`].
/// A write it cannot make (the switch, the end date) leaves it awaiting payment, recorded on the
/// subscription's activity for the team to act on.
async fn at_end_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    row: &SubscriptionRow,
    trial: &SubscriptionTrialRow,
) -> StoreResult<TrialOutcome> {
    let until = trial.until_date;
    match TrialEnd::parse(&trial.end_action) {
        TrialEnd::Manual => return Ok(TrialOutcome::AwaitingDecision),
        // Its end date moved off the trial's end: it went on.
        TrialEnd::Cancel => return Ok(TrialOutcome::Converted),
        TrialEnd::Fallback => {
            return Ok(if switch_on_tx(conn, row, until).await?.is_some() {
                TrialOutcome::Switched
            } else {
                TrialOutcome::Converted
            });
        }
        TrialEnd::Convert => {}
    }
    let Some(without_card) = without_card_on_tx(services, conn, row, trial, until).await? else {
        return Ok(TrialOutcome::Converted);
    };
    let (tenant_id, subscription_id) = (row.tenant_id, row.id);
    let written = match &without_card {
        TrialWithoutCard::AwaitPayment => return Ok(TrialOutcome::AwaitingPayment),
        TrialWithoutCard::Convert => return Ok(TrialOutcome::Converted),
        TrialWithoutCard::Cancel => services
            .store
            .transaction_with(conn, |conn| {
                async move {
                    crate::services::facts::record_end_date_tx(
                        conn,
                        tenant_id,
                        subscription_id,
                        Some(until),
                        actor,
                    )
                    .await
                }
                .scope_boxed()
            })
            .await
            .map(|()| TrialOutcome::Cancelled),
        TrialWithoutCard::Switch {
            plan_version_id,
            option,
        } => {
            let (plan_version_id, option) = (*plan_version_id, option.clone());
            services
                .store
                .transaction_with(conn, |conn| {
                    async move {
                        write_switch_phase_tx(
                            services,
                            conn,
                            actor,
                            timezone_history,
                            tenant_id,
                            subscription_id,
                            until,
                            plan_version_id,
                            option,
                        )
                        .await
                    }
                    .scope_boxed()
                })
                .await
                .map(|()| TrialOutcome::Switched)
        }
    };
    match written {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            log::error!(
                "Trial end of subscription {subscription_id} without a payment method could not \
                 {} and was left awaiting payment: {error:?}",
                without_card.as_str()
            );
            // A refusal the tenant can act on (an option not sold in the subscription's
            // currency, a version gone) is shown as it is; anything else stays generic.
            let reason = match error.current_context() {
                meteroid_domain::errors::StoreError::InvalidArgument(message) => {
                    Some(message.clone())
                }
                _ => None,
            };
            record_failed_end_tx(services, conn, row, without_card, reason).await?;
            Ok(TrialOutcome::AwaitingPayment)
        }
    }
}

/// A trial end action that could not be written, on the subscription's activity: `reason` when
/// the tenant can act on it, else a generic one; the error itself is logged.
async fn record_failed_end_tx(
    services: &Services,
    conn: &mut PgConn,
    row: &SubscriptionRow,
    without_card: TrialWithoutCard,
    reason: Option<String>,
) -> StoreResult<()> {
    use crate::repositories::entity_activity::EntityActivityInterface;
    use meteroid_domain::entity_activity::{Activity, ActivityType, AuditInput, EntityType};
    let activity = Activity::new(
        ActivityType::SubscriptionTrialEndActionFailed,
        EntityType::Subscription,
        row.id.as_uuid(),
    )
    .agg_customer(row.customer_id)
    .with_metadata(serde_json::json!({
        "action": without_card.as_str(),
        "plan_version_id": without_card.plan_version_id().map(|id| id.to_string()),
        "option": without_card.option(),
        "outcome": TrialOutcome::AwaitingPayment.as_str(),
        "error": reason.unwrap_or_else(|| "The change could not be written. Act on the subscription by hand, or contact support if it happens again.".to_string()),
    }));
    services
        .store
        .record_tx(
            conn,
            row.tenant_id,
            &Actor::System,
            AuditInput::Activity(activity),
        )
        .await
}
