//! A signed payment schedule (ADR-0022 §6, R-197): a quote's milestones, written on the
//! subscription it converts to, each billed once by a one-time fee row: on signature with the
//! first invoice, on its date, on its event once the operator dates it, or on an early ending.
use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, QuoteId, SubscriptionId, TenantId};
use diesel_models::PgConn;
use diesel_models::contract_milestones::{QuoteMilestoneRow, SubscriptionMilestoneRow};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use scoped_futures::ScopedFutureExt;

use crate::services::Services;
use crate::services::subscriptions::lock_in::{
    milestone_row_id, one_time_row, termination_fee_row_id,
};
use meteroid_domain::StoreResult;
use meteroid_domain::SubscriptionDetails;
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscription_phases::{
    MILESTONE_EVENT, MilestoneDue, MilestoneState, QuoteMilestone, SubscriptionMilestone,
};

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

pub(crate) fn quote_milestone_of(row: &QuoteMilestoneRow) -> QuoteMilestone {
    QuoteMilestone {
        label: row.label.clone(),
        amount_subunit: row.amount_subunit,
        due: MilestoneDue::from_columns(&row.due, row.due_date),
    }
}

fn milestone_of(row: SubscriptionMilestoneRow) -> SubscriptionMilestone {
    let state = match (row.billed_at, row.waived_at) {
        (_, Some(at)) => MilestoneState::Waived {
            at,
            reason: row.waived_reason.unwrap_or_default(),
        },
        (Some(at), None) => MilestoneState::Billed {
            at,
            on_ending: row.on_ending,
        },
        (None, None) => MilestoneState::Pending,
    };
    SubscriptionMilestone {
        id: row.id,
        subscription_id: row.subscription_id,
        label: row.label,
        amount_subunit: row.amount_subunit,
        due: MilestoneDue::from_columns(&row.due, row.due_date),
        due_kind: row.due,
        state,
    }
}

pub(crate) async fn quote_milestones_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Vec<QuoteMilestone>> {
    Ok(
        db(QuoteMilestoneRow::list(conn, tenant_id, quote_id).await)?
            .iter()
            .map(quote_milestone_of)
            .collect(),
    )
}

/// A quote's milestones, checked when saved and when sent: a date is after today.
pub(crate) fn check_quote_milestones(
    milestones: &[QuoteMilestone],
    today: NaiveDate,
) -> StoreResult<()> {
    if milestones.len() > 24 {
        return Err(invalid("a payment schedule has at most 24 milestones"));
    }
    for milestone in milestones {
        milestone.validate().map_err(invalid)?;
        if let MilestoneDue::Date { date } = milestone.due
            && date <= today
        {
            return Err(invalid(format!(
                "the milestone {} is dated {date}: a date after today",
                milestone.label.trim()
            )));
        }
    }
    Ok(())
}

/// The milestones a converted quote signed, written on its subscription; one on signature billed
/// with its first invoice, a date passed already billed now.
pub(in crate::services) async fn write_quote_milestones_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    quote_id: QuoteId,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    let rows = db(QuoteMilestoneRow::list(conn, tenant_id, quote_id).await)?;
    if rows.is_empty() {
        return Ok(());
    }
    let now = common_clock::now().naive_utc();
    let written: Vec<SubscriptionMilestoneRow> = rows
        .iter()
        .map(|row| SubscriptionMilestoneRow {
            id: uuid::Uuid::now_v7(),
            tenant_id,
            subscription_id,
            quote_milestone_id: Some(row.id),
            position: row.position,
            label: row.label.clone(),
            amount_subunit: row.amount_subunit,
            due: row.due.clone(),
            due_date: row.due_date,
            component_id: None,
            on_ending: false,
            billed_at: None,
            waived_at: None,
            waived_reason: None,
            created_at: now,
        })
        .collect();
    db(SubscriptionMilestoneRow::insert_batch(conn, &written).await)?;
    let today = common_clock::now().date_naive();
    let details = crate::repositories::SubscriptionInterface::get_subscription_details_with_conn(
        services.store.as_ref(),
        conn,
        tenant_id,
        subscription_id,
    )
    .await?;
    for row in written {
        let due_now = match MilestoneDue::from_columns(&row.due, row.due_date) {
            MilestoneDue::Signature => true,
            MilestoneDue::Date { date } => date <= today,
            MilestoneDue::Event => false,
        };
        if due_now {
            bill_milestone_tx(services, conn, actor, &details, &row).await?;
        }
    }
    Ok(())
}

/// Writes the milestone's fee row from today and settles it as a change of that day: on an
/// adjustment invoice once the subscription bills, else with its first invoice (R-093).
async fn bill_milestone_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    details: &SubscriptionDetails,
    milestone: &SubscriptionMilestoneRow,
) -> StoreResult<()> {
    use crate::services::evaluate::change::{Change, GiveBack};
    let sub = &details.subscription;
    let today = common_clock::now().date_naive();
    let id = milestone_row_id(milestone.id);
    let row = one_time_row(
        sub.id,
        id,
        &milestone.label,
        milestone.amount_subunit,
        &sub.currency,
        today,
    )?;
    db(row.insert(conn).await)?;
    let now = common_clock::now().naive_utc();
    db(SubscriptionMilestoneRow::mark_billed(conn, milestone.id, id, false, now).await)?;
    let billing = sub.activated_at.is_some()
        && sub.billing_start_date.unwrap_or(sub.start_date) <= today
        && !(sub.status == meteroid_domain::SubscriptionStatusEnum::TrialActive
            && crate::services::subscriptions::trial_is_free_tx(conn, sub).await?);
    if billing {
        services
            .settle_change_tx(
                conn,
                actor,
                sub,
                &details.customer,
                &Change::of_rows(today, GiveBack::LatestFirst, "milestone").without_packs(),
                common_clock::now(),
                "Contract milestone",
                meteroid_domain::enums::CreditNoteOrigin::Amendment,
            )
            .await?;
    }
    services
        .derive_state_tx(conn, actor, sub.tenant_id, sub.id, common_clock::now())
        .await?;
    audit_tx(
        services,
        conn,
        actor,
        details,
        milestone,
        serde_json::json!({ "milestone_billed": { "label": milestone.label, "amount_subunit": milestone.amount_subunit } }),
    )
    .await
}

async fn audit_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    details: &SubscriptionDetails,
    milestone: &SubscriptionMilestoneRow,
    metadata: serde_json::Value,
) -> StoreResult<()> {
    use crate::repositories::entity_activity::EntityActivityInterface;
    use meteroid_domain::entity_activity::{Activity, ActivityType, AuditInput, EntityType};
    let mut metadata = metadata;
    metadata["milestone_id"] = serde_json::json!(milestone.id);
    let activity = Activity::new(
        ActivityType::EntityUpdated,
        EntityType::Subscription,
        details.subscription.id.as_uuid(),
    )
    .agg_customer(details.subscription.customer_id)
    .with_metadata(metadata);
    services
        .store
        .record_tx(
            conn,
            details.subscription.tenant_id,
            actor,
            AuditInput::Activity(activity),
        )
        .await
}

/// Replaces a quote's payment schedule once checked; the caller locks the quote, a draft.
pub(crate) async fn replace_quote_milestones_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    milestones: &[QuoteMilestone],
) -> StoreResult<()> {
    check_quote_milestones(milestones, common_clock::now().date_naive())?;
    let now = common_clock::now().naive_utc();
    let rows: Vec<QuoteMilestoneRow> = milestones
        .iter()
        .enumerate()
        .map(|(position, milestone)| {
            let (due, due_date) = milestone.due.columns();
            QuoteMilestoneRow {
                id: uuid::Uuid::now_v7(),
                tenant_id,
                quote_id,
                position: i32::try_from(position).unwrap_or(i32::MAX),
                label: milestone.label.trim().to_string(),
                amount_subunit: milestone.amount_subunit,
                due,
                due_date,
                created_at: now,
            }
        })
        .collect();
    db(QuoteMilestoneRow::replace(conn, tenant_id, quote_id, &rows).await)
}

impl Services {
    pub(in crate::services) async fn get_quote_milestones(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Vec<QuoteMilestone>> {
        let mut conn = self.store.get_conn().await?;
        quote_milestones_tx(&mut conn, tenant_id, quote_id).await
    }

    /// Replaces a draft quote's payment schedule, and its document with it: what is signed states
    /// what is billed.
    pub(in crate::services) async fn set_quote_milestones(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        milestones: Vec<QuoteMilestone>,
    ) -> StoreResult<Vec<QuoteMilestone>> {
        self.store
            .transaction(|conn| {
                async move {
                    let quote = db(diesel_models::quotes::QuoteRow::find_by_id_for_update(
                        conn, tenant_id, quote_id,
                    )
                    .await)?;
                    if quote.status != diesel_models::enums::QuoteStatusEnum::Draft {
                        return Err(invalid(
                            "a quote's payment schedule is set while it is a draft: what was sent is signed as it was",
                        ));
                    }
                    replace_quote_milestones_tx(conn, tenant_id, quote_id, &milestones).await?;
                    crate::repositories::quote_signing::refresh_quote_document_tx(
                        conn, tenant_id, quote_id,
                    )
                    .await?;
                    quote_milestones_tx(conn, tenant_id, quote_id).await
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn list_subscription_milestones(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Vec<SubscriptionMilestone>> {
        let mut conn = self.store.get_conn().await?;
        Ok(
            db(SubscriptionMilestoneRow::list(&mut conn, tenant_id, subscription_id).await)?
                .into_iter()
                .map(milestone_of)
                .collect(),
        )
    }

    /// Dates a milestone not billed yet: an event reached ("go-live"), or a date moved. A date
    /// today or past bills it now (R-197).
    pub(in crate::services) async fn date_subscription_milestone(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        milestone_id: uuid::Uuid,
        date: NaiveDate,
    ) -> StoreResult<SubscriptionMilestone> {
        self.with_pending_milestone(tenant_id, milestone_id, |services, conn, details, row| {
            let actor = actor.clone();
            async move {
                if let Some(term) = diesel_models::subscription_phases::SubscriptionTermRow::find(
                    conn,
                    &tenant_id,
                    details.subscription.id,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                    && !term.auto_renew
                    && date >= term.term_end
                {
                    return Err(invalid(format!(
                        "the term ends on {}: a milestone is billed before",
                        term.term_end
                    )));
                }
                db(SubscriptionMilestoneRow::set_due_date(conn, row.id, Some(date)).await)?;
                audit_tx(
                    services,
                    conn,
                    &actor,
                    &details,
                    &row,
                    serde_json::json!({ "milestone_dated": { "label": row.label, "date": date } }),
                )
                .await?;
                if date <= common_clock::now().date_naive() {
                    let row = SubscriptionMilestoneRow {
                        due_date: Some(date),
                        ..row
                    };
                    bill_milestone_tx(services, conn, &actor, &details, &row).await?;
                }
                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    /// Waives a milestone not billed yet, with its reason: it is never billed.
    pub(in crate::services) async fn waive_subscription_milestone(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        milestone_id: uuid::Uuid,
        reason: String,
    ) -> StoreResult<SubscriptionMilestone> {
        let reason = reason.trim().to_string();
        if !(1..=500).contains(&reason.chars().count()) {
            return Err(invalid("a waiver gives its reason, at most 500 characters"));
        }
        self.with_pending_milestone(tenant_id, milestone_id, |services, conn, details, row| {
            let actor = actor.clone();
            let reason = reason.clone();
            async move {
                let now = common_clock::now().naive_utc();
                db(SubscriptionMilestoneRow::waive(conn, row.id, &reason, now).await)?;
                audit_tx(
                    services,
                    conn,
                    &actor,
                    &details,
                    &row,
                    serde_json::json!({ "milestone_waived": { "label": row.label, "reason": reason } }),
                )
                .await
            }
            .scope_boxed()
        })
        .await
    }

    /// `write` on a milestone still pending, under its customer's lock, then the milestone.
    async fn with_pending_milestone<'s, W>(
        &'s self,
        tenant_id: TenantId,
        milestone_id: uuid::Uuid,
        write: W,
    ) -> StoreResult<SubscriptionMilestone>
    where
        W: for<'c> FnOnce(
                &'c Services,
                &'c mut PgConn,
                SubscriptionDetails,
                SubscriptionMilestoneRow,
            ) -> scoped_futures::ScopedBoxFuture<'c, 'c, StoreResult<()>>
            + Send
            + 's,
    {
        self.store
            .transaction(|conn| {
                async move {
                    let row = db(SubscriptionMilestoneRow::find(
                        conn,
                        tenant_id,
                        milestone_id,
                    )
                    .await)?
                    .ok_or_else(|| {
                        Report::new(StoreError::ValueNotFound("milestone".to_string()))
                    })?;
                    let lock = SubscriptionRow::lock_customer_of_tenant(
                        conn,
                        tenant_id,
                        row.subscription_id,
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                    diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
                    let row = db(SubscriptionMilestoneRow::find(conn, tenant_id, milestone_id).await)?
                        .ok_or_else(|| {
                            Report::new(StoreError::ValueNotFound("milestone".to_string()))
                        })?;
                    let details =
                        crate::repositories::SubscriptionInterface::get_subscription_details_with_conn(
                            self.store.as_ref(),
                            conn,
                            tenant_id,
                            row.subscription_id,
                        )
                        .await?;
                    if details.subscription.status.is_terminal() {
                        return Err(Report::new(StoreError::Conflict(
                            "the subscription has ended: its milestones are settled".to_string(),
                        )));
                    }
                    if row.component_id.is_some() || row.billed_at.is_some() || row.waived_at.is_some()
                    {
                        return Err(Report::new(StoreError::Conflict(format!(
                            "the milestone {} is billed or waived already",
                            row.label
                        ))));
                    }
                    let id = row.id;
                    write(self, conn, details, row).await?;
                    let row = db(SubscriptionMilestoneRow::find(conn, tenant_id, id).await)?
                        .ok_or_else(|| {
                            Report::new(StoreError::ValueNotFound("milestone".to_string()))
                        })?;
                    Ok(milestone_of(row))
                }
                .scope_boxed()
            })
            .await
    }

    /// Bills the milestones whose date has come, of live subscriptions, each in its own
    /// transaction; returns how many were billed.
    pub(in crate::services) async fn bill_due_milestones(
        &self,
        today: NaiveDate,
    ) -> StoreResult<usize> {
        let due = {
            let mut conn = self.store.get_conn().await?;
            db(SubscriptionMilestoneRow::list_due(&mut conn, today, 500).await)?
        };
        let mut billed = 0;
        for (tenant_id, subscription_id, milestone_id) in due {
            let result = self
                .with_pending_milestone(tenant_id, milestone_id, |services, conn, details, row| {
                    async move {
                        bill_milestone_tx(services, conn, &Actor::System, &details, &row).await
                    }
                    .scope_boxed()
                })
                .await;
            match result {
                Ok(_) => billed += 1,
                Err(error) => log::warn!(
                    "Milestone {milestone_id} of subscription {subscription_id} was not billed: {error:?}"
                ),
            }
        }
        Ok(billed)
    }
}

impl crate::services::ServicesEdge {
    /// The milestones due by `today` billed (R-197).
    pub async fn bill_due_milestones(&self, today: NaiveDate) -> StoreResult<usize> {
        self.services.bill_due_milestones(today).await
    }
}

/// A fee row a subscription's contract bills apart from its plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractCharge {
    Milestone,
    TerminationFee,
}

/// The fee rows of `subscription_id` its contract writes: its milestones' and its termination
/// fee's, by the ids they are always written with.
pub async fn contract_charges(
    store: &crate::Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<
    std::collections::HashMap<common_domain::ids::SubscriptionPriceComponentId, ContractCharge>,
> {
    let mut conn = store.get_conn().await?;
    let mut charges: std::collections::HashMap<_, _> =
        db(SubscriptionMilestoneRow::list(&mut conn, tenant_id, subscription_id).await)?
            .into_iter()
            .map(|row| (milestone_row_id(row.id), ContractCharge::Milestone))
            .collect();
    charges.insert(
        termination_fee_row_id(subscription_id),
        ContractCharge::TerminationFee,
    );
    Ok(charges)
}

/// An event milestone dated by the operator still reads as signed: on its event.
pub fn signed_due(milestone: &SubscriptionMilestone) -> MilestoneDue {
    if milestone.due_kind == MILESTONE_EVENT {
        MilestoneDue::Event
    } else {
        milestone.due
    }
}
