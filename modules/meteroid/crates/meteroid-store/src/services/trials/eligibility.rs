//! What a customer is given once (R-159): every trial given at a creation is recorded with the
//! plan and family it starts on; an offer limited to itself, its plan or its family reads them.
use common_domain::actor::Actor;
use common_domain::ids::{CustomerId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::subscriptions::SubscriptionRowNew;
use diesel_models::trial_offers::{TrialOfferRow, TrialRedemptionRow};

use super::resolve::{PlanRef, already_had};
use super::{db, invalid};
use crate::services::Services;
use meteroid_domain::StoreResult;
use meteroid_domain::trials::{ResolvedTrial, TrialEligibility, TrialEndAction, TrialOffer};

/// Whether `customer` was already given what `offer` gives once on `plan`.
pub(super) async fn given_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer: CustomerId,
    offer: &TrialOffer,
    plan: &PlanRef,
) -> StoreResult<bool> {
    crate::services::offers::resolve::given_once_tx(
        conn,
        tenant_id,
        customer,
        offer.id,
        offer.eligibility,
        plan,
    )
    .await
}

/// A trial of a subscription just inserted, with its customer's calendar.
pub(crate) struct InsertedTrial<'a> {
    pub subscription: &'a SubscriptionRowNew,
    pub trial: &'a ResolvedTrial,
    pub timezone_history: TimezoneHistory,
}

/// The trials of subscriptions just inserted recorded, under their customers' locks, and what
/// ends them written: the subscription's end date for one cancelling, a phase switching plan for
/// one falling back; a manual end is decided at the end. One given once that the customer already had refuses the creation.
pub(in crate::services) async fn record_trials_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    trials: &[InsertedTrial<'_>],
) -> StoreResult<()> {
    for InsertedTrial {
        subscription,
        trial,
        timezone_history,
    } in trials
    {
        let tenant_id = subscription.tenant_id;
        let plan = PlanRef::of_version_tx(conn, tenant_id, subscription.plan_version_id).await?;
        if let Some(offer_id) = trial.offer
            && trial.eligibility != TrialEligibility::None
        {
            let offer = TrialOffer::try_from(
                db(TrialOfferRow::find(conn, &tenant_id, offer_id).await)?
                    .ok_or_else(|| invalid(format!("no trial offer {offer_id} to give")))?,
            )?;
            if given_tx(conn, tenant_id, subscription.customer_id, &offer, &plan).await? {
                return Err(already_had(&offer));
            }
        }
        db(TrialRedemptionRow::insert_batch(
            conn,
            &[TrialRedemptionRow {
                subscription_id: subscription.id,
                tenant_id,
                customer_id: subscription.customer_id,
                trial_offer_id: trial.offer,
                plan_id: plan.plan_id,
                product_family_id: plan.product_family_id,
                created_at: common_clock::now().naive_utc(),
            }],
        )
        .await)?;
        let until = trial.until(
            subscription
                .billing_start_date
                .unwrap_or(subscription.start_date),
        );
        match &trial.end_action {
            TrialEndAction::Convert | TrialEndAction::Manual => {}
            TrialEndAction::Cancel => {
                let end = subscription.end_date.map_or(until, |end| end.min(until));
                crate::services::facts::record_end_date_tx(
                    conn,
                    tenant_id,
                    subscription.id,
                    Some(end),
                    actor,
                )
                .await?;
            }
            TrialEndAction::Fallback {
                plan_version_id,
                option,
            } => {
                super::ending::write_switch_phase_tx(
                    services,
                    conn,
                    actor,
                    timezone_history,
                    tenant_id,
                    subscription.id,
                    until,
                    *plan_version_id,
                    option.clone(),
                )
                .await?;
            }
        }
    }
    Ok(())
}
