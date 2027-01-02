//! What an offer writes on a subscription, and when (R-174). At its creation: the application,
//! the applied coupons of its discount and credit grants, its dated add-ons; once it starts: the
//! credit funded and the entitlement rows. A subscription that never starts loses them all.
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    AppliedCouponId, BaseId, CouponId, OfferApplicationId, OfferGrantId, OfferId, SubscriptionId,
    TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::applied_coupons::{AppliedCouponRow, AppliedCouponRowNew};
use diesel_models::enums::SubscriptionStatusEnum;
use diesel_models::offers::{OfferApplicationItemRow, OfferApplicationRow};
use diesel_models::subscriptions::{SubscriptionRow, SubscriptionRowNew};
use itertools::Itertools;

use super::{catalog, db, invalid};
use crate::repositories::credit::customer_credit::{
    self as credit, CreditFunding, DEFAULT_PRIORITY,
};
use crate::services::Services;
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::CouponCreditScope;
use meteroid_domain::credit::source;
use meteroid_domain::credit::{CreditCost, GrantClassification, GrantScope};
use meteroid_domain::entitlements::EntitlementSpec;
use meteroid_domain::errors::OfferRefusal;
use meteroid_domain::offers::{
    AddOnEnd, GrantAnchor, GrantDefinition, GrantKind, GrantTarget, OfferGrant, OfferSource,
    ResolvedOffer,
};
use meteroid_domain::outbox_event::{OfferAppliedEvent, OfferGrantEndedEvent, OutboxEvent};
use meteroid_domain::trials::ResolvedTrial;
use meteroid_domain::usage_alert_events::GrantEndReason;

const APPLICATION_NAMESPACE: uuid::Uuid =
    uuid::Uuid::from_u128(0x2f6b_8c14_93d7_4e0a_b5c1_7a9e_04d3_6f28);

/// One per subscription, offer and coupon: a replay writes nothing (R-173).
fn application_id(
    subscription_id: SubscriptionId,
    offer_id: OfferId,
    coupon_id: Option<CouponId>,
) -> OfferApplicationId {
    let identity = format!(
        "{}|{}|{}",
        subscription_id.as_uuid(),
        offer_id.as_uuid(),
        coupon_id
            .map(|id| id.as_uuid().to_string())
            .unwrap_or_default()
    );
    uuid::Uuid::new_v5(&APPLICATION_NAMESPACE, identity.as_bytes()).into()
}

/// `ends_at`, ended with the application's phase at the latest (R-192).
fn clipped(
    timezone_history: &TimezoneHistory,
    ends_at: Option<NaiveDateTime>,
    ends_on: Option<NaiveDate>,
) -> Option<NaiveDateTime> {
    let phase_end = ends_on.map(|day| timezone_history.start_of(day).naive_utc());
    match (ends_at, phase_end) {
        (Some(ends_at), Some(phase_end)) => Some(ends_at.min(phase_end)),
        (ends_at, phase_end) => ends_at.or(phase_end),
    }
}

/// `until`, ended with the application's phase at the latest.
fn clipped_day(until: Option<NaiveDate>, ends_on: Option<NaiveDate>) -> Option<NaiveDate> {
    match (until, ends_on) {
        (Some(until), Some(ends_on)) => Some(until.min(ends_on)),
        (until, ends_on) => until.or(ends_on),
    }
}

/// A subscription created, as its offers read it; its codes are redeemed already (`codes`).
pub(crate) struct Created<'a> {
    pub subscription: &'a SubscriptionRowNew,
    pub timezone_history: TimezoneHistory,
    pub trial: Option<&'a ResolvedTrial>,
    pub offer: Option<&'a ResolvedOffer>,
}

/// The subscription an application is written on.
#[derive(Clone)]
pub(super) struct Owner {
    pub(super) id: SubscriptionId,
    pub(super) tenant_id: TenantId,
    pub(super) customer_id: common_domain::ids::CustomerId,
    pub(super) current_period_start: NaiveDate,
    pub(super) billing_day_anchor: u32,
    pub(super) timezone_history: TimezoneHistory,
}

/// From when the applied coupons of an application's discount and credit grants discount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiscountStart {
    /// The periods counted from its billing start (R-089), every line discounted.
    BillingStart,
    /// The service periods from this day, earlier lines keeping their price: a mid-life
    /// application's (R-184).
    From(NaiveDate),
}

impl Owner {
    pub(super) fn of(row: &SubscriptionRowNew, timezone_history: &TimezoneHistory) -> Self {
        Owner {
            id: row.id,
            tenant_id: row.tenant_id,
            customer_id: row.customer_id,
            current_period_start: row.current_period_start,
            billing_day_anchor: row.billing_day_anchor.max(0) as u32,
            timezone_history: timezone_history.clone(),
        }
    }
}

fn started(subscription: &SubscriptionRowNew) -> bool {
    match subscription.status {
        SubscriptionStatusEnum::Active => true,
        SubscriptionStatusEnum::TrialActive => !subscription.pending_checkout,
        _ => false,
    }
}

/// The offers of subscriptions just inserted recorded (R-174), in the caller's transaction and
/// after their codes were redeemed (`codes::redeem_tx`); those that started get the rest at once,
/// as of `at`.
pub(in crate::services) async fn record_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    created: &[Created<'_>],
    at: DateTime<Utc>,
) -> StoreResult<()> {
    for one in created {
        let subscription = one.subscription;
        let tenant_id = subscription.tenant_id;
        let start_on = subscription.start_date;
        let billing_start = subscription.billing_start_date.unwrap_or(start_on);
        let billing_start_on = one
            .trial
            .filter(|trial| trial.free)
            .map_or(billing_start, |trial| trial.until(billing_start));
        let mut events = Vec::new();

        if let Some(offer) = one.offer {
            let timezone_history = &one.timezone_history;
            // A named offer is the operator's or the API's, by who asked; a plan's or a quote's
            // keeps its source.
            let source = match offer.source {
                OfferSource::Operator | OfferSource::Api => OfferSource::of_actor(actor),
                source => source,
            };
            let application = insert_application_tx(
                conn,
                actor,
                Owner::of(subscription, timezone_history),
                offer.offer_id,
                None,
                source,
                &offer
                    .grants
                    .iter()
                    .map(|grant| grant.id)
                    .collect::<Vec<_>>(),
                start_on,
                billing_start_on,
                at.naive_utc(),
            )
            .await?
            .ok_or_else(|| {
                OfferRefusal::AlreadyApplied
                    .report("this offer is already applied to the subscription")
            })?;
            write_at_creation_tx(
                services,
                conn,
                actor,
                Owner::of(subscription, timezone_history),
                &application,
                &offer.grants,
                DiscountStart::BillingStart,
            )
            .await?;
            events.push(applied_event(&application));
        }

        crate::repositories::outbox::publish_outbox_events_tx(conn, events).await?;
        if started(subscription) {
            materialize_started_tx(services, conn, tenant_id, subscription.id, at).await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_application_tx(
    conn: &mut PgConn,
    actor: &Actor,
    subscription: Owner,
    offer_id: OfferId,
    coupon_id: Option<CouponId>,
    source: OfferSource,
    grant_ids: &[OfferGrantId],
    start_on: NaiveDate,
    billing_start_on: NaiveDate,
    applied_at: NaiveDateTime,
) -> StoreResult<Option<OfferApplicationRow>> {
    db(OfferApplicationRow {
        id: application_id(subscription.id, offer_id, coupon_id),
        tenant_id: subscription.tenant_id,
        offer_id,
        customer_id: subscription.customer_id,
        subscription_id: subscription.id,
        coupon_id,
        source: source.as_str().to_string(),
        start_on,
        billing_start_on,
        applied_at,
        actor_type: actor.actor_type().into(),
        actor_uuid: actor.as_uuid(),
        actor_alias: actor.actor_alias(),
        started_at: None,
        withdrawn_at: None,
        grant_ids: grant_ids.iter().copied().map(Some).collect(),
        ends_on: None,
        phase_id: None,
    }
    .insert(conn)
    .await)
}

pub(super) fn item(
    application: &OfferApplicationRow,
    grant_id: OfferGrantId,
    target: GrantTarget,
    ends_at: Option<NaiveDateTime>,
) -> OfferApplicationItemRow {
    let (kind, target_id) = target.columns();
    OfferApplicationItemRow {
        application_id: application.id,
        grant_id,
        tenant_id: application.tenant_id,
        kind: kind.to_string(),
        target_id,
        created_at: common_clock::now().naive_utc(),
        ended_at: None,
        ends_at,
    }
}

pub(super) fn applied_event(application: &OfferApplicationRow) -> OutboxEvent {
    OutboxEvent::OfferApplied(Box::new(OfferAppliedEvent {
        id: OfferAppliedEvent::event_id(application.id),
        tenant_id: application.tenant_id,
        customer_id: application.customer_id,
        subscription_id: application.subscription_id,
        offer_id: application.offer_id,
        application_id: application.id,
        coupon_id: application.coupon_id,
        source: match application.phase_id {
            Some(_) => meteroid_domain::usage_alert_events::PHASE_OFFER_SOURCE.to_string(),
            None => application.source.clone(),
        },
        grant_ids: application.grant_ids.iter().flatten().copied().collect(),
        applied_at: application.applied_at,
    }))
}

/// What an application writes when it is made: an applied coupon per discount or credit grant
/// (discounting from `discounts`), a dated add-on per add-on grant when the subscription runs.
pub(super) async fn write_at_creation_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    subscription: Owner,
    application: &OfferApplicationRow,
    grants: &[OfferGrant],
    discounts: DiscountStart,
) -> StoreResult<()> {
    // A phase's promotions discount from its start, until its end (R-192).
    let (effective_from, discounts_from) = match (application.phase_id, discounts) {
        (Some(_), _) => (application.start_on, Some(application.start_on)),
        (None, DiscountStart::BillingStart) => (
            crate::services::subscriptions::coupon_months_from(
                application.billing_start_on,
                subscription.current_period_start,
                subscription.billing_day_anchor,
            ),
            None,
        ),
        (None, DiscountStart::From(day)) => (day, Some(day)),
    };
    // A dated add-on is a timeline change, which only a running subscription takes: one not
    // running yet is given it when it starts (`materialize_started_tx`).
    let gives_add_ons = grants
        .iter()
        .any(|grant| matches!(grant.definition, GrantDefinition::AddOn(_)))
        && runs_tx(conn, subscription.clone()).await?;
    let mut items = Vec::new();
    let mut applied = Vec::new();
    for grant in grants {
        let ends_at = clipped(
            &subscription.timezone_history,
            grant.window.ends_at(
                &subscription.timezone_history,
                grant.kind(),
                application.start_on,
                application.billing_start_on,
                None,
            ),
            application.ends_on,
        );
        match &grant.definition {
            GrantDefinition::Discount(_) | GrantDefinition::Credit(_) => {
                let coupon_id = grant
                    .coupon_id
                    .ok_or_else(|| invalid(format!("grant {} has no coupon", grant.id)))?;
                let row = AppliedCouponRowNew {
                    id: AppliedCouponId::new(),
                    coupon_id,
                    customer_id: subscription.customer_id,
                    subscription_id: subscription.id,
                    is_active: true,
                    applied_amount: None,
                    applied_count: None,
                    last_applied_at: None,
                    effective_from,
                    discounts_from,
                    discounts_until: application.ends_on,
                };
                items.push(item(
                    application,
                    grant.id,
                    GrantTarget::AppliedCoupon(row.id),
                    ends_at,
                ));
                applied.push(row);
            }
            GrantDefinition::AddOn(add_on) if gives_add_ons => {
                if let Some(target) = write_add_on_tx(
                    services,
                    conn,
                    actor,
                    subscription.clone(),
                    application,
                    grant,
                    add_on,
                )
                .await?
                {
                    items.push(item(application, grant.id, target, ends_at));
                }
            }
            GrantDefinition::AddOn(_) | GrantDefinition::Entitlement(_) => {}
        }
    }
    if !applied.is_empty() {
        db(AppliedCouponRow::insert_batch(conn, applied.iter().collect()).await)?;
        db(AppliedCouponRow::snapshot_terms(
            conn,
            &applied.iter().map(|row| row.id).collect::<Vec<_>>(),
        )
        .await)?;
    }
    db(OfferApplicationItemRow::insert_batch(conn, &items).await)
}

/// Whether the subscription takes timeline changes now: active, or in its trial.
async fn runs_tx(conn: &mut PgConn, subscription: Owner) -> StoreResult<bool> {
    let row = db(SubscriptionRow::get_subscription_by_id(
        conn,
        &subscription.tenant_id,
        subscription.id,
    )
    .await)?;
    Ok(matches!(
        row.subscription.status,
        SubscriptionStatusEnum::Active | SubscriptionStatusEnum::TrialActive
    ))
}

/// A dated add-on, free over its window: a window started before today is given from today, one
/// already over gives nothing.
async fn write_add_on_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    subscription: Owner,
    application: &OfferApplicationRow,
    grant: &OfferGrant,
    add_on: &meteroid_domain::offers::GrantAddOn,
) -> StoreResult<Option<GrantTarget>> {
    let (from, until) = grant
        .window
        .dates(application.start_on, application.billing_start_on);
    let today = subscription.timezone_history.day_of(common_clock::now());
    let Some(until) = until.filter(|until| *until > today && *until > from) else {
        return Ok(None);
    };
    let item = crate::services::subscriptions::timeline_items::write_item_tx(
        services,
        conn,
        actor,
        &subscription.timezone_history,
        subscription.tenant_id,
        subscription.id,
        &meteroid_domain::subscription_phases::TimelineItemInput {
            add_on_id: add_on.add_on_id,
            existing: None,
            quantity: i32::try_from(add_on.quantity).unwrap_or(i32::MAX),
            start_date: from.max(today),
            until,
            terms: meteroid_domain::subscription_phases::TimelineItemTerms {
                free: true,
                end: match add_on.at_end {
                    AddOnEnd::Revert => meteroid_domain::subscription_phases::ItemEnd::Revert,
                    AddOnEnd::Convert => {
                        meteroid_domain::subscription_phases::ItemEnd::Convert { price: None }
                    }
                },
                prorated: true,
            },
            label: None,
            reason: Some("Offer".to_string()),
        },
    )
    .await?;
    Ok(Some(GrantTarget::AddOn {
        item_id: item.id,
        add_on: Some(item.lineage),
    }))
}

/// What the offers applied to a subscription give once it starts, at `at`: their credit funded,
/// their entitlement rows, and the dated add-ons it could not take before it ran. Every transition
/// starting it calls it; a replay writes nothing.
pub(in crate::services) async fn materialize_started_tx(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    materialize_tx(services, conn, tenant_id, subscription_id, at, false).await
}

/// [`materialize_started_tx`] for the promotions of the phases started by `at` alone: the
/// controller gives them on each step of a started subscription (R-192).
pub(in crate::services) async fn materialize_phase_promotions_tx(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    materialize_tx(services, conn, tenant_id, subscription_id, at, true).await
}

async fn materialize_tx(
    services: &Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    at: DateTime<Utc>,
    phases_only: bool,
) -> StoreResult<()> {
    let controls = &*services.store.hooks.credit;
    let applications: Vec<OfferApplicationRow> =
        db(OfferApplicationRow::list_by_subscriptions(conn, &tenant_id, &[subscription_id]).await)?
            .into_iter()
            .filter(|a| {
                a.started_at.is_none()
                    && a.withdrawn_at.is_none()
                    && (!phases_only || a.phase_id.is_some())
            })
            .collect();
    if applications.is_empty() {
        return Ok(());
    }
    let subscription =
        db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?;
    let timezone_history = subscription.timezone_history()?;
    let subscription = subscription.subscription;
    let today = timezone_history.day_of(at);
    let applications: Vec<OfferApplicationRow> = applications
        .into_iter()
        .filter(|a| a.start_on <= today)
        .collect();
    if applications.is_empty() {
        return Ok(());
    }
    let grant_ids: Vec<OfferGrantId> = applications
        .iter()
        .flat_map(|a| a.grant_ids.iter().flatten().copied())
        .unique()
        .collect();
    let grants = catalog::grants_by_ids_tx(conn, tenant_id, &grant_ids).await?;
    let ids: Vec<OfferApplicationId> = applications.iter().map(|a| a.id).collect();
    let recorded = db(OfferApplicationItemRow::list_by_applications(conn, &ids).await)?;

    let mut items = Vec::new();
    for application in &applications {
        for grant_id in application.grant_ids.iter().flatten() {
            let Some(grant) = grants.get(grant_id) else {
                continue;
            };
            let (from, until) = grant
                .window
                .dates(application.start_on, application.billing_start_on);
            let until = clipped_day(until, application.ends_on);
            match &grant.definition {
                GrantDefinition::Entitlement(entitlement) => {
                    if until.is_some_and(|until| until <= from) {
                        continue;
                    }
                    let spec = EntitlementSpec {
                        effect: entitlement.effect,
                        valid_from: Some(timezone_history.start_of(from)),
                        valid_until: until.map(|day| timezone_history.start_of(day)),
                        reason: Some("Offer".to_string()),
                        ..EntitlementSpec::new(entitlement.feature_id, entitlement.value.clone())
                    };
                    if let Some(row) =
                        crate::repositories::entitlements::insert_entitlement_spec_if_free_tx(
                            conn,
                            spec,
                            common_domain::ids::EntitlementEntityId::Subscription(subscription_id),
                            tenant_id,
                        )
                        .await?
                    {
                        items.push(item(
                            application,
                            grant.id,
                            GrantTarget::Entitlement(row.id),
                            clipped(
                                &timezone_history,
                                grant.window.ends_at(
                                    &timezone_history,
                                    grant.kind(),
                                    application.start_on,
                                    application.billing_start_on,
                                    None,
                                ),
                                application.ends_on,
                            ),
                        ));
                    }
                }
                GrantDefinition::Credit(definition) => {
                    // Ended before its subscription started (R-185): nothing is funded.
                    let Some(applied_coupon) = recorded.iter().find_map(|i| {
                        (i.application_id == application.id
                            && i.grant_id == grant.id
                            && i.kind == "APPLIED_COUPON"
                            && i.ended_at.is_none())
                        .then_some(i.target_id)
                    }) else {
                        continue;
                    };
                    // A discount coupon's own credit is funded as coupons' is, with its checks: it is
                    // linked. A code giving an offer is not its grants' coupon: funded below.
                    if application.coupon_id.is_some() && grant.coupon_id == application.coupon_id {
                        if let Some(funded) =
                            diesel_models::customer_credit::CustomerCreditGrantRow::find_by_source(
                                conn,
                                tenant_id,
                                source::COUPON,
                                applied_coupon,
                            )
                            .await?
                        {
                            items.push(item(
                                application,
                                grant.id,
                                GrantTarget::CreditGrant(funded.id),
                                grant.window.ends_at(
                                    &timezone_history,
                                    grant.kind(),
                                    application.start_on,
                                    application.billing_start_on,
                                    funded.expires_at,
                                ),
                            ));
                        }
                        continue;
                    }
                    let currency = subscription.currency.clone();
                    let Some(amount) = definition.amount_in(&currency) else {
                        return Err(invalid(format!(
                            "the offer grants credit with no amount in {currency}, the subscription's currency"
                        )));
                    };
                    let effective_at = match grant.window.anchor {
                        GrantAnchor::Start => at,
                        GrantAnchor::BillingStart => timezone_history
                            .start_of(application.billing_start_on)
                            .max(at),
                    };
                    let expires_at = grant
                        .window
                        .duration
                        .credit_term()
                        .and_then(|term| term.lapses_at(&timezone_history, effective_at));
                    let expires_at = clipped(
                        &timezone_history,
                        expires_at.map(|at| at.naive_utc()),
                        application.ends_on,
                    )
                    .map(|at| at.and_utc());
                    let amount_minor = meteroid_domain::coupons::CouponDiscount::Credit {
                        currency: currency.clone(),
                        amount,
                        expires_in_days: None,
                        scope: definition.scope,
                    }
                    .credit_minor()
                    .ok_or_else(|| {
                        invalid(
                            "promotional credit has more decimal places than its currency allows",
                        )
                    })?;
                    let funded = credit::fund_tx(
                        conn,
                        controls,
                        CreditFunding {
                            tenant_id,
                            customer_id: application.customer_id,
                            currency: currency.clone(),
                            scope: match definition.scope {
                                CouponCreditScope::Customer => GrantScope::customer_wide(),
                                CouponCreditScope::Subscription => GrantScope {
                                    subscription_id: Some(subscription_id),
                                    ..GrantScope::customer_wide()
                                },
                            },
                            amount_minor,
                            classification: GrantClassification::Promotional,
                            priority: DEFAULT_PRIORITY,
                            effective_at,
                            expires_at,
                            occurred_at: at,
                            now: at,
                            source_kind: source::COUPON,
                            source_id: applied_coupon,
                            cost: Some(CreditCost::given(&currency)),
                            rollover: None,
                            invoice_id: None,
                            line_local_id: None,
                            credit_note_id: None,
                            reason: "Offer".to_string(),
                            reference: None,
                            created_by: None,
                            pays_usage_from: None,
                        },
                    )
                    .await?;
                    items.push(item(
                        application,
                        grant.id,
                        GrantTarget::CreditGrant(funded.id),
                        grant.window.ends_at(
                            &timezone_history,
                            grant.kind(),
                            application.start_on,
                            application.billing_start_on,
                            funded.expires_at,
                        ),
                    ));
                }
                GrantDefinition::AddOn(add_on) => {
                    if recorded
                        .iter()
                        .any(|i| i.application_id == application.id && i.grant_id == grant.id)
                    {
                        continue;
                    }
                    let owner = Owner {
                        id: subscription_id,
                        tenant_id,
                        customer_id: application.customer_id,
                        current_period_start: subscription.current_period_start,
                        billing_day_anchor: subscription.billing_day_anchor.max(0) as u32,
                        timezone_history: timezone_history.clone(),
                    };
                    let actor = Actor::from_parts(
                        application.actor_type.into(),
                        application.actor_uuid,
                        application.actor_alias.clone(),
                    );
                    if let Some(target) =
                        write_add_on_tx(services, conn, &actor, owner, application, grant, add_on)
                            .await?
                    {
                        items.push(item(
                            application,
                            grant.id,
                            target,
                            grant.window.ends_at(
                                &timezone_history,
                                grant.kind(),
                                application.start_on,
                                application.billing_start_on,
                                None,
                            ),
                        ));
                    }
                }
                GrantDefinition::Discount(_) => {}
            }
        }
    }
    db(OfferApplicationItemRow::insert_batch(conn, &items).await)?;
    db(OfferApplicationRow::mark_started(conn, &ids, at.naive_utc()).await)
}

/// A phase's own offer applied from its start `start_on`, every window ending at `ends_on` at the
/// latest (R-192): its coupons recorded, its credit and entitlements given once it starts.
#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn apply_from_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    offer_id: OfferId,
    phase_id: common_domain::ids::SubscriptionPhaseId,
    start_on: NaiveDate,
    ends_on: Option<NaiveDate>,
) -> StoreResult<()> {
    let offer = catalog::find_tx(conn, tenant_id, offer_id).await?;
    let sub = db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?;
    let timezone_history = sub.timezone_history()?;
    let sub = sub.subscription;
    let owner = Owner {
        id: sub.id,
        tenant_id,
        customer_id: sub.customer_id,
        current_period_start: sub.current_period_start,
        billing_day_anchor: sub.billing_day_anchor.max(0) as u32,
        timezone_history: timezone_history.clone(),
    };
    let now = common_clock::now();
    let application = db(OfferApplicationRow {
        id: application_id(subscription_id, offer_id, None),
        tenant_id,
        offer_id,
        customer_id: sub.customer_id,
        subscription_id,
        coupon_id: None,
        source: OfferSource::of_actor(actor).as_str().to_string(),
        start_on,
        billing_start_on: start_on,
        applied_at: now.naive_utc(),
        actor_type: actor.actor_type().into(),
        actor_uuid: actor.as_uuid(),
        actor_alias: actor.actor_alias(),
        started_at: None,
        withdrawn_at: None,
        grant_ids: offer.grants.iter().map(|g| Some(g.id)).collect(),
        ends_on,
        phase_id: Some(phase_id),
    }
    .insert(conn)
    .await)?
    .ok_or_else(|| {
        OfferRefusal::AlreadyApplied.report("this phase's promotions are already applied")
    })?;
    write_at_creation_tx(
        services,
        conn,
        actor,
        owner,
        &application,
        &offer.grants,
        DiscountStart::From(start_on),
    )
    .await?;
    crate::repositories::outbox::publish_outbox_events_tx(conn, vec![applied_event(&application)])
        .await?;
    let started = match sub.status {
        SubscriptionStatusEnum::Active => true,
        SubscriptionStatusEnum::TrialActive => !sub.pending_checkout,
        _ => false,
    };
    if started && start_on <= timezone_history.day_of(now) {
        materialize_phase_promotions_tx(services, conn, tenant_id, subscription_id, now).await?;
    }
    Ok(())
}

/// One application withdrawn before it started: its applied coupons deactivated, its dated
/// add-ons withdrawn, `offer.grant_ended` sent.
pub(in crate::services) async fn withdraw_application_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    application: &OfferApplicationRow,
) -> StoreResult<()> {
    let now = common_clock::now().naive_utc();
    db(OfferApplicationRow::withdraw(conn, application.id, now).await)?;
    let ended =
        db(OfferApplicationItemRow::end_for_applications(conn, &[application.id], now).await)?;
    end_targets_tx(
        conn,
        timezone_history,
        tenant_id,
        application.subscription_id,
        &ended,
    )
    .await?;
    publish_ended_tx(
        conn,
        std::slice::from_ref(application),
        &ended,
        GrantEndReason::Withdrawn,
        tenant_id,
    )
    .await
}

/// An application's end moved with its phase: its applied coupons and entitlement rows end
/// there, and its items say so. Funded credit keeps its expiry.
pub(in crate::services) async fn move_end_tx(
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    application: &OfferApplicationRow,
    ends_on: Option<NaiveDate>,
) -> StoreResult<()> {
    db(OfferApplicationRow::set_ends_on(conn, application.id, ends_on).await)?;
    let grant_ids: Vec<OfferGrantId> = application.grant_ids.iter().flatten().copied().collect();
    let grants = catalog::grants_by_ids_tx(conn, tenant_id, &grant_ids).await?;
    for item in db(OfferApplicationItemRow::list_by_applications(conn, &[application.id]).await)? {
        let Some(grant) = grants.get(&item.grant_id) else {
            continue;
        };
        let (from, until) = grant
            .window
            .dates(application.start_on, application.billing_start_on);
        let until = clipped_day(until, ends_on);
        match GrantTarget::parse(&item.kind, item.target_id) {
            Some(GrantTarget::AppliedCoupon(id)) => {
                db(AppliedCouponRow::set_discounts_until(conn, id, ends_on).await)?;
            }
            Some(GrantTarget::Entitlement(id)) => {
                crate::repositories::entitlements::redate_entitlement_tx(
                    conn,
                    actor,
                    tenant_id,
                    id,
                    Some(timezone_history.start_of(from)),
                    until.map(|day| timezone_history.start_of(day)),
                )
                .await?;
            }
            _ => continue,
        }
        db(OfferApplicationItemRow::set_ends_at(
            conn,
            item.kind.as_str(),
            item.target_id,
            until.map(|day| timezone_history.start_of(day).naive_utc()),
        )
        .await)?;
    }
    Ok(())
}

/// What ended items wrote, undone: applied coupons deactivated, dated add-ons withdrawn.
async fn end_targets_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    ended: &[OfferApplicationItemRow],
) -> StoreResult<()> {
    for row in ended {
        match GrantTarget::parse(&row.kind, row.target_id) {
            Some(GrantTarget::AppliedCoupon(id)) => {
                db(AppliedCouponRow::deactivate(conn, id).await)?;
            }
            Some(GrantTarget::AddOn { item_id, .. }) => {
                crate::services::subscriptions::timeline_items::withdraw_item_by_id_tx(
                    conn,
                    timezone_history,
                    tenant_id,
                    subscription_id,
                    item_id,
                    "Withdrawn with its subscription",
                )
                .await?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// A subscription that never started loses what its offers gave (R-174): its applied coupons
/// deactivated, its dated add-ons withdrawn, the applications withdrawn, `offer.grant_ended` sent.
pub(in crate::services) async fn withdraw_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    let now = common_clock::now().naive_utc();
    let withdrawn =
        db(
            OfferApplicationRow::withdraw_for_subscription(conn, &tenant_id, subscription_id, now)
                .await,
        )?;
    let ids: Vec<OfferApplicationId> = withdrawn.iter().map(|a| a.id).collect();
    let ended = db(OfferApplicationItemRow::end_for_applications(conn, &ids, now).await)?;
    end_targets_tx(conn, timezone_history, tenant_id, subscription_id, &ended).await?;
    publish_ended_tx(
        conn,
        &withdrawn,
        &ended,
        GrantEndReason::Withdrawn,
        tenant_id,
    )
    .await
}

/// The subscription ended: its grants end with it, but customer-wide credit, which outlives it
/// (R-175). The engines end their rows themselves; this records it and sends `offer.grant_ended`.
pub(crate) async fn end_with_subscription_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    ended_at: NaiveDateTime,
) -> StoreResult<()> {
    let applications: Vec<OfferApplicationRow> =
        db(OfferApplicationRow::list_by_subscriptions(conn, &tenant_id, &[subscription_id]).await)?
            .into_iter()
            .filter(|a| a.withdrawn_at.is_none())
            .collect();
    if applications.is_empty() {
        return Ok(());
    }
    let ids: Vec<OfferApplicationId> = applications.iter().map(|a| a.id).collect();
    let items = db(OfferApplicationItemRow::list_by_applications(conn, &ids).await)?;
    let grant_ids: Vec<OfferGrantId> = items.iter().map(|i| i.grant_id).unique().collect();
    let grants = catalog::grants_by_ids_tx(conn, tenant_id, &grant_ids).await?;
    let outlives = |grant_id: &OfferGrantId| {
        grants.get(grant_id).is_some_and(|grant| {
            matches!(&grant.definition, GrantDefinition::Credit(c) if c.scope == CouponCreditScope::Customer)
        })
    };
    let open: Vec<&OfferApplicationItemRow> = items
        .iter()
        .filter(|i| i.ended_at.is_none() && !outlives(&i.grant_id))
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    let ended = db(OfferApplicationItemRow::end_targets(
        conn,
        &open.iter().map(|i| i.target_id).collect::<Vec<_>>(),
        ended_at,
    )
    .await)?;
    publish_ended_tx(
        conn,
        &applications,
        &ended,
        GrantEndReason::SubscriptionEnded,
        tenant_id,
    )
    .await
}

/// The grants that wrote `applied_coupons` ended at `at`, their subscription moved off the
/// coupon's plans (B13): their items ended, `offer.grant_ended` sent once each (`plan_changed`).
pub(crate) async fn end_coupon_items_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    applied_coupons: &[AppliedCouponId],
    at: NaiveDateTime,
) -> StoreResult<()> {
    if applied_coupons.is_empty() {
        return Ok(());
    }
    let targets: Vec<uuid::Uuid> = applied_coupons.iter().map(|id| id.as_uuid()).collect();
    let ended = db(OfferApplicationItemRow::end_targets(conn, &targets, at).await)?;
    if ended.is_empty() {
        return Ok(());
    }
    let applications =
        db(OfferApplicationRow::list_by_subscriptions(conn, &tenant_id, &[subscription_id]).await)?;
    publish_ended_tx(
        conn,
        &applications,
        &ended,
        GrantEndReason::PlanChanged,
        tenant_id,
    )
    .await
}

pub(crate) async fn publish_ended_tx(
    conn: &mut PgConn,
    applications: &[OfferApplicationRow],
    ended: &[OfferApplicationItemRow],
    reason: GrantEndReason,
    tenant_id: TenantId,
) -> StoreResult<()> {
    let ids: Vec<OfferGrantId> = ended.iter().map(|i| i.grant_id).unique().collect();
    let grants = catalog::grants_by_ids_tx(conn, tenant_id, &ids).await?;
    let events: Vec<OutboxEvent> = ended
        .iter()
        .unique_by(|i| (i.application_id, i.grant_id))
        .filter_map(|i| {
            let application = applications.iter().find(|a| a.id == i.application_id)?;
            let kind = grants
                .get(&i.grant_id)
                .map_or(GrantKind::Discount, OfferGrant::kind);
            Some(OutboxEvent::OfferGrantEnded(Box::new(
                OfferGrantEndedEvent {
                    id: OfferGrantEndedEvent::event_id(application.id, i.grant_id),
                    tenant_id: application.tenant_id,
                    customer_id: application.customer_id,
                    subscription_id: application.subscription_id,
                    offer_id: application.offer_id,
                    application_id: application.id,
                    grant_id: i.grant_id,
                    kind: kind.as_str().to_string(),
                    reason,
                    ended_at: i
                        .ended_at
                        .unwrap_or_else(|| common_clock::now().naive_utc()),
                },
            )))
        })
        .collect();
    crate::repositories::outbox::publish_outbox_events_tx(conn, events).await
}
