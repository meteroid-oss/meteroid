//! The one way a subscription starts: every transition to Active or TrialActive from a state that
//! had not started goes through `mark_subscription_started_tx`, so what is owed at start (the
//! credit of promo codes applied before it started, its `Activated` webhook) follows every
//! activation path, once. An activation paid before the start date only settles
//! the start: the billing controller starts the subscription on that date, through here too.
use crate::services::Services;
use crate::services::credit::coupon_grant::{
    has_started, mint_started_subscription_coupon_credit_tx,
};
use crate::store::PgConn;
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{SubscriptionId, TenantId};
use diesel_models::enums::SubscriptionStatusEnum;
pub(crate) use diesel_models::subscription_facts::StartSettledBy;
use diesel_models::subscriptions::{SubscriptionCycleRowPatch, SubscriptionRow};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::outbox_event::SubscriptionUpdateType;
use scoped_futures::ScopedFutureExt;

pub(crate) enum StartTransition {
    /// First activation: a no-op once `activated_at` is set. It settles the start, `by`.
    Activate {
        current_period_start: NaiveDate,
        current_period_end: Option<NaiveDate>,
        status: SubscriptionStatusEnum,
        by: StartSettledBy,
    },
    /// TrialExpired back to Active once paid: the payment settles the start.
    TrialExpiredToActive {
        current_period_start: NaiveDate,
        current_period_end: Option<NaiveDate>,
    },
    /// A lifecycle transition of a subscription that had not started (its start date, a trial).
    Cycle(SubscriptionCycleRowPatch),
}

/// The opening period of a subscription whose fixed term ends in it stops at its end date, as a
/// renewal's does (R-084).
pub(crate) fn cut_at_term_end(
    end_date: Option<NaiveDate>,
    current_period_end: Option<NaiveDate>,
) -> Option<NaiveDate> {
    match (end_date, current_period_end) {
        (Some(end_date), Some(end)) if end_date <= end => Some(end_date),
        _ => current_period_end,
    }
}

pub(in crate::services) async fn mark_subscription_started_tx(
    conn: &mut PgConn,
    services: &Services,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    transition: StartTransition,
) -> StoreResult<()> {
    mark_subscription_started_at_tx(
        conn,
        services,
        tenant_id,
        subscription_id,
        transition,
        common_clock::now(),
    )
    .await
}

/// The subscription row's own start: the one writer of these row updates.
#[allow(clippy::disallowed_methods)]
async fn write_start(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    end_date: Option<NaiveDate>,
    transition: StartTransition,
) -> StoreResult<()> {
    match transition {
        StartTransition::Activate {
            current_period_start,
            current_period_end,
            status,
            by: _,
        } => {
            let current_period_end = cut_at_term_end(end_date, current_period_end);
            SubscriptionRow::activate_subscription(
                conn,
                &subscription_id,
                &tenant_id,
                current_period_start,
                current_period_end,
                status,
            )
            .await
        }
        StartTransition::TrialExpiredToActive {
            current_period_start,
            current_period_end,
        } => {
            let current_period_end = cut_at_term_end(end_date, current_period_end);
            SubscriptionRow::transition_trial_expired_to_active(
                conn,
                &subscription_id,
                &tenant_id,
                current_period_start,
                current_period_end,
            )
            .await
        }
        StartTransition::Cycle(patch) => {
            if patch.id != subscription_id || patch.tenant_id != tenant_id {
                return Err(Report::new(StoreError::InvalidArgument(
                    "the cycle transition is for another subscription".to_owned(),
                )));
            }
            patch.patch(conn).await
        }
    }
    .map_err(Into::<Report<StoreError>>::into)?;
    Ok(())
}

/// `mark_subscription_started_tx` at `at`, the moment it starts in business time: the clock, or
/// a replay's moment.
pub(in crate::services) async fn mark_subscription_started_at_tx(
    conn: &mut PgConn,
    services: &Services,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    transition: StartTransition,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    let displayed = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let timezone_history = displayed.timezone_history()?;
    let before = displayed.subscription;
    if let StartTransition::Activate { by, .. } = &transition
        && at < timezone_history.start_of(before.start_date)
    {
        return settle_start_before_its_date_tx(conn, services, &before, *by, at).await;
    }
    let starts_trial = match &transition {
        StartTransition::Activate { status, .. } => *status == SubscriptionStatusEnum::TrialActive,
        StartTransition::TrialExpiredToActive { .. } => false,
        StartTransition::Cycle(patch) => patch.status == Some(SubscriptionStatusEnum::TrialActive),
    };
    let settled_by = match &transition {
        StartTransition::Activate { by, .. } => Some(*by),
        StartTransition::TrialExpiredToActive { .. } => Some(StartSettledBy::Payment),
        StartTransition::Cycle(_) => None,
    };
    write_start(
        conn,
        tenant_id,
        subscription_id,
        before.end_date,
        transition,
    )
    .await?;
    if let Some(by) = settled_by {
        settle_start_at_tx(conn, tenant_id, subscription_id, by, at).await?;
    }
    mint_started_subscription_coupon_credit_tx(
        conn,
        &*services.store.hooks.credit,
        tenant_id,
        subscription_id,
        at,
    )
    .await?;
    crate::services::offers::materialize_started_tx(services, conn, tenant_id, subscription_id, at)
        .await?;
    if starts_trial {
        crate::services::customer_emails::trials::enqueue_trial_started_email_tx(
            conn,
            tenant_id,
            subscription_id,
        )
        .await?;
    }
    let after = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .subscription;
    // Only the write that starts it: a repeated activation, or a renewal, finds it started. A
    // trial that expired unpaid had stopped, so its payment starts it again.
    if !has_started(&before) && has_started(&after) {
        services
            .emit_subscription_updated_tx(
                conn,
                tenant_id,
                subscription_id,
                SubscriptionUpdateType::Activated,
            )
            .await?;
    }
    Ok(())
}

/// An activation paid before the start date: activated when paid, so a cancellation before the
/// start gives the payment back and counts it out no earlier than it was counted in. Its status
/// and period stay the billing controller's, pending until the start date.
async fn settle_start_before_its_date_tx(
    conn: &mut PgConn,
    services: &Services,
    row: &SubscriptionRow,
    by: StartSettledBy,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    SubscriptionRow::stamp_activated_at(conn, &row.id, &row.tenant_id, at.naive_utc())
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    settle_start_at_tx(conn, row.tenant_id, row.id, by, at).await?;
    services
        .derive_state_tx(conn, &Actor::System, row.tenant_id, row.id, at)
        .await?;
    Ok(())
}

/// Records that the start is paid for, `by`, at `at`: a trial awaiting that payment converts.
async fn settle_start_at_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    by: StartSettledBy,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    crate::services::facts::settle_start_tx(conn, tenant_id, subscription_id, at.naive_utc(), by)
        .await?;
    crate::services::trials::ending::convert_awaiting_payment_tx(
        conn,
        tenant_id,
        subscription_id,
        at.naive_utc(),
    )
    .await
}

impl crate::services::ServicesEdge {
    /// A subscription a sandbox replay starts at `start`, as the lifecycle would have: inserted not
    /// started, then activated with its first period issued and its coupons redeemed at `start`.
    pub(crate) async fn start_replayed_subscription(
        &self,
        actor: meteroid_domain::entity_activity::Actor,
        subscription: meteroid_domain::CreateSubscription,
        tenant_id: TenantId,
        start: DateTime<Utc>,
        delivery: crate::services::InvoiceDelivery,
    ) -> StoreResult<(
        meteroid_domain::CreatedSubscription,
        Option<meteroid_domain::DetailedInvoice>,
    )> {
        if start > common_clock::now() {
            return Err(Report::new(StoreError::InvalidArgument(
                "a subscription cannot be started at a future moment".to_owned(),
            )));
        }
        let mut conn = self.store.get_conn().await?;
        let actor = &actor;
        let subscription = &subscription;
        let (created, invoice) = self
            .services
            .transaction_reading_usage_first(&mut conn, |services, conn| {
                let batch = vec![subscription.clone()];
                async move {
                    let context = services
                        .gather_subscription_context(
                            conn,
                            &batch,
                            tenant_id,
                            &services.store.settings.crypt_key,
                        )
                        .await?;
                    let details = services.build_subscription_details(&batch, &context)?;
                    let mut processed = Vec::with_capacity(details.len());
                    for sub in details {
                        if sub.customer.timezone_history.day_of(start)
                            != sub.subscription.start_date
                        {
                            return Err(Report::new(StoreError::InvalidArgument(
                                "a subscription is started on its start date".to_owned(),
                            )));
                        }
                        let payment = services.setup_payment_provider(&sub, &context)?;
                        let mut one = services
                            .process_subscription(&sub, &payment, &context, tenant_id, None)?;
                        one.defer_start()?;
                        processed.push(one);
                    }
                    let created = services
                        .persist_subscriptions_at(
                            conn,
                            actor,
                            &processed,
                            tenant_id,
                            &services.store.settings.public_url,
                            start,
                        )
                        .await?
                        .pop()
                        .ok_or_else(|| {
                            Report::new(StoreError::InsertError).attach("No subscription inserted")
                        })?;
                    let invoice = services
                        .replay_subscription_at_tx(conn, tenant_id, created.id, start, delivery)
                        .await?;
                    Ok((created, invoice))
                }
                .scope_boxed()
            })
            .await?;
        self.services
            .handle_post_insertion(
                actor,
                self.store.eventbus.clone(),
                std::slice::from_ref(&created),
            )
            .await?;
        Ok((created, invoice))
    }
}
