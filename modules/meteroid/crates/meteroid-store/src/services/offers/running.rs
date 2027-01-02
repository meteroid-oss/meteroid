//! A running subscription given an offer or a code (R-184), and its grants ended early (R-185).
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, CouponId, CreditGrantId, CustomerId, OfferApplicationId, OfferGrantId,
    OfferId, SubscriptionId, TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::applied_coupons::{AppliedCouponDetailedRow, AppliedCouponRow};
use diesel_models::customer_credit::CustomerCreditGrantRow;
use diesel_models::entitlements::EntitlementRow;
use diesel_models::offers::{OfferApplicationItemRow, OfferApplicationRow};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use itertools::Itertools;

use super::apply::{self, DiscountStart, Owner};
use super::codes::{
    self, Anchoring, CheckedCode, CodeAsk, CodeContext, CodeRefusal, CodeUse, Redeemed, Redemption,
};
use super::follow::{AddOnEndMove, move_add_on_end_tx};
use super::{catalog, db, invalid};
use crate::repositories::SubscriptionInterface;
use crate::repositories::entity_activity::EntityActivityInterface;
use crate::services::Services;
use meteroid_domain::StoreResult;
use meteroid_domain::credit::source;
use meteroid_domain::entity_activity::{Activity, ActivityType, AuditInput, EntityType};
use meteroid_domain::enums::ScheduledEventTypeEnum;
use meteroid_domain::errors::{NotApplicable, OfferRefusal, StoreError};
use meteroid_domain::offers::{GrantDefinition, GrantTarget, Offer, OfferSource};
use meteroid_domain::usage_alert_events::GrantEndReason;
use meteroid_domain::{Subscription, SubscriptionDetails, SubscriptionStatusEnum};

fn not_found(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::ValueNotFound(message.into()))
}

/// The customer of the subscription locked, its billing inputs bumped: open drafts recompute.
/// Gives the customer's zones, read with the lock.
async fn lock_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<TimezoneHistory> {
    let lock = SubscriptionRow::lock_customer_of_tenant(conn, tenant_id, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
    Ok(lock.timezone_history().clone())
}

/// A subscription given something mid-life runs: active or in its trial, activated, no
/// cancellation or plan change pending (R-184).
fn ensure_running(details: &SubscriptionDetails) -> StoreResult<()> {
    let subscription = &details.subscription;
    if !matches!(
        subscription.status,
        SubscriptionStatusEnum::Active | SubscriptionStatusEnum::TrialActive
    ) || subscription.activated_at.is_none()
    {
        return Err(invalid("an offer is applied to a running subscription"));
    }
    if details.pending_events.iter().any(|event| {
        matches!(
            event.event_type,
            ScheduledEventTypeEnum::CancelSubscription | ScheduledEventTypeEnum::ApplyPlanChange
        )
    }) {
        return Err(
            meteroid_domain::errors::StateRefusal::SubscriptionChangePending.report(
                StoreError::FailedPrecondition(
                    "the subscription has a pending cancellation or plan change".to_string(),
                ),
            ),
        );
    }
    Ok(())
}

async fn running_tx(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<SubscriptionDetails> {
    lock_tx(conn, tenant_id, subscription_id).await?;
    let details = services
        .store
        .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
        .await?;
    ensure_running(&details)?;
    Ok(details)
}

/// Why `offer` cannot be given to the running `subscription` whose discounts would start on
/// `discounts_from`: a trial, discounts starting after its end, a grant not givable in its
/// currency (R-184, R-189).
fn unapplicable(
    offer: &Offer,
    subscription: &Subscription,
    discounts_from: NaiveDate,
) -> Option<(OfferRefusal, String)> {
    if offer.trial.is_some() {
        return Some((
            OfferRefusal::TrialNotApplicable,
            format!(
                "the offer {} gives a trial, given when a subscription is created",
                offer.name
            ),
        ));
    }
    let discounts = offer
        .grants
        .iter()
        .any(|grant| matches!(grant.definition, GrantDefinition::Discount(_)));
    if discounts
        && subscription
            .end_date
            .is_some_and(|end| end <= discounts_from)
    {
        return Some((
            OfferRefusal::NotApplicable(NotApplicable::EndsBefore),
            format!(
                "the subscription ends before the discounts of the offer {} would start on \
                 {discounts_from}",
                offer.name
            ),
        ));
    }
    let currency = subscription.currency.as_str();
    offer.grants.iter().find_map(|grant| {
        super::resolve::not_givable_in(grant, currency).map(|reason| {
            (
                OfferRefusal::NotApplicable(reason),
                format!(
                    "the offer {} gives a grant that cannot be given in {currency}, the \
                     subscription's currency",
                    offer.name
                ),
            )
        })
    })
}

/// A code checked for the running subscription `details` as of `at` (R-181 `Running`, R-184),
/// with the day its discounts would start. `lock`: the redemption's check, in its transaction.
pub(super) async fn check_now_tx(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    code: &CodeAsk<'_>,
    lock: bool,
    at: DateTime<Utc>,
) -> StoreResult<(Result<CheckedCode, CodeRefusal>, NaiveDate)> {
    let subscription = &details.subscription;
    let add_on_ids: Vec<AddOnId> = details.add_ons.iter().map(|a| a.add_on_id).collect();
    let discounts_from = crate::services::subscriptions::coupon_start(conn, details, at).await?;
    let context = CodeContext {
        tenant_id: subscription.tenant_id,
        customer: Some(subscription.customer_id),
        plan: Some((subscription.plan_id, subscription.plan_version_id)),
        add_on_ids: &add_on_ids,
        currency: Some(subscription.currency.as_str()),
        at,
        use_: CodeUse::Running {
            subscription: subscription.id,
        },
    };
    let checked = codes::check_explained_tx(conn, &context, std::slice::from_ref(code), lock)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| invalid("the code was not checked"))?
        .and_then(
            |checked| match unapplicable(&checked.offer, subscription, discounts_from) {
                Some((refusal, message)) => Err(CodeRefusal {
                    refusal,
                    message,
                    coupon: Some(Box::new(checked.coupon)),
                }),
                None => Ok(checked),
            },
        );
    Ok((checked, discounts_from))
}

/// What a code would give the running subscription now, or why it is refused; nothing locked.
pub(super) async fn check_redeem_now_tx(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    code: &CodeAsk<'_>,
) -> StoreResult<Result<CheckedCode, CodeRefusal>> {
    let details = services
        .store
        .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
        .await?;
    ensure_running(&details)?;
    Ok(
        check_now_tx(conn, &details, code, false, common_clock::now())
            .await?
            .0,
    )
}

#[allow(clippy::too_many_arguments)]
async fn record_activity_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    customer_id: CustomerId,
    kind: ActivityType,
    metadata: serde_json::Value,
) -> StoreResult<()> {
    services
        .store
        .record_tx(
            conn,
            tenant_id,
            actor,
            AuditInput::Activity(
                Activity::new(kind, EntityType::Subscription, subscription_id.as_uuid())
                    .agg_customer(customer_id)
                    .with_metadata(metadata),
            ),
        )
        .await
}

/// The catalog offer `offer_id` checked for the running subscription `details` as of `at` (R-184),
/// with the day its discounts would start; the inner error is why it is refused.
async fn check_offer_now_tx(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    offer_id: OfferId,
    at: DateTime<Utc>,
) -> StoreResult<(StoreResult<Offer>, NaiveDate)> {
    let subscription = &details.subscription;
    let tenant_id = subscription.tenant_id;
    let discounts_from = crate::services::subscriptions::coupon_start(conn, details, at).await?;
    let refused = |report: Report<StoreError>| -> StoreResult<(StoreResult<Offer>, NaiveDate)> {
        Ok((Err(report), discounts_from))
    };
    let offer = match super::resolve::catalog_offer_tx(conn, tenant_id, offer_id).await {
        Ok(offer) => offer,
        Err(unavailable) => return refused(unavailable),
    };
    if let Some((refusal, message)) = unapplicable(&offer, subscription, discounts_from) {
        return refused(refusal.report(message));
    }
    if offer.grants.is_empty() {
        return refused(invalid("the offer gives no grant"));
    }
    if db(OfferApplicationRow::find(conn, &tenant_id, subscription.id, offer.id).await)?.is_some() {
        return refused(
            OfferRefusal::AlreadyApplied
                .report("this offer is already applied to the subscription"),
        );
    }
    let plan = crate::services::trials::PlanRef::of_version_tx(
        conn,
        tenant_id,
        subscription.plan_version_id,
    )
    .await?;
    if super::resolve::given_tx(conn, tenant_id, subscription.customer_id, &offer, &plan).await? {
        return refused(OfferRefusal::AlreadyGiven.report(format!(
            "the customer has already had this offer ({})",
            offer.name
        )));
    }
    Ok((Ok(offer), discounts_from))
}

/// What a catalog offer would give the running subscription now, with the day its discounts
/// start, or why it is refused (the inner error); nothing locked.
pub(super) async fn check_apply_now_tx(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    offer_id: OfferId,
) -> StoreResult<StoreResult<(Offer, NaiveDate)>> {
    let details = services
        .store
        .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
        .await?;
    ensure_running(&details)?;
    let (checked, discounts_from) =
        check_offer_now_tx(conn, &details, offer_id, common_clock::now()).await?;
    Ok(checked.map(|offer| (offer, discounts_from)))
}

/// A catalog offer applied to the running subscription now (R-184): from today, its discounts
/// from the next period in force, the period in course undiscounted.
pub(in crate::services) async fn apply_now_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    offer_id: OfferId,
    source: OfferSource,
) -> StoreResult<OfferApplicationId> {
    let details = running_tx(services, conn, tenant_id, subscription_id).await?;
    let subscription = &details.subscription;
    let now = common_clock::now();
    let (checked, discounts_from) = check_offer_now_tx(conn, &details, offer_id, now).await?;
    let offer = checked?;
    let owner = Owner {
        id: subscription.id,
        tenant_id,
        customer_id: subscription.customer_id,
        current_period_start: subscription.current_period_start,
        billing_day_anchor: u32::from(subscription.billing_day_anchor),
        timezone_history: subscription.timezone_history.clone(),
    };
    let application = apply::insert_application_tx(
        conn,
        actor,
        owner.clone(),
        offer.id,
        None,
        source,
        &offer.grants.iter().map(|g| g.id).collect::<Vec<_>>(),
        subscription.timezone_history.day_of(now),
        discounts_from,
        now.naive_utc(),
    )
    .await?
    .ok_or_else(|| {
        OfferRefusal::AlreadyApplied.report("this offer is already applied to the subscription")
    })?;
    apply::write_at_creation_tx(
        services,
        conn,
        actor,
        owner,
        &application,
        &offer.grants,
        DiscountStart::From(discounts_from),
    )
    .await?;
    crate::repositories::outbox::publish_outbox_events_tx(
        conn,
        vec![apply::applied_event(&application)],
    )
    .await?;
    apply::materialize_started_tx(services, conn, tenant_id, subscription_id, now).await?;
    record_activity_tx(
        services,
        conn,
        actor,
        tenant_id,
        subscription_id,
        subscription.customer_id,
        ActivityType::SubscriptionOfferApplied,
        serde_json::json!({
            "offer_id": offer.id.to_string(),
            "effective_from": discounts_from,
        }),
    )
    .await?;
    Ok(application.id)
}

/// The coupons a plan-change or add-on checkout was priced with, redeemed on the subscription it
/// changes (`bought`: the add-ons it buys, not written yet), discounts from the change's day;
/// those redeemed there already are left as they are.
#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn redeem_on_plan_change_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    coupon_ids: &[CouponId],
    bought: &[AddOnId],
    use_: CodeUse<'_>,
    discounts_from: NaiveDate,
) -> StoreResult<()> {
    if coupon_ids.is_empty() {
        return Ok(());
    }
    let redeemed = codes::redeemed_on_tx(conn, tenant_id, subscription_id).await?;
    let asks: Vec<CodeAsk<'_>> = coupon_ids
        .iter()
        .filter(|id| !redeemed.contains(id))
        .map(|id| CodeAsk::Id(*id))
        .collect();
    if asks.is_empty() {
        return Ok(());
    }
    let details = services
        .store
        .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
        .await?;
    let subscription = &details.subscription;
    let add_on_ids: Vec<AddOnId> = details
        .add_ons
        .iter()
        .map(|a| a.add_on_id)
        .chain(bought.iter().copied())
        .collect();
    let now = common_clock::now();
    let context = CodeContext {
        tenant_id,
        customer: Some(subscription.customer_id),
        plan: Some((subscription.plan_id, subscription.plan_version_id)),
        add_on_ids: &add_on_ids,
        currency: Some(subscription.currency.as_str()),
        at: now,
        use_,
    };
    let checked = codes::check_or_refuse_tx(conn, &context, &asks, true).await?;
    let redemptions: Vec<Redemption<'_>> = checked
        .iter()
        .map(|one| Redemption {
            subscription_id,
            tenant_id,
            checked: one,
            source: OfferSource::Coupon,
            anchoring: Anchoring::Running { discounts_from },
        })
        .collect();
    let redeemed = codes::redeem_tx(services, conn, actor, &redemptions, now).await?;
    for (one, redeemed) in checked.iter().zip(redeemed) {
        record_activity_tx(
            services,
            conn,
            actor,
            tenant_id,
            subscription_id,
            subscription.customer_id,
            ActivityType::SubscriptionOfferApplied,
            serde_json::json!({
                "offer_id": one.offer.id.to_string(),
                "coupon_id": redeemed.coupon_id.to_string(),
                "effective_from": discounts_from,
            }),
        )
        .await?;
    }
    Ok(())
}

/// A code redeemed on the running subscription now (R-181, R-183, R-184): checked under its
/// coupon's lock, counted, recorded as an application naming it, its discounts from the next
/// period in force. The cancel flow's is a `RETENTION` application, every other a `COUPON` one.
pub(in crate::services) async fn redeem_now_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    code: &CodeAsk<'_>,
    source: OfferSource,
) -> StoreResult<Redeemed> {
    let source = match source {
        OfferSource::Retention => OfferSource::Retention,
        _ => OfferSource::Coupon,
    };
    let details = running_tx(services, conn, tenant_id, subscription_id).await?;
    let subscription = &details.subscription;
    let now = common_clock::now();
    let (checked, discounts_from) = check_now_tx(conn, &details, code, true, now).await?;
    let checked = checked.map_err(|refused| refused.report())?;
    let redeemed = codes::redeem_tx(
        services,
        conn,
        actor,
        &[Redemption {
            subscription_id,
            tenant_id,
            checked: &checked,
            source,
            anchoring: Anchoring::Running { discounts_from },
        }],
        now,
    )
    .await?
    .into_iter()
    .next()
    .ok_or_else(|| invalid("the code was not redeemed"))?;
    let (kind, metadata) = match source {
        OfferSource::Retention => (
            ActivityType::SubscriptionCouponApplied,
            serde_json::json!({
                "coupon_id": redeemed.coupon_id.to_string(),
                "effective_from": discounts_from,
            }),
        ),
        _ => (
            ActivityType::SubscriptionOfferApplied,
            serde_json::json!({
                "offer_id": checked.offer.id.to_string(),
                "coupon_id": redeemed.coupon_id.to_string(),
                "effective_from": discounts_from,
            }),
        ),
    };
    record_activity_tx(
        services,
        conn,
        actor,
        tenant_id,
        subscription_id,
        subscription.customer_id,
        kind,
        metadata,
    )
    .await?;
    Ok(redeemed)
}

/// The grant `grant_id` of the subscription ended now (R-185).
pub(in crate::services) async fn end_grant_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    grant_id: OfferGrantId,
) -> StoreResult<()> {
    let timezone_history = lock_tx(conn, tenant_id, subscription_id).await?;
    let application =
        db(OfferApplicationRow::list_by_subscriptions(conn, &tenant_id, &[subscription_id]).await)?
            .into_iter()
            .find(|a| a.grant_ids.contains(&Some(grant_id)))
            .ok_or_else(|| {
                not_found(format!(
                    "grant {grant_id} is not given to subscription {subscription_id}"
                ))
            })?;
    end_grants_tx(
        services,
        conn,
        actor,
        tenant_id,
        &timezone_history,
        &application,
        &[grant_id],
    )
    .await
}

/// The redemption of `coupon_id` on the subscription ended now (R-185): every grant of the
/// application naming it; one recorded before applications (an applied coupon of its own) is
/// deactivated, its funded credit ended, with no event (no grant exists).
pub(in crate::services) async fn end_coupon_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    coupon_id: CouponId,
) -> StoreResult<()> {
    let timezone_history = lock_tx(conn, tenant_id, subscription_id).await?;
    if let Some(application) =
        db(OfferApplicationRow::find_by_coupon(conn, &tenant_id, subscription_id, coupon_id).await)?
    {
        let grant_ids: Vec<OfferGrantId> =
            application.grant_ids.iter().flatten().copied().collect();
        return end_grants_tx(
            services,
            conn,
            actor,
            tenant_id,
            &timezone_history,
            &application,
            &grant_ids,
        )
        .await;
    }
    let redeemed: Vec<AppliedCouponRow> =
        db(AppliedCouponDetailedRow::list_by_subscription_id(conn, &subscription_id).await)?
            .into_iter()
            .map(|row| row.applied_coupon)
            .filter(|applied| applied.coupon_id == coupon_id)
            .collect();
    let in_grants = db(OfferApplicationItemRow::targets_with_grants(
        conn,
        &redeemed
            .iter()
            .map(|applied| applied.id)
            .collect::<Vec<_>>(),
    )
    .await)?;
    let redeemed: Vec<AppliedCouponRow> = redeemed
        .into_iter()
        .filter(|applied| !in_grants.contains(&applied.id))
        .collect();
    if redeemed.is_empty() {
        return Err(not_found(format!(
            "coupon {coupon_id} is not redeemed on subscription {subscription_id}"
        )));
    }
    let mut credit = Vec::new();
    for applied in &redeemed {
        if applied.is_active {
            db(AppliedCouponRow::deactivate(conn, applied.id).await)?;
        }
        credit.extend(funded_by_tx(conn, tenant_id, applied.id.as_uuid()).await?);
    }
    let now = common_clock::now();
    crate::services::credit::subscription_end::end_credit_grants_tx(
        conn,
        &*services.store.hooks.credit,
        tenant_id,
        &credit,
        now,
        now,
    )
    .await?;
    Ok(())
}

/// The credit funded by the applied coupon `applied_coupon` (a code's, or a grant's), if any.
async fn funded_by_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    applied_coupon: uuid::Uuid,
) -> StoreResult<Option<CreditGrantId>> {
    Ok(
        CustomerCreditGrantRow::find_by_source(conn, tenant_id, source::COUPON, applied_coupon)
            .await?
            .map(|grant| grant.id),
    )
}

/// `grant_ids` of `application` ended now in every engine they wrote to, their items ended and
/// `offer.grant_ended` sent once each (R-185). Already ended, they change nothing; one that wrote
/// nothing yet, its subscription not started, is refused.
async fn end_grants_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    timezone_history: &TimezoneHistory,
    application: &OfferApplicationRow,
    grant_ids: &[OfferGrantId],
) -> StoreResult<()> {
    if application.withdrawn_at.is_some() || grant_ids.is_empty() {
        return Ok(());
    }
    let grants = catalog::grants_by_ids_tx(conn, tenant_id, grant_ids).await?;
    let items: Vec<OfferApplicationItemRow> =
        db(OfferApplicationItemRow::list_by_applications(conn, &[application.id]).await)?
            .into_iter()
            .filter(|i| grant_ids.contains(&i.grant_id))
            .collect();
    if application.started_at.is_none()
        && let Some(unwritten) = grant_ids
            .iter()
            .find(|id| !items.iter().any(|i| i.grant_id == **id))
    {
        return Err(
            OfferRefusal::NotApplicable(NotApplicable::NothingWritten).report(format!(
                "grant {unwritten} wrote nothing yet: its subscription has not started"
            )),
        );
    }
    let open: Vec<&OfferApplicationItemRow> =
        items.iter().filter(|i| i.ended_at.is_none()).collect();
    if open.is_empty() {
        return Ok(());
    }

    let now = common_clock::now();
    let today = timezone_history.day_of(now);
    let mut credit: Vec<CreditGrantId> = Vec::new();
    for item in &open {
        let credit_grant = grants
            .get(&item.grant_id)
            .is_some_and(|grant| matches!(grant.definition, GrantDefinition::Credit(_)));
        match GrantTarget::parse(&item.kind, item.target_id) {
            Some(GrantTarget::AppliedCoupon(id)) => {
                db(AppliedCouponRow::deactivate(conn, id).await)?;
                if credit_grant {
                    credit.extend(funded_by_tx(conn, tenant_id, id.as_uuid()).await?);
                }
            }
            Some(GrantTarget::CreditGrant(id)) => credit.push(id),
            Some(GrantTarget::Entitlement(lineage)) => {
                end_entitlement_tx(
                    conn,
                    actor,
                    tenant_id,
                    lineage,
                    timezone_history.start_of(today),
                )
                .await?;
            }
            Some(GrantTarget::AddOn { item_id, .. }) => {
                move_add_on_end_tx(
                    services,
                    conn,
                    actor,
                    timezone_history,
                    tenant_id,
                    application.subscription_id,
                    item_id,
                    today,
                    AddOnEndMove::Ended,
                )
                .await?;
            }
            None => {}
        }
    }
    let credit: Vec<CreditGrantId> = credit.into_iter().unique().collect();
    crate::services::credit::subscription_end::end_credit_grants_tx(
        conn,
        &*services.store.hooks.credit,
        tenant_id,
        &credit,
        now,
        now,
    )
    .await?;

    let ended = db(OfferApplicationItemRow::end_targets(
        conn,
        &open.iter().map(|i| i.target_id).collect::<Vec<_>>(),
        now.naive_utc(),
    )
    .await)?;
    apply::publish_ended_tx(
        conn,
        std::slice::from_ref(application),
        &ended,
        GrantEndReason::Revoked,
        tenant_id,
    )
    .await?;
    let ended_grants: Vec<OfferGrantId> = ended.iter().map(|i| i.grant_id).unique().collect();
    for grant_id in ended_grants {
        record_activity_tx(
            services,
            conn,
            actor,
            tenant_id,
            application.subscription_id,
            application.customer_id,
            ActivityType::SubscriptionGrantEnded,
            serde_json::json!({
                "offer_id": application.offer_id.to_string(),
                "grant_id": grant_id.to_string(),
                "coupon_id": application.coupon_id.map(|id| id.to_string()),
            }),
        )
        .await?;
    }
    Ok(())
}

/// An entitlement grant's row ended `until` (the start of the customer's today) by a successor
/// in its lineage, revoked when it had not started; one ending earlier is left as it is.
async fn end_entitlement_tx(
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    lineage: common_domain::ids::EntitlementId,
    until: DateTime<Utc>,
) -> StoreResult<()> {
    if !db(EntitlementRow::has_open(conn, tenant_id, lineage).await)? {
        return Ok(());
    }
    let open = db(EntitlementRow::lock_open(conn, tenant_id, lineage).await)?;
    if open
        .valid_until
        .is_some_and(|valid_until| valid_until <= until)
    {
        return Ok(());
    }
    crate::repositories::entitlements::redate_entitlement_tx(
        conn,
        actor,
        tenant_id,
        lineage,
        open.valid_from,
        Some(until),
    )
    .await?;
    Ok(())
}
