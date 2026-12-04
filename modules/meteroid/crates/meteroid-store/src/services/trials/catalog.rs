//! Plans' trials. A plan's trial is its start offer's, written through
//! `offers::catalog::set_plan_start_offer_tx` (R-153, R-188).
use std::collections::HashMap;

use common_domain::actor::Actor;
use common_domain::ids::{BaseId, OfferId, PlanId, PlanVersionId, TenantId};
use diesel_models::PgConn;
use diesel_models::plans::PlanRow;
use diesel_models::trial_offers::TrialOfferRow;
use error_stack::Report;

use super::{db, invalid};
use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::{Activity, ActivityType, AuditInput, EntityType};
use meteroid_domain::errors::StoreError;
use meteroid_domain::offers::{Keep, StartOfferChange};
use meteroid_domain::plan_options::PlanOption;
use meteroid_domain::price_cells::{currencies, priced_options, sold_options};
use meteroid_domain::price_components::PriceComponent;
use meteroid_domain::trials::{
    PlanTrial, ResolvedTrial, TRIAL_IS_FREE, TrialEndAction, TrialOffer, TrialTerms,
    TrialWithoutCard,
};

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
    if terms.as_ref().is_some_and(|terms| !terms.free) {
        return Err(meteroid_domain::errors::TrialRefusal::Billed.report(TRIAL_IS_FREE));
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

/// A trial's switch: to a published plan version, in one of its options when it names one,
/// priced in some currency when the version is priced at all.
pub(crate) async fn switch_target_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    option: Option<&str>,
) -> StoreResult<()> {
    published_tx(conn, tenant_id, plan_version_id).await?;
    let Some(alias) = option.map(str::trim) else {
        return Ok(());
    };
    let target = SwitchTarget::read_tx(conn, tenant_id, plan_version_id).await?;
    // A hidden option is allowed: a switch is applied, never advertised.
    let Some(option) = target.option(alias) else {
        return Err(invalid(format!(
            "the plan a trial switches to has no option \"{alias}\""
        )));
    };
    if !currencies(&target.components).is_empty()
        && !priced_options(&target.options, &target.components)
            .iter()
            .any(|(_, id)| *id == option.id)
    {
        return Err(invalid(format!(
            "{} of {} is priced in no currency",
            option.name, target.plan_name
        )));
    }
    Ok(())
}

/// What a switch's version sells, read once to check it in several currencies.
struct SwitchTarget {
    plan_name: String,
    options: Vec<PlanOption>,
    components: Vec<PriceComponent>,
}

impl SwitchTarget {
    async fn read_tx(
        conn: &mut PgConn,
        tenant_id: TenantId,
        version: PlanVersionId,
    ) -> StoreResult<Self> {
        let plan_name = db(PlanRow::get_with_version(conn, version, tenant_id).await)?
            .plan
            .name;
        let options =
            crate::services::subscriptions::currency::plan_options_of(conn, tenant_id, &[version])
                .await?
                .remove(&version)
                .unwrap_or_default();
        let components =
            crate::repositories::price_components::price_components_of(conn, version, tenant_id)
                .await?;
        Ok(SwitchTarget {
            plan_name,
            options,
            components,
        })
    }

    fn option(&self, alias: &str) -> Option<&PlanOption> {
        self.options
            .iter()
            .find(|option| option.alias.eq_ignore_ascii_case(alias.trim()))
    }

    /// The option named `alias`, when it is not sold in `currency`.
    fn unsold_in(&self, alias: &str, currency: &str) -> Option<&PlanOption> {
        let option = self.option(alias)?;
        let sold = sold_options(&self.options, &self.components, currency)
            .iter()
            .any(|sold| sold.id == option.id);
        (!sold).then_some(option)
    }
}

/// The switches of `end_action` and `without_card` that name an option, by version.
fn named_switches<'a>(
    end_action: &'a TrialEndAction,
    without_card: &'a TrialWithoutCard,
) -> Vec<(PlanVersionId, &'a str)> {
    let at_end = end_action.fallback_version().zip(end_action.option());
    let no_card = without_card.plan_version_id().zip(without_card.option());
    at_end.into_iter().chain(no_card).collect()
}

/// The currencies `version` sells some option in.
async fn sold_currencies_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version: PlanVersionId,
) -> StoreResult<Vec<String>> {
    let options =
        crate::services::subscriptions::currency::plan_options_of(conn, tenant_id, &[version])
            .await?
            .remove(&version)
            .unwrap_or_default();
    let components =
        crate::repositories::price_components::price_components_of(conn, version, tenant_id)
            .await?;
    Ok(currencies(&components)
        .into_iter()
        .filter(|currency| !sold_options(&options, &components, currency).is_empty())
        .collect())
}

/// The offer's trial switches naming an option sold in every currency the plans giving the offer
/// are sold in: a subscription on one of them switches in its own currency.
pub(crate) async fn offer_switches_sold_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    offer_id: OfferId,
) -> StoreResult<()> {
    let offer = crate::services::offers::catalog::find_tx(conn, tenant_id, offer_id).await?;
    let Some(trial) = offer.trial.as_ref() else {
        return Ok(());
    };
    let switches = named_switches(&trial.end_action, &trial.without_card);
    if switches.is_empty() {
        return Ok(());
    }
    let plans = plans_of_tx(conn, tenant_id, &[offer_id])
        .await?
        .remove(&offer_id)
        .unwrap_or_default();
    for plan_id in plans {
        let plan = db(PlanRow::find_by_id(conn, plan_id, tenant_id).await)?;
        let Some(version) = plan
            .active_version_id
            .filter(|_| plan.archived_at.is_none())
        else {
            continue;
        };
        let sold_in = sold_currencies_tx(conn, tenant_id, version).await?;
        for (switch_version, alias) in &switches {
            let target = SwitchTarget::read_tx(conn, tenant_id, *switch_version).await?;
            if let Some(currency) = sold_in
                .iter()
                .find(|currency| target.unsold_in(alias, currency).is_some())
                && let Some(option) = target.option(alias)
            {
                return Err(invalid(format!(
                    "{} of {} is not sold in {currency}, which {} is sold in",
                    option.name, target.plan_name, plan.name
                )));
            }
        }
    }
    Ok(())
}

/// A creation's trial switches naming an option sold in `currency`, the subscription's: it never
/// changes currency when it switches.
pub(crate) async fn switches_sold_in_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    trial: &ResolvedTrial,
    currency: &str,
) -> StoreResult<()> {
    for (version, alias) in named_switches(&trial.end_action, &trial.without_card) {
        let target = SwitchTarget::read_tx(conn, tenant_id, version).await?;
        if let Some(option) = target.unsold_in(alias, currency) {
            return Err(invalid(format!(
                "the trial switches to {} of {}, which is not sold in {currency}",
                option.name, target.plan_name
            )));
        }
    }
    Ok(())
}
