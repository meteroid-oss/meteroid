//! A phase's promotions are its own offer (ADR 0019, never listed in the catalog), applied to the
//! subscription from the phase's start, every window ending with the phase at the latest
//! (ADR 0023 §3, R-192).
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, OfferId, SubscriptionId, SubscriptionPhaseId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::offers::OfferApplicationRow;
use error_stack::Report;

use crate::services::Services;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::offers::{
    GrantAnchor, GrantDefinition, GrantDuration, GrantWindow, OfferGrantNew, OfferNew,
};
use meteroid_domain::subscription_phases::{PhasePromotion, SubscriptionPhase};
use meteroid_domain::trials::TrialEligibility;

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

fn window(promotion: &PhasePromotion) -> GrantWindow {
    // A phase's offer starts and bills from the phase's start: both anchors read that day, and a
    // discount counts from billing's (R-171).
    GrantWindow {
        anchor: GrantAnchor::BillingStart,
        duration: promotion
            .months
            .map_or(GrantDuration::Forever, GrantDuration::Months),
    }
}

/// A discount, credit or entitlement for 1 to 120 months or the whole phase. An add-on over a
/// phase is one of the phase's add-ons.
pub(crate) fn validate(promotion: &PhasePromotion) -> StoreResult<()> {
    if matches!(promotion.definition, GrantDefinition::AddOn(_)) {
        return Err(invalid(
            "an add-on over a phase is one of the phase's add-ons, not a promotion",
        ));
    }
    match &promotion.definition {
        GrantDefinition::Discount(discount) => {
            meteroid_domain::coupons::validate_fixed_amounts(
                &discount.discount,
                &discount.fixed_amounts,
            )
            .map_err(Report::new)?;
        }
        GrantDefinition::Credit(credit) => {
            let discount = meteroid_domain::coupons::CouponDiscount::Credit {
                currency: credit.currency.clone(),
                amount: credit.amount,
                expires_in_days: None,
                scope: credit.scope,
            };
            discount.validate().map_err(Report::new)?;
            meteroid_domain::coupons::validate_fixed_amounts(&discount, &credit.amounts)
                .map_err(Report::new)?;
        }
        GrantDefinition::Entitlement(_) | GrantDefinition::AddOn(_) => {}
    }
    window(promotion)
        .validate(promotion.definition.kind())
        .map_err(Report::new)
}

/// The offer of a phase giving `promotions`: the same while they are, so writing a phase again
/// keeps what it applied.
fn offer_id(phase_id: SubscriptionPhaseId, promotions: &[PhasePromotion]) -> OfferId {
    let given = serde_json::to_string(promotions).unwrap_or_default();
    OfferId::from(uuid::Uuid::new_v5(&phase_id.as_uuid(), given.as_bytes()))
}

/// Each live phase's promotions applied from its start to its end. An application whose phase
/// went, or whose promotions changed, before it started is withdrawn; a started one keeps its
/// grants, its end moving with its phase's.
pub(in crate::services) async fn sync_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    let phases: Vec<SubscriptionPhase> =
        crate::services::subscriptions::phases::list_phases_tx(conn, tenant_id, subscription_id)
            .await?
            .into_iter()
            .filter(|phase| !phase.terms.promotions.is_empty())
            .collect();
    let applied: Vec<OfferApplicationRow> =
        OfferApplicationRow::list_by_subscriptions(conn, &tenant_id, &[subscription_id])
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .filter(|application| {
                application.phase_id.is_some() && application.withdrawn_at.is_none()
            })
            .collect();
    let wanted: Vec<(&SubscriptionPhase, OfferId)> = phases
        .iter()
        .map(|phase| (phase, offer_id(phase.id, &phase.terms.promotions)))
        .collect();

    for application in &applied {
        match wanted.iter().find(|(phase, offer)| {
            application.phase_id == Some(phase.id) && application.offer_id == *offer
        }) {
            Some((phase, _)) if application.ends_on != phase.end_date => {
                crate::services::offers::apply::move_end_tx(
                    conn,
                    actor,
                    timezone_history,
                    tenant_id,
                    application,
                    phase.end_date,
                )
                .await?;
            }
            Some(_) => {}
            None if application.started_at.is_none() => {
                crate::services::offers::apply::withdraw_application_tx(
                    conn,
                    timezone_history,
                    tenant_id,
                    application,
                )
                .await?;
            }
            None => {}
        }
    }
    for (phase, offer) in wanted {
        if applied
            .iter()
            .any(|a| a.phase_id == Some(phase.id) && a.offer_id == offer)
        {
            continue;
        }
        write_offer_tx(conn, tenant_id, offer, phase).await?;
        crate::services::offers::apply::apply_from_tx(
            services,
            conn,
            actor,
            tenant_id,
            subscription_id,
            offer,
            phase.id,
            phase.start_date,
            phase.end_date,
        )
        .await?;
    }
    Ok(())
}

/// The phase's own offer, written once for the promotions it gives.
async fn write_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    offer: OfferId,
    phase: &SubscriptionPhase,
) -> StoreResult<()> {
    if crate::services::offers::catalog::find_tx(conn, tenant_id, offer)
        .await
        .is_ok()
    {
        return Ok(());
    }
    // Grant coupons print the offer name on invoices.
    let name = phase
        .label
        .clone()
        .unwrap_or_else(|| "Discount".to_string());
    crate::services::offers::catalog::create_as_tx(
        conn,
        tenant_id,
        offer,
        OfferNew {
            name,
            description: None,
            trial: None,
            grants: phase
                .terms
                .promotions
                .iter()
                .map(|promotion| OfferGrantNew {
                    window: window(promotion),
                    definition: promotion.definition.clone(),
                })
                .collect(),
            eligibility: TrialEligibility::None,
        },
        // Never the phase's name, which a catalog offer would want for its own code.
        Some(format!("phase-{}", offer.as_uuid().simple())),
        false,
    )
    .await
    .map(|_| ())
}
