use crate::repositories::SubscriptionInterface;
use crate::repositories::entity_activity::EntityActivityInterface;
use crate::repositories::price_components::PriceComponentInterface;
use crate::services::Services;
use crate::services::evaluate::change::{Change, GiveBack, change_documents};
use crate::services::subscriptions::currency::{plan_options_of, record_plan_option};
use crate::services::subscriptions::cycle_reset::{self, CycleDecision, CycleReset, CycleSubject};
use crate::services::subscriptions::proration::{
    DayFraction, OwnGrid, detect_plan_change_direction,
};
use crate::services::subscriptions::timeline_rewrite;
use crate::store::PgConn;
use chrono::{Datelike, NaiveDate};
use common_domain::ids::{
    AddOnId, BaseId, CouponId, CreditNoteId, PlanVersionId, PriceComponentId, ProductId,
    SubscriptionId, SubscriptionPriceComponentId, TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::plan_component_prices::PlanComponentPriceRow;
use diesel_models::plan_version_add_ons::PlanVersionAddOnRow;
use diesel_models::plans::PlanRow;
use diesel_models::price_components::PriceComponentRow;
use diesel_models::prices::PriceRow;
use diesel_models::query::credit_inputs;
use diesel_models::slot_transactions::SlotTransactionRow;
use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
use diesel_models::subscription_changes::SubscriptionChangeRow;
use diesel_models::subscription_components::{
    SubscriptionComponentRow, SubscriptionComponentRowNew,
};
use diesel_models::subscription_facts::SubscriptionEndingRow;
use diesel_models::subscriptions::{SubscriptionCycleRowPatch, SubscriptionRow};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::{Activity, ActivityType, Actor, AuditInput, EntityType};
use meteroid_domain::enums::SubscriptionFeeBillingPeriod;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::OptionChoice;
use meteroid_domain::plan_options::PlanOption;
use meteroid_domain::price_cells::{resolve_option, sold_options};
use meteroid_domain::price_components::resolve_legacy_subscription_fee;
use meteroid_domain::prices::{
    LegacyPricingData, Price, Pricing, extract_legacy_pricing, fee_type_billing_period,
    resolve_subscription_fee,
};
use meteroid_domain::scheduled_events::{
    ComponentMapping, ScheduledEvent, ScheduledEventData, ScheduledEventNew,
};
use meteroid_domain::subscription_changes::{
    AddedComponent, ChangeDirection, DueNow, ImmediatePlanChangeResult, MatchedComponent,
    PlanChangeMode, PlanChangeOutcome, PlanChangePreview, PlanChangePreviewExtended,
    PlanChangePreviewFull, PreviewPart, ProrationSummary, RemovedComponent,
};
use meteroid_domain::subscription_changes::{
    BillingCycle, ChargedPeriod, PeriodShare, PlanTarget, TargetPrice,
};
use meteroid_domain::subscription_components::{
    ComponentParameterization, ComponentParameters, SubscriptionComponent,
    SubscriptionComponentNew, SubscriptionComponentNewInternal, SubscriptionFee,
};
use meteroid_domain::subscription_phases::RewriteEntry;
use meteroid_domain::utils::periods::calculate_advance_period_range;
use meteroid_domain::{SubscriptionAddOn, SubscriptionStatusEnum};
use scoped_futures::ScopedFutureExt;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone)]
enum TargetPricing {
    V2 {
        product_id: ProductId,
        prices: Vec<Price>,
        /// How the charge bills its product.
        fee_structure: meteroid_domain::prices::FeeStructure,
    },
    Legacy(LegacyPricingData),
}

struct TargetComponent {
    id: PriceComponentId,
    name: String,
    pricing: TargetPricing,
}

impl TargetComponent {
    fn product_id(&self) -> Option<ProductId> {
        match &self.pricing {
            TargetPricing::V2 { product_id, .. } => Some(*product_id),
            TargetPricing::Legacy(_) => None,
        }
    }

    /// The current component the target continues: the same product billed the same way, its
    /// metric and its quantity included (`FeeStructure::same_shape`). A product charged another
    /// way by the target (per seat where it was a flat fee, usage of another metric) is another
    /// charge: the old one is removed, the new one added.
    fn matching<'a>(
        &self,
        current: &'a [SubscriptionComponent],
    ) -> Option<&'a SubscriptionComponent> {
        let TargetPricing::V2 {
            product_id,
            fee_structure,
            ..
        } = &self.pricing
        else {
            return None;
        };
        current.iter().find(|c| {
            c.product_id == Some(*product_id)
                && meteroid_domain::prices::FeeStructure::of_fee(&c.fee).same_shape(fee_structure)
        })
    }
}

struct ValidatedPlanChangeContext {
    subscription_details: meteroid_domain::SubscriptionDetails,
    target_components: Vec<TargetComponent>,
    units: meteroid_domain::credit_units::CreditUnitsById,
    target_minimum: Option<meteroid_domain::plan_minimums::PlanMinimum>,
    compatible_add_on_ids: Vec<AddOnId>,
    /// The option of the target version moved to.
    target_option: Option<PlanOption>,
    /// The prices the change sets on the target's charges (R-163).
    prices: Vec<TargetPrice>,
    /// The currency a provisional subscription is fixed in as it leaves for a plan that bills
    /// (ADR-0028), already read into `subscription_details`; written by the change.
    leaving: Option<String>,
}

/// A minimum commitment is a term of the period: it changes at the period's end, never within.
const MINIMUM_COMMITMENT_AT_PERIOD_END: &str = "This subscription or the target plan has a minimum commitment; plan changes take effect at the end of the period.";

impl ValidatedPlanChangeContext {
    fn immediate_allowed(&self) -> bool {
        self.subscription_details.minimum.is_none() && self.target_minimum.is_none()
    }
}

/// Whether a change may target a draft version: only a simulation, which writes nothing, does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftTarget {
    Refused,
    Simulated,
}

async fn load_validated_plan_change_context(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    target: PlanTarget,
    drafts: DraftTarget,
) -> StoreResult<ValidatedPlanChangeContext> {
    load_plan_change_context(
        conn,
        store,
        tenant_id,
        subscription_id,
        target,
        None,
        drafts,
    )
    .await
}

/// The plan version and fees a switch written ahead starts from: those in force on its day,
/// earlier changes written ahead included.
pub(crate) struct SwitchFrom {
    pub plan_version_id: PlanVersionId,
    pub plan_option_id: Option<common_domain::ids::PlanOptionId>,
    pub components: Vec<SubscriptionComponent>,
}

async fn load_plan_change_context(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    target: PlanTarget,
    from: Option<SwitchFrom>,
    drafts: DraftTarget,
) -> StoreResult<ValidatedPlanChangeContext> {
    let new_plan_version_id = target.version;
    let prices = target.prices.clone();
    let mut subscription_details = store
        .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
        .await?;

    validate_subscription_for_plan_change(&subscription_details.subscription.status)?;

    let in_force = match from {
        Some(from) => {
            subscription_details.price_components = from.components;
            subscription_details.subscription.plan_option_id = from.plan_option_id;
            subscription_details.plan_option = match from.plan_option_id {
                Some(option) => Some(
                    diesel_models::plan_version_options::PlanVersionOptionRow::find_by_id(
                        conn, tenant_id, option,
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
                    .into(),
                ),
                None => None,
            };
            from.plan_version_id
        }
        None => subscription_details.subscription.plan_version_id,
    };
    // A provisional subscription leaving for a plan that bills is priced in the currency it
    // will be fixed in (ADR-0028); any other keeps its own.
    let provisional = subscription_details.subscription.currency_provisional;
    let mut leaving = crate::services::subscriptions::provisional::currency_on_leaving_tx(
        conn,
        tenant_id,
        subscription_details.subscription.customer_id,
        provisional,
        new_plan_version_id,
        target.option.as_ref(),
    )
    .await?;
    // A price the change sets bills on a plan that bills nothing.
    if leaving.is_none() && prices.iter().any(|p| p.price > rust_decimal::Decimal::ZERO) {
        leaving = crate::services::subscriptions::provisional::currency_on_billing_tx(
            conn,
            tenant_id,
            subscription_details.subscription.customer_id,
            provisional,
            &subscription_details.subscription.currency,
            None,
        )
        .await?;
    }
    if let Some(currency) = &leaving {
        subscription_details.subscription.currency = currency.clone();
        subscription_details.subscription.currency_provisional = false;
    }
    let sub_currency = &subscription_details.subscription.currency;
    let target_option = target_option(
        conn,
        store,
        tenant_id,
        &target,
        subscription_details.plan_option.as_ref(),
        sub_currency,
        fixed_fee_cadence(
            &subscription_details.price_components,
            subscription_details.subscription.period,
        ),
    )
    .await?;
    // On its own plan version, a change moves to another option, asked.
    if in_force == new_plan_version_id
        && (target.option.is_none()
            || target_option.as_ref().map(|option| option.id)
                == subscription_details.subscription.plan_option_id)
    {
        return Err(Report::new(StoreError::InvalidArgument(
            "Cannot change to the current plan version".to_string(),
        )));
    }

    let target_plan = PlanRow::get_with_version(conn, new_plan_version_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    let target_version = target_plan.version.ok_or_else(|| {
        Report::new(StoreError::ValueNotFound(
            "Target plan version not found".to_string(),
        ))
    })?;

    if target_version.is_draft_version && drafts == DraftTarget::Refused {
        return Err(Report::new(StoreError::InvalidArgument(
            "Cannot switch to a draft plan version".to_string(),
        )));
    }

    // A subscription reads all of its amounts one way, and a change prorates the old plan
    // against the new one: a credit quoted tax-included cannot be netted against a charge
    // quoted net. Like currency, the basis is fixed for the subscription's life.
    if target_version.tax_inclusive != subscription_details.subscription.tax_inclusive {
        let describe = |inclusive: bool| {
            if inclusive {
                "tax-inclusive"
            } else {
                "tax-exclusive"
            }
        };
        return Err(Report::new(StoreError::InvalidArgument(format!(
            "Tax basis mismatch: subscription prices are {} but target plan prices are {}",
            describe(subscription_details.subscription.tax_inclusive),
            describe(target_version.tax_inclusive)
        ))));
    }

    // A change keeps the subscription's currency, its charges priced in the option's cells.
    let target_components = load_target_components_with_prices(
        conn,
        tenant_id,
        new_plan_version_id,
        target_version.currency.clone(),
        sub_currency,
        target_option.as_ref(),
    )
    .await?;
    refuse_legacy_in_another_currency(&target_components, &target_version.currency, sub_currency)?;

    let mut target_minimum =
        crate::repositories::plans::load_plan_minimum(conn, new_plan_version_id).await?;
    // A plan minimum is in its version's currency: it never lands on a subscription billed in
    // another, as a creation would refuse it. An overridden minimum stays as it is.
    let overridden = subscription_details
        .minimum
        .as_ref()
        .is_some_and(|m| m.is_override);
    if target_minimum.is_some()
        && !overridden
        && !target_version.currency.eq_ignore_ascii_case(sub_currency)
    {
        // On its own version the subscription was created without it: it stays so.
        if new_plan_version_id == subscription_details.subscription.plan_version_id {
            target_minimum = None;
        } else {
            return Err(Report::new(StoreError::InvalidArgument(format!(
                "The target plan's minimum commitment is in {}, the subscription is billed in {sub_currency}: override its minimum first",
                target_version.currency
            ))));
        }
    }

    let units = crate::repositories::credit_units::load_credit_units(
        conn,
        tenant_id,
        target_components
            .iter()
            .flat_map(|target| match &target.pricing {
                TargetPricing::V2 { prices, .. } => prices.as_slice(),
                TargetPricing::Legacy(_) => &[],
            })
            .flat_map(Price::credit_unit_ids),
    )
    .await?;

    let compatible_add_on_ids =
        PlanVersionAddOnRow::list_by_plan_version_id(conn, new_plan_version_id, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|pva| pva.add_on_id)
            .collect();

    if let Some(unknown) = prices.iter().find(|price| {
        !target_components
            .iter()
            .any(|target| target.id == price.component_id)
    }) {
        return Err(Report::new(StoreError::InvalidArgument(format!(
            "The plan changed to has no component {}",
            unknown.component_id
        ))));
    }
    for price in &prices {
        crate::services::subscriptions::phases::validate_price(price.price)?;
    }

    Ok(ValidatedPlanChangeContext {
        subscription_details,
        target_components,
        units,
        target_minimum,
        compatible_add_on_ids,
        target_option,
        prices,
        leaving,
    })
}

/// The cadence the subscription's fixed fees bill on, the longest of them when several: its
/// term, which an option sells. Its `period` is the shortest of all its fees, usage included (an
/// annual platform fee beside monthly usage bills on a monthly period): read only without a fixed
/// fee.
pub(crate) fn fixed_fee_cadence(
    components: &[SubscriptionComponent],
    period: meteroid_domain::enums::BillingPeriodEnum,
) -> meteroid_domain::enums::BillingPeriodEnum {
    components
        .iter()
        .filter(|component| {
            !matches!(
                component.fee,
                SubscriptionFee::Usage { .. }
                    | SubscriptionFee::OneTime { .. }
                    | SubscriptionFee::Credit { .. }
            )
        })
        .filter_map(|component| component.period.as_billing_period_opt())
        .max()
        .unwrap_or(period)
}

/// The option of `version` a change naming none moves the subscription of `details` to, as
/// [`target_option`] picks it: a change written before options were recorded on it.
pub(crate) async fn unnamed_target_option(
    conn: &mut PgConn,
    store: &crate::Store,
    details: &meteroid_domain::SubscriptionDetails,
    version: PlanVersionId,
) -> StoreResult<Option<PlanOption>> {
    Ok(unnamed_target_choice(conn, store, details, version)
        .await?
        .map(|chosen| chosen.option))
}

/// [`unnamed_target_option`], with why it is that one.
pub(crate) async fn unnamed_target_choice(
    conn: &mut PgConn,
    store: &crate::Store,
    details: &meteroid_domain::SubscriptionDetails,
    version: PlanVersionId,
) -> StoreResult<Option<ChosenOption>> {
    Ok(
        target_choice(conn, store, details, &PlanTarget::from(version))
            .await?
            .1,
    )
}

/// The currency a change of the subscription of `details` to `target` is priced in, and the
/// option it moves to (the one `target` names, else as [`unnamed_target_option`] picks it).
pub(crate) async fn target_choice(
    conn: &mut PgConn,
    store: &crate::Store,
    details: &meteroid_domain::SubscriptionDetails,
    target: &PlanTarget,
) -> StoreResult<(String, Option<ChosenOption>)> {
    let sub = &details.subscription;
    // In the currency a provisional subscription leaving for a plan that bills takes.
    let currency = crate::services::subscriptions::provisional::currency_on_leaving_tx(
        conn,
        sub.tenant_id,
        sub.customer_id,
        sub.currency_provisional,
        target.version,
        target.option.as_ref(),
    )
    .await?
    .unwrap_or_else(|| sub.currency.clone());
    let chosen = choose_target_option(
        conn,
        store,
        sub.tenant_id,
        target,
        details.plan_option.as_ref(),
        &currency,
        fixed_fee_cadence(&details.price_components, sub.period),
    )
    .await?;
    Ok((currency, chosen))
}

#[derive(Clone, Debug)]
pub(crate) struct ChosenOption {
    pub option: PlanOption,
    pub choice: OptionChoice,
    /// The longest cadence it bills a fixed fee on in the subscription's currency.
    pub period: Option<meteroid_domain::enums::BillingPeriodEnum>,
}

/// The longest cadence `option` bills a fixed fee on in `currency`; none when it bills none.
fn option_cadence(
    components: &[meteroid_domain::price_components::PriceComponent],
    option: &PlanOption,
    currency: &str,
) -> Option<meteroid_domain::enums::BillingPeriodEnum> {
    let cell = meteroid_domain::price_cells::OptionPricing::new(option.id, currency);
    components
        .iter()
        .flat_map(|component| cell.prices(component))
        .filter(|price| !meteroid_domain::price_cells::cadence_free(&price.pricing))
        .map(|price| price.cadence)
        .max()
}

/// A subscription never changes currency: a target selling nothing in it is refused.
fn not_sold_in(currency: &str) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(format!(
        "The new plan version is not sold in {currency}, and a subscription never changes currency"
    )))
}

/// Whether `version` sells some option in `currency` (a version without options sells in any);
/// a pre-currency charge sells in its version's currency only.
pub(crate) async fn sells_in_currency(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    version: PlanVersionId,
    currency: &str,
) -> StoreResult<bool> {
    let components = store
        .list_price_components_with_conn(conn, version, tenant_id)
        .await?;
    if components
        .iter()
        .any(|c| c.prices.is_empty() && c.legacy_pricing.is_some())
    {
        let plan = PlanRow::get_with_version(conn, version, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        if plan
            .version
            .is_some_and(|v| !v.currency.eq_ignore_ascii_case(currency))
        {
            return Ok(false);
        }
    }
    let options = plan_options_of(conn, tenant_id, &[version])
        .await?
        .remove(&version)
        .unwrap_or_default();
    Ok(options.is_empty() || !sold_options(&options, &components, currency).is_empty())
}

/// The option a change moves to, never in another currency: the one asked when sold in the
/// subscription's, else its own by alias when sold there, else the one billing its fixed fees on
/// `period` (see [`fixed_fee_cadence`]), else the first sold there. None for a version without
/// options; refused when nothing of the target is sold in the currency.
async fn choose_target_option(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    target: &PlanTarget,
    current: Option<&PlanOption>,
    currency: &str,
    period: meteroid_domain::enums::BillingPeriodEnum,
) -> StoreResult<Option<ChosenOption>> {
    let options = plan_options_of(conn, tenant_id, &[target.version])
        .await?
        .remove(&target.version)
        .unwrap_or_default();
    if options.is_empty() {
        return Ok(None);
    }
    let components = store
        .list_price_components_with_conn(conn, target.version, tenant_id)
        .await?;
    let sold = sold_options(&options, &components, currency);
    let chosen = |option: &PlanOption, choice| {
        Ok(Some(ChosenOption {
            option: option.clone(),
            choice,
            period: option_cadence(&components, option, currency),
        }))
    };
    if let Some(asked) = target.option.as_ref() {
        let option = resolve_option(&options, Some(asked))?;
        if !sold.iter().any(|sold| sold.id == option.id) {
            return Err(Report::new(StoreError::InvalidArgument(format!(
                "{} is not sold in {currency}, and a subscription never changes currency",
                option.name
            ))));
        }
        return chosen(option, OptionChoice::Named);
    }
    if sold.is_empty() {
        return Err(not_sold_in(currency));
    }
    if let Some(kept) = current.and_then(|current| {
        sold.iter()
            .find(|option| option.alias.eq_ignore_ascii_case(&current.alias))
    }) {
        return chosen(kept, OptionChoice::Kept);
    }
    let on_period = sold.iter().find(|option| {
        let cell = meteroid_domain::price_cells::OptionPricing::new(option.id, currency);
        components.iter().any(|component| {
            cell.prices(component).iter().any(|price| {
                !meteroid_domain::price_cells::cadence_free(&price.pricing)
                    && price.cadence == period
            })
        })
    });
    match on_period {
        Some(option) => chosen(option, OptionChoice::SamePeriod),
        None => match sold.first() {
            Some(first) => chosen(first, OptionChoice::First),
            None => Err(not_sold_in(currency)),
        },
    }
}

/// [`choose_target_option`], the option only.
async fn target_option(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    target: &PlanTarget,
    current: Option<&PlanOption>,
    currency: &str,
    period: meteroid_domain::enums::BillingPeriodEnum,
) -> StoreResult<Option<PlanOption>> {
    Ok(
        choose_target_option(conn, store, tenant_id, target, current, currency, period)
            .await?
            .map(|chosen| chosen.option),
    )
}

/// An immediate plan change previewed: what it bills, gives back and adds of packs, and in full
/// what it issues and leaves.
struct ImmediatePreview {
    prepared: PreparedPlanChange,
    charged: i64,
    credited: i64,
    incoming: Vec<meteroid_domain::subscription_changes::PackChange>,
    outgoing: crate::services::subscriptions::plan_change_credit::OutgoingEstimate,
    due: DueNow,
    outcome: PlanChangeOutcome,
}

impl Services {
    pub(in crate::services) async fn schedule_plan_change(
        &self,
        actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: Vec<ComponentParameterization>,
    ) -> StoreResult<ScheduledEvent> {
        self.schedule_plan_change_reporting(
            actor,
            subscription_id,
            tenant_id,
            target,
            component_params,
        )
        .await
        .map(|(event, _)| event)
    }

    /// [`Self::schedule_plan_change`], with what it did to the subscription's timeline (R-162).
    pub(in crate::services) async fn schedule_plan_change_reporting(
        &self,
        actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: Vec<ComponentParameterization>,
    ) -> StoreResult<(ScheduledEvent, Vec<RewriteEntry>)> {
        let target: PlanTarget = target.into();
        self.store
            .transaction(|conn| {
                let actor = &actor;
                let component_params = &component_params;
                let target = target.clone();
                async move {
                    self.schedule_plan_change_tx(
                        conn,
                        actor,
                        subscription_id,
                        tenant_id,
                        target,
                        component_params,
                    )
                    .await
                }
                .scope_boxed()
            })
            .await
    }

    /// [`Self::schedule_plan_change_reporting`] inside the caller's transaction.
    pub(in crate::services) async fn schedule_plan_change_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: PlanTarget,
        component_params: &[ComponentParameterization],
    ) -> StoreResult<(ScheduledEvent, Vec<RewriteEntry>)> {
        let new_plan_version_id = target.version;
        let prices = target.prices.clone();
        let lock = SubscriptionRow::lock_subscription_for_update(conn, subscription_id).await?;
        credit_inputs::bump_customer(conn, &lock).await?;
        refuse_while_a_paid_change_is_pending(conn, tenant_id, subscription_id, None).await?;

        let ctx = load_validated_plan_change_context(
            conn,
            &self.store,
            tenant_id,
            subscription_id,
            target,
            DraftTarget::Refused,
        )
        .await?;
        let customer_id = ctx.subscription_details.subscription.customer_id;
        // Fixed as the change is recorded: its rows are written in that currency now.
        if let Some(currency) = &ctx.leaving {
            crate::services::subscriptions::provisional::fix_tx(
                conn,
                &*self.store.hooks.credit,
                &lock,
                subscription_id,
                currency,
                crate::services::subscriptions::provisional::Ahead::Rewritten,
            )
            .await?;
        }

        let component_mappings = build_component_mappings(
            &ctx.subscription_details.price_components,
            &ctx.target_components,
            &ctx.units,
            component_params,
            &ctx.prices,
        )?;

        let effective_date = ctx
            .subscription_details
            .subscription
            .current_period_end
            .ok_or_else(|| {
                Report::new(StoreError::InvalidArgument(
                    "Subscription has no current_period_end".to_string(),
                ))
            })?;

        refuse_after_a_cancellation(
            conn,
            tenant_id,
            subscription_id,
            &ctx.subscription_details.subscription.timezone_history,
            effective_date,
        )
        .await?;

        // The timeline from its day is written again over it (R-162); a phase
        // switching plan that day takes this plan instead.
        let mut lifted = timeline_rewrite::lift_tx(
            conn,
            lock.timezone_history(),
            tenant_id,
            subscription_id,
            effective_date,
        )
        .await?;
        let dropped = lifted.drop_rollouts(conn).await?;
        crate::services::subscriptions::phases::withdraw_one_offs_tx(
            conn,
            lock.timezone_history(),
            tenant_id,
            subscription_id,
            &[diesel_models::enums::SubscriptionChangeKindEnum::PlanChange],
            "Replaced by new plan change",
        )
        .await?;
        let replaced = lifted.replace_switch_on(
            effective_date,
            meteroid_domain::subscription_phases::PhasePlan {
                plan_version_id: new_plan_version_id,
                option: ctx.target_option.as_ref().map(|o| o.alias.clone()),
                component_params: component_params.to_vec(),
                name: None,
            },
            &prices,
        );
        let event = match replaced {
            Some(_) => None,
            // Written as facts now, the change's rows dated from the period's end.
            None => Some(
                crate::services::facts::pending::schedule_as_facts_tx(
                    &self.store,
                    conn,
                    ScheduledEventNew {
                        subscription_id,
                        tenant_id,
                        scheduled_time: ctx
                            .subscription_details
                            .subscription
                            .timezone_history
                            .start_of(effective_date)
                            .naive_utc(),
                        event_data: ScheduledEventData::ApplyPlanChange {
                            source_plan_version_id: Some(
                                ctx.subscription_details.subscription.plan_version_id,
                            ),
                            new_plan_version_id,
                            new_plan_option_id: ctx.target_option.as_ref().map(|o| o.id),
                            component_mappings,
                            addon_close: Vec::new(),
                            addon_insert: Vec::new(),
                        },
                        source: "api".to_string(),
                        created_by: actor.clone(),
                    },
                )
                .await?,
            ),
        };
        let mut timeline = dropped;
        timeline.extend(timeline_rewrite::replay_tx(self, conn, actor, lifted).await?);
        let event = match (event, replaced) {
            (Some(event), _) => event,
            (None, Some(phase)) => {
                timeline_rewrite::mark_switch_replaced(&mut timeline, phase);
                timeline_rewrite::phase_change_tx(conn, tenant_id, subscription_id, phase).await?
            }
            (None, None) => {
                return Err(Report::new(StoreError::InvalidArgument(
                    "the plan change was not written".to_string(),
                )));
            }
        };
        // A period's end already past (the controller behind): dated as a late change.
        let timezone_history = ctx.subscription_details.subscription.timezone_history;
        if effective_date <= timezone_history.day_of(common_clock::now()) {
            crate::repositories::subscriptions::usage_attribution::settle_late_change(
                conn,
                tenant_id,
                subscription_id,
                effective_date,
                "The plan change",
            )
            .await?;
        }
        self.derive_state_tx(conn, actor, tenant_id, subscription_id, common_clock::now())
            .await?;

        let activity = Activity::new(
            ActivityType::SubscriptionPlanChangeScheduled,
            EntityType::Subscription,
            subscription_id.as_uuid(),
        )
        .with_metadata(serde_json::json!({
            "new_plan_version_id": new_plan_version_id.to_string(),
            "effective_at": event.scheduled_time.to_string(),
        }))
        .agg_customer(customer_id);
        self.store
            .record_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
            .await?;

        crate::services::volume_agreements::recheck_memberships_tx(
            conn,
            lock.timezone_history(),
            tenant_id,
            subscription_id,
        )
        .await?;
        Ok((event, timeline))
    }

    pub(in crate::services) async fn preview_plan_change(
        &self,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: Vec<ComponentParameterization>,
        mode: Option<PlanChangeMode>,
    ) -> StoreResult<PlanChangePreviewExtended> {
        Ok(self
            .preview_plan_change_with(
                subscription_id,
                tenant_id,
                target.into(),
                component_params,
                mode,
                false,
            )
            .await?
            .preview)
    }

    /// [`Self::preview_plan_change`], with what the change issues (its documents, with their
    /// lines), the renewal under it and the subscription it leaves.
    pub(in crate::services) async fn preview_plan_change_in_full(
        &self,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: Vec<ComponentParameterization>,
        mode: Option<PlanChangeMode>,
    ) -> StoreResult<PlanChangePreviewFull> {
        self.preview_plan_change_with(
            subscription_id,
            tenant_id,
            target.into(),
            component_params,
            mode,
            true,
        )
        .await
    }

    async fn preview_plan_change_with(
        &self,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: PlanTarget,
        component_params: Vec<ComponentParameterization>,
        mode: Option<PlanChangeMode>,
        in_full: bool,
    ) -> StoreResult<PlanChangePreviewFull> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let new_plan_version_id = target.version;
            let mut conn = self.store.get_conn().await?;

            let ctx = load_validated_plan_change_context(
                &mut conn,
                &self.store,
                tenant_id,
                subscription_id,
                target.clone(),
                DraftTarget::Refused,
            )
            .await?;

            let is_immediate = matches!(mode, Some(PlanChangeMode::Immediate));
            let immediate_allowed = ctx.immediate_allowed();
            let currency = ctx.subscription_details.subscription.currency.clone();

            let effective_date = if is_immediate {
                ctx.subscription_details
                    .subscription
                    .timezone_history
                    .day_of(common_clock::now())
            } else {
                ctx.subscription_details
                    .subscription
                    .current_period_end
                    .unwrap_or(ctx.subscription_details.subscription.current_period_start)
            };

            if is_immediate {
                drop(ctx);
                // Previewed over what applying it writes over (the timeline ahead lifted, the
                // changes written for later withdrawn), in a transaction rolled back.
                let component_params = &component_params;
                let previewed = self
                    .rolled_back_reading_usage_first(&mut conn, |services, conn| {
                        let target = target.clone();
                        async move {
                            services
                                .preview_immediate_plan_change_tx(
                                    conn,
                                    subscription_id,
                                    tenant_id,
                                    target,
                                    component_params,
                                    effective_date,
                                    in_full,
                                )
                                .await
                        }
                        .scope_boxed()
                    })
                    .await?;
                let ImmediatePreview {
                    prepared,
                    charged,
                    credited,
                    incoming,
                    outgoing,
                    due,
                    outcome,
                } = previewed;
                drop(conn);
                let proration =
                    prepared.proration_summary(charged, credited, incoming, &outgoing, Some(due));
                return Ok(PlanChangePreviewFull {
                    preview: PlanChangePreviewExtended {
                        preview: prepared.preview,
                        proration: Some(proration),
                        change_direction: prepared.direction,
                        immediate_allowed,
                        default_billing_cycle: prepared.default_cycle.alignment(),
                        currency,
                    },
                    outcome,
                });
            }

            let mut preview = build_plan_change_preview(
                &ctx.subscription_details.price_components,
                &ctx.target_components,
                &ctx.units,
                &component_params,
                &ctx.prices,
                effective_date,
                &HashMap::new(),
            )?;

            resolve_preview_slot_counts(
                &mut conn,
                tenant_id,
                subscription_id,
                &component_params,
                &mut preview,
            )
            .await?;

            let precision = meteroid_domain::constants::Currencies::resolve_currency_precision(
                &ctx.subscription_details.subscription.currency,
            )
            .unwrap_or(2);

            let same_plan =
                on_its_own_plan(&mut conn, &ctx.subscription_details, new_plan_version_id).await?;
            let change_direction = detect_plan_change_direction(
                &preview.matched,
                &preview.added,
                &preview.removed,
                precision,
                same_plan,
            );

            // At the period's end the change issues nothing of its own: its renewal bills it.
            let mut outcome = PlanChangeOutcome::default();
            if in_full {
                drop(ctx);
                match self
                    .prepare_plan_change_inner(
                        &mut conn,
                        subscription_id,
                        tenant_id,
                        target,
                        &component_params,
                        effective_date,
                        DraftTarget::Refused,
                    )
                    .await
                {
                    Ok(prepared) => {
                        self.lay_plan_change_after(
                            &mut conn,
                            &prepared,
                            new_plan_version_id,
                            effective_date,
                            None,
                            false,
                            &mut outcome,
                        )
                        .await;
                    }
                    Err(error) => {
                        log::warn!(
                            "The plan change of subscription {subscription_id} at its period's end was not previewed in full: {error:?}"
                        );
                        outcome.missing = vec![PreviewPart::NextInvoice, PreviewPart::SubscriptionAfter];
                    }
                }
            }

            Ok(PlanChangePreviewFull {
                preview: PlanChangePreviewExtended {
                    preview,
                    proration: None,
                    change_direction,
                    immediate_allowed,
                    default_billing_cycle: None,
                    currency,
                },
                outcome,
            })
        })
        .await
    }

    /// An immediate plan change previewed in the caller's transaction, which rolls back: prepared
    /// and its base cleared as applying it does (R-162), then its rows laid over the facts. A
    /// document the lifted timeline, replayed on apply, would rewrite is left out, never guessed.
    #[allow(clippy::too_many_arguments)]
    async fn preview_immediate_plan_change_tx(
        &self,
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: PlanTarget,
        component_params: &[ComponentParameterization],
        effective_date: NaiveDate,
        in_full: bool,
    ) -> StoreResult<ImmediatePreview> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let new_plan_version_id = target.version;
            let prepared = self
                .prepare_plan_change_tx(
                    conn,
                    subscription_id,
                    tenant_id,
                    target,
                    component_params,
                    effective_date,
                )
                .await?;
            // As applying it fixes it, in the transaction the preview rolls back.
            if let Some(currency) = &prepared.leaving {
                crate::services::subscriptions::provisional::fix_locked_tx(
                    conn,
                    &*self.store.hooks.credit,
                    subscription_id,
                    currency,
                    crate::services::subscriptions::provisional::Ahead::Rewritten,
                )
                .await?;
            }
            let (lifted, _) = clear_ahead_of_immediate_change_tx(
                conn,
                &prepared,
                tenant_id,
                subscription_id,
                effective_date,
            )
            .await?;
            let renewal = prepared
                .subscription_details
                .subscription
                .current_period_end;
            let rewrites_period = lifted
                .first_day()
                .is_some_and(|day| renewal.is_none_or(|end| day < end));
            let rewrites_renewal = lifted
                .first_day()
                .is_some_and(|day| renewal.is_none_or(|end| day <= end));

            let mut outcome = PlanChangeOutcome::default();
            // What the change bills and gives back: its rows laid over the facts at its date; a
            // change starting billing bills the new plan's first invoice.
            let (charged, credited, incoming, outgoing, due, renewal_overlay) = if prepared
                .starts_billing()
            {
                let first = self
                    .plan_change_quote(conn, &prepared, new_plan_version_id, effective_date, &[])
                    .await?;
                let charged = (
                    first.subtotal,
                    0,
                    pack_charges(&first.invoice_lines, prepared.precision),
                    Default::default(),
                    DueNow::from(&first),
                    None,
                );
                if in_full {
                    outcome.invoice = Some(first);
                }
                charged
            } else {
                let mut overlay = self
                    .plan_change_overlay(conn, &prepared, new_plan_version_id, effective_date)
                    .await?;
                // The old packs' fees go on the notes, as the checkout's quote credits them.
                let outgoing = self
                    .estimate_outgoing_packs_tx(conn, &prepared, effective_date)
                    .await?;
                let documents = self
                    .preview_change_documents(
                        conn,
                        &prepared.subscription_details,
                        &overlay,
                        prepared.billing_change(effective_date),
                        outgoing.fee_credits(),
                        Default::default(),
                    )
                    .await?;
                let incoming = documents
                    .adjustment
                    .as_ref()
                    .map_or_else(Vec::new, |invoice| {
                        pack_charges(&invoice.invoice_lines, prepared.precision)
                    });
                if in_full {
                    outcome.invoice = documents.adjustment.clone();
                    outcome.credit_note = documents.credit_note.clone();
                }
                let due = DueNow::from(&documents.quote());
                // The renewal reads what the change's adjustment bills as issued, as it will
                // once the adjustment is written: over the same rows, so the charges match.
                overlay.billed = documents.billed;
                (
                    documents.charged,
                    documents.credited,
                    incoming,
                    outgoing,
                    due,
                    Some(overlay),
                )
            };
            if in_full {
                if rewrites_period {
                    outcome.invoice = None;
                    outcome.credit_note = None;
                    outcome
                        .missing
                        .extend([PreviewPart::Invoice, PreviewPart::CreditNote]);
                }
                self.lay_plan_change_after(
                    conn,
                    &prepared,
                    new_plan_version_id,
                    effective_date,
                    renewal_overlay,
                    rewrites_renewal,
                    &mut outcome,
                )
                .await;
            }
            Ok(ImmediatePreview {
                prepared,
                charged,
                credited,
                incoming,
                outgoing,
                due,
                outcome,
            })
        })
        .await
    }

    /// The subscription `prepared` leaves from `on`, the renewal under it (left out when
    /// `renewal_rewritten`) and its MRR, laid on `outcome`; best-effort: a preview never fails
    /// on them.
    #[allow(clippy::too_many_arguments)]
    async fn lay_plan_change_after(
        &self,
        conn: &mut PgConn,
        prepared: &PreparedPlanChange,
        new_plan_version_id: PlanVersionId,
        on: NaiveDate,
        overlay: Option<crate::services::evaluate::load::Overlay>,
        renewal_rewritten: bool,
        outcome: &mut PlanChangeOutcome,
    ) {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        let laid: StoreResult<()> = Box::pin(async {
            let overlay = match overlay {
                Some(overlay) => overlay,
                None => {
                    self.plan_change_overlay(conn, prepared, new_plan_version_id, on)
                        .await?
                }
            };
            let before = &prepared.subscription_details;
            let mut after =
                crate::services::evaluate::preview::details_after(conn, before, &overlay).await?;
            after.add_ons.retain(|a| {
                !prepared
                    .ending_add_ons
                    .iter()
                    .any(|ending| ending.id == a.id)
            });
            after.minimum = prepared
                .hypothetical_details(new_plan_version_id, before, on)
                .minimum;
            after.plan_option = prepared.target_option.clone();
            // A change inside the period may move the subscription onto another cadence's
            // period: the renewal shown is at that period's end. A change at the period's end
            // renews at that end, and a trial's change keeps the trial's period.
            let inside_period = before
                .subscription
                .current_period_end
                .is_some_and(|end| on < end);
            if inside_period && !prepared.is_trial() {
                if prepared.starts_billing() {
                    crate::services::evaluate::preview::billing_from_change(&mut after, on);
                }
                crate::services::evaluate::preview::on_period_after(conn, &mut after, &overlay, on)
                    .await?;
            }
            if renewal_rewritten {
                outcome.missing.push(PreviewPart::NextInvoice);
            } else {
                match self
                    .preview_next_invoice(conn, &after, &overlay, None)
                    .await
                {
                    Ok(invoice) => outcome.next_invoice = Some(invoice),
                    Err(error) => {
                        log::warn!(
                            "The renewal after a plan change of {} was not previewed: {error:?}",
                            before.subscription.id
                        );
                        outcome.missing.push(PreviewPart::NextInvoice);
                    }
                }
            }
            let seats_after = seats_after_change(
                &before.subscription.timezone_history,
                prepared.component_mappings(),
                &held_seat_quantities(before),
                on,
            );
            outcome.mrr_after_cents = Some(
                self.mrr_after_change(conn, before, &after, on, seats_after)
                    .await?,
            );
            outcome.subscription_after = Some(after);
            Ok(())
        })
        .await;
        if let Err(error) = laid {
            log::warn!(
                "The subscription after a plan change of {} was not previewed: {error:?}",
                prepared.subscription_details.subscription.id
            );
            if outcome.next_invoice.is_none()
                && !outcome.missing.contains(&PreviewPart::NextInvoice)
            {
                outcome.missing.push(PreviewPart::NextInvoice);
            }
            outcome.missing.push(PreviewPart::SubscriptionAfter);
        }
    }

    /// The MRR of `after`, the subscription `before` changed, stated as applying the change would:
    /// both component sets floored by their minimum and netted, the difference laid on the stored
    /// figure.
    pub(in crate::services) async fn mrr_after_change(
        &self,
        conn: &mut PgConn,
        before: &meteroid_domain::SubscriptionDetails,
        after: &meteroid_domain::SubscriptionDetails,
        on: NaiveDate,
        seats_after: HashMap<common_domain::ids::ManagedQuantityId, i64>,
    ) -> StoreResult<i64> {
        use crate::services::subscriptions::utils::{subscription_mrr, with_add_on_lines};
        let sub = &before.subscription;
        let precision =
            meteroid_domain::constants::Currencies::resolve_currency_precision(&sub.currency)
                .unwrap_or(2);
        // Seat add-ons at their quantity's live count, after the change at the counts it sets.
        let before_add_ons =
            add_ons_at_live_seats(conn, sub.tenant_id, sub.id, &before.add_ons).await?;
        let mut after_add_ons =
            add_ons_at_live_seats(conn, sub.tenant_id, sub.id, &after.add_ons).await?;
        let asked: HashMap<common_domain::ids::ManagedQuantityId, u32> = seats_after
            .iter()
            .map(|(quantity, count)| (*quantity, u32::try_from(*count).unwrap_or(0)))
            .collect();
        for add_on in &mut after_add_ons {
            at_live_count(&mut add_on.fee, &asked);
        }
        let before_lines = with_add_on_lines(
            &before_add_ons,
            calculate_components_mrr_with_slots(
                conn,
                sub.tenant_id,
                sub.id,
                &before.price_components,
                precision,
            )
            .await?,
            precision,
        );
        let after_lines = with_add_on_lines(
            &after_add_ons,
            calculate_components_mrr_with_counts(
                conn,
                sub.tenant_id,
                sub.id,
                &after.price_components,
                precision,
                seats_after,
            )
            .await?,
            precision,
        );
        let rate_after = self
            .tax_inclusive_rate_for(conn, after, &after_lines, on)
            .await?;
        let minimum_after = after
            .minimum
            .as_ref()
            .map(|min| (min.amount_subunit, &min.scope));
        let minimum_before = before
            .minimum
            .as_ref()
            .map(|min| (min.amount_subunit, &min.scope));
        Ok(sub.mrr_cents as i64
            + subscription_mrr(
                &after_lines,
                minimum_after,
                after.subscription.period,
                rate_after,
            )
            - subscription_mrr(
                &before_lines,
                minimum_before,
                sub.period,
                sub.tax_inclusive_rate,
            ))
    }

    pub(in crate::services) async fn cancel_plan_change(
        &self,
        actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
    ) -> StoreResult<()> {
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    let lock = SubscriptionRow::lock_subscription_for_update(conn, subscription_id)
                        .await?;
                    credit_inputs::bump_customer(conn, &lock).await?;

                    let pending_changes =
                        crate::services::subscriptions::phases::pending_one_offs_tx(
                            conn,
                            tenant_id,
                            subscription_id,
                            &[diesel_models::enums::SubscriptionChangeKindEnum::PlanChange],
                        )
                        .await?;

                    let event = pending_changes.first().ok_or_else(|| {
                        Report::new(StoreError::ValueNotFound(
                            "No pending plan change found for this subscription".to_string(),
                        ))
                    })?;

                    if !self
                        .cancel_pending_change_tx(
                            conn,
                            actor,
                            lock.timezone_history(),
                            event,
                            "Cancelled by user",
                        )
                        .await?
                    {
                        return Err(Report::new(StoreError::ValueNotFound(
                            "No pending plan change found for this subscription".to_string(),
                        )));
                    }

                    let customer_id =
                        SubscriptionRow::get_customer_id(conn, &tenant_id, subscription_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;

                    let activity = Activity::new(
                        ActivityType::SubscriptionPlanChangeCancelled,
                        EntityType::Subscription,
                        subscription_id.as_uuid(),
                    )
                    .agg_customer(customer_id);
                    self.store
                        .record_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                        .await
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn cancel_scheduled_event(
        &self,
        actor: Actor,
        event_id: common_domain::ids::ScheduledEventId,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
    ) -> StoreResult<()> {
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    // Before the event is read: the lifecycle runs an event holding the customer,
                    // so an event read pending here is still pending when cancelled below.
                    SubscriptionRow::get_customer_id(conn, &tenant_id, subscription_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    let lock = SubscriptionRow::lock_customer_of(conn, subscription_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    credit_inputs::bump_customer(conn, &lock).await?;
                    let change = SubscriptionChangeRow::find_by_id(conn, event_id, &tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    let activity_type = match change {
                        Some(change) => {
                            if change.subscription_id != subscription_id {
                                return Err(Report::new(StoreError::InvalidArgument(
                                    "Event does not belong to the specified subscription"
                                        .to_string(),
                                )));
                            }
                            // Customers may only cancel changes they themselves scheduled.
                            if actor.is_customer() && !change.created_by_customer {
                                return Err(Report::new(StoreError::InvalidArgument(
                                    "This scheduled change can only be modified by your account manager"
                                        .to_string(),
                                )));
                            }
                            // A phase's boundary goes with its phase, from the subscription's phases.
                            if crate::services::subscriptions::phases::is_timeline_change(&change) {
                                return Err(Report::new(StoreError::InvalidArgument(
                                    "This change is a phase of the subscription: edit its phases"
                                        .to_string(),
                                )));
                            }
                            if !self
                                .cancel_pending_change_tx(
                                    conn,
                                    actor,
                                    lock.timezone_history(),
                                    &change,
                                    "Cancelled by user",
                                )
                                .await?
                            {
                                return Err(Report::new(StoreError::InvalidArgument(
                                    "Only pending events can be cancelled".to_string(),
                                )));
                            }
                            match change.kind {
                                diesel_models::enums::SubscriptionChangeKindEnum::PlanChange => {
                                    ActivityType::SubscriptionPlanChangeCancelled
                                }
                                diesel_models::enums::SubscriptionChangeKindEnum::Amendment
                                | diesel_models::enums::SubscriptionChangeKindEnum::Phase => {
                                    ActivityType::SubscriptionAmendmentCancelled
                                }
                            }
                        }
                        // Not a change: the subscription's cancellation, named by its ending.
                        None => {
                            let cancellation = SubscriptionEndingRow::find_pending_cancellation(
                                conn,
                                tenant_id,
                                event_id.as_uuid(),
                            )
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?
                            .ok_or_else(|| {
                                Report::new(StoreError::InvalidArgument(
                                    "Only pending events can be cancelled".to_string(),
                                ))
                            })?;
                            if cancellation.subscription_id != subscription_id {
                                return Err(Report::new(StoreError::InvalidArgument(
                                    "Event does not belong to the specified subscription"
                                        .to_string(),
                                )));
                            }
                            if actor.is_customer()
                                && cancellation.actor_type
                                    != diesel_models::enums::ActorTypeEnum::Customer
                            {
                                return Err(Report::new(StoreError::InvalidArgument(
                                    "This scheduled change can only be modified by your account manager"
                                        .to_string(),
                                )));
                            }
                            crate::services::facts::withdraw_cancellation_tx(conn, subscription_id)
                                .await?;
                            // Undone before its day, its churn was never booked: none is.
                            diesel_models::subscription_events::SubscriptionEventRow::withdraw_unbooked_cancellation(
                                conn,
                                &lock,
                                subscription_id,
                            )
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                            self.derive_state_tx(
                                conn,
                                actor,
                                tenant_id,
                                subscription_id,
                                common_clock::now(),
                            )
                            .await?;
                            ActivityType::SubscriptionCancellationUndone
                        }
                    };
                    let activity_type = Some(activity_type);

                    if let Some(activity_type) = activity_type {
                        let customer_id =
                            SubscriptionRow::get_customer_id(conn, &tenant_id, subscription_id)
                                .await
                                .map_err(Into::<Report<StoreError>>::into)?;

                        let activity = Activity::new(
                            activity_type,
                            EntityType::Subscription,
                            subscription_id.as_uuid(),
                        )
                        .agg_customer(customer_id);
                        self.store
                            .record_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                            .await?;
                    }

                    Ok(())
                }
                .scope_boxed()
            })
            .await
    }

    /// Cancels a change before its date: its rows from its date go; the state is derived again.
    /// False when it was no longer pending.
    pub(in crate::services) async fn cancel_pending_change_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        timezone_history: &TimezoneHistory,
        event: &SubscriptionChangeRow,
        reason: &str,
    ) -> StoreResult<bool> {
        // The timeline after it was written over it: written again over what it leaves (R-162).
        let lifted = timeline_rewrite::lift_tx(
            conn,
            timezone_history,
            event.tenant_id,
            event.subscription_id,
            timezone_history.day_of(event.effective_at.and_utc()),
        )
        .await?;
        let cancelled = crate::services::facts::pending::withdraw_pending_tx(
            conn,
            timezone_history,
            event,
            reason,
        )
        .await?;
        timeline_rewrite::replay_tx(self, conn, actor, lifted).await?;
        if cancelled {
            self.derive_state_tx(
                conn,
                actor,
                event.tenant_id,
                event.subscription_id,
                common_clock::now(),
            )
            .await?;
        }
        Ok(cancelled)
    }

    pub(in crate::services) async fn apply_plan_change_immediate(
        &self,
        typed_actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: Vec<ComponentParameterization>,
    ) -> StoreResult<ImmediatePlanChangeResult> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(self.apply_plan_change_requested(
            typed_actor,
            subscription_id,
            tenant_id,
            target.into(),
            component_params,
            PlanChangeDay::Holding(common_clock::now()),
            None,
        ))
        .await
    }

    pub(crate) async fn apply_plan_change_immediate_at(
        &self,
        actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: Vec<ComponentParameterization>,
        change_date: NaiveDate,
    ) -> StoreResult<ImmediatePlanChangeResult> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(self.apply_plan_change_requested(
            actor,
            subscription_id,
            tenant_id,
            target.into(),
            component_params,
            PlanChangeDay::On(change_date),
            None,
        ))
        .await
    }

    /// [`Self::apply_plan_change_immediate_at`] asked at `requested_at` when given, else now.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn apply_plan_change_requested(
        &self,
        actor: Actor,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: PlanTarget,
        component_params: Vec<ComponentParameterization>,
        day: PlanChangeDay,
        requested_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> StoreResult<ImmediatePlanChangeResult> {
        let new_plan_version_id = target.version;
        let mut conn = self.store.get_conn().await?;
        self.transaction_reading_usage_first(&mut conn, |services, conn| {
            let actor = &actor;
            let component_params = &component_params;
            let target = target.clone();
            async move {
                let lock =
                    SubscriptionRow::lock_subscription_for_update(conn, subscription_id).await?;
                let change_date = day.in_calendar(lock.timezone_history());
                let mut prepared = services
                    .prepare_plan_change_locked_tx(
                        conn,
                        &lock,
                        subscription_id,
                        tenant_id,
                        target,
                        component_params,
                        change_date,
                    )
                    .await?;
                prepared.requested_at = requested_at;
                refuse_while_a_paid_change_is_pending(conn, tenant_id, subscription_id, None)
                    .await?;
                refuse_after_a_cancellation(
                    conn,
                    tenant_id,
                    subscription_id,
                    &prepared.subscription_details.subscription.timezone_history,
                    change_date,
                )
                .await?;
                let customer_id = prepared.subscription_details.customer.id;

                let starts_billing = prepared.starts_billing();

                let (adjustment, credit_note_ids) = services
                    .apply_and_invoice_plan_change_tx(
                        conn,
                        actor,
                        &prepared,
                        new_plan_version_id,
                        change_date,
                        crate::services::evaluate::change::AdjustmentIssue::AsSubscription,
                        None,
                    )
                    .await?;
                let adjustment_invoice_id = adjustment.map(|invoice| invoice.id);

                // Billing starts on the change: the new plan's first invoice, at its rate.
                let first_invoice_id = if starts_billing {
                    use crate::services::InvoiceBillingMode;

                    let invoice = services
                        .bill_subscription_tx(
                            conn,
                            actor,
                            tenant_id,
                            subscription_id,
                            InvoiceBillingMode::Immediate,
                        )
                        .await?;
                    invoice.map(|inv| inv.invoice.id)
                } else {
                    None
                };

                let activity = Activity::new(
                    ActivityType::SubscriptionPlanChanged,
                    EntityType::Subscription,
                    subscription_id.as_uuid(),
                )
                .with_metadata(serde_json::json!({
                    "new_plan_version_id": new_plan_version_id.to_string(),
                    "change_date": change_date.to_string(),
                }))
                .agg_customer(customer_id);
                services
                    .store
                    .record_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                    .await?;

                Ok(ImmediatePlanChangeResult {
                    adjustment_invoice_id,
                    credit_note_ids,
                    first_invoice_id,
                    effective_date: change_date,
                })
            }
            .scope_boxed()
        })
        .await
    }

    /// Applies the change: the old plan settled first (unused fees credited on notes, its packs'
    /// period credit removed), so that credit never pays the new plan's charges, then what the
    /// facts owe invoiced, finalized as `issue` says (R-166). Returns the adjustment invoice.
    pub(crate) async fn apply_and_invoice_plan_change_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        prepared: &PreparedPlanChange,
        new_plan_version_id: PlanVersionId,
        change_date: NaiveDate,
        issue: crate::services::evaluate::change::AdjustmentIssue,
        codes: Option<(&[CouponId], crate::services::offers::codes::CodeUse<'_>)>,
    ) -> StoreResult<(Option<meteroid_domain::Invoice>, Vec<CreditNoteId>)> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let subscription = &prepared.subscription_details.subscription;
            let notes = self
                .execute_plan_change_tx(
                    conn,
                    actor,
                    prepared,
                    subscription.id,
                    subscription.tenant_id,
                    new_plan_version_id,
                    change_date,
                )
                .await?;
            let checkout_coupons = match codes {
                Some((coupon_ids, use_)) if !coupon_ids.is_empty() => {
                    crate::services::offers::running::redeem_on_plan_change_tx(
                        self,
                        conn,
                        actor,
                        subscription.tenant_id,
                        subscription.id,
                        coupon_ids,
                        &[],
                        use_,
                        change_date,
                    )
                    .await?;
                    applied_coupons_of(conn, subscription.id, coupon_ids).await?
                }
                _ => Vec::new(),
            };
            if prepared.starts_billing() {
                return Ok((None, notes));
            }
            let target_plan =
                diesel_models::plan_versions::PlanVersionRow::get_plan_ids_by_version_ids(
                    conn,
                    &[new_plan_version_id],
                )
                .await?
                .remove(&new_plan_version_id);
            let bills = self
                .plan_change_bills(conn, subscription, change_date)
                .await?;
            let invoice = self
                .issue_change_adjustment_tx(
                    conn,
                    actor,
                    subscription,
                    &prepared.subscription_details.customer,
                    change_date,
                    &bills,
                    issue,
                    crate::services::invoices::AdjustmentCoupons {
                        coupons: &checkout_coupons,
                        plan: target_plan,
                        add_ons: &[],
                    },
                )
                .await?;
            Ok((invoice, notes))
        })
        .await
    }

    /// What an immediate plan change on `on` bills, from the facts it wrote: the new fees' stubs
    /// and, on the period's first day after its invoice, the old fees' arrears (R-011, R-080).
    pub(crate) async fn plan_change_bills(
        &self,
        conn: &mut PgConn,
        subscription: &meteroid_domain::Subscription,
        on: NaiveDate,
    ) -> StoreResult<Vec<meteroid_domain::LineItem>> {
        let change = Change {
            previous_period_start:
                diesel_models::subscription_events::SubscriptionEventRow::cut_period_start(
                    conn,
                    subscription.id,
                    on,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?,
            ..Change::of_rows(
                &subscription.timezone_history,
                on,
                GiveBack::Unused,
                "plan change",
            )
        };
        Ok(change_documents(
            conn,
            subscription.tenant_id,
            subscription.id,
            &change,
            None,
            Some(self.usage_client.as_ref()),
        )
        .await?
        .bills)
    }

    /// Prepare phase: validates, loads data, calculates proration.
    /// Must be called within a transaction.
    pub(in crate::services) async fn prepare_plan_change_tx(
        &self,
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: &[ComponentParameterization],
        change_date: NaiveDate,
    ) -> StoreResult<PreparedPlanChange> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let lock = SubscriptionRow::lock_subscription_for_update(conn, subscription_id).await?;
            self.prepare_plan_change_locked_tx(
                conn,
                &lock,
                subscription_id,
                tenant_id,
                target,
                component_params,
                change_date,
            )
            .await
        })
        .await
    }

    /// [`Self::prepare_plan_change_tx`] under the lock the caller took.
    #[allow(clippy::too_many_arguments)]
    async fn prepare_plan_change_locked_tx(
        &self,
        conn: &mut PgConn,
        lock: &diesel_models::lock::CustomerLock,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: &[ComponentParameterization],
        change_date: NaiveDate,
    ) -> StoreResult<PreparedPlanChange> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            credit_inputs::bump_customer(conn, lock).await?;
            let prepared = self
                .prepare_plan_change_inner(
                    conn,
                    subscription_id,
                    tenant_id,
                    target.into(),
                    component_params,
                    change_date,
                    DraftTarget::Refused,
                )
                .await?;
            prepared.ensure_immediate_allowed()?;
            Ok(prepared)
        })
        .await
    }

    /// Read-only version of prepare (no row lock). For previews/GetCheckout.
    pub(in crate::services) async fn prepare_plan_change_readonly(
        &self,
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: impl Into<PlanTarget>,
        component_params: &[ComponentParameterization],
        change_date: NaiveDate,
    ) -> StoreResult<PreparedPlanChange> {
        let target: PlanTarget = target.into();
        self.prepare_plan_change_inner(
            conn,
            subscription_id,
            tenant_id,
            target,
            component_params,
            change_date,
            DraftTarget::Refused,
        )
        .await
    }

    /// [`Self::prepare_plan_change_readonly`] to a version that may still be a draft, for a
    /// simulation: what it prepares is never applied.
    pub(in crate::services) async fn prepare_plan_change_simulated(
        &self,
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: PlanVersionId,
        change_date: NaiveDate,
    ) -> StoreResult<PreparedPlanChange> {
        self.prepare_plan_change_inner(
            conn,
            subscription_id,
            tenant_id,
            target.into(),
            &[],
            change_date,
            DraftTarget::Simulated,
        )
        .await
    }

    async fn prepare_plan_change_inner(
        &self,
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        target: PlanTarget,
        component_params: &[ComponentParameterization],
        change_date: NaiveDate,
        drafts: DraftTarget,
    ) -> StoreResult<PreparedPlanChange> {
        let target_version = target.version;
        let requested_cycle = target.billing_cycle;
        let ctx = load_validated_plan_change_context(
            conn,
            &self.store,
            tenant_id,
            subscription_id,
            target,
            drafts,
        )
        .await?;

        // Ids the new components are inserted with, stamped on the lines billing them so a later
        // change in the period credits those lines.
        let new_component_ids: HashMap<PriceComponentId, SubscriptionPriceComponentId> = ctx
            .target_components
            .iter()
            .map(|target| (target.id, SubscriptionPriceComponentId::new()))
            .collect();

        let mut preview = build_plan_change_preview(
            &ctx.subscription_details.price_components,
            &ctx.target_components,
            &ctx.units,
            component_params,
            &ctx.prices,
            change_date,
            &new_component_ids,
        )?;

        resolve_preview_slot_counts(
            conn,
            tenant_id,
            subscription_id,
            component_params,
            &mut preview,
        )
        .await?;

        // A component the target bills exactly as before is carried over: nothing is credited
        // or charged for it, and its new row continues the lineage of the lines that billed it.
        let carried: HashMap<PriceComponentId, SubscriptionPriceComponentId> = preview
            .matched
            .iter()
            .filter(|m| m.current_period == m.new_period && same_fee(&m.current_fee, &m.new_fee))
            .filter_map(|m| {
                let key = m.current_net_key.as_deref()?;
                let root = ctx
                    .subscription_details
                    .price_components
                    .iter()
                    .find(|c| c.lineage().to_string() == key)?
                    .lineage();
                Some((m.price_component_id?, root))
            })
            .collect();

        let precision = meteroid_domain::constants::Currencies::resolve_currency_precision(
            &ctx.subscription_details.subscription.currency,
        )
        .unwrap_or(2);

        let same_plan = on_its_own_plan(conn, &ctx.subscription_details, target_version).await?;
        let direction = detect_plan_change_direction(
            &preview.matched,
            &preview.added,
            &preview.removed,
            precision,
            same_plan,
        );

        let period_start = ctx.subscription_details.subscription.current_period_start;
        let period_end = ctx
            .subscription_details
            .subscription
            .current_period_end
            .ok_or_else(|| {
                Report::new(StoreError::InvalidArgument(
                    "Subscription has no current_period_end".to_string(),
                ))
            })?;

        if change_date < period_start || change_date > period_end {
            return Err(Report::new(StoreError::InvalidArgument(format!(
                "Change date {} is outside current period [{}, {}]",
                change_date, period_start, period_end
            ))));
        }

        let ending_add_ons: Vec<SubscriptionAddOn> = ctx
            .subscription_details
            .add_ons
            .iter()
            .filter(|a| !ctx.compatible_add_on_ids.contains(&a.add_on_id))
            .cloned()
            .collect();
        let component_mappings = build_component_mappings(
            &ctx.subscription_details.price_components,
            &ctx.target_components,
            &ctx.units,
            component_params,
            &ctx.prices,
        )?;
        let free_trial = ctx.subscription_details.subscription.status
            == SubscriptionStatusEnum::TrialActive
            && super::trial_is_free_tx(conn, &ctx.subscription_details.subscription).await?;
        let leaves_free_plan = leaves_a_free_plan(
            conn,
            &ctx.subscription_details,
            &component_mappings,
            change_date,
        )
        .await?;

        let outgoing = OwnGrid::read(
            conn,
            &ctx.subscription_details.subscription,
            (period_start, period_end),
            change_date,
        )
        .await?;
        let period = (period_start, period_end, outgoing.billed(change_date).2);
        let cadence = ComponentMapping::derive_billing_period(&component_mappings)
            .unwrap_or(ctx.subscription_details.subscription.period);
        let cycle_subject = CycleSubject {
            details: &ctx.subscription_details,
            period: (period_start, period_end),
            on: change_date,
            cadence,
            starts_billing: free_trial || leaves_free_plan,
        };
        let cycle = cycle_reset::decide(conn, &cycle_subject, requested_cycle).await?;
        let default_cycle = match requested_cycle {
            Some(_) => {
                cycle_reset::decide(conn, &cycle_subject, None)
                    .await?
                    .billing_cycle
            }
            None => cycle.billing_cycle,
        };
        Ok(PreparedPlanChange {
            cycle,
            default_cycle,
            cadence,
            leaving: ctx.leaving,
            free_trial,
            leaves_free_plan,
            subscription_details: ctx.subscription_details,
            component_mappings,
            new_component_ids,
            carried,
            settle_outgoing: true,
            preview,
            period,
            change_date,
            direction,
            precision,
            target_minimum: ctx.target_minimum,
            compatible_add_on_ids: ctx.compatible_add_on_ids,
            ending_add_ons,
            target_option: ctx.target_option,
            requested_at: None,
        })
    }

    /// Execute phase: settles what the old plan billed for the rest of the period (credit notes,
    /// pack credit removed), then applies the plan change (component rotation, MRR recalc, event).
    /// Returns the credit notes issued.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_plan_change_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        prepared: &PreparedPlanChange,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        new_plan_version_id: PlanVersionId,
        change_date: NaiveDate,
    ) -> StoreResult<Vec<CreditNoteId>> {
        self.execute_plan_change_reporting_tx(
            conn,
            actor,
            prepared,
            subscription_id,
            tenant_id,
            new_plan_version_id,
            change_date,
        )
        .await
        .map(|(notes, _)| notes)
    }

    /// [`Self::execute_plan_change_tx`], with what it did to the subscription's timeline.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_plan_change_reporting_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        prepared: &PreparedPlanChange,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
        new_plan_version_id: PlanVersionId,
        change_date: NaiveDate,
    ) -> StoreResult<(Vec<CreditNoteId>, Vec<RewriteEntry>)> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
        // Fixed before any row is written: what the change prices is in that currency.
        if let Some(currency) = &prepared.leaving {
            crate::services::subscriptions::provisional::fix_locked_tx(
                conn,
                &*self.store.hooks.credit,
                subscription_id,
                currency,
                crate::services::subscriptions::provisional::Ahead::Rewritten,
            )
            .await?;
        }
        // Billing starting on the change settles nothing: no money changed hands before it.
        let settles_outgoing = !prepared.starts_billing() && prepared.settle_outgoing;

        let (lifted, mut timeline) = clear_ahead_of_immediate_change_tx(
            conn,
            prepared,
            tenant_id,
            subscription_id,
            change_date,
        )
        .await?;

        let component_mappings = &prepared.component_mappings;
        let old_plan_version_id = prepared.subscription_details.subscription.plan_version_id;

        let new_period =
            ComponentMapping::derive_billing_period(component_mappings).map(|p| p.into());

        self.store
            .hooks
            .signals
            .subscription_plan_changed(
                conn,
                tenant_id,
                prepared.subscription_details.subscription.customer_id,
                subscription_id,
                common_clock::now().naive_utc(),
            )
            .await?;

        let mut components_to_close = Vec::new();
        let mut components_to_insert: Vec<SubscriptionComponentRowNew> = Vec::new();

        for mapping in component_mappings {
            match mapping {
                ComponentMapping::Matched {
                    current_component_id,
                    target_component_id,
                    product_id,
                    price_id,
                    name,
                    fee,
                    period,
                    priced,
                    ..
                } => {
                    components_to_close.push(*current_component_id);
                    let mut row_new: SubscriptionComponentRowNew = SubscriptionComponentNew {
                        subscription_id,
                        internal: SubscriptionComponentNewInternal {
                            price_component_id: Some(*target_component_id),
                            product_id: Some(*product_id),
                            name: name.clone(),
                            period: *period,
                            fee: fee.clone(),
                            is_override: *priced,
                            price_id: (!priced).then_some(*price_id),
                            effective_from: change_date,
                        },
                    }
                    .try_into()
                    .map_err(|_| {
                        StoreError::InvalidArgument(
                            "Failed to convert matched component for plan change".to_string(),
                        )
                    })?;
                    if let Some(id) = prepared.new_component_ids.get(target_component_id) {
                        row_new.id = *id;
                    }
                    row_new.lineage_id = prepared.carried.get(target_component_id).copied();
                    components_to_insert.push(row_new);
                }
                ComponentMapping::Added {
                    target_component_id,
                    product_id,
                    price_id,
                    name,
                    fee,
                    period,
                    ..
                } => {
                    let mut row_new: SubscriptionComponentRowNew = SubscriptionComponentNew {
                        subscription_id,
                        internal: SubscriptionComponentNewInternal {
                            price_component_id: Some(*target_component_id),
                            product_id: *product_id,
                            name: name.clone(),
                            period: *period,
                            fee: fee.clone(),
                            is_override: false,
                            price_id: *price_id,
                            effective_from: change_date,
                        },
                    }
                    .try_into()
                    .map_err(|_| {
                        StoreError::InvalidArgument(
                            "Failed to convert new component for plan change".to_string(),
                        )
                    })?;
                    if let Some(id) = prepared.new_component_ids.get(target_component_id) {
                        row_new.id = *id;
                    }
                    components_to_insert.push(row_new);
                }
                ComponentMapping::Removed {
                    current_component_id,
                } => {
                    components_to_close.push(*current_component_id);
                }
            }
        }

        crate::services::facts::close_components_tx(conn, &components_to_close, change_date)
            .await?;

        if !components_to_insert.is_empty() {
            let refs: Vec<&SubscriptionComponentRowNew> = components_to_insert.iter().collect();
            SubscriptionComponentRow::insert_subscription_component_batch(conn, refs)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        }

        // Refresh the subscription minimum snapshot from the new plan version.
        // Operator-set / quote-sourced overrides (`is_override = true`) are preserved —
        // those represent negotiated contracts that survive plan changes. Only plain
        // plan-snapshots (`is_override = false`) get re-snapped.
        refresh_subscription_minimum_on_plan_change(
            conn,
            subscription_id,
            new_plan_version_id,
            change_date,
        )
        .await?;

        // A target seat fee counting a quantity the subscription holds carries its seats.
        let held = held_seat_quantities(&prepared.subscription_details);
        let timezone_history = &prepared.subscription_details.subscription.timezone_history;
        let written_at = common_clock::now().naive_utc();
        let seeds: Vec<_> = component_mappings
            .iter()
            .filter_map(|mapping| match mapping {
                ComponentMapping::Added { fee, seats, .. } => {
                    plan_change_seat_seed(timezone_history, fee, *seats, false, &held, change_date)
                }
                // A count the change sets is written as the scheduled change writes it.
                ComponentMapping::Matched { fee, seats, .. } => {
                    plan_change_seat_seed(timezone_history, fee, *seats, true, &held, change_date)
                }
                ComponentMapping::Removed { .. } => None,
            })
            // Over a seed of the same instant (the subscription's own, on a change the day it
            // starts) it is the latest, for the held count as for billing.
            .map(|mut tx| {
                tx.transaction_at = written_at.max(tx.effective_at);
                (subscription_id, tx)
            })
            .collect();
        let rows =
            crate::repositories::subscriptions::slots::ledger_rows(conn, tenant_id, &seeds).await?;
        SlotTransactionRow::insert_batch(conn, rows.iter().collect())
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        let ended_addons = SubscriptionAddOnRow::close_incompatible(
            conn,
            &subscription_id,
            &prepared.compatible_add_on_ids,
            change_date,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        super::utils::rescope_coupons_to_plan_tx(
            conn,
            timezone_history,
            tenant_id,
            subscription_id,
            new_plan_version_id,
            change_date,
        )
        .await?;

        if !ended_addons.is_empty() {
            log::info!(
                "Ended {} incompatible add-on(s) during plan change for subscription {}: {:?}",
                ended_addons.len(),
                subscription_id,
                ended_addons.iter().map(|a| a.add_on_id).collect::<Vec<_>>(),
            );
        }

        let renews_on = crate::services::facts::record_plan_change_tx(
            conn,
            tenant_id,
            subscription_id,
            change_date,
            new_plan_version_id,
            new_period
                .clone()
                .unwrap_or_else(|| prepared.subscription_details.subscription.period.into()),
            prepared.starts_billing(),
            prepared.cycle_reset_on(change_date),
        )
        .await?;
        crate::repositories::credit_overage::ensure_subscription_overage_priced_tx(
            conn,
            tenant_id,
            Some(new_plan_version_id),
            components_to_insert
                .iter()
                .map(|row| (row.subscription_id, row.price_id)),
        )
        .await?;
        crate::repositories::subscriptions::usage_attribution::settle_late_change(
            conn,
            tenant_id,
            subscription_id,
            change_date,
            "The plan change",
        )
        .await?;

        // The old plan's give-backs read the facts just written.
        let credit_note_ids = if settles_outgoing {
            self.settle_outgoing_components_tx(conn, actor, prepared, change_date)
                .await?
        } else {
            Vec::new()
        };

        let mut details = if settles_outgoing {
                // Marks the change whose ended lines are settled, now or once their invoice is issued.
                serde_json::json!({
                    "new_plan_version_id": new_plan_version_id.to_string(),
                    "old_plan_version_id": old_plan_version_id.to_string(),
                    "mode": "immediate",
                    "outgoing": "settled",
                    "notes": credit_note_ids.iter().map(|id| id.as_uuid().to_string()).collect::<Vec<_>>(),
                    "seats": prepared.outgoing_seats(),
                })
            } else {
                serde_json::json!({
                    "new_plan_version_id": new_plan_version_id.to_string(),
                    "old_plan_version_id": old_plan_version_id.to_string(),
                    "mode": "immediate",
                })
        };
        let reset = prepared.cycle_reset_on(change_date);
        if let (Some(reset), Some(object)) = (reset, details.as_object_mut()) {
            // The grid it opened, for the readers of switches, and the period it cut short, for
            // its settlement once that period's draft is issued.
            object.insert(
                "cadence_origin".to_owned(),
                serde_json::json!(reset.first_period_start.to_string()),
            );
            object.insert(
                "cycle_reset".to_owned(),
                serde_json::json!({
                    "billing_cycle": billing_cycle_label(prepared.cycle.billing_cycle),
                    "cut_period_start": reset.cut_period_start.map(|day| day.to_string()),
                }),
            );
        }
        let sub_event = diesel_models::subscription_events::SubscriptionEventRow {
            id: uuid::Uuid::now_v7(),
            subscription_id,
            event_type: diesel_models::enums::SubscriptionEventType::Switch,
            details: Some(details),
            created_at: common_clock::now().naive_utc(),
            mrr_delta: None,
            bi_mrr_movement_log_id: None,
            applies_to: change_date,
        };
        sub_event
            .insert(conn)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        if prepared.starts_billing() {
            // Billing starts fresh on change_date: the period, billing start and anchor from it,
            // and a trial it ends becomes Active. A cycle aligned later starts with a stub to it.
            let first_period_start = reset.map_or(change_date, |reset| reset.first_period_start);
            let new_anchor = first_period_start.day();
            let billing_period: meteroid_domain::enums::BillingPeriodEnum = renews_on.into();
            let mut period_range =
                calculate_advance_period_range(change_date, new_anchor, true, &billing_period);
            if first_period_start > change_date {
                period_range.end = first_period_start;
            }

            let patch = SubscriptionCycleRowPatch {
                id: subscription_id,
                tenant_id,
                status: prepared
                    .is_trial()
                    .then(|| SubscriptionStatusEnum::Active.into()),
                current_period_start: Some(change_date),
                current_period_end: Some(Some(period_range.end)),
                pending_checkout: None,
                billing_start_date: Some(change_date),
                billing_day_anchor: Some(new_anchor as i16),
                terminated_at: None,
            };
            patch.patch(conn).await?;
            // Out of a trial the facts' billing start stays the subscription's: the free fees'
            // periods up to the change are settled for good, never billed as its arrears.
            if !prepared.is_trial() {
                let watermarks = SubscriptionRow::reconcile_from(conn, subscription_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                let (from, arrears_from) =
                    crate::services::evaluate::load::settled_before(watermarks, change_date);
                SubscriptionRow::set_reconcile_from(conn, subscription_id, from, arrears_from)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
            }

            log::info!(
                "Billing started via plan change for subscription {} (trial: {}): period [{}, {}]",
                subscription_id,
                prepared.is_trial(),
                change_date,
                period_range.end,
            );
        } else if prepared.is_trial() {
            // Paid trial: keep billing period (already being billed), just transition status.
            let patch = SubscriptionCycleRowPatch {
                id: subscription_id,
                tenant_id,
                status: Some(SubscriptionStatusEnum::Active.into()),
                current_period_start: None,
                current_period_end: None,
                pending_checkout: None,
                billing_start_date: None,
                billing_day_anchor: None,
                terminated_at: None,
            };
            patch.patch(conn).await?;

            log::info!(
                "Paid trial ended via plan change for subscription {}",
                subscription_id,
            );
        }

        timeline.extend(timeline_rewrite::replay_tx(self, conn, actor, lifted).await?);

        // The plan, its cadence and the period it cuts, the MRR and the outbox: the writer's,
        // from the facts just written, read at the change's instant.
        self.derive_state_tx(
            conn,
            actor,
            tenant_id,
            subscription_id,
            prepared
                .subscription_details
                .subscription
                .timezone_history
                .start_of(change_date),
        )
        .await?;
        // A version without options leaves none of the old version's.
        let option = prepared.target_option.as_ref().map(|option| option.id);
        if option.is_some()
            || prepared.subscription_details.subscription.plan_version_id != new_plan_version_id
        {
            record_plan_option(conn, subscription_id, option).await?;
        }

        log::info!(
            "Applied immediate plan change for subscription {}: plan_version={}, direction={:?}",
            subscription_id,
            new_plan_version_id,
            prepared.direction,
        );

        crate::services::volume_agreements::recheck_memberships_tx(
            conn,
            &prepared.subscription_details.subscription.timezone_history,
            tenant_id,
            subscription_id,
        )
        .await?;
        Ok((credit_note_ids, timeline))
        })
        .await
    }
}

/// Intermediate struct holding validated and computed data from the prepare phase.
pub struct PreparedPlanChange {
    /// What the change does to the billing cycle.
    cycle: CycleDecision,
    /// The billing cycle the tenant's default gives this change, shown beside the one it asks.
    default_cycle: BillingCycle,
    /// The billing period the change moves to.
    cadence: meteroid_domain::enums::BillingPeriodEnum,
    pub subscription_details: meteroid_domain::SubscriptionDetails,
    component_mappings: Vec<ComponentMapping>,
    new_component_ids: HashMap<PriceComponentId, SubscriptionPriceComponentId>,
    /// Target components carried over unchanged, with the lineage root they continue.
    pub(crate) carried: HashMap<PriceComponentId, SubscriptionPriceComponentId>,
    /// False when an earlier release already netted the old plan's credits on the adjustment.
    settle_outgoing: bool,
    preview: PlanChangePreview,
    /// The period the change lands in and the share of it left from its day.
    period: (NaiveDate, NaiveDate, DayFraction),
    change_date: NaiveDate,
    direction: ChangeDirection,
    precision: u8,
    target_minimum: Option<meteroid_domain::plan_minimums::PlanMinimum>,
    /// In a trial that bills nothing, as activation decides it (`trial_is_free_tx`).
    free_trial: bool,
    /// Active on a plan billing nothing and never billed, moved inside its period to one that
    /// bills.
    leaves_free_plan: bool,
    compatible_add_on_ids: Vec<AddOnId>,
    /// The subscription's add-ons the target plan version does not offer: they end at the change.
    pub(crate) ending_add_ons: Vec<SubscriptionAddOn>,
    /// The option of the target version moved to.
    pub(crate) target_option: Option<PlanOption>,
    /// When it was asked, when not now: asked by its day, its notes keep the change's date.
    pub(crate) requested_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The currency a provisional subscription is fixed in by the change (ADR-0028).
    pub(crate) leaving: Option<String>,
}

impl PreparedPlanChange {
    /// The change without the old plan's settlement: what a preview writes, its documents
    /// computed apart.
    pub(crate) fn without_settlement(mut self) -> Self {
        self.settle_outgoing = false;
        self
    }

    /// What the change maps each component to, as its rows are written from.
    pub(crate) fn component_mappings(&self) -> &[ComponentMapping] {
        &self.component_mappings
    }

    /// The seats of each unit the old plan had when the change read them: a deferred settlement
    /// cannot read them back once the new plan's seats are recorded under the same unit.
    pub(crate) fn outgoing_seats(&self) -> BTreeMap<String, u32> {
        self.preview
            .matched
            .iter()
            .map(|m| &m.current_fee)
            .chain(self.preview.removed.iter().map(|r| &r.current_fee))
            .filter_map(|fee| match fee {
                SubscriptionFee::Slot {
                    unit,
                    initial_slots,
                    ..
                } => Some((unit.clone(), *initial_slots)),
                _ => None,
            })
            .collect()
    }

    /// A change paid on an adjustment invoice an earlier release issued: that invoice netted the
    /// old plan's credits as negative lines and billed no pack, so nothing more is settled; the
    /// change inserts the components it billed.
    pub(crate) fn adopt_legacy_adjustment(&mut self, invoice: &meteroid_domain::Invoice) {
        self.settle_outgoing = false;
        // That invoice billed the new plan prorated on the period: its grid stays.
        self.leaves_free_plan = false;
        self.cycle = CycleDecision::KEPT;
        for line in &invoice.line_items {
            if let (Some(target), Some(id)) = (line.price_component_id, line.sub_component_id)
                && let Some(slot) = self.new_component_ids.get_mut(&target)
            {
                *slot = id;
            }
        }
    }

    /// The billing cycle reset the change makes when laid on `on`, none when it keeps the grid.
    pub(in crate::services) fn cycle_reset_on(&self, on: NaiveDate) -> Option<CycleReset> {
        self.cycle.reset.filter(|_| on == self.change_date)
    }

    /// The change as its documents read it on `on`: a cycle it restarts reads the period it cuts
    /// short from the dates its lines billed.
    pub(in crate::services) fn billing_change(&self, on: NaiveDate) -> Change {
        Change {
            previous_period_start: self
                .cycle_reset_on(on)
                .and_then(|reset| reset.cut_period_start),
            ..Change::of_rows(
                &self.subscription_details.subscription.timezone_history,
                on,
                GiveBack::Unused,
                "plan change",
            )
        }
    }

    /// The day the change was prepared for.
    pub fn change_date(&self) -> NaiveDate {
        self.change_date
    }

    /// The summary of what the change bills (`charged`, the packs it buys among it) and takes
    /// back: `credited` of its fees, as the facts reconcile them, and the old packs' fees.
    pub(crate) fn proration_summary(
        &self,
        charged: i64,
        credited: i64,
        incoming: Vec<meteroid_domain::subscription_changes::PackChange>,
        outgoing: &crate::services::subscriptions::plan_change_credit::OutgoingEstimate,
        due_now: Option<DueNow>,
    ) -> ProrationSummary {
        // The credits as the notes would issue them: the fees' unused time and the packs', net.
        let pack_credits: i64 = outgoing.packs.iter().map(|pack| pack.fee_credit).sum();
        let credits_total_cents = -(credited + pack_credits);
        let (period_start, period_end, factor) = self.period;
        // The opening invoice bills the new plan's first period whole: no day is prorated.
        let opening = self.starts_billing();
        let (proration_factor, days_remaining, days_in_period) = if opening {
            (1.0, 0, 0)
        } else {
            (
                factor.as_f64(),
                (period_end - self.change_date).num_days().max(0) as u32,
                (period_end - period_start).num_days().max(0) as u32,
            )
        };
        let mut pack_changes = incoming;
        pack_changes.extend(outgoing.packs.iter().flat_map(|pack| pack.changes()));
        ProrationSummary {
            document: if opening {
                meteroid_domain::subscription_changes::ChangeDocument::OpeningInvoice
            } else {
                meteroid_domain::subscription_changes::ChangeDocument::Adjustment
            },
            credits_total_cents,
            charges_total_cents: charged,
            net_amount_cents: charged + credits_total_cents,
            // Credits are issued on credit notes, never netted into a charge.
            net_credit_cents: credits_total_cents,
            // Plan changes don't introduce new arrears components, so no deferred amount.
            arrears_charge_cents: 0,
            proration_factor,
            days_remaining,
            days_in_period,
            pack_changes,
            due_now,
            charged_period: if opening { None } else { self.charged_period() },
        }
    }

    /// The days the change's charge pays for: up to the period's end when the billing day stays,
    /// up to the new cycle's first billing day, or a full period when the cycle starts that day.
    fn charged_period(&self) -> Option<ChargedPeriod> {
        let from = self.change_date;
        let (_, period_end, _) = self.period;
        let prorated = |until| ChargedPeriod {
            from,
            until,
            share: PeriodShare::Prorated,
        };
        let Some(reset) = self.cycle.reset else {
            return Some(prorated(period_end));
        };
        if reset.first_period_start > from {
            return Some(prorated(reset.first_period_start));
        }
        let grid =
            billing_core::timeline::Grid::from_start(from, from.day(), self.cadence.as_months())?;
        let (_, until) = grid.period_containing(from)?;
        Some(ChargedPeriod {
            from,
            until,
            share: PeriodShare::Whole,
        })
    }

    /// `base` (the subscription now, or as it was at a past cycle) moved to the target version, in
    /// memory, for a preview to price. Each component keeps its row (id, effective dates, lineage)
    /// and takes the target fee of its product: the biller's history then never counts a row twice,
    /// and a component that started later is not backdated. Components the target drops are left
    /// out; a product the change does not know (only in `base`'s history) keeps its fee; the
    /// target's new components start on `added_from`. The minimum and the cadence are the target's.
    pub fn hypothetical_details(
        &self,
        target_version_id: PlanVersionId,
        base: &meteroid_domain::SubscriptionDetails,
        added_from: NaiveDate,
    ) -> meteroid_domain::SubscriptionDetails {
        let mut details = base.clone();
        let subscription_id = details.subscription.id;
        let current = &self.subscription_details.price_components;

        let mut by_component = HashMap::new();
        let mut by_product = HashMap::new();
        let mut removed_components = std::collections::HashSet::new();
        let mut removed_products = std::collections::HashSet::new();
        let mut added = Vec::new();
        for mapping in &self.component_mappings {
            match mapping {
                ComponentMapping::Matched {
                    current_component_id,
                    product_id,
                    ..
                } => {
                    by_component.insert(*current_component_id, mapping);
                    by_product.insert(*product_id, mapping);
                }
                ComponentMapping::Removed {
                    current_component_id,
                } => {
                    removed_components.insert(*current_component_id);
                    if let Some(product_id) = current
                        .iter()
                        .find(|c| c.id == *current_component_id)
                        .and_then(|c| c.product_id)
                    {
                        removed_products.insert(product_id);
                    }
                }
                ComponentMapping::Added {
                    target_component_id,
                    product_id,
                    price_id,
                    name,
                    fee,
                    period,
                    ..
                } => added.push(SubscriptionComponent {
                    id: common_domain::ids::SubscriptionPriceComponentId::new(),
                    price_component_id: Some(*target_component_id),
                    product_id: *product_id,
                    subscription_id,
                    name: name.clone(),
                    period: *period,
                    fee: fee.clone(),
                    price_id: *price_id,
                    effective_from: added_from,
                    effective_to: None,
                    lineage_id: None,
                    added_by_amendment: false,
                }),
            }
        }

        details.price_components = base
            .price_components
            .iter()
            .filter_map(|c| {
                let target = by_component
                    .get(&c.id)
                    .or_else(|| c.product_id.and_then(|p| by_product.get(&p)));
                match target {
                    Some(ComponentMapping::Matched {
                        target_component_id,
                        product_id,
                        price_id,
                        name,
                        fee,
                        period,
                        ..
                    }) => Some(SubscriptionComponent {
                        price_component_id: Some(*target_component_id),
                        product_id: Some(*product_id),
                        price_id: Some(*price_id),
                        name: name.clone(),
                        fee: fee.clone(),
                        period: *period,
                        ..c.clone()
                    }),
                    _ if removed_components.contains(&c.id)
                        || c.product_id.is_some_and(|p| removed_products.contains(&p)) =>
                    {
                        None
                    }
                    _ => Some(c.clone()),
                }
            })
            .chain(added)
            .collect();
        if !details.minimum.as_ref().is_some_and(|m| m.is_override) {
            details.minimum = self.target_minimum.as_ref().map(|m| {
                meteroid_domain::subscription_minimums::SubscriptionMinimum {
                    subscription_id,
                    amount_subunit: m.amount_subunit,
                    scope: m.scope.clone(),
                    is_override: false,
                }
            });
        }
        if let Some(period) = ComponentMapping::derive_billing_period(&self.component_mappings) {
            details.subscription.period = period;
        }
        details.subscription.plan_version_id = target_version_id;
        details
    }

    /// The target's new slot components: the change seeds their ledger with `initial_slots`.
    pub fn added_slot_units(&self) -> Vec<String> {
        self.component_mappings
            .iter()
            .filter_map(|m| match m {
                ComponentMapping::Added {
                    fee: SubscriptionFee::Slot { unit, .. },
                    ..
                } => Some(unit.clone()),
                _ => None,
            })
            .collect()
    }

    /// A minimum commitment, held or targeted, keeps the change to the period's end.
    pub(crate) fn ensure_immediate_allowed(&self) -> StoreResult<()> {
        if self.subscription_details.minimum.is_some() || self.target_minimum.is_some() {
            return Err(Report::new(StoreError::FailedPrecondition(
                MINIMUM_COMMITMENT_AT_PERIOD_END.to_owned(),
            )));
        }
        Ok(())
    }

    /// Nothing billed before the change, billing starts on it: a free trial it ends, or a plan
    /// billing nothing it leaves inside the period. The new plan's first period runs from its day,
    /// billed whole on the opening invoice; nothing is prorated or given back.
    /// The billing cycle the change applies, as decided from its request or the tenant's default.
    pub(crate) fn billing_cycle(&self) -> BillingCycle {
        self.cycle.billing_cycle
    }

    pub fn starts_billing(&self) -> bool {
        self.free_trial || self.leaves_free_plan
    }

    /// Follows the checkout that sold it, `quoted` whether its payment was quoted as billing
    /// starting on the change: a plan billing nothing is left so only then. False when that quote
    /// no longer applies (invoiced since, or its plan bills now).
    pub(crate) fn follow_quote(&mut self, quoted: bool) -> bool {
        if !quoted && self.leaves_free_plan {
            self.leaves_free_plan = false;
            // Decided for billing starting on the change: within its period it keeps the grid.
            if !self.free_trial {
                self.cycle = CycleDecision::KEPT;
            }
        }
        !quoted || self.starts_billing()
    }

    /// [`Self::starts_billing`] for its rows laid on `on`: a plan billing nothing left on another
    /// day than the one prepared (a forecast at the period's end) keeps its grid.
    pub(crate) fn starts_billing_on(&self, on: NaiveDate) -> bool {
        self.free_trial || (self.leaves_free_plan && on == self.change_date)
    }

    pub fn is_trial(&self) -> bool {
        self.subscription_details.subscription.status == SubscriptionStatusEnum::TrialActive
    }
}

/// How a switch's event names the billing cycle it applied, as the API spells it.
fn billing_cycle_label(cycle: BillingCycle) -> String {
    match cycle {
        BillingCycle::Unchanged => "unchanged".to_owned(),
        BillingCycle::PlanChangeDate => "plan_change_date".to_owned(),
        BillingCycle::StartOfMonth => "start_of_month".to_owned(),
        BillingCycle::Date(_) => "date".to_owned(),
    }
}

/// What an immediate plan change is written over, its apply and its preview alike: the timeline
/// from its day lifted (R-162) without the rollouts it supersedes nor, in a trial, the switch for
/// the trial's end, and the changes written for a later date (they hold the rows it closes).
pub(crate) async fn clear_ahead_of_immediate_change_tx(
    conn: &mut PgConn,
    prepared: &PreparedPlanChange,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    change_date: NaiveDate,
) -> StoreResult<(timeline_rewrite::Lifted, Vec<RewriteEntry>)> {
    let timezone_history = &prepared.subscription_details.subscription.timezone_history;
    let mut lifted = timeline_rewrite::lift_tx(
        conn,
        timezone_history,
        tenant_id,
        subscription_id,
        change_date,
    )
    .await?;
    let mut timeline = lifted.drop_rollouts(conn).await?;
    if prepared.is_trial() {
        timeline.extend(
            lifted
                .drop_switches_until(
                    conn,
                    prepared.period.1,
                    "the trial ended with the plan change",
                )
                .await?,
        );
    }
    crate::services::subscriptions::phases::withdraw_one_offs_tx(
        conn,
        timezone_history,
        tenant_id,
        subscription_id,
        crate::services::facts::pending::CHANGES,
        "Replaced by immediate plan change",
    )
    .await?;
    Ok((lifted, timeline))
}

/// Whether a change on `on` to `mappings` moves the active, never billed subscription of `details`
/// from a plan billing nothing to one that bills inside its period, as Stripe resets the cycle
/// leaving a zero amount. A billed one keeps its grid: a new anchor reshapes billed periods.
async fn leaves_a_free_plan(
    conn: &mut PgConn,
    details: &meteroid_domain::SubscriptionDetails,
    mappings: &[ComponentMapping],
    on: NaiveDate,
) -> StoreResult<bool> {
    let sub = &details.subscription;
    let target_bills = mappings.iter().any(|mapping| match mapping {
        ComponentMapping::Matched { fee, .. } | ComponentMapping::Added { fee, .. } => {
            fee.bills_on_its_cycle()
        }
        ComponentMapping::Removed { .. } => false,
    });
    if sub.status != SubscriptionStatusEnum::Active
        || sub.current_period_end.is_none_or(|end| on >= end)
        || !details.cycle_bills_nothing()
        || !target_bills
    {
        return Ok(false);
    }
    let invoiced =
        diesel_models::invoices::InvoiceRow::subscription_billed(conn, sub.tenant_id, sub.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    Ok(!invoiced)
}

/// A plan change taking effect once the subscription is cancelled changes nothing (R-092).
async fn refuse_after_a_cancellation(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    effective_date: NaiveDate,
) -> StoreResult<()> {
    let cancels_on = SubscriptionEndingRow::list_of(conn, tenant_id, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .filter(|ending| {
            ending.tenant_id == tenant_id
                && ending.kind == diesel_models::subscription_facts::ENDING_CANCEL
        })
        .map(|ending| timezone_history.day_of(ending.at.and_utc()))
        .min();
    match cancels_on.filter(|on| *on <= effective_date) {
        Some(cancels_on) => Err(Report::new(StoreError::InvalidArgument(format!(
            "The subscription is cancelled on {cancels_on}, before this plan change would take \
             effect on {effective_date}",
        )))),
        None => Ok(()),
    }
}

/// A plan change paid by a checkout still awaiting its payment applies when that payment settles:
/// another change meanwhile would be overtaken, or overtake it on stale prices. Refused: the
/// pending checkout is cancelled first (its payment, if it still settles, becomes credit).
/// The mappings a phase's switch to `target` writes from the fees in force on its day, as a
/// scheduled plan change maps them, and the option it moves to (R-150).
pub(crate) async fn switch_mappings_tx(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    target: PlanTarget,
    from: SwitchFrom,
    component_params: &[ComponentParameterization],
) -> StoreResult<(
    Vec<ComponentMapping>,
    Option<common_domain::ids::PlanOptionId>,
)> {
    let ctx = load_plan_change_context(
        conn,
        store,
        tenant_id,
        subscription_id,
        target,
        Some(from),
        DraftTarget::Refused,
    )
    .await?;
    let mappings = build_component_mappings(
        &ctx.subscription_details.price_components,
        &ctx.target_components,
        &ctx.units,
        component_params,
        &ctx.prices,
    )?;
    Ok((mappings, ctx.target_option.map(|option| option.id)))
}

pub(crate) async fn refuse_while_a_paid_change_is_pending(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    except: Option<common_domain::ids::CheckoutSessionId>,
) -> StoreResult<()> {
    if let Some(pending) =
        diesel_models::checkout_sessions::CheckoutSessionRow::plan_change_awaiting_payment(
            conn,
            tenant_id,
            subscription_id,
            except,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    {
        return Err(meteroid_domain::errors::StateRefusal::SubscriptionChangePending.report(
            StoreError::FailedPrecondition(format!(
                "A plan change for this subscription is awaiting its payment (checkout session {pending}). Wait for the payment to complete or fail, or cancel that checkout session, before changing the subscription again."
            )),
        ));
    }
    Ok(())
}

fn validate_subscription_for_plan_change(status: &SubscriptionStatusEnum) -> StoreResult<()> {
    match status {
        SubscriptionStatusEnum::Active | SubscriptionStatusEnum::TrialActive => Ok(()),
        _ => Err(Report::new(StoreError::InvalidArgument(format!(
            "Cannot schedule plan change for subscription in {:?} status",
            status
        )))),
    }
}

/// A legacy charge has one amount, in its version's currency: it never bills a subscription in
/// another, where €49 would be billed as $49.
fn refuse_legacy_in_another_currency(
    components: &[TargetComponent],
    version_currency: &str,
    sub_currency: &str,
) -> StoreResult<()> {
    if version_currency.eq_ignore_ascii_case(sub_currency) {
        return Ok(());
    }
    match components
        .iter()
        .find(|c| matches!(c.pricing, TargetPricing::Legacy(_)))
    {
        Some(legacy) => Err(Report::new(StoreError::InvalidArgument(format!(
            "{} is priced in {version_currency} only (a pre-currency price), the subscription is billed in {sub_currency}: price it in {sub_currency} first",
            legacy.name
        )))),
        None => Ok(()),
    }
}

/// Load target components with prices. For v1 components (no v2 prices, Row has legacy_fee),
/// extract legacy pricing data (no fake IDs). Returns components with TargetPricing.
async fn load_target_components_with_prices(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    currency: String,
    subscription_currency: &str,
    option: Option<&PlanOption>,
) -> StoreResult<Vec<TargetComponent>> {
    let component_rows =
        PriceComponentRow::list_by_plan_version_id(conn, tenant_id, plan_version_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

    let component_ids: Vec<PriceComponentId> = component_rows.iter().map(|c| c.id).collect();

    // Load v2 prices via plan_component_price join table
    let mut prices_by_component: HashMap<PriceComponentId, Vec<Price>> = HashMap::new();
    let mut priced_elsewhere: std::collections::HashSet<PriceComponentId> =
        std::collections::HashSet::new();
    if !component_ids.is_empty() {
        let pcp_rows = PlanComponentPriceRow::list_by_component_ids(conn, &component_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        if !pcp_rows.is_empty() {
            let price_ids: Vec<_> = pcp_rows.iter().map(|pcp| pcp.price_id).collect();
            let price_rows = PriceRow::list_by_ids(conn, &price_ids, tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

            let prices_by_id: HashMap<_, _> = price_rows
                .into_iter()
                .map(|row| {
                    let id = row.id;
                    Price::try_from(row).map(|p| (id, p))
                })
                .collect::<Result<_, _>>()?;

            let in_option = |pcp: &PlanComponentPriceRow| {
                option.is_none_or(|option| option.id == pcp.option_id)
            };
            for pcp in &pcp_rows {
                match prices_by_id.get(&pcp.price_id) {
                    Some(price)
                        if in_option(pcp)
                            && price.currency.eq_ignore_ascii_case(subscription_currency) =>
                    {
                        let prices = prices_by_component
                            .entry(pcp.plan_component_id)
                            .or_default();
                        // A price the same in several options is linked once per option.
                        if !prices.iter().any(|p| p.id == price.id) {
                            prices.push(price.clone());
                        }
                    }
                    Some(_) => {
                        priced_elsewhere.insert(pcp.plan_component_id);
                    }
                    None => {}
                }
            }
        }
    }

    // A fee priced in other currencies or options only would be dropped from the bill: refuse.
    if let Some(row) = component_rows.iter().find(|row| {
        priced_elsewhere.contains(&row.id) && !prices_by_component.contains_key(&row.id)
    }) {
        return Err(Report::new(StoreError::InvalidArgument(match option {
            Some(option) => format!(
                "{} has no price in {subscription_currency} for {}",
                row.name, option.name
            ),
            None => format!("{} has no price in {subscription_currency}", row.name),
        })));
    }

    // Extract legacy pricing for v1 components
    let mut legacy_by_component: HashMap<PriceComponentId, LegacyPricingData> = HashMap::new();
    for row in &component_rows {
        if !prices_by_component.contains_key(&row.id)
            && let Some(legacy_json) = &row.legacy_fee
        {
            let legacy = extract_legacy_pricing(legacy_json, currency.clone())?;
            legacy_by_component.insert(row.id, legacy);
        }
    }

    let component_rows: Vec<_> = component_rows
        .into_iter()
        .filter(|row| {
            prices_by_component.contains_key(&row.id)
                || legacy_by_component.contains_key(&row.id)
                || row.product_id.is_none()
        })
        .collect();
    let components = component_rows
        .into_iter()
        .map(|row| {
            let id = row.id;
            if let Some(prices) = prices_by_component.remove(&id) {
                let product_id = row.product_id.ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(format!(
                        "V2 component {} has no product_id",
                        row.name
                    )))
                })?;
                let fee_structure =
                    meteroid_domain::price_components::structure_of_json(row.fee_structure)?
                        .ok_or_else(|| {
                            Report::new(StoreError::InvalidArgument(format!(
                                "Charge {} has no fee structure",
                                row.name
                            )))
                        })?;
                Ok(TargetComponent {
                    id: row.id,
                    name: row.name,
                    pricing: TargetPricing::V2 {
                        product_id,
                        prices,
                        fee_structure,
                    },
                })
            } else if let Some(legacy) = legacy_by_component.remove(&id) {
                Ok(TargetComponent {
                    id: row.id,
                    name: row.name,
                    pricing: TargetPricing::Legacy(legacy),
                })
            } else {
                Err(Report::new(StoreError::InvalidArgument(format!(
                    "Component {} has no pricing data",
                    row.name
                ))))
            }
        })
        .collect::<Result<Vec<_>, Report<StoreError>>>()?;

    Ok(components)
}

/// What a matched current component (same product) carries over to the target's price choice.
#[derive(Clone, Copy)]
struct Ported {
    period: SubscriptionFeeBillingPeriod,
    /// The committed capacity of a capacity fee.
    capacity: Option<u64>,
}

impl Ported {
    fn of(current: &SubscriptionComponent) -> Self {
        Ported {
            period: current.period,
            capacity: match current.fee {
                SubscriptionFee::Capacity { included, .. } => Some(included),
                _ => None,
            },
        }
    }

    /// For a component of a product the subscription doesn't have yet: the subscription's own
    /// cadence, its shortest recurring one.
    fn subscription_cadence(current: &[SubscriptionComponent]) -> Option<Self> {
        current
            .iter()
            .map(|component| component.period)
            .filter(|period| *period != SubscriptionFeeBillingPeriod::OneTime)
            .min_by_key(SubscriptionFeeBillingPeriod::as_months)
            .map(|period| Ported {
                period,
                capacity: None,
            })
    }
}

/// Resolve the fee and period for a target component.
///
/// Price selection priority:
/// 1. Explicit parametrization (from API caller) → use its billing_period / committed_capacity
/// 2. Ported cadence, then committed capacity, of the matched current component (same product_id);
///    for a new product, the subscription's cadence
/// 3. Single price → use it
/// 4. Multiple prices with no selection → error
fn resolve_target_fee(
    target: &TargetComponent,
    units: &meteroid_domain::credit_units::CreditUnitsById,
    explicit_params: Option<&ComponentParameters>,
    ported: Option<Ported>,
) -> Result<
    (
        SubscriptionFeeBillingPeriod,
        meteroid_domain::SubscriptionFee,
        Option<common_domain::ids::PriceId>,
    ),
    Report<StoreError>,
> {
    match &target.pricing {
        TargetPricing::V2 {
            prices,
            fee_structure,
            ..
        } => {
            let price = select_target_price(prices, explicit_params, ported, &target.name)?;

            let fee = resolve_subscription_fee(
                fee_structure,
                &price.pricing,
                price.credit_unit.as_ref(),
                units,
                explicit_params,
            )?;
            let period = fee_type_billing_period(fee_structure)
                .unwrap_or_else(|| price.cadence.as_subscription_billing_period());

            Ok((period, fee, Some(price.id)))
        }
        TargetPricing::Legacy(legacy) => {
            let params = build_legacy_params(explicit_params, ported);
            let resolved = resolve_legacy_subscription_fee(legacy, params.as_ref())?;
            Ok((resolved.period, resolved.fee, None))
        }
    }
}

/// Select the right price from a V2 component's price list.
fn select_target_price<'a>(
    prices: &'a [Price],
    explicit_params: Option<&ComponentParameters>,
    ported: Option<Ported>,
    component_name: &str,
) -> Result<&'a Price, Report<StoreError>> {
    // Single price → always use it
    if prices.len() == 1 {
        return Ok(&prices[0]);
    }

    let mut candidates: Vec<&Price> = prices.iter().collect();

    // 1. Filter by explicit params
    if let Some(params) = explicit_params {
        if let Some(bp) = &params.billing_period {
            let target = bp.as_subscription_billing_period();
            candidates.retain(|p| p.cadence.as_subscription_billing_period() == target);
        }
        if let Some(cap) = params.committed_capacity {
            candidates.retain(|p| match &p.pricing {
                Pricing::Capacity { included, .. } => *included == cap,
                _ => true,
            });
        }
    }

    // 2. If still ambiguous, try the ported cadence, then the ported committed capacity, of the
    //    matched current component. Each narrows only when it matches something: no guess.
    if candidates.len() > 1
        && let Some(ported) = ported
    {
        let by_period: Vec<&Price> = candidates
            .iter()
            .filter(|p| p.cadence.as_subscription_billing_period() == ported.period)
            .copied()
            .collect();
        if !by_period.is_empty() {
            candidates = by_period;
        }
        if candidates.len() > 1
            && let Some(cap) = ported.capacity
        {
            let by_capacity: Vec<&Price> = candidates
                .iter()
                .filter(|p| matches!(&p.pricing, Pricing::Capacity { included, .. } if *included == cap))
                .copied()
                .collect();
            if !by_capacity.is_empty() {
                candidates = by_capacity;
            }
        }
    }

    match candidates.len() {
        1 => Ok(candidates[0]),
        0 => Err(Report::new(StoreError::InvalidArgument(format!(
            "No matching price found for component '{}'",
            component_name
        )))),
        _ => Err(Report::new(StoreError::InvalidArgument(format!(
            "Multiple prices match for component '{}' — provide billing_period or committed_capacity to disambiguate",
            component_name
        )))),
    }
}

/// Build ComponentParameters for legacy pricing resolution from explicit params or what the
/// matched current component carries over.
fn build_legacy_params(
    explicit_params: Option<&ComponentParameters>,
    ported: Option<Ported>,
) -> Option<ComponentParameters> {
    if explicit_params.is_some() {
        return explicit_params.cloned();
    }
    let ported = ported?;
    let billing_period = ported.period.as_billing_period_opt();
    (billing_period.is_some() || ported.capacity.is_some()).then_some(ComponentParameters {
        initial_slot_count: None,
        billing_period,
        committed_capacity: ported.capacity,
    })
}

/// `fee` of `target` at the price the change sets on it, one amount (R-163); whether it sets one.
fn at_target_price(
    fee: SubscriptionFee,
    target: &TargetComponent,
    prices: &[TargetPrice],
) -> StoreResult<(SubscriptionFee, bool)> {
    let Some(asked) = prices.iter().find(|price| price.component_id == target.id) else {
        return Ok((fee, false));
    };
    let priced = meteroid_domain::subscription_phases::repriced(&fee, asked.price).ok_or_else(|| {
        Report::new(StoreError::InvalidArgument(format!(
            "{} is not priced by one amount (a rate, a seat, a capacity): its price cannot be set",
            target.name
        )))
    })?;
    Ok((priced, true))
}

fn build_component_mappings(
    current_components: &[SubscriptionComponent],
    target_components: &[TargetComponent],
    units: &meteroid_domain::credit_units::CreditUnitsById,
    component_params: &[ComponentParameterization],
    prices: &[TargetPrice],
) -> StoreResult<Vec<ComponentMapping>> {
    let params_by_id: HashMap<PriceComponentId, &ComponentParameters> = component_params
        .iter()
        .map(|p| (p.component_id, &p.parameters))
        .collect();

    let mut mappings = Vec::new();
    let mut matched_current_ids = std::collections::HashSet::new();

    // Match target components to current by product and how it is billed
    for target in target_components {
        let explicit_params = params_by_id.get(&target.id).copied();

        // Try to find a matching current component (v2 only)
        let matched_current = target.matching(current_components);

        if let Some(current) = matched_current {
            matched_current_ids.insert(current.id);

            let (period, fee, price_id) =
                resolve_target_fee(target, units, explicit_params, Some(Ported::of(current)))?;
            let (fee, priced) = at_target_price(fee, target, prices)?;

            let price_id = price_id.ok_or_else(|| {
                Report::new(StoreError::InvalidArgument(format!(
                    "Matched component {} has no price_id",
                    target.name
                )))
            })?;

            mappings.push(ComponentMapping::Matched {
                current_component_id: current.id,
                target_component_id: target.id,
                product_id: target.product_id().ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(format!(
                        "Matched component {} has no product_id",
                        target.name
                    )))
                })?,
                price_id,
                name: target.name.clone(),
                seats: explicit_params
                    .and_then(|params| params.initial_slot_count)
                    .filter(|_| matches!(fee, SubscriptionFee::Slot { .. })),
                priced,
                fee,
                period,
            });
            continue;
        }

        // No match found — this is a new component
        let (period, fee, price_id) = resolve_target_fee(
            target,
            units,
            explicit_params,
            Ported::subscription_cadence(current_components),
        )?;
        let (fee, priced) = at_target_price(fee, target, prices)?;
        let price_id = price_id.filter(|_| !priced);

        mappings.push(ComponentMapping::Added {
            target_component_id: target.id,
            product_id: target.product_id(),
            price_id,
            name: target.name.clone(),
            seats: explicit_params
                .and_then(|params| params.initial_slot_count)
                .filter(|_| matches!(fee, SubscriptionFee::Slot { .. })),
            fee,
            period,
        });
    }

    // Current components not matched → removed
    for current in current_components {
        if !matched_current_ids.contains(&current.id) {
            mappings.push(ComponentMapping::Removed {
                current_component_id: current.id,
            });
        }
    }

    Ok(mappings)
}

fn same_fee(current: &SubscriptionFee, new: &SubscriptionFee) -> bool {
    matches!(
        (serde_json::to_value(current), serde_json::to_value(new)),
        (Ok(current), Ok(new)) if current == new
    )
}

#[allow(clippy::too_many_arguments)]
fn build_plan_change_preview(
    current_components: &[SubscriptionComponent],
    target_components: &[TargetComponent],
    units: &meteroid_domain::credit_units::CreditUnitsById,
    component_params: &[ComponentParameterization],
    prices: &[TargetPrice],
    effective_date: chrono::NaiveDate,
    component_ids: &HashMap<PriceComponentId, SubscriptionPriceComponentId>,
) -> StoreResult<PlanChangePreview> {
    let params_by_id: HashMap<PriceComponentId, &ComponentParameters> = component_params
        .iter()
        .map(|p| (p.component_id, &p.parameters))
        .collect();

    let mut matched = Vec::new();
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut matched_current_ids = std::collections::HashSet::new();

    for target in target_components {
        let explicit_params = params_by_id.get(&target.id).copied();

        let matched_current = target.matching(current_components);

        if let Some(current) = matched_current {
            matched_current_ids.insert(current.id);

            let (new_period, new_fee, _) =
                resolve_target_fee(target, units, explicit_params, Some(Ported::of(current)))?;
            let (new_fee, _) = at_target_price(new_fee, target, prices)?;

            matched.push(MatchedComponent {
                product_id: target.product_id().ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(format!(
                        "Matched component {} has no product_id",
                        target.name
                    )))
                })?,
                current_name: current.name.clone(),
                current_fee: current.fee.clone(),
                current_period: current.period,
                new_name: target.name.clone(),
                new_fee,
                new_period,
                current_net_key: Some(current.lineage().to_string()),
                billed_component_id: component_ids.get(&target.id).copied(),
                price_component_id: Some(target.id),
            });
            continue;
        }

        let (period, fee, _) = resolve_target_fee(
            target,
            units,
            explicit_params,
            Ported::subscription_cadence(current_components),
        )?;
        let (fee, _) = at_target_price(fee, target, prices)?;

        let instance_quantity = crate::services::subscriptions::proration::fee_instance_count(&fee);
        added.push(AddedComponent {
            name: target.name.clone(),
            fee,
            period,
            net_key: None,
            billed_component_id: component_ids.get(&target.id).copied(),
            billed_add_on_id: None,
            instance_quantity: Some(instance_quantity),
            price_component_id: Some(target.id),
        });
    }

    for current in current_components {
        if !matched_current_ids.contains(&current.id) {
            removed.push(RemovedComponent {
                name: current.name.clone(),
                current_fee: current.fee.clone(),
                current_period: current.period,
                net_key: Some(current.lineage().to_string()),
            });
        }
    }

    Ok(PlanChangePreview {
        matched,
        added,
        removed,
        effective_date,
    })
}

/// The managed quantities the subscription's seat fees count, plan charges and add-ons.
pub(crate) fn held_seat_quantities(
    details: &meteroid_domain::SubscriptionDetails,
) -> std::collections::HashSet<common_domain::ids::ManagedQuantityId> {
    details
        .price_components
        .iter()
        .map(|c| &c.fee)
        .chain(details.add_ons.iter().map(|a| &a.fee))
        .filter_map(SubscriptionFee::seat_quantity)
        .collect()
}

/// What a plan change writes for a target's seat fee: nothing when the subscription holds its
/// quantity already and the change sets no count, its seats carrying whatever charge or product
/// counted them (R-108, R-137); the count the change sets; else the fee's initial count. A fee
/// naming no quantity (a v1 target) carries when `matched`, as before quantities.
pub(crate) fn plan_change_seat_seed(
    timezone_history: &TimezoneHistory,
    fee: &SubscriptionFee,
    sets: Option<u32>,
    matched: bool,
    held: &std::collections::HashSet<common_domain::ids::ManagedQuantityId>,
    on: NaiveDate,
) -> Option<meteroid_domain::slot_transactions::SlotTransactionNewInternal> {
    let mut seed = meteroid_domain::slot_transactions::SlotTransactionNewInternal::from_fee(
        fee,
        timezone_history,
        on,
    )?;
    let carried = match fee.seat_quantity() {
        Some(quantity) => held.contains(&quantity),
        None => matched,
    };
    match (carried, sets) {
        (true, None) => None,
        (_, Some(count)) => {
            seed.prev_active_slots = i32::try_from(count).unwrap_or(i32::MAX);
            Some(seed)
        }
        (false, None) => Some(seed),
    }
}

/// Whether `version` is one of the subscription's own plan: a change of its option or cadence.
async fn on_its_own_plan(
    conn: &mut PgConn,
    details: &meteroid_domain::SubscriptionDetails,
    version: PlanVersionId,
) -> StoreResult<bool> {
    Ok(
        diesel_models::plan_versions::PlanVersionRow::get_plan_ids_by_version_ids(conn, &[version])
            .await?
            .remove(&version)
            == Some(details.subscription.plan_id),
    )
}

/// The counts the quantities of a change's target hold once it applies, as its facts lay them:
/// the count the change sets, else the initial one of a quantity not held yet. A quantity held
/// and not set keeps its live count, so it is absent.
pub(crate) fn seats_after_change(
    timezone_history: &TimezoneHistory,
    mappings: &[ComponentMapping],
    held: &std::collections::HashSet<common_domain::ids::ManagedQuantityId>,
    on: NaiveDate,
) -> HashMap<common_domain::ids::ManagedQuantityId, i64> {
    mappings
        .iter()
        .filter_map(|mapping| match mapping {
            ComponentMapping::Added { fee, seats, .. } => {
                plan_change_seat_seed(timezone_history, fee, *seats, false, held, on)
            }
            ComponentMapping::Matched { fee, seats, .. } => {
                plan_change_seat_seed(timezone_history, fee, *seats, true, held, on)
            }
            ComponentMapping::Removed { .. } => None,
        })
        .filter_map(|seed| Some((seed.quantity_id?, i64::from(seed.prev_active_slots))))
        .collect()
}

/// Resolves actual slot counts from `slot_transaction` into the preview's fees.
///
/// `initial_slots` in a `SubscriptionFee::Slot` is only a seed value from subscription creation.
/// The real slot count lives in the `slot_transaction` table. For proration and direction
/// detection we need the actual count, so we patch it into the fee before those calculations.
///
/// For matched components, both `current_fee` and `new_fee` are patched — the customer
/// keeps their seats across plan changes.
async fn resolve_preview_slot_counts(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    component_params: &[ComponentParameterization],
    preview: &mut PlanChangePreview,
) -> StoreResult<()> {
    // The quantities held, each counted once
    let mut quantities: Vec<common_domain::ids::ManagedQuantityId> = Vec::new();
    for fee in preview
        .matched
        .iter()
        .map(|m| &m.current_fee)
        .chain(preview.removed.iter().map(|r| &r.current_fee))
    {
        if let Some(quantity) = fee.seat_quantity()
            && !quantities.contains(&quantity)
        {
            quantities.push(quantity);
        }
    }

    let mut counts: HashMap<common_domain::ids::ManagedQuantityId, u32> = HashMap::new();
    for quantity in quantities {
        let actual = SlotTransactionRow::fetch_active_slots(
            conn,
            tenant_id,
            subscription_id,
            quantity,
            common_clock::now().naive_utc(),
        )
        .await
        .map(|slots| slots.unwrap_or(0) as u32)
        .unwrap_or(0);
        counts.insert(quantity, actual);
    }

    // Patch fees: a target fee counting a quantity held keeps its seats (R-137)
    fn patch(
        fee: &mut SubscriptionFee,
        counts: &HashMap<common_domain::ids::ManagedQuantityId, u32>,
    ) {
        if let SubscriptionFee::Slot {
            quantity_id: Some(quantity),
            initial_slots,
            ..
        } = fee
            && let Some(&actual) = counts.get(quantity)
        {
            *initial_slots = actual;
        }
    }

    // A target fee whose count the change sets keeps it.
    let sets = |component: Option<PriceComponentId>| {
        component_params.iter().any(|param| {
            Some(param.component_id) == component && param.parameters.initial_slot_count.is_some()
        })
    };
    for m in &mut preview.matched {
        patch(&mut m.current_fee, &counts);
        if !sets(m.price_component_id) {
            patch(&mut m.new_fee, &counts);
        }
    }
    for a in &mut preview.added {
        if !sets(a.price_component_id) {
            patch(&mut a.fee, &counts);
        }
    }
    for r in &mut preview.removed {
        patch(&mut r.current_fee, &counts);
    }

    Ok(())
}

/// Calculates MRR for subscription components, using actual slot counts from `slot_transaction`
/// instead of the fee's `initial_slots` (which is just the seed value at creation time).
///
/// `get_subscription_details_with_conn` resolves V2 fees from product/price definitions,
/// which always returns `initial_slots = min_slots`. For correct MRR we need the current
/// slot count from the `slot_transaction` ledger.
pub(crate) async fn calculate_components_mrr_with_slots(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    components: &[meteroid_domain::subscription_components::SubscriptionComponent],
    precision: u8,
) -> StoreResult<Vec<crate::services::subscriptions::utils::MrrLine>> {
    calculate_components_mrr_with_counts(
        conn,
        tenant_id,
        subscription_id,
        components,
        precision,
        HashMap::new(),
    )
    .await
}

/// [`calculate_components_mrr_with_slots`], the quantities of `counts` held at those counts
/// instead of the ledger's: a change previewed before it writes them.
pub(crate) async fn calculate_components_mrr_with_counts(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    components: &[meteroid_domain::subscription_components::SubscriptionComponent],
    precision: u8,
    counts: HashMap<common_domain::ids::ManagedQuantityId, i64>,
) -> StoreResult<Vec<crate::services::subscriptions::utils::MrrLine>> {
    use crate::services::subscriptions::utils::{
        MrrLine, calculate_mrr, fee_period_total_cents, monthly_share,
    };

    // Query the count of each quantity held once
    let mut slot_counts: HashMap<common_domain::ids::ManagedQuantityId, i64> = counts;
    for c in components {
        if let Some(quantity) = c.fee.seat_quantity()
            && !slot_counts.contains_key(&quantity)
        {
            let count = SlotTransactionRow::fetch_active_slots(
                conn,
                tenant_id,
                subscription_id,
                quantity,
                common_clock::now().naive_utc(),
            )
            .await
            .map(|slots| i64::from(slots.unwrap_or(0)))
            .map_err(Into::<Report<StoreError>>::into)?;
            slot_counts.insert(quantity, count);
        }
    }

    let mut lines = Vec::with_capacity(components.len());
    for c in components {
        let (monthly, period_total) = match &c.fee {
            SubscriptionFee::Slot { model, .. } => {
                let count = c
                    .fee
                    .seat_quantity()
                    .and_then(|quantity| slot_counts.get(&quantity).copied())
                    .unwrap_or(0);
                let total = model.period_total_minor(u64::try_from(count).unwrap_or(0), precision);
                // Rounded through the same `monthly_share` `calculate_mrr` uses: this
                // branch recomputes what creation computed, and a figure truncated here
                // against a half-up one there books a phantom one-cent contraction on the
                // first amendment.
                (monthly_share(total, i64::from(c.period.as_months())), total)
            }
            _ => (
                calculate_mrr(&c.fee, &c.period, precision),
                fee_period_total_cents(&c.fee, precision),
            ),
        };
        lines.push(MrrLine::new(&c.fee, monthly, c.product_id).with_period_total(period_total));
    }

    Ok(lines)
}

/// The live count of each of `quantities` the subscription holds, from the ledger; a quantity
/// with no seat transaction yet is left out.
pub(crate) async fn live_seat_counts(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    quantities: Vec<common_domain::ids::ManagedQuantityId>,
) -> StoreResult<HashMap<common_domain::ids::ManagedQuantityId, u32>> {
    let now = common_clock::now().naive_utc();
    let mut counts = HashMap::new();
    for quantity in quantities {
        if counts.contains_key(&quantity) {
            continue;
        }
        let count =
            SlotTransactionRow::fetch_active_slots(conn, tenant_id, subscription_id, quantity, now)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        if let Some(count) = count {
            counts.insert(quantity, u32::try_from(count).unwrap_or(0));
        }
    }
    Ok(counts)
}

/// A seat fee at its quantity's live count in `counts`, when held: what it bills, never the
/// seats it was added with.
pub(crate) fn at_live_count(
    fee: &mut SubscriptionFee,
    counts: &HashMap<common_domain::ids::ManagedQuantityId, u32>,
) {
    if let SubscriptionFee::Slot {
        quantity_id: Some(quantity),
        initial_slots,
        ..
    } = fee
        && let Some(count) = counts.get(quantity)
    {
        *initial_slots = *count;
    }
}

/// `add_ons` with each seat add-on's fee at its quantity's live count, as
/// `calculate_components_mrr_with_slots` reads the components': a seat add-on bills the count it
/// shares with every charge counting its quantity (R-137, R-138), whatever it was added with.
pub(crate) async fn add_ons_at_live_seats(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    add_ons: &[SubscriptionAddOn],
) -> StoreResult<Vec<SubscriptionAddOn>> {
    let quantities = add_ons
        .iter()
        .filter_map(|a| a.fee.seat_quantity())
        .collect();
    let counts = live_seat_counts(conn, tenant_id, subscription_id, quantities).await?;
    Ok(add_ons
        .iter()
        .map(|a| {
            let mut a = a.clone();
            at_live_count(&mut a.fee, &counts);
            a
        })
        .collect())
}

/// On plan change, refresh the `subscription_minimum` snapshot from the new plan version's
/// `plan_version_minimum`. **Preserves operator/quote overrides** (`is_override = true`):
/// those represent negotiated contracts and survive plan changes.
///
/// Behaviour matrix:
///
/// | existing snapshot       | new plan has min | result                                       |
/// |-------------------------|------------------|----------------------------------------------|
/// | none                    | none             | nothing                                      |
/// | none                    | yes              | new snapshot, is_override = false            |
/// | plan-snapshot           | none             | snapshot deleted (no floor on new plan)      |
/// | plan-snapshot           | yes              | snapshot replaced from new plan              |
/// | override                | -                | left untouched                               |
pub(crate) async fn refresh_subscription_minimum_on_plan_change(
    conn: &mut crate::store::PgConn,
    subscription_id: common_domain::ids::SubscriptionId,
    new_plan_version_id: common_domain::ids::PlanVersionId,
    on: NaiveDate,
) -> StoreResult<()> {
    use diesel_models::plan_version_adjustments::{
        PlanVersionAdjustmentComponentRow, PlanVersionAdjustmentRow,
    };
    use diesel_models::subscription_adjustments::{
        SubscriptionAdjustmentComponentRow, SubscriptionAdjustmentComponentRowNew,
        SubscriptionAdjustmentRow, SubscriptionAdjustmentRowNew,
    };

    let existing = SubscriptionAdjustmentRow::find_by_subscription_id(conn, &subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    if matches!(&existing, Some(e) if e.is_override) {
        return Ok(());
    }

    // The plan-snapshot ends with the change: the new plan might have another or none.
    if existing.is_some() {
        SubscriptionAdjustmentRow::end_current(conn, &subscription_id, on)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }

    // Snapshot from the new plan version, if any.
    let Some(plan_min_row) =
        PlanVersionAdjustmentRow::find_by_plan_version_id(conn, &new_plan_version_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    else {
        return Ok(());
    };
    // Never a minimum in another currency than the subscription's (refused or dropped before).
    {
        use diesel::{ExpressionMethods, QueryDsl};
        use diesel_models::errors::IntoDbResult;
        use diesel_models::run::RunQueryDsl;
        use diesel_models::schema::{plan_version, subscription};
        use error_stack::ResultExt;
        let sub_currency: String = subscription::table
            .filter(subscription::id.eq(subscription_id))
            .select(subscription::currency)
            .first(conn)
            .await
            .attach("Error while reading the subscription's currency")
            .into_db_result()
            .map_err(Into::<Report<StoreError>>::into)?;
        let version_currency: String = plan_version::table
            .filter(plan_version::id.eq(new_plan_version_id))
            .select(plan_version::currency)
            .first(conn)
            .await
            .attach("Error while reading the plan version's currency")
            .into_db_result()
            .map_err(Into::<Report<StoreError>>::into)?;
        if !sub_currency.eq_ignore_ascii_case(&version_currency) {
            return Ok(());
        }
    }

    SubscriptionAdjustmentRowNew {
        subscription_id,
        kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
        amount_subunit: plan_min_row.amount_subunit,
        includes_all_components: plan_min_row.includes_all_components,
        is_override: false,
        effective_from: on,
    }
    .insert(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    if !plan_min_row.includes_all_components {
        let plan_components =
            PlanVersionAdjustmentComponentRow::list_by_plan_version_id(conn, &new_plan_version_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        let sub_components: Vec<SubscriptionAdjustmentComponentRowNew> = plan_components
            .into_iter()
            .map(|c| SubscriptionAdjustmentComponentRowNew {
                subscription_id,
                kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
                product_id: c.product_id,
                effective_from: on,
            })
            .collect();
        SubscriptionAdjustmentComponentRow::insert_batch(conn, &sub_components)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }

    Ok(())
}

/// The packs `lines` bill, as a change's summary shows them bought.
fn pack_charges(
    lines: &[meteroid_domain::LineItem],
    precision: u8,
) -> Vec<meteroid_domain::subscription_changes::PackChange> {
    use meteroid_domain::subscription_changes::{PackChange, PackChangeKind};
    lines
        .iter()
        .filter(|line| line.kind == meteroid_domain::LineItemKind::Credit)
        .map(|line| PackChange {
            name: line.name.clone(),
            kind: PackChangeKind::Charge,
            amount_cents: line.amount_subtotal,
            credit_minor: line.credit_grant_amount.unwrap_or(0),
            credit_unit: line.credit_grant_unit.clone(),
            credit_precision: line
                .credit_grant_unit
                .as_ref()
                .map_or(precision, |unit| unit.precision),
            promotional: line.credit_grant_included,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, PriceId, TenantId};
    use meteroid_domain::enums::BillingPeriodEnum;

    fn rate_price(cadence: BillingPeriodEnum) -> Price {
        Price {
            id: PriceId::new(),
            product_id: ProductId::new(),
            cadence,
            currency: "USD".to_owned(),
            pricing: Pricing::Rate {
                rate: rust_decimal::Decimal::TEN,
            },
            tenant_id: TenantId::new(),
            created_at: common_clock::now().naive_utc(),
            archived_at: None,
            catalog: true,
            credit_unit: None,
        }
    }

    #[test]
    fn a_new_product_with_several_cadences_takes_the_subscription_one() {
        let prices = [
            rate_price(BillingPeriodEnum::Monthly),
            rate_price(BillingPeriodEnum::Annual),
        ];
        assert!(select_target_price(&prices, None, None, "Support").is_err());

        let monthly = Ported {
            period: SubscriptionFeeBillingPeriod::Monthly,
            capacity: None,
        };
        let price = select_target_price(&prices, None, Some(monthly), "Support").unwrap();
        assert_eq!(price.cadence, BillingPeriodEnum::Monthly);
    }

    fn seats(quantity: Option<common_domain::ids::ManagedQuantityId>) -> SubscriptionFee {
        SubscriptionFee::Slot {
            unit: "Seats".to_owned(),
            quantity_id: quantity,
            model: meteroid_domain::price_components::RatingModel::PerUnit {
                rate: rust_decimal::Decimal::TEN,
            },
            min_slots: Some(1),
            max_slots: None,
            initial_slots: 1,
        }
    }

    /// A target seat fee of a quantity held carries its count, unless the change sets one; one of
    /// another quantity starts at its initial count. A fee naming no quantity reads as before
    /// quantities: matched it carries, added it starts anew.
    /// Rules: R-108, R-137
    #[test]
    fn a_target_seat_fee_carries_the_count_of_a_quantity_held() {
        use common_domain::ids::ManagedQuantityId;
        let on = chrono::NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
        let (held, other) = (ManagedQuantityId::new(), ManagedQuantityId::new());
        let holding = std::collections::HashSet::from([held]);

        assert!(
            plan_change_seat_seed(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                &seats(Some(held)),
                None,
                false,
                &holding,
                on
            )
            .is_none()
        );
        assert!(
            plan_change_seat_seed(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                &seats(Some(held)),
                None,
                true,
                &holding,
                on
            )
            .is_none()
        );
        let set = plan_change_seat_seed(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            &seats(Some(held)),
            Some(7),
            false,
            &holding,
            on,
        )
        .expect("a count set");
        assert_eq!((set.quantity_id, set.prev_active_slots), (Some(held), 7));
        let fresh = plan_change_seat_seed(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            &seats(Some(other)),
            None,
            true,
            &holding,
            on,
        )
        .expect("another quantity starts anew");
        assert_eq!(
            (fresh.quantity_id, fresh.prev_active_slots),
            (Some(other), 1)
        );

        assert!(
            plan_change_seat_seed(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                &seats(None),
                None,
                true,
                &holding,
                on
            )
            .is_none()
        );
        assert!(
            plan_change_seat_seed(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                &seats(None),
                None,
                false,
                &holding,
                on
            )
            .is_some()
        );
        assert!(
            plan_change_seat_seed(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                &SubscriptionFee::Rate {
                    rate: rust_decimal::Decimal::TEN
                },
                None,
                false,
                &holding,
                on
            )
            .is_none(),
            "no seats, no seed"
        );
    }

    /// The MRR after a change counts the seats it asks for: 7 on the quantity held, 1 (the
    /// initial count) on a new one; a held quantity it sets nothing on keeps its live count.
    /// Rules: R-108, R-137
    #[test]
    fn a_change_previews_the_seats_it_sets() {
        use common_domain::ids::{
            ManagedQuantityId, PriceComponentId, SubscriptionPriceComponentId,
        };
        let on = chrono::NaiveDate::from_ymd_opt(2024, 3, 1).unwrap();
        let (held, kept, other) = (
            ManagedQuantityId::new(),
            ManagedQuantityId::new(),
            ManagedQuantityId::new(),
        );
        let holding = std::collections::HashSet::from([held, kept]);
        let matched = |quantity, count: Option<u32>| ComponentMapping::Matched {
            current_component_id: SubscriptionPriceComponentId::new(),
            target_component_id: PriceComponentId::new(),
            product_id: ProductId::new(),
            price_id: PriceId::new(),
            name: "Seats".to_owned(),
            fee: seats(Some(quantity)),
            period: SubscriptionFeeBillingPeriod::Monthly,
            seats: count,
            priced: false,
        };
        let added = ComponentMapping::Added {
            target_component_id: PriceComponentId::new(),
            product_id: None,
            price_id: None,
            name: "Agents".to_owned(),
            fee: seats(Some(other)),
            period: SubscriptionFeeBillingPeriod::Monthly,
            seats: None,
        };
        let after = seats_after_change(
            &common_domain::timezone_history::TimezoneHistory::UTC,
            &[matched(held, Some(7)), matched(kept, None), added],
            &holding,
            on,
        );
        assert_eq!(after, HashMap::from([(held, 7), (other, 1)]));
    }
}

/// A charge of a plan version as it would bill a subscription, at the version's list price in
/// the subscription's currency and option, matched to the fee it continues by product and shape
/// as a plan change matches it (ADR-0026).
#[derive(Debug, Clone)]
pub struct ListedFee {
    pub plan_component_id: PriceComponentId,
    pub name: String,
    /// The subscription's component it continues.
    pub continues: Option<SubscriptionPriceComponentId>,
    pub fee: SubscriptionFee,
}

/// What `version` lists for `details`' subscription with `components` in force, the add-ons it
/// offers and the option it moves to. A charge no price of which fits the subscription is refused,
/// as the plan change.
pub(crate) async fn listed_fees_tx(
    conn: &mut PgConn,
    store: &crate::Store,
    tenant_id: TenantId,
    details: &meteroid_domain::SubscriptionDetails,
    components: &[SubscriptionComponent],
    version: PlanVersionId,
) -> StoreResult<(Vec<ListedFee>, Vec<AddOnId>, Option<ChosenOption>)> {
    let currency = &details.subscription.currency;
    let target = PlanTarget::from(version);
    let chosen = choose_target_option(
        conn,
        store,
        tenant_id,
        &target,
        details.plan_option.as_ref(),
        currency,
        fixed_fee_cadence(components, details.subscription.period),
    )
    .await?;
    let option = chosen.as_ref().map(|chosen| &chosen.option);
    let plan = PlanRow::get_with_version(conn, version, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let version_row = plan.version.ok_or_else(|| {
        Report::new(StoreError::ValueNotFound(
            "plan version not found".to_string(),
        ))
    })?;
    let targets = load_target_components_with_prices(
        conn,
        tenant_id,
        version,
        version_row.currency.clone(),
        currency,
        option,
    )
    .await?;
    refuse_legacy_in_another_currency(&targets, &version_row.currency, currency)?;
    let units = crate::repositories::credit_units::load_credit_units(
        conn,
        tenant_id,
        targets
            .iter()
            .flat_map(|target| match &target.pricing {
                TargetPricing::V2 { prices, .. } => prices.as_slice(),
                TargetPricing::Legacy(_) => &[],
            })
            .flat_map(Price::credit_unit_ids),
    )
    .await?;
    let mut listed = Vec::with_capacity(targets.len());
    for target in &targets {
        let current = target.matching(components);
        let (_, fee, _) = resolve_target_fee(target, &units, None, current.map(Ported::of))?;
        listed.push(ListedFee {
            plan_component_id: target.id,
            name: target.name.clone(),
            continues: current.map(|c| c.id),
            fee,
        });
    }
    let add_ons = PlanVersionAddOnRow::list_by_plan_version_id(conn, version, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|pva| pva.add_on_id)
        .collect();
    Ok((listed, add_ons, chosen))
}

/// The coupons of `coupon_ids` applied to `subscription_id`, as its invoices read them.
pub(crate) async fn applied_coupons_of(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
    coupon_ids: &[CouponId],
) -> StoreResult<Vec<meteroid_domain::AppliedCouponDetailed>> {
    diesel_models::applied_coupons::AppliedCouponDetailedRow::list_by_subscription_id(
        conn,
        &subscription_id,
    )
    .await?
    .into_iter()
    .filter(|row| coupon_ids.contains(&row.applied_coupon.coupon_id))
    .map(TryInto::try_into)
    .collect()
}

/// The day an immediate plan change applies on: a stated one, or the customer's day holding an
/// instant, read under the lock the change is made under.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PlanChangeDay {
    On(NaiveDate),
    Holding(chrono::DateTime<chrono::Utc>),
}

impl PlanChangeDay {
    fn in_calendar(self, timezone_history: &TimezoneHistory) -> NaiveDate {
        match self {
            Self::On(day) => day,
            Self::Holding(at) => timezone_history.day_of(at),
        }
    }
}
