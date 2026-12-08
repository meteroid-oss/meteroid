//! A customer's self-service plan change, as the portal and the client API offer it: to a
//! self-serve plan of their family sold in their currency, or another option of their own plan,
//! as their portal policy allows.
use crate::features::{Entitlements, PORTAL_SELF_SERVICE_NOT_IN_PLAN, ensure_portal_self_service};
use crate::portal::policies::Policies;
use chrono::NaiveDate;
use common_domain::ids::{
    CheckoutSessionId, CustomerId, InvoiceId, PlanVersionId, PriceComponentId, ScheduledEventId,
    SubscriptionId, TenantId,
};
use error_stack::Report;
use meteroid_domain::SubscriptionDetails;
use meteroid_domain::enums::ScheduledEventTypeEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::portal_policy::{PortalAccess, PortalAction, PortalPolicy};
use meteroid_domain::price_cells::{OptionPricing, resolve_option, sold_options};
use meteroid_domain::price_components::PriceComponent;
use meteroid_domain::subscription_changes::{
    ChangeDirection, PlanChangeMode, PlanChangePreviewExtended, PlanTarget,
};
use meteroid_domain::subscription_components::ComponentParameterization;
use meteroid_domain::usage_levels::{LevelPick, plan_change_levels};
use meteroid_store::repositories::PlansInterface;
use meteroid_store::repositories::plans::PlansInterfaceAuto;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use meteroid_store::{Services, Store};

/// Why a customer may not self-serve changes to a subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfServiceRefusal {
    Status,
    PendingChange,
    NotOnOffer,
}

impl SelfServiceRefusal {
    pub fn message(&self) -> &'static str {
        match self {
            SelfServiceRefusal::Status => {
                "This subscription can only be changed while it is active"
            }
            SelfServiceRefusal::PendingChange => {
                "A plan change or cancellation is already scheduled: cancel it to make another change"
            }
            SelfServiceRefusal::NotOnOffer => "Managed by your account team",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlanChangeError {
    /// The tenant's plan does not include the portal's self-service.
    #[error("{PORTAL_SELF_SERVICE_NOT_IN_PLAN}")]
    NotInPlan,
    #[error("Not the customer's subscription")]
    NotYours,
    #[error("{}", .0.message())]
    Refused(SelfServiceRefusal),
    /// The target plan's eligibility rule refuses the customer.
    #[error("{0}")]
    Ineligible(String),
    /// Not among the self-serve plans the customer may switch to.
    #[error("This plan is not available to switch to")]
    PlanNotOffered,
    /// No option of the plan is offered to the customer.
    #[error("This plan is not available to you")]
    PlanNotAvailable,
    #[error("This option is not available to you")]
    OptionNotAvailable,
    #[error("This is your current plan")]
    CurrentPlan,
    /// The subscription's portal policy refuses the change.
    #[error("{0}")]
    PolicyRefused(String),
    #[error("{0:?}")]
    Store(Report<StoreError>),
    /// The portal policy or a gate could not be read.
    #[error("{0}")]
    Status(tonic::Status),
}

impl From<Report<StoreError>> for PlanChangeError {
    fn from(error: Report<StoreError>) -> Self {
        Self::Store(error)
    }
}

impl From<tonic::Status> for PlanChangeError {
    fn from(status: tonic::Status) -> Self {
        Self::Status(status)
    }
}

type Result<T> = std::result::Result<T, PlanChangeError>;

/// A customer's plan change: the plan version moved to, the option asked (by alias or id) and
/// the levels picked for its usage-levels charges (by the target's component, in units).
#[derive(Debug, Clone)]
pub struct PlanChangeRequest {
    pub subscription_id: SubscriptionId,
    pub plan_version_id: PlanVersionId,
    pub option: Option<String>,
    pub levels: Vec<(PriceComponentId, u64)>,
}

/// What a customer may move to: their subscription's policy and their currency's prices.
#[derive(Clone)]
pub struct CustomerOffer {
    pub policy: PortalPolicy,
    /// The subscription's currency: a plan change keeps it, unless provisional (ADR-0028).
    pub currency: String,
    /// Whether the change resolved moves to another option of the same plan.
    pub period_switch: bool,
}

impl CustomerOffer {
    /// Other options of a plan are offered unless switching is hidden.
    pub fn switches_options(&self) -> bool {
        self.policy.access(PortalAction::SwitchOption) != PortalAccess::Hidden
    }

    pub fn self_serve_downgrade(&self) -> bool {
        self.policy.allows(PortalAction::Downgrade)
    }
}

/// What a change moves to, as resolved for the customer.
pub struct ResolvedTarget {
    pub target: PlanTarget,
    pub offer: CustomerOffer,
    /// The target's components narrowed to the cells it lands on.
    pub cells: Vec<PriceComponent>,
}

/// A plan change previewed, nothing written.
pub struct PlanChangePreviewed {
    pub details: SubscriptionDetails,
    pub plan: meteroid_domain::Plan,
    pub option_alias: Option<String>,
    pub result: PlanChangePreviewExtended,
    cells: Vec<PriceComponent>,
    levels: Vec<(PriceComponentId, u64)>,
}

impl PlanChangePreviewed {
    /// The usage-levels charges of the target, each on the level the change lands on.
    pub fn picks(&self) -> Vec<LevelPick<'_>> {
        plan_change_levels(&self.details.price_components, &self.cells, &self.levels)
            .unwrap_or_default()
    }

    pub fn applies_now(&self) -> bool {
        applies_now(&self.result)
    }

    /// The target's components, narrowed to the cells the change lands on.
    pub fn cells(&self) -> &[PriceComponent] {
        &self.cells
    }
}

/// Where a confirmed plan change stands.
#[derive(Debug, Clone)]
pub enum PlanChangeOutcome {
    /// Applied now, billed on an invoice.
    Completed {
        adjustment_invoice_id: Option<InvoiceId>,
        invoice_pending: bool,
    },
    Scheduled {
        scheduled_event_id: ScheduledEventId,
    },
    /// Made once the customer pays the checkout the token opens.
    CheckoutRequired {
        checkout_session_id: CheckoutSessionId,
        checkout_token: String,
    },
}

#[derive(Debug, Clone)]
pub struct PlanChangeConfirmed {
    pub direction: ChangeDirection,
    pub effective_date: NaiveDate,
    pub outcome: PlanChangeOutcome,
}

pub struct PlanChanges<'a> {
    pub store: &'a Store,
    pub services: &'a Services,
    pub entitlements: &'a dyn Entitlements,
    pub policies: &'a Policies,
}

impl PlanChanges<'_> {
    /// Refuses unless the tenant's plan includes the portal's self-service.
    pub async fn ensure_self_service(&self, tenant_id: TenantId) -> Result<()> {
        ensure_portal_self_service(self.entitlements, self.store, tenant_id)
            .await
            .map_err(|status| {
                if status.code() == tonic::Code::PermissionDenied {
                    PlanChangeError::NotInPlan
                } else {
                    PlanChangeError::Status(status)
                }
            })
    }

    /// The customer's subscription, read whole.
    pub async fn subscription(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        subscription_id: SubscriptionId,
    ) -> Result<SubscriptionDetails> {
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await?;
        if details.subscription.customer_id != customer_id {
            return Err(PlanChangeError::NotYours);
        }
        Ok(details)
    }

    /// What the change would do, nothing written: at once for an upgrade that may apply now
    /// (prorated), else at the period's end.
    pub async fn preview(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        request: PlanChangeRequest,
    ) -> Result<PlanChangePreviewed> {
        let details = self
            .subscription(tenant_id, customer_id, request.subscription_id)
            .await?;
        let resolved = self
            .target(tenant_id, &details, request.plan_version_id, request.option)
            .await?;
        let (levels, params): (Vec<(PriceComponentId, u64)>, Vec<ComponentParameterization>) =
            plan_change_levels(&details.price_components, &resolved.cells, &request.levels)
                .map_err(Report::new)?
                .iter()
                .map(|pick| ((pick.component.id, pick.included), pick.parameterization()))
                .unzip();

        let plan = self
            .store
            .get_plan_by_version_id(request.plan_version_id, tenant_id)
            .await?
            .plan;

        let initial = self
            .services
            .preview_plan_change(
                request.subscription_id,
                tenant_id,
                resolved.target.clone(),
                params.clone(),
                None,
            )
            .await?;
        // An upgrade applying now is previewed again at once, for its proration and date.
        let result = if applies_now(&initial) {
            self.services
                .preview_plan_change(
                    request.subscription_id,
                    tenant_id,
                    resolved.target.clone(),
                    params,
                    Some(PlanChangeMode::Immediate),
                )
                .await?
        } else {
            initial
        };
        Ok(PlanChangePreviewed {
            option_alias: target_alias(&resolved.target),
            details,
            plan,
            result,
            cells: resolved.cells,
            levels,
        })
    }

    /// Makes the change: an upgrade that may apply now goes through a checkout when the
    /// customer pays online, else is applied and invoiced; any other change is scheduled for the
    /// period's end. `delegated` marks the checkout's token as opened with delegated credentials.
    pub async fn confirm(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        request: PlanChangeRequest,
        delegated: bool,
    ) -> Result<PlanChangeConfirmed> {
        self.ensure_self_service(tenant_id).await?;
        let subscription_id = request.subscription_id;
        let details = self
            .subscription(tenant_id, customer_id, subscription_id)
            .await?;
        let ResolvedTarget {
            target,
            offer,
            cells,
        } = self
            .target(tenant_id, &details, request.plan_version_id, request.option)
            .await?;
        let params: Vec<ComponentParameterization> =
            plan_change_levels(&details.price_components, &cells, &request.levels)
                .map_err(Report::new)?
                .iter()
                .map(LevelPick::parameterization)
                .collect();

        let preview = self
            .services
            .preview_plan_change(
                subscription_id,
                tenant_id,
                target.clone(),
                params.clone(),
                None,
            )
            .await?;
        let direction = preview.change_direction;
        self.policies
            .of(tenant_id, subscription_id)
            .await?
            .ensure(plan_change_action(&offer, direction))
            .map_err(|refusal| PlanChangeError::PolicyRefused(refusal.message()))?;

        let actor = common_domain::actor::Actor::Customer { id: customer_id };
        if !applies_now(&preview) {
            let event = self
                .services
                .schedule_plan_change(actor, subscription_id, tenant_id, target, params)
                .await?;
            return Ok(PlanChangeConfirmed {
                direction,
                effective_date: event.scheduled_time.date(),
                outcome: PlanChangeOutcome::Scheduled {
                    scheduled_event_id: event.id,
                },
            });
        }
        if self.collects_online(tenant_id, &details).await? {
            let today = common_clock::now().date_naive();
            let session = self
                .services
                .create_plan_change_checkout_session_with(
                    tenant_id,
                    subscription_id,
                    target,
                    params,
                    details.subscription.customer_id,
                    details.subscription.payment_methods_config.clone(),
                    today,
                    None,
                    None,
                )
                .await?;
            let checkout_token = self
                .store
                .checkout_portal_token(tenant_id, session.id, delegated)
                .await?;
            return Ok(PlanChangeConfirmed {
                direction,
                effective_date: common_clock::now().date_naive(),
                outcome: PlanChangeOutcome::CheckoutRequired {
                    checkout_session_id: session.id,
                    checkout_token,
                },
            });
        }
        // Nothing to pay online with: applied now, billed on an invoice.
        let applied = self
            .services
            .apply_plan_change_immediate(actor, subscription_id, tenant_id, target, params)
            .await?;
        Ok(PlanChangeConfirmed {
            direction,
            effective_date: applied.effective_date,
            outcome: PlanChangeOutcome::Completed {
                invoice_pending: invoice_pending(
                    &details,
                    applied.adjustment_invoice_id.is_some() || applied.first_invoice_id.is_some(),
                ),
                adjustment_invoice_id: applied.adjustment_invoice_id,
            },
        })
    }

    /// Whether the subscription's payment can be taken online now: checkout is offered only then.
    pub async fn collects_online(
        &self,
        tenant_id: TenantId,
        details: &SubscriptionDetails,
    ) -> Result<bool> {
        Ok(self
            .services
            .collects_online(
                tenant_id,
                details.subscription.payment_methods_config.as_ref(),
                &details.customer,
            )
            .await?)
    }

    /// What a customer's plan change moves to: a self-serve plan of the family sold in their
    /// currency, or another option of their own plan, always an option offered to them.
    pub async fn target(
        &self,
        tenant_id: TenantId,
        details: &SubscriptionDetails,
        new_plan_version_id: PlanVersionId,
        asked_option: Option<String>,
    ) -> Result<ResolvedTarget> {
        let plan = self
            .self_service_plan(tenant_id, details)
            .await?
            .map_err(PlanChangeError::Refused)?;
        let mut offer = self.customer_offer(tenant_id, details).await?;
        let asked = option_ref(asked_option);

        let same_version = new_plan_version_id == details.subscription.plan_version_id;
        if !same_version {
            let offered = self
                .store
                .list_self_service_plans(
                    tenant_id,
                    plan.product_family_id,
                    listing_currency(details),
                    plan.id,
                    false,
                )
                .await?;
            let Some(target) = offered
                .iter()
                .find(|p| p.plan_version_id == new_plan_version_id)
            else {
                return Err(PlanChangeError::PlanNotOffered);
            };
            let target = self
                .store
                .get_plan(
                    target.plan_id,
                    tenant_id,
                    meteroid_domain::PlanVersionFilter::Active,
                )
                .await?;
            admits(target.plan.eligibility.as_ref(), details)
                .map_err(PlanChangeError::Ineligible)?;
        }

        // The option the change lands on is always one offered to the customer in their
        // currency: the one asked, else their own, never one priced elsewhere.
        let components = self
            .store
            .list_price_components(new_plan_version_id, tenant_id)
            .await?;
        let target_plan = self
            .store
            .get_plan_by_version_id(new_plan_version_id, tenant_id)
            .await?;
        let free = target_plan.version.as_ref().is_some_and(|version| {
            meteroid_domain::price_components::bills_nothing(&components, version.minimum.is_some())
        });
        let options = target_plan
            .version
            .map(|version| version.options)
            .unwrap_or_default();
        let asked_option = asked
            .as_ref()
            .and_then(|asked| resolve_option(&options, Some(asked)).ok())
            .map(|option| PlanOptionRef::Alias(option.alias.clone()));
        // As the change itself prices it (ADR-0028, `provisional::currency_on_leaving_tx`).
        offer.currency = self
            .services
            .plan_change_currency(
                &details.subscription,
                new_plan_version_id,
                asked_option.as_ref(),
            )
            .await?;
        let current = current_alias(details);
        let offered = offered_options(&offer, current, same_version, &options, &components, free);
        let option = match &asked {
            Some(asked) => {
                let option = resolve_option(&options, Some(asked))
                    .map_err(|_| PlanChangeError::OptionNotAvailable)?;
                offered.iter().copied().find(|o| o.id == option.id)
            }
            None => kept_option(&offered, current),
        };
        let Some(option) = option else {
            return Err(if offered.is_empty() || asked.is_none() {
                PlanChangeError::PlanNotAvailable
            } else {
                PlanChangeError::OptionNotAvailable
            });
        };
        let switches = current != Some(option.alias.as_str());
        if same_version && !switches {
            return Err(PlanChangeError::CurrentPlan);
        }
        offer.period_switch = same_version && switches;
        let mut cells = components;
        pricing_of(option, &offer.currency).narrow(&mut cells);
        Ok(ResolvedTarget {
            target: PlanTarget {
                version: new_plan_version_id,
                // By alias: a plan-change checkout keeps it as text.
                option: Some(PlanOptionRef::Alias(option.alias.clone())),
                prices: Vec::new(),
            },
            offer,
            cells,
        })
    }

    /// What the customer may do with the subscription, and its currency plans are priced in.
    pub async fn customer_offer(
        &self,
        tenant_id: TenantId,
        details: &SubscriptionDetails,
    ) -> Result<CustomerOffer> {
        Ok(CustomerOffer {
            policy: self.policies.of(tenant_id, details.subscription.id).await?,
            currency: details.subscription.currency.clone(),
            period_switch: false,
        })
    }

    /// The subscription's plan when the customer may self-serve it, else why not.
    pub async fn self_service_plan(
        &self,
        tenant_id: TenantId,
        details: &SubscriptionDetails,
    ) -> Result<std::result::Result<meteroid_domain::Plan, SelfServiceRefusal>> {
        if let Err(refusal) = self.self_service_open(tenant_id, details).await? {
            return Ok(Err(refusal));
        }
        // A plan not on offer (no self-service rank) is managed by the account team; how one on
        // offer is sold is its subscriptions' portal policy.
        let plan = self
            .store
            .get_plan(
                details.subscription.plan_id,
                tenant_id,
                meteroid_domain::PlanVersionFilter::Active,
            )
            .await?;
        Ok(if plan.plan.self_service_rank.is_some() {
            Ok(plan.plan)
        } else {
            Err(SelfServiceRefusal::NotOnOffer)
        })
    }

    /// Whether the subscription is open to the customer's changes: active, no change pending.
    pub async fn self_service_open(
        &self,
        tenant_id: TenantId,
        details: &SubscriptionDetails,
    ) -> Result<std::result::Result<(), SelfServiceRefusal>> {
        use meteroid_domain::SubscriptionStatusEnum;

        let status_ok = matches!(
            details.subscription.status,
            SubscriptionStatusEnum::Active | SubscriptionStatusEnum::TrialActive
        );
        if !status_ok {
            return Ok(Err(SelfServiceRefusal::Status));
        }

        // A pending cancellation, plan change or phase blocks further self-service edits; a
        // rollout's price change does not: the customer's own plan change supersedes it.
        let rollout_changes: Vec<_> = meteroid_store::services::rollouts::pending_price_changes(
            self.store,
            tenant_id,
            details.subscription.id,
        )
        .await?
        .into_iter()
        .flat_map(|change| change.change_ids)
        .collect();
        let has_blocking_event = details.pending_events.iter().any(|e| {
            !rollout_changes.contains(&e.id)
                && matches!(
                    e.event_type,
                    ScheduledEventTypeEnum::CancelSubscription
                        | ScheduledEventTypeEnum::ApplyPlanChange
                        | ScheduledEventTypeEnum::ApplyPhase
                )
        });
        Ok(if has_blocking_event {
            Err(SelfServiceRefusal::PendingChange)
        } else {
            Ok(())
        })
    }
}

fn target_alias(target: &PlanTarget) -> Option<String> {
    match &target.option {
        Some(PlanOptionRef::Alias(alias)) => Some(alias.clone()),
        _ => None,
    }
}

/// An option asked by id or alias; blank is none.
fn option_ref(value: Option<String>) -> Option<PlanOptionRef> {
    use common_domain::ids::{AliasOr, PlanOptionId};
    let value = value?.trim().to_string();
    if value.is_empty() {
        return None;
    }
    Some(match value.parse::<AliasOr<PlanOptionId>>() {
        Ok(AliasOr::Id(id)) => PlanOptionRef::Id(id),
        _ => PlanOptionRef::Alias(value),
    })
}

/// An upgrade applies at once, unless a minimum commitment holds it to the period's end; any other
/// change is scheduled there.
pub fn applies_now(preview: &PlanChangePreviewExtended) -> bool {
    preview.change_direction == ChangeDirection::Upgrade && preview.immediate_allowed
}

/// What a customer's plan change is, as their portal policy governs it: another option of the
/// plan they are on is never a downgrade to arrange; a move that bills no less is an upgrade.
pub fn plan_change_action(offer: &CustomerOffer, direction: ChangeDirection) -> PortalAction {
    if offer.period_switch {
        PortalAction::SwitchOption
    } else if direction == ChangeDirection::Downgrade {
        PortalAction::Downgrade
    } else {
        PortalAction::Upgrade
    }
}

/// A customer's change billed outside a checkout, on a subscription whose invoices the team
/// finalizes: its invoice is a draft until then (R-166).
pub fn invoice_pending(details: &SubscriptionDetails, invoiced: bool) -> bool {
    invoiced && !details.subscription.auto_advance_invoices
}

/// The currency the plans a subscription may move to are listed in: its own, fixed; a
/// provisional one (ADR-0028) its customer's, else any.
pub fn listing_currency(details: &SubscriptionDetails) -> Option<&str> {
    if details.subscription.currency_provisional {
        details.customer.currency.as_deref()
    } else {
        Some(details.subscription.currency.as_str())
    }
}

/// The alias of the option the subscription bought; none for one made before options.
pub fn current_alias(details: &SubscriptionDetails) -> Option<&str> {
    details
        .plan_option
        .as_ref()
        .map(|option| option.alias.as_str())
}

pub fn pricing_of(option: &PlanOption, currency: &str) -> OptionPricing {
    OptionPricing::new(option.id, currency)
}

/// The options of a plan offered in the customer's currency: every one sold there when they may
/// switch, else only the one a change keeps them on. Empty: not offered. A hidden option never
/// is, but the one they are on of their own plan (`own`). A plan billing nothing (`free`) sells
/// all its options in every currency (ADR-0028).
pub fn offered_options<'a>(
    offer: &CustomerOffer,
    current: Option<&str>,
    own: bool,
    options: &'a [PlanOption],
    components: &[PriceComponent],
    free: bool,
) -> Vec<&'a PlanOption> {
    let mut sold = if free {
        options.iter().collect()
    } else {
        sold_options(options, components, &offer.currency)
    };
    sold.retain(|o| !o.hidden || (own && current == Some(o.alias.as_str())));
    if offer.switches_options() {
        return sold;
    }
    kept_option(&sold, current).into_iter().collect()
}

/// The option a change lands on when none is asked: the customer's own alias, else the first.
pub fn kept_option<'a>(
    offered: &[&'a PlanOption],
    current: Option<&str>,
) -> Option<&'a PlanOption> {
    current
        .and_then(|alias| offered.iter().copied().find(|o| o.alias == alias))
        .or_else(|| offered.first().copied())
}

/// Whether the customer may get a plan of `rule` by themselves.
pub fn admits(
    rule: Option<&meteroid_domain::eligibility::Eligibility>,
    details: &SubscriptionDetails,
) -> std::result::Result<(), String> {
    let Some(rule) = rule else {
        return Ok(());
    };
    let facts = meteroid_domain::eligibility::CustomerFacts::of(&details.customer);
    meteroid_domain::eligibility::check(rule, &facts).map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meteroid_domain::subscription_changes::PlanChangePreview;

    fn preview(direction: ChangeDirection, immediate_allowed: bool) -> PlanChangePreviewExtended {
        PlanChangePreviewExtended {
            preview: PlanChangePreview {
                matched: vec![],
                added: vec![],
                removed: vec![],
                effective_date: chrono::NaiveDate::from_ymd_opt(2024, 1, 16).unwrap(),
            },
            proration: None,
            change_direction: direction,
            immediate_allowed,
            currency: "EUR".to_string(),
        }
    }

    #[test]
    fn a_minimum_commitment_routes_an_upgrade_to_the_period_end() {
        assert!(applies_now(&preview(ChangeDirection::Upgrade, true)));
        assert!(!applies_now(&preview(ChangeDirection::Upgrade, false)));
        assert!(!applies_now(&preview(ChangeDirection::Downgrade, true)));
        assert!(!applies_now(&preview(ChangeDirection::Lateral, true)));
    }
}
