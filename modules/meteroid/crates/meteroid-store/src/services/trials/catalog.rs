//! Plans' trials. A plan's trial is its start offer's, written through
//! `offers::catalog::set_plan_start_offer_tx` (R-153, R-188).
use std::collections::HashMap;

use common_domain::actor::Actor;
use common_domain::ids::{BaseId, OfferId, PlanId, TenantId};
use diesel_models::PgConn;
use diesel_models::plans::PlanRow;
use diesel_models::trial_offers::TrialOfferRow;
use error_stack::Report;

use super::{db, invalid};
use crate::StoreResult;
use crate::domain::entity_activity::{Activity, ActivityType, AuditInput, EntityType};
use crate::domain::offers::{Keep, StartOfferChange};
use crate::domain::trials::{PlanTrial, TRIAL_IS_FREE, TrialOffer, TrialTerms};
use crate::errors::StoreError;

pub(crate) async fn find_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    id: OfferId,
) -> StoreResult<TrialOffer> {
    TrialOffer::try_from(
        db(TrialOfferRow::find(conn, &tenant_id, id).await)?
            .ok_or_else(|| Report::new(StoreError::ValueNotFound("trial offer".to_string())))?,
    )
}

pub(crate) async fn plans_of_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    offers: &[OfferId],
) -> StoreResult<HashMap<OfferId, Vec<PlanId>>> {
    let mut plans: HashMap<OfferId, Vec<PlanId>> = HashMap::new();
    for (offer, plan) in db(TrialOfferRow::plans_of(conn, &tenant_id, offers).await)? {
        plans.entry(offer).or_default().push(plan);
    }
    Ok(plans)
}

/// The trial of each of `plans` that has one, with the plans sharing its offer.
pub(crate) async fn plan_trials_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plans: &[PlanId],
) -> StoreResult<HashMap<PlanId, PlanTrial>> {
    let offers = db(TrialOfferRow::of_plans(conn, &tenant_id, plans).await)?;
    let ids: Vec<_> = offers.iter().map(|(_, row)| row.id).collect();
    let sharing = plans_of_tx(conn, tenant_id, &ids).await?;
    offers
        .into_iter()
        .map(|(plan, row)| {
            let plans = sharing.get(&row.id).cloned().unwrap_or_else(|| vec![plan]);
            Ok((
                plan,
                PlanTrial {
                    offer: TrialOffer::try_from(row)?,
                    plans,
                },
            ))
        })
        .collect()
}

/// The plan's trial set to an offer, or removed, in the caller's transaction.
pub(crate) async fn set_plan_trial_offer_tx(
    internal: &crate::store::StoreInternal,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    plan_id: PlanId,
    offer: Option<OfferId>,
) -> StoreResult<()> {
    db(PlanRow::find_by_id(conn, plan_id, tenant_id).await)?;
    if let Some(offer) = offer {
        let found = db(TrialOfferRow::find(conn, &tenant_id, offer).await)?;
        if found.is_none_or(|row| row.archived_at.is_some()) {
            return Err(invalid(format!("no trial offer {offer} to give")));
        }
    }
    db(TrialOfferRow::set_for_plan(conn, &tenant_id, plan_id, offer).await)?;
    audit_tx(internal, conn, actor, tenant_id, plan_id).await
}

/// The plan's trial set to `terms`, in the caller's transaction, as its start offer's trial: the
/// rest of the start offer kept (R-188). `None` removes the trial, the offer with it when it
/// gives nothing else.
pub(crate) async fn set_plan_trial_tx(
    internal: &crate::store::StoreInternal,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    plan_id: PlanId,
    terms: Option<TrialTerms>,
) -> StoreResult<()> {
    if terms.is_some_and(|terms| !terms.free) {
        return Err(crate::errors::TrialRefusal::Billed.report(TRIAL_IS_FREE));
    }
    crate::services::offers::catalog::set_plan_start_offer_tx(
        internal,
        conn,
        actor,
        tenant_id,
        plan_id,
        StartOfferChange::Inline {
            trial: Keep::Set(terms),
            grants: Keep::Keep,
            eligibility: None,
        },
    )
    .await
}

/// Every term set over the current ones; a trial giving the plan's own features gives none of
/// another.
pub(crate) fn normalized(
    terms: TrialTerms,
    plan_id: PlanId,
    current: Option<&TrialTerms>,
) -> TrialTerms {
    let terms = terms.over(current);
    TrialTerms {
        trial_plan_id: terms.trial_plan_id.filter(|id| *id != plan_id),
        ..terms
    }
}

pub(crate) async fn audit_tx(
    internal: &crate::store::StoreInternal,
    conn: &mut PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    plan_id: PlanId,
) -> StoreResult<()> {
    let activity = Activity::new(
        ActivityType::EntityUpdated,
        EntityType::Plan,
        plan_id.as_uuid(),
    )
    .with_metadata(serde_json::json!({ "changes": [{ "field": "trial" }] }));
    internal
        .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
        .await
}

/// A trial's end switches to a published plan version.
pub(crate) async fn published_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: common_domain::ids::PlanVersionId,
) -> StoreResult<()> {
    let version = db(PlanRow::get_with_version(conn, plan_version_id, tenant_id).await)?
        .version
        .ok_or_else(|| invalid("no such plan version for the trial's end to switch to"))?;
    if version.is_draft_version {
        return Err(invalid(
            "a trial's end switches to a published plan version",
        ));
    }
    Ok(())
}
