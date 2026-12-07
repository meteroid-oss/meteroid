use crate::portal::subscription::PortalSubscriptionServiceComponents;
use crate::portal::subscription::error::PortalSubscriptionApiError;
use crate::portal::wallets::mapping::credit_unit_label;
use common_domain::ids::{AddOnId, BillableMetricId, CreditUnitId, PlanVersionId, SubscriptionId};
use common_grpc::middleware::server::auth::RequestExt;
use error_stack::Report;
use meteroid_app::conversions::ProtoConv;
use meteroid_app::features::ensure_portal_self_service;
use meteroid_domain::enums::{
    BillingPeriodEnum, ScheduledEventTypeEnum, SubscriptionFeeBillingPeriod,
};
use meteroid_domain::managed_quantities::SeatChange;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::plans::FullPlan;
use meteroid_domain::portal_policy::{PortalAccess, PortalAction};
use meteroid_domain::price_cells::{OptionPricing, cadence_free, resolve_option, sold_options};
use meteroid_domain::prices::Pricing;
use meteroid_domain::subscription_changes::{
    ChangeDirection as DomainChangeDirection, PlanChangeMode, PlanTarget,
};
use meteroid_domain::subscription_components::{
    ComponentParameterization, SubscriptionComponent, SubscriptionFee,
};
use meteroid_domain::usage_levels::{LevelPick, plan_change_levels};
use meteroid_grpc::meteroid::api::prices::v1 as prices_proto;
use meteroid_grpc::meteroid::api::subscriptions::v1 as sub_proto;
use meteroid_grpc::meteroid::portal::subscription::v1::portal_subscription_service_server::PortalSubscriptionService;
use meteroid_grpc::meteroid::portal::subscription::v1::*;
use meteroid_store::repositories::CreditUnitsInterface;
use meteroid_store::repositories::PlansInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::add_ons::AddOnInterfaceAuto;
use meteroid_store::repositories::plan_version_add_ons::PlanVersionAddOnInterface;
use meteroid_store::repositories::plans::PlansInterfaceAuto;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use std::collections::HashMap;
use tonic::{Request, Response, Status};

// ---------------------------------------------------------------------------
// Fee mapping helpers
// ---------------------------------------------------------------------------

fn map_billing_period(period: &BillingPeriodEnum) -> i32 {
    match period {
        BillingPeriodEnum::Monthly => sub_proto::SubscriptionFeeBillingPeriod::Monthly.into(),
        BillingPeriodEnum::Quarterly => sub_proto::SubscriptionFeeBillingPeriod::Quarterly.into(),
        BillingPeriodEnum::Semiannual => sub_proto::SubscriptionFeeBillingPeriod::Semiannual.into(),
        BillingPeriodEnum::Annual => sub_proto::SubscriptionFeeBillingPeriod::Yearly.into(),
    }
}

fn map_sub_billing_period(period: &SubscriptionFeeBillingPeriod) -> i32 {
    match period {
        SubscriptionFeeBillingPeriod::OneTime => {
            sub_proto::SubscriptionFeeBillingPeriod::OneTime.into()
        }
        SubscriptionFeeBillingPeriod::Monthly => {
            sub_proto::SubscriptionFeeBillingPeriod::Monthly.into()
        }
        SubscriptionFeeBillingPeriod::Quarterly => {
            sub_proto::SubscriptionFeeBillingPeriod::Quarterly.into()
        }
        SubscriptionFeeBillingPeriod::Semiannual => {
            sub_proto::SubscriptionFeeBillingPeriod::Semiannual.into()
        }
        SubscriptionFeeBillingPeriod::Annual => {
            sub_proto::SubscriptionFeeBillingPeriod::Yearly.into()
        }
    }
}

fn map_fee(fee: &SubscriptionFee, period: &SubscriptionFeeBillingPeriod) -> ComponentFee {
    use meteroid_domain::price_components::fixed_quantity_amount;
    let (fee_type, amount, unit) = match fee {
        SubscriptionFee::Rate { rate } => (prices_proto::FeeType::Rate, rate.to_string(), None),
        SubscriptionFee::OneTime {
            rate,
            quantity,
            model,
        } => (
            prices_proto::FeeType::OneTime,
            fixed_quantity_amount(
                *rate,
                rust_decimal::Decimal::from(*quantity),
                model.as_ref(),
            )
            .to_string(),
            None,
        ),
        SubscriptionFee::Credit { rate, quantity, .. } => (
            prices_proto::FeeType::Credit,
            (rate * rust_decimal::Decimal::from(*quantity)).to_string(),
            None,
        ),
        SubscriptionFee::Recurring {
            rate,
            quantity,
            model,
            ..
        } => (
            prices_proto::FeeType::ExtraRecurring,
            fixed_quantity_amount(
                *rate,
                rust_decimal::Decimal::from(*quantity),
                model.as_ref(),
            )
            .to_string(),
            None,
        ),
        SubscriptionFee::Capacity { rate, .. } => {
            (prices_proto::FeeType::Capacity, rate.to_string(), None)
        }
        SubscriptionFee::Slot { model, unit, .. } => (
            prices_proto::FeeType::Slot,
            model.headline_rate().to_string(),
            Some(unit.clone()),
        ),
        SubscriptionFee::Usage { .. } => (prices_proto::FeeType::Usage, String::new(), None),
    };

    ComponentFee {
        fee_type: fee_type.into(),
        amount,
        cadence: map_sub_billing_period(period),
        unit,
        credit_unit: fee_credit_unit_to_grpc(fee),
        credit_unit_label: None,
        credit_amount: match fee {
            SubscriptionFee::Credit {
                credit_amount,
                quantity,
                ..
            } => Some((credit_amount * rust_decimal::Decimal::from(*quantity)).to_string()),
            _ => None,
        },
    }
}

fn label_fee_unit(
    fee: &mut ComponentFee,
    units: &meteroid_domain::credit_units::CreditUnitsById,
) -> Result<(), Status> {
    if let Some(unit) = &fee.credit_unit {
        let id = CreditUnitId::from_proto(&unit.credit_unit_id)?;
        fee.credit_unit_label = units.get(&id).map(credit_unit_label);
    }
    Ok(())
}

/// The credit unit a usage/capacity overage is billed at, or a credit pack's granted unit (no
/// rate: the pack itself is paid in money), same resolution the dashboard shows.
fn fee_credit_unit_to_grpc(
    fee: &SubscriptionFee,
) -> Option<sub_proto::subscription_fee::FeeCreditUnit> {
    match fee {
        SubscriptionFee::Usage {
            credit_unit: Some(unit),
            ..
        }
        | SubscriptionFee::Capacity {
            credit_unit: Some(unit),
            ..
        } => Some(sub_proto::subscription_fee::FeeCreditUnit {
            credit_unit_id: unit.unit_id.as_proto(),
            code: unit.code.clone(),
            precision: u32::from(unit.precision),
            rate: Some(unit.rate.to_string()),
            name: None,
            plural_name: None,
        }),
        SubscriptionFee::Credit {
            credit_unit: Some(unit),
            ..
        } => Some(sub_proto::subscription_fee::FeeCreditUnit {
            credit_unit_id: unit.unit_id.as_proto(),
            code: unit.code.clone(),
            precision: u32::from(unit.precision),
            rate: None,
            name: None,
            plural_name: None,
        }),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Direction mapping
// ---------------------------------------------------------------------------

/// An upgrade applies at once, unless a minimum commitment holds it to the period's end; any other
/// change is scheduled there.
fn applies_now(preview: &meteroid_domain::subscription_changes::PlanChangePreviewExtended) -> bool {
    preview.change_direction == DomainChangeDirection::Upgrade && preview.immediate_allowed
}

/// What a customer's plan change is, as their portal policy governs it: another option of the
/// plan they are on is never a downgrade to arrange; a move that bills no less is an upgrade.
fn plan_change_action(offer: &CustomerOffer, direction: DomainChangeDirection) -> PortalAction {
    if offer.period_switch {
        PortalAction::SwitchOption
    } else if direction == DomainChangeDirection::Downgrade {
        PortalAction::Downgrade
    } else {
        PortalAction::Upgrade
    }
}

fn map_change_direction(dir: DomainChangeDirection) -> i32 {
    match dir {
        DomainChangeDirection::Upgrade => ChangeDirection::Upgrade.into(),
        DomainChangeDirection::Downgrade => ChangeDirection::Downgrade.into(),
        DomainChangeDirection::Lateral => ChangeDirection::Lateral.into(),
    }
}

fn map_proration_summary(
    summary: &meteroid_domain::subscription_changes::ProrationSummary,
) -> ProrationSummary {
    ProrationSummary {
        credits_total_cents: summary.credits_total_cents,
        charges_total_cents: summary.charges_total_cents,
        net_amount_cents: summary.net_amount_cents,
        arrears_charge_cents: summary.arrears_charge_cents,
        proration_factor: summary.proration_factor,
        days_remaining: summary.days_remaining,
        days_in_period: summary.days_in_period,
        pack_changes: summary
            .pack_changes
            .iter()
            .map(crate::subscriptions::mapping::plan_change::pack_change_to_grpc)
            .collect(),
        due_now: summary.due_now.map(|due| DueNow {
            subtotal_cents: due.subtotal_cents,
            discount_cents: due.discount_cents,
            promotional_credits_cents: due.promotional_credits_cents,
            tax_cents: due.tax_cents,
            total_cents: due.total_cents,
            applied_credits_cents: due.applied_credits_cents,
            amount_due_cents: due.amount_due_cents,
        }),
    }
}

/// Build a wire preview from an add-on amendment preview. The immediate figures
/// come from the taxed adjustment invoice the apply path would issue (`None` for
/// scheduled decreases — no charge now).
fn map_amendment_quantity_preview(
    ext: &meteroid_domain::subscription_amendment::AmendmentPreviewExtended,
    immediate: bool,
    effective_date: chrono::NaiveDate,
    currency: String,
) -> QuantityChangePreview {
    let inv = ext.adjustment_invoice.as_ref();
    QuantityChangePreview {
        change_direction: map_change_direction(ext.change_direction),
        effective_date: effective_date.as_proto(),
        immediate,
        currency,
        immediate_subtotal_cents: inv.map(|i| i.subtotal).unwrap_or(0),
        immediate_tax_cents: inv.map(|i| i.tax_amount).unwrap_or(0),
        immediate_total_cents: inv.map(|i| i.total).unwrap_or(0),
        immediate_amount_due_cents: inv.map(|i| i.amount_due).unwrap_or(0),
        proration: ext.proration.as_ref().map(map_proration_summary),
    }
}

/// Build a wire preview from a seat (slot) update preview. The immediate figures
/// come from the same taxed invoice the apply path bills; a change waiting for the
/// period's end, as the quantity's policies say, bills nothing now.
fn map_slot_quantity_preview(
    preview: &meteroid_domain::slot_transactions::SlotUpdatePreview,
    currency: String,
) -> QuantityChangePreview {
    let immediate = !preview.deferred;
    let inv = preview.adjustment_invoice.as_ref();
    let direction = if preview.delta > 0 {
        DomainChangeDirection::Upgrade
    } else {
        DomainChangeDirection::Downgrade
    };
    let proration = if immediate && preview.delta > 0 && preview.days_total > 0 {
        let charge = inv.map(|i| i.subtotal).unwrap_or(0);
        Some(ProrationSummary {
            credits_total_cents: 0,
            charges_total_cents: charge,
            net_amount_cents: charge,
            arrears_charge_cents: 0,
            proration_factor: preview.days_remaining as f64 / preview.days_total as f64,
            days_remaining: preview.days_remaining.max(0) as u32,
            days_in_period: preview.days_total.max(0) as u32,
            pack_changes: Vec::new(),
            due_now: None,
        })
    } else {
        None
    };
    QuantityChangePreview {
        change_direction: map_change_direction(direction),
        effective_date: preview.effective_at.as_proto(),
        immediate,
        currency,
        immediate_subtotal_cents: inv.map(|i| i.subtotal).unwrap_or(0),
        immediate_tax_cents: inv.map(|i| i.tax_amount).unwrap_or(0),
        immediate_total_cents: inv.map(|i| i.total).unwrap_or(0),
        immediate_amount_due_cents: inv.map(|i| i.amount_due).unwrap_or(0),
        proration,
    }
}

// ---------------------------------------------------------------------------
// Headline fee extraction
// ---------------------------------------------------------------------------

fn fee_type_priority(fee: &SubscriptionFee) -> Option<u8> {
    match fee {
        SubscriptionFee::Rate { .. } => Some(0),
        SubscriptionFee::Slot { .. } => Some(1),
        SubscriptionFee::Capacity { .. } => Some(2),
        _ => None,
    }
}

fn pick_headline_fee(components: &[SubscriptionComponent]) -> Option<ComponentFee> {
    components
        .iter()
        .filter_map(|c| fee_type_priority(&c.fee).map(|p| (p, c)))
        .min_by_key(|(p, _)| *p)
        .map(|(_, c)| map_fee(&c.fee, &c.period))
}

fn pricing_priority(pricing: &Pricing) -> Option<u8> {
    match pricing {
        Pricing::Rate { .. } => Some(0),
        Pricing::Slot { .. } => Some(1),
        Pricing::Capacity { .. } => Some(2),
        _ => None,
    }
}

/// A capacity price's credit unit (overage denomination), resolved against `units` — the
/// catalog fetched for the plan's own prices. `None` for a money-priced capacity fee.
fn price_credit_unit_to_grpc(
    price: &meteroid_domain::prices::Price,
    units: &meteroid_domain::credit_units::CreditUnitsById,
) -> Option<sub_proto::subscription_fee::FeeCreditUnit> {
    let credit_unit = price.credit_unit.as_ref()?;
    let unit = units.get(&credit_unit.unit_id)?;
    Some(sub_proto::subscription_fee::FeeCreditUnit {
        credit_unit_id: unit.id.as_proto(),
        code: unit.code.to_string(),
        precision: u32::from(unit.precision),
        rate: Some(credit_unit.rate.to_string()),
        name: Some(unit.name.clone()),
        plural_name: Some(unit.plural_name.clone()),
    })
}

/// The seat charge a portal request names: the subscription's add-on `add_on_id` when set, else
/// its plan charge `component_id`; refused unless it charges per seat of a quantity.
fn seat_fee_of<'a>(
    details: &'a meteroid_domain::SubscriptionDetails,
    component_id: &str,
    add_on_id: Option<String>,
) -> Result<
    (
        meteroid_domain::slot_transactions::SeatCharge,
        &'a SubscriptionFee,
    ),
    Status,
> {
    use meteroid_domain::slot_transactions::SeatCharge;
    let (charge, fee) = match add_on_id.filter(|id| !id.is_empty()) {
        Some(id) => {
            let add_on_id = AddOnId::from_proto(&id)?;
            let add_on = details
                .add_ons
                .iter()
                .find(|a| a.add_on_id == add_on_id)
                .ok_or_else(|| {
                    PortalSubscriptionApiError::NotFound(format!(
                        "Add-on {add_on_id} not found on this subscription"
                    ))
                })?;
            (SeatCharge::AddOn(add_on_id), &add_on.fee)
        }
        None => {
            let price_component_id =
                common_domain::ids::PriceComponentId::from_proto(component_id)?;
            let component = details
                .price_components
                .iter()
                .find(|c| c.price_component_id == Some(price_component_id))
                .ok_or_else(|| {
                    PortalSubscriptionApiError::NotFound(format!(
                        "Component {price_component_id} not found on this subscription"
                    ))
                })?;
            (SeatCharge::Component(price_component_id), &component.fee)
        }
    };
    match fee {
        SubscriptionFee::Slot {
            quantity_id: Some(_),
            ..
        } => Ok((charge, fee)),
        SubscriptionFee::Capacity { .. } => Err(PortalSubscriptionApiError::InvalidArgument(
            "A usage-levels charge changes level, not quantity".to_string(),
        )
        .into()),
        _ => Err(PortalSubscriptionApiError::InvalidArgument(format!(
            "{charge:?} is not a seat charge"
        ))
        .into()),
    }
}

/// (priority, fee_type, amount, cadence, unit, credit_unit)
type HeadlineCandidate = (
    u8,
    i32,
    String,
    i32,
    Option<String>,
    Option<sub_proto::subscription_fee::FeeCreditUnit>,
);

/// Extract headline fee from a plan's price components for a given currency. `units` resolves a
/// capacity price's credit unit, same as the subscribed-plan headline (`map_fee`) shows it.
fn pick_plan_headline_fee(
    plan: &FullPlan,
    currency: &str,
    units: &meteroid_domain::credit_units::CreditUnitsById,
) -> Option<ComponentFee> {
    let mut candidates: Vec<HeadlineCandidate> = Vec::new();

    for component in &plan.price_components {
        // v2 prices
        for price in &component.prices {
            if price.currency.eq_ignore_ascii_case(currency)
                && let Some(priority) = pricing_priority(&price.pricing)
            {
                let (fee_type, amount, unit) = match &price.pricing {
                    Pricing::Rate { rate } => (prices_proto::FeeType::Rate, rate.to_string(), None),
                    Pricing::Slot { model, .. } => {
                        // The charge's seat label, else its product's name
                        let unit_name = match component.structure() {
                            Some(meteroid_domain::prices::FeeStructure::Slot {
                                unit_name, ..
                            }) => Some(unit_name.clone()),
                            _ => component
                                .product_id
                                .and_then(|pid| plan.products.get(&pid))
                                .map(|p| p.name.clone()),
                        };
                        (
                            prices_proto::FeeType::Slot,
                            model.headline_rate().to_string(),
                            unit_name,
                        )
                    }
                    Pricing::Capacity { rate, .. } => {
                        (prices_proto::FeeType::Capacity, rate.to_string(), None)
                    }
                    _ => continue,
                };
                let credit_unit = price_credit_unit_to_grpc(price, units);
                candidates.push((
                    priority,
                    fee_type.into(),
                    amount,
                    map_billing_period(&price.cadence),
                    unit,
                    credit_unit,
                ));
            }
        }

        // v1 legacy pricing (never credit-priced)
        if let Some(legacy) = &component.legacy_pricing
            && legacy.currency.eq_ignore_ascii_case(currency)
        {
            for (cadence, pricing) in &legacy.pricing_entries {
                if let Some(priority) = pricing_priority(pricing) {
                    let (fee_type, amount, unit) = match pricing {
                        Pricing::Rate { rate } => {
                            (prices_proto::FeeType::Rate, rate.to_string(), None)
                        }
                        Pricing::Slot { model, .. } => {
                            let unit_name = match &legacy.fee_structure {
                                meteroid_domain::prices::FeeStructure::Slot {
                                    unit_name, ..
                                } => Some(unit_name.clone()),
                                _ => None,
                            };
                            (
                                prices_proto::FeeType::Slot,
                                model.headline_rate().to_string(),
                                unit_name,
                            )
                        }
                        Pricing::Capacity { rate, .. } => {
                            (prices_proto::FeeType::Capacity, rate.to_string(), None)
                        }
                        _ => continue,
                    };
                    candidates.push((
                        priority,
                        fee_type.into(),
                        amount,
                        map_billing_period(cadence),
                        unit,
                        None,
                    ));
                }
            }
        }
    }

    candidates
        .into_iter()
        .min_by_key(|(p, _, _, _, _, _)| *p)
        .map(
            |(_, fee_type, amount, cadence, unit, credit_unit)| ComponentFee {
                fee_type,
                amount,
                cadence,
                unit,
                credit_unit_label: credit_unit
                    .as_ref()
                    .and_then(|label| CreditUnitId::from_proto(&label.credit_unit_id).ok())
                    .and_then(|id| units.get(&id))
                    .map(credit_unit_label),
                credit_unit,
                credit_amount: None,
            },
        )
}

/// Why a customer may not self-serve changes to a subscription.
enum SelfServiceRefusal {
    Status,
    PendingChange,
    NotOnOffer,
}

impl SelfServiceRefusal {
    fn message(&self) -> &'static str {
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

#[tonic::async_trait]
impl PortalSubscriptionService for PortalSubscriptionServiceComponents {
    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_details(
        &self,
        request: Request<GetSubscriptionDetailsRequest>,
    ) -> Result<Response<GetSubscriptionDetailsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // Verify customer owns this subscription
        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let policy = self.policies.of(tenant_id, details.subscription.id).await?;
        let can_change_plan = self.can_self_serve(tenant_id, &details).await?
            && [
                PortalAction::Upgrade,
                PortalAction::Downgrade,
                PortalAction::SwitchOption,
            ]
            .iter()
            .any(|action| policy.access(*action) != PortalAccess::Hidden);
        let price_changes = meteroid_store::services::rollouts::pending_price_changes(
            &self.store,
            tenant_id,
            subscription_id,
        )
        .await
        .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let mut headline_fee = pick_headline_fee(&details.price_components);
        self.label_fee_units(tenant_id, headline_fee.iter_mut().collect())
            .await?;

        let online_payment_enabled = self.collects_online(tenant_id, &details).await?;

        let plan_inputs = self
            .services
            .portal_plan_inputs(tenant_id, &[subscription_id])
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .remove(&subscription_id)
            .unwrap_or_default();
        let credit_units = self
            .store
            .get_credit_units_by_ids(
                tenant_id,
                crate::portal::pricing::plan_credit_unit_ids(&plan_inputs),
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let plan_price = crate::portal::pricing::subscription_plan_price(
            &details.subscription.currency,
            details.subscription.period,
            details.subscription.current_period_start,
            &plan_inputs,
            &credit_units,
        )?;

        let trial = self
            .services
            .customer_trial(tenant_id, &details)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .map(portal_trial_to_proto);

        let contract_ends_on = self
            .services
            .contract_ends_on(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .map(|date| date.as_proto());

        let contract = self
            .services
            .get_subscription_term(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let contract = match contract {
            None => None,
            Some(term) => {
                use meteroid_domain::subscription_phases::{MilestoneDue, MilestoneState};
                let milestones = self
                    .services
                    .list_subscription_milestones(tenant_id, subscription_id)
                    .await
                    .map_err(Into::<PortalSubscriptionApiError>::into)?
                    .into_iter()
                    .filter(|m| !matches!(m.state, MilestoneState::Waived { .. }))
                    .map(|m| PortalMilestone {
                        label: m.label,
                        amount_subunit: m.amount_subunit,
                        due_on: match m.due {
                            MilestoneDue::Date { date } => Some(date.as_proto()),
                            MilestoneDue::Signature | MilestoneDue::Event => None,
                        },
                        billed: matches!(m.state, MilestoneState::Billed { .. }),
                    })
                    .collect();
                Some(PortalContract {
                    term_end: term.term_end.as_proto(),
                    auto_renew: term.auto_renew,
                    opt_out_deadline: (term.auto_renew && term.notice_days > 0)
                        .then(|| term.notice_cutoff.as_proto()),
                    milestones,
                })
            }
        };

        let cancel_returns_to = self
            .services
            .cancel_returns_to(tenant_id, details.subscription.plan_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let subscription = SubscriptionDetails {
            cancel_returns_to,
            permissions: Some(meteroid_grpc_mapping::portal_policy::actions_to_proto(
                policy.actions(),
            )),
            contract,
            contract_ends_on,
            trial,
            id: details.subscription.id.as_proto(),
            plan_name: details.subscription.plan_name.clone(),
            plan_id: details.subscription.plan_id.as_proto(),
            plan_version_id: details.subscription.plan_version_id.as_proto(),
            status: format!("{:?}", details.subscription.status),
            current_period_end: details
                .subscription
                .current_period_end
                .map(|d| d.as_proto()),
            headline_fee,
            currency: details.subscription.currency.clone(),
            can_change_plan,
            pending_event: match price_changes.into_iter().next() {
                // A rollout's change reads as the new prices it sets.
                Some(change)
                    if details
                        .pending_events
                        .first()
                        .is_none_or(|e| change.change_ids.contains(&e.id)) =>
                {
                    Some(PendingEvent {
                        id: change
                            .change_ids
                            .first()
                            .map(|id| id.as_proto())
                            .unwrap_or_default(),
                        event_type: PendingEventType::PriceChange.into(),
                        scheduled_date: change.on.as_proto(),
                        new_plan_name: change.plan_name,
                        cancel_reason: None,
                        customer_cancellable: false,
                        amendment_summary: None,
                        price_changes: change
                            .lines
                            .into_iter()
                            .map(|line| PriceChangeLine {
                                name: line.name,
                                current: line.current.map(|d| d.normalize().to_string()),
                                new: line.new.map(|d| d.normalize().to_string()),
                                usage: line.usage,
                            })
                            .collect(),
                    })
                }
                _ => details.pending_events.into_iter().next().map(|e| {
                    let event_type = match e.event_type {
                        ScheduledEventTypeEnum::ApplyPlanChange => PendingEventType::PlanChange,
                        ScheduledEventTypeEnum::CancelSubscription => PendingEventType::Cancel,
                        ScheduledEventTypeEnum::ApplyAmendment
                        | ScheduledEventTypeEnum::ApplyPhase => PendingEventType::Amendment,
                    };
                    let customer_cancellable = e.customer_initiated;
                    let amendment_summary =
                        e.amendment_summary.map(|s| sub_proto::AmendmentSummary {
                            added_component_names: s.added_component_names,
                            removed_component_names: s.removed_component_names,
                            added_add_on_names: s.added_add_on_names,
                            removed_add_on_names: s.removed_add_on_names,
                        });
                    PendingEvent {
                        id: e.id.as_proto(),
                        event_type: event_type.into(),
                        scheduled_date: e.scheduled_date.as_proto(),
                        new_plan_name: e.new_plan_name,
                        cancel_reason: e.cancel_reason,
                        customer_cancellable,
                        amendment_summary,
                        price_changes: Vec::new(),
                    }
                }),
            },
            online_payment_enabled,
            plan_price: Some(plan_price),
            option_name: details.plan_option.as_ref().map(|o| o.name.clone()),
        };

        Ok(Response::new(GetSubscriptionDetailsResponse {
            subscription: Some(subscription),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_available_plans(
        &self,
        request: Request<ListAvailablePlansRequest>,
    ) -> Result<Response<ListAvailablePlansResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        // Look up the full plan to get product_family_id and price_components for headline fee
        let plan = self
            .store
            .get_full_plan(
                details.subscription.plan_id,
                tenant_id,
                meteroid_domain::PlanVersionFilter::Active,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // Only what preview and confirm accept is offered.
        let self_service_plans = if self.can_self_serve(tenant_id, &details).await? {
            self.store
                .list_self_service_plans(
                    tenant_id,
                    plan.plan.product_family_id,
                    listing_currency(&details),
                    details.subscription.plan_id,
                    false,
                )
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?
        } else {
            Vec::new()
        };

        let offer = self.customer_offer(tenant_id, &details).await?;

        // Build available plans list — include the current plan too if it has a rank
        let mut plans: Vec<AvailablePlan> = Vec::new();
        let plan_rank = plan.plan.self_service_rank;

        if let Some(rank) = plan.plan.self_service_rank {
            let version_id = details.subscription.plan_version_id;
            if let Some(available) = self
                .available_plan(tenant_id, &details, &offer, plan, version_id, rank, true)
                .await?
            {
                plans.push(available);
            }
        }

        for sp in self_service_plans {
            let full_plan = self
                .store
                .get_full_plan(
                    sp.plan_id,
                    tenant_id,
                    meteroid_domain::PlanVersionFilter::Active,
                )
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?;
            if let Some(available) = self
                .available_plan(
                    tenant_id,
                    &details,
                    &offer,
                    full_plan,
                    sp.plan_version_id,
                    sp.self_service_rank,
                    false,
                )
                .await?
            {
                plans.push(available);
            }
        }

        // A plan above the current one is an upgrade, below a downgrade: hidden ones are not offered.
        if let Some(current) = plan_rank {
            plans.retain(|p| {
                let hidden = |action| offer.policy.access(action) == PortalAccess::Hidden;
                !(p.self_service_rank > current && hidden(PortalAction::Upgrade)
                    || p.self_service_rank < current && hidden(PortalAction::Downgrade))
            });
        }
        plans.sort_by_key(|p| p.self_service_rank);

        Ok(Response::new(ListAvailablePlansResponse {
            plans,
            period_switch: offer.switches_options(),
            self_serve_downgrade: offer.self_serve_downgrade(),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_plan_change(
        &self,
        request: Request<PreviewPlanChangeRequest>,
    ) -> Result<Response<PreviewPlanChangeResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let new_plan_version_id = PlanVersionId::from_proto(&inner.new_plan_version_id)?;

        // Verify ownership
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let (target, _, cells) = self
            .self_service_target(tenant_id, &details, new_plan_version_id, inner.option)
            .await?;
        let picks = plan_change_levels(
            &details.price_components,
            &cells,
            &level_choices(&inner.levels)?,
        )
        .map_err(|e| PortalSubscriptionApiError::from(Report::new(e)))?;
        let component_params: Vec<_> = picks.iter().map(LevelPick::parameterization).collect();

        // Get target plan name
        let target_plan = self
            .store
            .get_plan_by_version_id(new_plan_version_id, tenant_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // First preview without mode to detect direction cheaply
        let initial_result = self
            .services
            .preview_plan_change(
                subscription_id,
                tenant_id,
                target.clone(),
                component_params.clone(),
                None,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // For upgrades, re-preview with Immediate mode to get proration + correct effective_date
        let result = if applies_now(&initial_result) {
            self.services
                .preview_plan_change(
                    subscription_id,
                    tenant_id,
                    target,
                    component_params,
                    Some(PlanChangeMode::Immediate),
                )
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?
        } else {
            initial_result
        };

        let mut component_changes: Vec<ComponentChangePreview> = Vec::new();
        for c in &result.preview.matched {
            component_changes.push(ComponentChangePreview {
                component_name: c.new_name.clone(),
                is_new: false,
                current_fee: Some(map_fee(&c.current_fee, &c.current_period)),
                new_fee: Some(map_fee(&c.new_fee, &c.new_period)),
            });
        }
        for c in &result.preview.added {
            component_changes.push(ComponentChangePreview {
                component_name: c.name.clone(),
                is_new: true,
                current_fee: None,
                new_fee: Some(map_fee(&c.fee, &c.period)),
            });
        }

        self.label_fee_units(
            tenant_id,
            component_changes
                .iter_mut()
                .flat_map(|change| {
                    change
                        .current_fee
                        .iter_mut()
                        .chain(change.new_fee.iter_mut())
                })
                .collect(),
        )
        .await?;

        let mut proration = result.proration.as_ref().map(map_proration_summary);
        if let Some(proration) = proration.as_mut() {
            self.name_pack_units(tenant_id, &mut proration.pack_changes)
                .await?;
        }

        let levels = self
            .plan_change_levels_proto(tenant_id, &details, &picks, &result.preview)
            .await?;

        Ok(Response::new(PreviewPlanChangeResponse {
            preview: Some(PlanChangePreview {
                effective_date: result.preview.effective_date.as_proto(),
                component_changes,
                change_direction: map_change_direction(result.change_direction),
                proration,
            }),
            new_plan_name: target_plan.plan.name,
            levels,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn confirm_plan_change(
        &self,
        request: Request<ConfirmPlanChangeRequest>,
    ) -> Result<Response<ConfirmPlanChangeResponse>, Status> {
        let tenant_id = request.tenant()?;
        ensure_portal_self_service(self.feature_resolver.as_ref(), &self.store, tenant_id).await?;
        let delegated = request.delegated();
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let new_plan_version_id = PlanVersionId::from_proto(&inner.new_plan_version_id)?;

        // Verify ownership
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let (target, offer, cells) = self
            .self_service_target(tenant_id, &details, new_plan_version_id, inner.option)
            .await?;
        let component_params: Vec<_> = plan_change_levels(
            &details.price_components,
            &cells,
            &level_choices(&inner.levels)?,
        )
        .map_err(|e| PortalSubscriptionApiError::from(Report::new(e)))?
        .iter()
        .map(LevelPick::parameterization)
        .collect();

        // Detect direction to determine mode
        let preview_result = self
            .services
            .preview_plan_change(
                subscription_id,
                tenant_id,
                target.clone(),
                component_params.clone(),
                None,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let direction = preview_result.change_direction;
        self.policies
            .ensure(
                tenant_id,
                details.subscription.id,
                plan_change_action(&offer, direction),
            )
            .await?;

        match direction {
            DomainChangeDirection::Upgrade if applies_now(&preview_result) => {
                if self.collects_online(tenant_id, &details).await? {
                    self.create_plan_change_checkout_response(
                        tenant_id,
                        delegated,
                        subscription_id,
                        target,
                        component_params,
                        &details,
                        direction,
                    )
                    .await
                } else {
                    // Nothing to pay online with: applied now, billed on an invoice.
                    let result = self
                        .services
                        .apply_plan_change_immediate(
                            common_domain::actor::Actor::Customer { id: customer_id },
                            subscription_id,
                            tenant_id,
                            target,
                            component_params,
                        )
                        .await
                        .map_err(Into::<PortalSubscriptionApiError>::into)?;

                    Ok(Response::new(ConfirmPlanChangeResponse {
                        effective_date: result.effective_date.as_proto(),
                        change_direction: map_change_direction(direction),
                        scheduled_event_id: None,
                        invoice_pending: invoice_pending(
                            &details,
                            result.adjustment_invoice_id.is_some()
                                || result.first_invoice_id.is_some(),
                        ),
                        adjustment_invoice_id: result
                            .adjustment_invoice_id
                            .map(|id| id.to_string()),
                        status: PlanChangeStatus::PlanChangeCompleted.into(),
                        checkout_token: None,
                    }))
                }
            }
            DomainChangeDirection::Upgrade
            | DomainChangeDirection::Downgrade
            | DomainChangeDirection::Lateral => {
                let event = self
                    .services
                    .schedule_plan_change(
                        common_domain::actor::Actor::Customer { id: customer_id },
                        subscription_id,
                        tenant_id,
                        target,
                        component_params,
                    )
                    .await
                    .map_err(Into::<PortalSubscriptionApiError>::into)?;

                Ok(Response::new(ConfirmPlanChangeResponse {
                    effective_date: event.scheduled_time.date().as_proto(),
                    change_direction: map_change_direction(direction),
                    scheduled_event_id: Some(event.id.to_string()),
                    adjustment_invoice_id: None,
                    status: PlanChangeStatus::PlanChangeScheduled.into(),
                    checkout_token: None,
                    invoice_pending: false,
                }))
            }
        }
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_scheduled_event(
        &self,
        request: Request<CancelScheduledEventRequest>,
    ) -> Result<Response<CancelScheduledEventResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let event_id = common_domain::ids::ScheduledEventId::from_proto(&inner.event_id)?;

        // Verify ownership
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        self.services
            .cancel_scheduled_event(
                common_domain::actor::Actor::Customer { id: customer_id },
                event_id,
                subscription_id,
                tenant_id,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(CancelScheduledEventResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_subscription(
        &self,
        request: Request<CancelSubscriptionRequest>,
    ) -> Result<Response<CancelSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        // Verify ownership
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }
        self.policies
            .ensure(tenant_id, details.subscription.id, PortalAction::Cancel)
            .await?;

        let effective_at = if inner.at_contract_end {
            let ends_on = self
                .services
                .contract_ends_on(tenant_id, subscription_id)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?
                .ok_or_else(|| {
                    Status::failed_precondition(
                        "The subscription can be cancelled at the end of its billing period",
                    )
                })?;
            CancellationEffectiveAt::Date(ends_on)
        } else {
            CancellationEffectiveAt::EndOfBillingPeriod
        };

        self.services
            .cancel_subscription(
                common_domain::actor::Actor::Customer { id: customer_id },
                subscription_id,
                tenant_id,
                inner.reason,
                effective_at,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // Surface the resulting effective date and, for end-of-period
        // cancellations, the scheduled event id so the customer can un-cancel.
        let refreshed = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let cancel_event = refreshed
            .pending_events
            .into_iter()
            .find(|e| e.event_type == ScheduledEventTypeEnum::CancelSubscription);

        let (effective_date, scheduled_event_id) = match cancel_event {
            Some(e) => (e.scheduled_date.as_proto(), Some(e.id.to_string())),
            None => (common_clock::now().date_naive().as_proto(), None),
        };

        Ok(Response::new(CancelSubscriptionResponse {
            effective_date,
            scheduled_event_id,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_upcoming_invoice(
        &self,
        request: Request<GetUpcomingInvoiceRequest>,
    ) -> Result<Response<GetUpcomingInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let forecast = self
            .services
            .upcoming_invoice_forecast(&details)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let invoice = crate::portal::upcoming::upcoming_invoice_view(
            &self.store,
            &details,
            forecast.invoice_date,
            forecast.content,
            forecast.credit_estimate_shared,
            &forecast.billed_first,
        )
        .await?;

        Ok(Response::new(GetUpcomingInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_available_add_ons(
        &self,
        request: Request<ListAvailableAddOnsRequest>,
    ) -> Result<Response<ListAvailableAddOnsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let plan_version_add_ons = self
            .store
            .list_plan_version_add_ons(details.subscription.plan_version_id, tenant_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if plan_version_add_ons.is_empty() {
            return Ok(Response::new(ListAvailableAddOnsResponse {
                add_ons: vec![],
            }));
        }

        let addon_ids: Vec<AddOnId> = plan_version_add_ons
            .iter()
            .map(|pva| pva.add_on_id)
            .collect();

        let add_ons = self
            .store
            .list_add_ons_by_ids(tenant_id, addon_ids)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let addon_map: HashMap<AddOnId, _> = add_ons.iter().map(|a| (a.id, a)).collect();

        // Build the prices map from enriched add-on data
        let mut prices_map = HashMap::new();
        for addon in &add_ons {
            for price in addon.catalog_prices() {
                prices_map.insert(price.id, price);
            }
        }

        let units = self
            .store
            .get_credit_units_by_ids(
                tenant_id,
                prices_map
                    .values()
                    .flat_map(meteroid_domain::Price::credit_unit_ids)
                    .collect(),
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // Count existing subscription add-ons per add_on_id
        let mut current_quantities: HashMap<AddOnId, i32> = HashMap::new();
        for sa in &details.add_ons {
            *current_quantities.entry(sa.add_on_id).or_insert(0) += sa.quantity;
        }

        let mut result_add_ons = Vec::new();
        for pva in &plan_version_add_ons {
            let Some(addon) = addon_map.get(&pva.add_on_id) else {
                continue;
            };

            if addon.archived_at.is_some() {
                continue;
            }

            let self_serviceable = pva.self_serviceable.unwrap_or(addon.self_serviceable);
            if !self_serviceable {
                continue;
            }

            let max_instances = pva
                .max_instances_per_subscription
                .or(addon.max_instances_per_subscription);
            // Kept at its max too, so the customer can still see and reduce it.
            let current_qty = current_quantities.get(&addon.id).copied().unwrap_or(0);

            // Offered only at a price in the subscription's currency, on its term.
            let Ok(addon) = addon.in_currency(
                &details.subscription.currency,
                Some(details.subscription.period),
            ) else {
                continue;
            };
            let resolved = match addon.resolve_subscription_fee(&prices_map, &units, None) {
                Ok(r) => r,
                Err(_) => continue,
            };

            let mut fee = map_fee(&resolved.fee, &resolved.period);
            label_fee_unit(&mut fee, &units)?;

            result_add_ons.push(AvailableAddOn {
                add_on_id: addon.id.as_proto(),
                name: addon.name.clone(),
                description: addon.description.clone(),
                fee: Some(fee),
                current_quantity: current_qty,
                max_instances,
            });
        }

        Ok(Response::new(ListAvailableAddOnsResponse {
            add_ons: result_add_ons,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn purchase_add_on(
        &self,
        request: Request<PurchaseAddOnRequest>,
    ) -> Result<Response<PurchaseAddOnResponse>, Status> {
        let tenant_id = request.tenant()?;
        let delegated = request.delegated();
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let add_on_id = AddOnId::from_proto(&inner.add_on_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        // Gate self-service eligibility (status, pending events); the portal policy follows.
        self.quantity_self_service(tenant_id, &details).await??;

        // Validate: plan_version_add_on exists
        let plan_version_add_ons = self
            .store
            .list_plan_version_add_ons(details.subscription.plan_version_id, tenant_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let pva = plan_version_add_ons
            .iter()
            .find(|p| p.add_on_id == add_on_id)
            .ok_or_else(|| {
                PortalSubscriptionApiError::NotFound(format!(
                    "Add-on {} not available for this plan",
                    add_on_id
                ))
            })?;

        let addon = self
            .store
            .get_add_on_by_id(tenant_id, add_on_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if addon.archived_at.is_some() {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                "Add-on is archived".to_string(),
            )
            .into());
        }

        let self_serviceable = pva.self_serviceable.unwrap_or(addon.self_serviceable);
        if !self_serviceable {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                "Add-on is not self-serviceable".to_string(),
            )
            .into());
        }

        let addon = addon
            .in_currency(
                &details.subscription.currency,
                Some(details.subscription.period),
            )
            .map_err(|e| match e {
                meteroid_domain::errors::StoreError::InvalidArgument(message) => {
                    PortalSubscriptionApiError::InvalidArgument(message)
                }
                other => PortalSubscriptionApiError::InvalidArgument(other.to_string()),
            })?;

        let max_instances = pva
            .max_instances_per_subscription
            .or(addon.max_instances_per_subscription);
        let current_qty: i32 = details
            .add_ons
            .iter()
            .filter(|sa| sa.add_on_id == add_on_id)
            .map(|sa| sa.quantity)
            .sum();

        if let Some(max) = max_instances
            && current_qty >= max
        {
            return Err(PortalSubscriptionApiError::InvalidArgument(format!(
                "Add-on {} has reached maximum instances ({})",
                addon.name, max
            ))
            .into());
        }

        // Checkout only takes an upfront charge it can collect online; otherwise the add-on is
        // attached now and anything owed is billed on an invoice.
        self.policies
            .ensure(tenant_id, details.subscription.id, PortalAction::BuyAddOns)
            .await?;
        let resolved = self.resolve_addon_fee(tenant_id, &addon).await?;
        if !resolved.fee.has_upfront_charge() || !self.collects_online(tenant_id, &details).await? {
            use meteroid_domain::subscription_add_ons::{
                CreateSubscriptionAddOn, SubscriptionAddOnCustomization,
            };
            use meteroid_domain::subscription_amendment::{
                AddOnChanges, ComponentChanges, SubscriptionAmendment,
            };

            let actor = common_domain::actor::Actor::Customer { id: customer_id };
            let amendment = SubscriptionAmendment {
                apply_mode: PlanChangeMode::Immediate,
                component_changes: ComponentChanges::default(),
                add_on_changes: AddOnChanges {
                    added: vec![CreateSubscriptionAddOn {
                        add_on_id: addon.id,
                        customization: SubscriptionAddOnCustomization::None,
                        quantity: 1,
                    }],
                    edited: vec![],
                    removed: vec![],
                },
            };

            let result = self
                .services
                .apply_amendment_immediate(actor, subscription_id, tenant_id, amendment)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?;

            return Ok(Response::new(PurchaseAddOnResponse {
                status: AddOnPurchaseStatus::AddonPurchaseCompleted.into(),
                checkout_token: None,
                add_on_name: Some(addon.name.clone()),
                invoice_pending: invoice_pending(&details, result.adjustment_invoice_id.is_some()),
            }));
        }

        self.create_addon_purchase_checkout_response(
            tenant_id,
            delegated,
            subscription_id,
            &details,
            &addon,
        )
        .await
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_component_usage(
        &self,
        request: Request<GetSubscriptionComponentUsageRequest>,
    ) -> Result<Response<GetSubscriptionComponentUsageResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let metric_id = BillableMetricId::from_proto(&inner.metric_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let period = meteroid_grpc_mapping::shared::usage::resolve_usage_period(
            inner.start_date.as_ref(),
            inner.end_date.as_ref(),
            &details.subscription,
        )?;

        let usage = self
            .services
            .get_subscription_component_usage(&details, metric_id, period)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(GetSubscriptionComponentUsageResponse {
            data_points: usage
                .data
                .into_iter()
                .map(|point| PortalUsageDataPoint {
                    window_start: point.window_start.to_string(),
                    window_end: point.window_end.to_string(),
                    value: point.value.to_string(),
                    dimensions: point.dimensions,
                })
                .collect(),
            period_start: usage.period.start.as_proto(),
            period_end: usage.period.end.as_proto(),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_adjustable_components(
        &self,
        request: Request<ListAdjustableComponentsRequest>,
    ) -> Result<Response<ListAdjustableComponentsResponse>, Status> {
        use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let can_self_serve = self
            .quantity_self_service(tenant_id, &details)
            .await?
            .is_ok();
        let can_change_level =
            can_self_serve && self.self_service_plan(tenant_id, &details).await?.is_ok();
        // A lower level is the customer's to pick when their policy lets them downgrade.
        let level_downgrade = can_change_level
            && self
                .customer_offer(tenant_id, &details)
                .await?
                .self_serve_downgrade();
        let mut levels = self
            .services
            .list_capacity_levels(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let currency = details.subscription.currency.clone();

        let mut components: Vec<AdjustableComponent> = Vec::new();
        // Charges counting one quantity share its count: it is listed once, by its first charge.
        let mut listed_quantities: Vec<common_domain::ids::ManagedQuantityId> = Vec::new();
        for component in &details.price_components {
            let Some(price_component_id) = component.price_component_id else {
                continue;
            };
            match &component.fee {
                SubscriptionFee::Slot {
                    unit,
                    quantity_id,
                    min_slots,
                    max_slots,
                    initial_slots,
                    ..
                } => {
                    if let Some(quantity) = quantity_id {
                        if listed_quantities.contains(quantity) {
                            continue;
                        }
                        listed_quantities.push(*quantity);
                    }
                    // Live seat count of its quantity; fall back to the fee's initial_slots when
                    // no transactions exist yet.
                    let current = match quantity_id {
                        Some(quantity) => self
                            .store
                            .get_active_slots_value(tenant_id, subscription_id, *quantity, None)
                            .await
                            .map(|v| v as i64)
                            .unwrap_or(*initial_slots as i64),
                        None => *initial_slots as i64,
                    };

                    let scheduled = match quantity_id {
                        Some(quantity) => {
                            scheduled_seats(
                                &self.store,
                                tenant_id,
                                subscription_id,
                                *quantity,
                                current,
                            )
                            .await?
                        }
                        None => None,
                    };
                    components.push(AdjustableComponent {
                        component_id: price_component_id.as_proto(),
                        name: component.name.clone(),
                        kind: "seats".to_string(),
                        current,
                        min: min_slots.map(|m| m as i64),
                        max: max_slots.map(|m| m as i64),
                        unit: Some(unit.clone()),
                        currency: currency.clone(),
                        unit_fee: Some(map_fee(&component.fee, &component.period)),
                        levels: vec![],
                        add_on_id: None,
                        scheduled,
                    });
                }
                SubscriptionFee::Capacity {
                    included,
                    metric_id,
                    ..
                } => {
                    // What its units count, as its metric names them.
                    let unit = details
                        .metrics
                        .iter()
                        .find(|metric| metric.id == *metric_id)
                        .and_then(|metric| metric.unit_plural.clone());
                    // Its levels, when the plan sells several: the customer moves between them
                    // with ChangeLevel (R-135).
                    let cell = levels
                        .iter()
                        .position(|l| l.subscription_component_id == component.id)
                        .map(|i| levels.swap_remove(i))
                        .filter(|cell| cell.levels.len() > 1)
                        .map(|cell| cell.levels)
                        .unwrap_or_default();
                    components.push(AdjustableComponent {
                        component_id: price_component_id.as_proto(),
                        name: component.name.clone(),
                        kind: "capacity".to_string(),
                        current: *included as i64,
                        min: None,
                        max: None,
                        unit,
                        currency: currency.clone(),
                        unit_fee: Some(map_fee(&component.fee, &component.period)),
                        levels: cell
                            .iter()
                            .map(|level| CapacityLevel {
                                price_id: level.price_id.as_proto(),
                                included: level.included,
                                fee: Some(map_fee(
                                    &level_fee(&component.fee, level),
                                    &component.period,
                                )),
                                overage_rate: level.overage_rate.to_string(),
                                current: level.current,
                            })
                            .collect(),
                        add_on_id: None,
                        scheduled: None,
                    });
                }
                _ => continue,
            }
        }

        // Add-ons charging per seat, their quantity not listed by a plan charge already.
        for add_on in &details.add_ons {
            let SubscriptionFee::Slot {
                unit,
                quantity_id: Some(quantity),
                min_slots,
                max_slots,
                initial_slots,
                ..
            } = &add_on.fee
            else {
                continue;
            };
            if listed_quantities.contains(quantity) {
                continue;
            }
            listed_quantities.push(*quantity);
            let current = self
                .store
                .get_active_slots_value(tenant_id, subscription_id, *quantity, None)
                .await
                .map(|v| v as i64)
                .unwrap_or(*initial_slots as i64);
            let scheduled =
                scheduled_seats(&self.store, tenant_id, subscription_id, *quantity, current)
                    .await?;
            components.push(AdjustableComponent {
                component_id: String::new(),
                name: add_on.name.clone(),
                kind: "seats".to_string(),
                current,
                min: min_slots.map(|m| m as i64),
                max: max_slots.map(|m| m as i64),
                unit: Some(unit.clone()),
                currency: currency.clone(),
                unit_fee: Some(map_fee(&add_on.fee, &add_on.period)),
                levels: vec![],
                add_on_id: Some(add_on.add_on_id.as_proto()),
                scheduled,
            });
        }

        self.label_fee_units(
            tenant_id,
            components
                .iter_mut()
                .flat_map(|component| {
                    component.unit_fee.as_mut().into_iter().chain(
                        component
                            .levels
                            .iter_mut()
                            .filter_map(|level| level.fee.as_mut()),
                    )
                })
                .collect(),
        )
        .await?;

        Ok(Response::new(ListAdjustableComponentsResponse {
            components,
            can_self_serve,
            // Reserved for a future per-plan policy flag; downgrades are always
            // allowed (deferred to period end) for now.
            allow_downgrade: true,
            level_downgrade,
            invoices_reviewed: !details.subscription.auto_advance_invoices,
            can_change_level,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn update_add_on_quantity(
        &self,
        request: Request<UpdateAddOnQuantityRequest>,
    ) -> Result<Response<UpdateAddOnQuantityResponse>, Status> {
        use meteroid_domain::subscription_amendment::{
            AddOnChanges, ComponentChanges, EditSubscriptionAddOn, SubscriptionAmendment,
        };

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let add_on_id = AddOnId::from_proto(&inner.add_on_id)?;
        let target = inner.quantity;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        // Gate self-service eligibility (status, pending events); the portal policy follows.
        self.quantity_self_service(tenant_id, &details).await??;

        // Find the live subscription add-on for this add_on_id.
        let sub_add_on = details
            .add_ons
            .iter()
            .find(|sa| sa.add_on_id == add_on_id)
            .ok_or_else(|| {
                PortalSubscriptionApiError::NotFound(format!(
                    "Add-on {} not active on this subscription",
                    add_on_id
                ))
            })?;

        let current: u32 = sub_add_on.quantity.max(0) as u32;
        let action = if target > current {
            PortalAction::BuyAddOns
        } else {
            PortalAction::RemoveAddOns
        };
        self.policies
            .ensure(tenant_id, details.subscription.id, action)
            .await?;

        // Bounds: 0 <= target <= max_instances.
        let plan_version_add_ons = self
            .store
            .list_plan_version_add_ons(details.subscription.plan_version_id, tenant_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let plan_max = plan_version_add_ons
            .iter()
            .find(|p| p.add_on_id == add_on_id)
            .and_then(|pva| pva.max_instances_per_subscription);
        let max_instances = match plan_max {
            Some(max) => Some(max),
            None => {
                self.store
                    .get_add_on_by_id(tenant_id, add_on_id)
                    .await
                    .map_err(Into::<PortalSubscriptionApiError>::into)?
                    .max_instances_per_subscription
            }
        };
        if let Some(max) = max_instances
            && target as i32 > max
        {
            return Err(PortalSubscriptionApiError::InvalidArgument(format!(
                "Quantity {} exceeds the maximum of {} for this add-on",
                target, max
            ))
            .into());
        }

        if target == current {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                "Quantity is unchanged".to_string(),
            )
            .into());
        }

        let actor = common_domain::actor::Actor::Customer { id: customer_id };

        if target > current {
            // Increase: apply immediately, prorated. The adjustment invoice is issued and
            // collected now only if the subscription auto-advances its invoices (R-166).
            let amendment = SubscriptionAmendment {
                apply_mode: PlanChangeMode::Immediate,
                component_changes: ComponentChanges::default(),
                add_on_changes: AddOnChanges {
                    added: vec![],
                    edited: vec![EditSubscriptionAddOn {
                        subscription_add_on_id: sub_add_on.id,
                        quantity: Some(target),
                        customization: None,
                    }],
                    removed: vec![],
                },
            };

            let result = self
                .services
                .apply_amendment_immediate(actor, subscription_id, tenant_id, amendment)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?;

            Ok(Response::new(UpdateAddOnQuantityResponse {
                status: AdjustmentStatus::AdjustmentCompleted.into(),
                effective_date: Some(result.effective_date.as_proto()),
                checkout_token: None,
                scheduled_event_id: None,
                invoice_pending: invoice_pending(&details, result.adjustment_invoice_id.is_some()),
            }))
        } else {
            // Decrease / remove: at period end.
            let add_on_changes = if target == 0 {
                AddOnChanges {
                    added: vec![],
                    edited: vec![],
                    removed: vec![sub_add_on.id],
                }
            } else {
                AddOnChanges {
                    added: vec![],
                    edited: vec![EditSubscriptionAddOn {
                        subscription_add_on_id: sub_add_on.id,
                        quantity: Some(target),
                        customization: None,
                    }],
                    removed: vec![],
                }
            };

            let amendment = SubscriptionAmendment {
                apply_mode: PlanChangeMode::EndOfPeriod,
                component_changes: ComponentChanges::default(),
                add_on_changes,
            };

            let event = self
                .services
                .schedule_amendment(actor, subscription_id, tenant_id, amendment)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?;

            Ok(Response::new(UpdateAddOnQuantityResponse {
                status: AdjustmentStatus::AdjustmentScheduled.into(),
                effective_date: Some(event.scheduled_time.date().as_proto()),
                checkout_token: None,
                scheduled_event_id: Some(event.id.to_string()),
                invoice_pending: false,
            }))
        }
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn update_seats(
        &self,
        request: Request<UpdateSeatsRequest>,
    ) -> Result<Response<UpdateSeatsResponse>, Status> {
        use meteroid_domain::slot_transactions::SlotUpgradeBillingMode;
        use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let target = inner.quantity;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        self.quantity_self_service(tenant_id, &details).await??;

        // Locate the seat charge (a plan charge or an add-on) and its bounds.
        let (charge, fee) = seat_fee_of(&details, &inner.component_id, inner.add_on_id)?;
        let (quantity, min_slots, max_slots) = match fee {
            SubscriptionFee::Slot {
                quantity_id: Some(quantity),
                min_slots,
                max_slots,
                ..
            } => (*quantity, *min_slots, *max_slots),
            _ => unreachable!("seat_fee_of returns a seat fee naming its quantity"),
        };

        // Bounds: min_slots <= target <= max_slots.
        if let Some(min) = min_slots
            && target < min
        {
            return Err(PortalSubscriptionApiError::InvalidArgument(format!(
                "Quantity {} is below the minimum of {} seats",
                target, min
            ))
            .into());
        }
        if let Some(max) = max_slots
            && target > max
        {
            return Err(PortalSubscriptionApiError::InvalidArgument(format!(
                "Quantity {} exceeds the maximum of {} seats",
                target, max
            ))
            .into());
        }

        let current = self
            .store
            .get_active_slots_value(tenant_id, subscription_id, quantity, None)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)? as i64;
        let scheduled =
            scheduled_seats(&self.store, tenant_id, subscription_id, quantity, current).await?;
        let action = seat_target_action(target as i64, current, scheduled.as_ref())?;
        self.policies
            .ensure(tenant_id, details.subscription.id, action)
            .await?;

        // Increases are billed on the prorated adjustment invoice, auto-charged to the saved
        // method (Optimistic, as add-on increases); a count replaces any change still waiting.
        let result = self
            .services
            .update_subscription_slots(
                tenant_id,
                subscription_id,
                charge,
                SeatChange::To(target),
                SlotUpgradeBillingMode::Optimistic,
                common_domain::actor::Actor::Customer { id: customer_id },
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // As the quantity's policies placed it: either direction may wait for the period's end.
        Ok(Response::new(UpdateSeatsResponse {
            status: if result.deferred {
                AdjustmentStatus::AdjustmentScheduled
            } else {
                AdjustmentStatus::AdjustmentCompleted
            }
            .into(),
            effective_date: Some(result.effective_date.as_proto()),
            checkout_token: None,
            scheduled_event_id: None,
            invoice_pending: invoice_pending(&details, result.invoice_id.is_some()),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_add_on_quantity(
        &self,
        request: Request<PreviewAddOnQuantityRequest>,
    ) -> Result<Response<PreviewAddOnQuantityResponse>, Status> {
        use meteroid_domain::subscription_amendment::{
            AddOnChanges, ComponentChanges, EditSubscriptionAddOn, SubscriptionAmendment,
        };

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let add_on_id = AddOnId::from_proto(&inner.add_on_id)?;
        let target = inner.quantity;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }
        self.quantity_self_service(tenant_id, &details).await??;

        let sub_add_on = details
            .add_ons
            .iter()
            .find(|sa| sa.add_on_id == add_on_id)
            .ok_or_else(|| {
                PortalSubscriptionApiError::NotFound(format!(
                    "Add-on {} not active on this subscription",
                    add_on_id
                ))
            })?;
        let current: u32 = sub_add_on.quantity.max(0) as u32;

        if target == current {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                "Quantity is unchanged".to_string(),
            )
            .into());
        }

        let currency = details.subscription.currency.clone();
        let period_end = details.subscription.current_period_end;

        // Build the SAME amendment the apply route uses, so the preview matches the
        // eventual charge exactly. Increases bill now (Immediate); decreases/removals
        // defer to period end (EndOfPeriod, no charge now).
        let (amendment, immediate, effective_date) = if target > current {
            let amendment = SubscriptionAmendment {
                apply_mode: PlanChangeMode::Immediate,
                component_changes: ComponentChanges::default(),
                add_on_changes: AddOnChanges {
                    added: vec![],
                    edited: vec![EditSubscriptionAddOn {
                        subscription_add_on_id: sub_add_on.id,
                        quantity: Some(target),
                        customization: None,
                    }],
                    removed: vec![],
                },
            };
            (amendment, true, common_clock::now().date_naive())
        } else {
            let add_on_changes = if target == 0 {
                AddOnChanges {
                    added: vec![],
                    edited: vec![],
                    removed: vec![sub_add_on.id],
                }
            } else {
                AddOnChanges {
                    added: vec![],
                    edited: vec![EditSubscriptionAddOn {
                        subscription_add_on_id: sub_add_on.id,
                        quantity: Some(target),
                        customization: None,
                    }],
                    removed: vec![],
                }
            };
            let amendment = SubscriptionAmendment {
                apply_mode: PlanChangeMode::EndOfPeriod,
                component_changes: ComponentChanges::default(),
                add_on_changes,
            };
            let eff = period_end.unwrap_or_else(|| common_clock::now().date_naive());
            (amendment, false, eff)
        };

        let ext = self
            .services
            .preview_amendment(subscription_id, tenant_id, amendment)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(PreviewAddOnQuantityResponse {
            preview: Some(map_amendment_quantity_preview(
                &ext,
                immediate,
                effective_date,
                currency,
            )),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_seats(
        &self,
        request: Request<PreviewSeatsRequest>,
    ) -> Result<Response<PreviewSeatsResponse>, Status> {
        use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let target = inner.quantity;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }
        self.quantity_self_service(tenant_id, &details).await??;

        let (charge, fee) = seat_fee_of(&details, &inner.component_id, inner.add_on_id)?;
        let quantity = fee
            .seat_quantity()
            .expect("seat_fee_of returns a seat fee naming its quantity");

        let current = self
            .store
            .get_active_slots_value(tenant_id, subscription_id, quantity, None)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)? as i64;
        let scheduled =
            scheduled_seats(&self.store, tenant_id, subscription_id, quantity, current).await?;
        seat_target_action(target as i64, current, scheduled.as_ref())?;

        let currency = details.subscription.currency.clone();
        if target as i64 == current {
            return Ok(Response::new(PreviewSeatsResponse {
                preview: Some(scheduled_change_withdrawn(currency)),
            }));
        }

        let preview = self
            .services
            .preview_slot_update(tenant_id, subscription_id, charge, SeatChange::To(target))
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(PreviewSeatsResponse {
            preview: Some(map_slot_quantity_preview(&preview, currency)),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_level_change(
        &self,
        request: Request<PreviewLevelChangeRequest>,
    ) -> Result<Response<PreviewLevelChangeResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let target = self
            .level_target(tenant_id, &details, &inner.component_id, &inner.price_id)
            .await?;
        let preview = self
            .services
            .preview_capacity_level_change(
                tenant_id,
                subscription_id,
                target.subscription_component_id,
                target.price_id,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let immediate = preview.apply_mode == PlanChangeMode::Immediate;
        Ok(Response::new(PreviewLevelChangeResponse {
            preview: Some(map_amendment_quantity_preview(
                &preview.preview,
                immediate,
                preview.effective_date,
                details.subscription.currency.clone(),
            )),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn change_level(
        &self,
        request: Request<ChangeLevelRequest>,
    ) -> Result<Response<ChangeLevelResponse>, Status> {
        use meteroid_domain::subscription_amendment::LevelChangeOutcome;

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        self.policies
            .ensure(
                tenant_id,
                details.subscription.id,
                PortalAction::ChangeLevels,
            )
            .await?;
        let target = self
            .level_target(tenant_id, &details, &inner.component_id, &inner.price_id)
            .await?;
        // A higher level is billed now, prorated, on the adjustment invoice collected as the
        // subscription's are; a lower one is scheduled for the period's end (R-135).
        let outcome = self
            .services
            .change_capacity_level(
                common_domain::actor::Actor::Customer { id: customer_id },
                tenant_id,
                subscription_id,
                target.subscription_component_id,
                target.price_id,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(match outcome {
            LevelChangeOutcome::Applied(result) => ChangeLevelResponse {
                status: AdjustmentStatus::AdjustmentCompleted.into(),
                effective_date: Some(result.effective_date.as_proto()),
                scheduled_event_id: None,
                invoice_pending: invoice_pending(&details, result.adjustment_invoice_id.is_some()),
                adjustment_invoice_id: result.adjustment_invoice_id.map(|id| id.to_string()),
            },
            LevelChangeOutcome::Scheduled(event) => ChangeLevelResponse {
                status: AdjustmentStatus::AdjustmentScheduled.into(),
                effective_date: Some(event.scheduled_time.date().as_proto()),
                scheduled_event_id: Some(event.id.to_string()),
                adjustment_invoice_id: None,
                invoice_pending: false,
            },
        }))
    }
}

/// A customer's change billed outside a checkout, on a subscription whose invoices the team
/// finalizes: its invoice is a draft until then (R-166).
fn invoice_pending(details: &meteroid_domain::SubscriptionDetails, invoiced: bool) -> bool {
    invoiced && !details.subscription.auto_advance_invoices
}

/// A usage-levels charge's fee at `level`: its current fee, repriced.
fn level_fee(
    current: &SubscriptionFee,
    level: &meteroid_domain::subscription_amendment::CapacityLevel,
) -> SubscriptionFee {
    match current {
        SubscriptionFee::Capacity {
            metric_id,
            credit_unit,
            ..
        } => SubscriptionFee::Capacity {
            rate: level.rate,
            included: level.included,
            overage_rate: level.overage_rate,
            metric_id: *metric_id,
            credit_unit: credit_unit.clone(),
        },
        other => other.clone(),
    }
}

/// The levels a customer picked for the usage-levels charges of the plan they move to.
fn level_choices(
    levels: &[LevelChoice],
) -> Result<Vec<(common_domain::ids::PriceComponentId, u64)>, Status> {
    levels
        .iter()
        .map(|level| {
            Ok((
                common_domain::ids::PriceComponentId::from_proto(&level.component_id)?,
                level.included,
            ))
        })
        .collect()
}

/// The units of the level the subscription holds of `component`'s product; none when it does not
/// have that charge.
fn held_level(
    current: &[SubscriptionComponent],
    component: &meteroid_domain::price_components::PriceComponent,
) -> Option<u64> {
    let product = component.product_id?;
    current
        .iter()
        .filter(|c| c.product_id == Some(product))
        .find_map(|c| match c.fee {
            SubscriptionFee::Capacity { included, .. } => Some(included),
            _ => None,
        })
}

/// The level a customer asked their usage-levels charge to move to.
struct LevelTarget {
    subscription_component_id: common_domain::ids::SubscriptionPriceComponentId,
    price_id: common_domain::ids::PriceId,
}

impl PortalSubscriptionServiceComponents {
    /// The level `price_id` of the charge `component_id` (its plan component), when the customer
    /// may move to it: their plan is self-serve (a sales-led plan is the account team's), and a
    /// lower level only when their policy lets them downgrade.
    async fn level_target(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
        component_id: &str,
        price_id: &str,
    ) -> Result<LevelTarget, Status> {
        use common_domain::ids::{PriceComponentId, PriceId};

        let price_component_id = PriceComponentId::from_proto(component_id)?;
        let price_id = PriceId::from_proto(price_id)?;

        ensure_portal_self_service(self.feature_resolver.as_ref(), &self.store, tenant_id).await?;
        self.self_service_plan(tenant_id, details)
            .await?
            .map_err(|refusal| {
                Status::from(PortalSubscriptionApiError::FailedPrecondition(
                    match refusal {
                        SelfServiceRefusal::NotOnOffer => refusal.message(),
                        _ => "This subscription cannot change level right now",
                    }
                    .to_string(),
                ))
            })?;

        let cell = self
            .services
            .list_capacity_levels(tenant_id, details.subscription.id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .into_iter()
            .find(|cell| cell.price_component_id == price_component_id)
            .ok_or_else(|| {
                PortalSubscriptionApiError::NotFound(format!(
                    "Component {} has no levels on this subscription",
                    price_component_id
                ))
            })?;
        let level = cell
            .levels
            .iter()
            .find(|level| level.price_id == price_id)
            .ok_or_else(|| {
                PortalSubscriptionApiError::InvalidArgument(
                    "This level is not available to you".to_string(),
                )
            })?;
        if level.included < cell.included {
            self.policies
                .ensure(tenant_id, details.subscription.id, PortalAction::Downgrade)
                .await?;
        }
        Ok(LevelTarget {
            subscription_component_id: cell.subscription_component_id,
            price_id,
        })
    }

    /// The usage-levels charges of the plan a change moves to, each with its levels and the one
    /// the change lands on.
    async fn plan_change_levels_proto(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
        picks: &[LevelPick<'_>],
        preview: &meteroid_domain::subscription_changes::PlanChangePreview,
    ) -> Result<Vec<PlanChangeLevels>, Status> {
        use meteroid_store::repositories::billable_metrics::BillableMetricInterface;

        if picks.is_empty() {
            return Ok(Vec::new());
        }
        // What its units count: the metric of its fee as the change prices it.
        let metric_of = |pick: &LevelPick<'_>| {
            preview
                .matched
                .iter()
                .find(|m| pick.component.product_id == Some(m.product_id))
                .map(|m| &m.new_fee)
                .or_else(|| {
                    preview
                        .added
                        .iter()
                        .find(|a| a.name == pick.component.name)
                        .map(|a| &a.fee)
                })
                .and_then(|fee| match fee {
                    SubscriptionFee::Capacity { metric_id, .. } => Some(*metric_id),
                    _ => None,
                })
        };
        let missing: Vec<BillableMetricId> = picks
            .iter()
            .filter_map(metric_of)
            .filter(|id| !details.metrics.iter().any(|m| m.id == *id))
            .collect();
        let fetched = if missing.is_empty() {
            Vec::new()
        } else {
            self.store
                .find_billable_metrics_by_ids(&missing, tenant_id)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?
        };
        let unit_of = |id: BillableMetricId| {
            details
                .metrics
                .iter()
                .chain(fetched.iter())
                .find(|m| m.id == id)
                .and_then(|m| m.unit_plural.clone())
        };
        Ok(picks
            .iter()
            .map(|pick| PlanChangeLevels {
                component_id: pick.component.id.as_proto(),
                name: pick.component.name.clone(),
                unit: metric_of(pick).and_then(unit_of),
                levels: pick
                    .levels
                    .iter()
                    .filter_map(|price| match &price.pricing {
                        Pricing::Capacity {
                            rate,
                            included,
                            overage_rate,
                        } => Some(CapacityLevel {
                            price_id: price.id.as_proto(),
                            included: *included,
                            fee: Some(ComponentFee {
                                fee_type: prices_proto::FeeType::Capacity.into(),
                                amount: rate.to_string(),
                                cadence: map_billing_period(&price.cadence),
                                unit: None,
                                credit_unit: None,
                                credit_unit_label: None,
                                credit_amount: None,
                            }),
                            overage_rate: overage_rate.to_string(),
                            current: *included == pick.included,
                        }),
                        _ => None,
                    })
                    .collect(),
                held: held_level(&details.price_components, pick.component),
            })
            .collect())
    }

    /// Whether the subscription's payment can be taken online now: checkout is offered only then.
    async fn collects_online(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<bool, Status> {
        self.services
            .collects_online(
                tenant_id,
                details.subscription.payment_methods_config.as_ref(),
                &details.customer,
            )
            .await
            .map_err(|e| PortalSubscriptionApiError::from(e).into())
    }

    /// Whether the customer may change quantities (seats, add-ons), else the refusal to return:
    /// the portal's self-service, an active subscription and no change pending, whether or not
    /// its plan is on offer, unless it is a custom plan. Its portal policy is checked apart.
    async fn quantity_self_service(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<Result<(), Status>, Status> {
        if let Err(refused) =
            ensure_portal_self_service(self.feature_resolver.as_ref(), &self.store, tenant_id).await
        {
            return Ok(Err(refused));
        }
        let refused = |refusal: SelfServiceRefusal| -> Status {
            PortalSubscriptionApiError::FailedPrecondition(refusal.message().to_string()).into()
        };
        if let Err(refusal) = self.self_service_open(tenant_id, details).await? {
            return Ok(Err(refused(refusal)));
        }
        // A custom plan was negotiated: its quantities are the account team's, whatever policy.
        let plan = self
            .store
            .get_plan(
                details.subscription.plan_id,
                tenant_id,
                meteroid_domain::PlanVersionFilter::Active,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        Ok(
            if plan.plan.plan_type == meteroid_domain::enums::PlanTypeEnum::Custom {
                Err(refused(SelfServiceRefusal::NotOnOffer))
            } else {
                Ok(())
            },
        )
    }

    /// Whether the customer may self-serve a plan change: as [`Self::quantity_self_service`],
    /// and its plan has a self-service rank (sales-led/custom plans are the account team's).
    async fn can_self_serve(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<bool, Status> {
        if ensure_portal_self_service(self.feature_resolver.as_ref(), &self.store, tenant_id)
            .await
            .is_err()
        {
            return Ok(false);
        }
        Ok(self.self_service_plan(tenant_id, details).await?.is_ok())
    }

    /// What a customer's plan change moves to: a self-serve plan of the family sold in their
    /// currency, or another option of their own plan, always an option offered to them. Returns
    /// the offer read for it, and the target's components narrowed to the cells it lands on.
    async fn self_service_target(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
        new_plan_version_id: PlanVersionId,
        asked_option: Option<String>,
    ) -> Result<
        (
            PlanTarget,
            CustomerOffer,
            Vec<meteroid_domain::price_components::PriceComponent>,
        ),
        Status,
    > {
        let plan = self
            .self_service_plan(tenant_id, details)
            .await?
            .map_err(|refusal| {
                Status::from(PortalSubscriptionApiError::FailedPrecondition(
                    refusal.message().to_string(),
                ))
            })?;
        let mut offer = self.customer_offer(tenant_id, details).await?;
        let asked = crate::plans::mapping::plans::option_ref_from_proto(asked_option);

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
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?;
            let Some(target) = offered
                .iter()
                .find(|p| p.plan_version_id == new_plan_version_id)
            else {
                return Err(PortalSubscriptionApiError::InvalidArgument(
                    "This plan is not available to switch to".to_string(),
                )
                .into());
            };
            let target = self
                .store
                .get_plan(
                    target.plan_id,
                    tenant_id,
                    meteroid_domain::PlanVersionFilter::Active,
                )
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?;
            if let Err(refusal) = admits(target.plan.eligibility.as_ref(), details) {
                return Err(PortalSubscriptionApiError::FailedPrecondition(refusal).into());
            }
        }

        // The option the change lands on is always one offered to the customer in their
        // currency: the one asked, else their own, never one priced elsewhere.
        let components = {
            use meteroid_store::repositories::price_components::PriceComponentInterfaceAuto;
            self.store
                .list_price_components(new_plan_version_id, tenant_id)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?
        };
        let target_plan = self
            .store
            .get_plan_by_version_id(new_plan_version_id, tenant_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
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
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let current = current_alias(details);
        let offered = offered_options(&offer, current, same_version, &options, &components, free);
        let option = match &asked {
            Some(asked) => {
                let option = resolve_option(&options, Some(asked)).map_err(|_| {
                    Status::from(PortalSubscriptionApiError::InvalidArgument(
                        "This option is not available to you".to_string(),
                    ))
                })?;
                offered.iter().copied().find(|o| o.id == option.id)
            }
            None => kept_option(&offered, current),
        };
        let Some(option) = option else {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                if offered.is_empty() || asked.is_none() {
                    "This plan is not available to you"
                } else {
                    "This option is not available to you"
                }
                .to_string(),
            )
            .into());
        };
        let switches = current != Some(option.alias.as_str());
        if same_version && !switches {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                "This is your current plan".to_string(),
            )
            .into());
        }
        // A move to another option of the plan they are on.
        offer.period_switch = same_version && switches;
        let mut cells = components;
        pricing_of(option, &offer.currency).narrow(&mut cells);
        Ok((
            PlanTarget {
                version: new_plan_version_id,
                // By alias: a plan-change checkout keeps it as text.
                option: Some(PlanOptionRef::Alias(option.alias.clone())),
                prices: Vec::new(),
            },
            offer,
            cells,
        ))
    }

    /// What the customer may do with the subscription, and its currency plans are priced in.
    async fn customer_offer(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<CustomerOffer, Status> {
        Ok(CustomerOffer {
            policy: self.policies.of(tenant_id, details.subscription.id).await?,
            currency: details.subscription.currency.clone(),
            period_switch: false,
        })
    }

    /// `catalog` as the customer may move to it: a price per option offered in their currency.
    /// None when it is not offered, except their current plan, then priced as they pay it.
    #[allow(clippy::too_many_arguments)]
    async fn available_plan(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
        offer: &CustomerOffer,
        catalog: FullPlan,
        plan_version_id: PlanVersionId,
        rank: i32,
        is_current: bool,
    ) -> Result<Option<AvailablePlan>, Status> {
        let period = details.subscription.period;
        let free = meteroid_domain::price_components::bills_nothing(
            &catalog.price_components,
            catalog.version.minimum.is_some(),
        );
        let currency = self
            .services
            .plan_change_currency(&details.subscription, plan_version_id, None)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let offer = &CustomerOffer {
            currency: currency.clone(),
            ..offer.clone()
        };
        let current = current_alias(details);
        let offered: Vec<PlanOption> = offered_options(
            offer,
            current,
            is_current,
            &catalog.version.options,
            &catalog.price_components,
            free,
        )
        .into_iter()
        .cloned()
        .collect();
        let eligible = admits(catalog.plan.eligibility.as_ref(), details).is_ok();
        if (offered.is_empty() || !eligible) && !is_current {
            return Ok(None);
        }
        let metrics = self
            .services
            .portal_billable_metrics(
                tenant_id,
                &crate::portal::pricing::plan_metric_ids(&catalog),
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let mut options = Vec::with_capacity(offered.len());
        for option in &offered {
            let mut priced = catalog.clone();
            pricing_of(option, &currency).narrow(&mut priced.price_components);
            let units = self.plan_credit_units(tenant_id, &priced).await?;
            let price = crate::portal::pricing::plan_price(
                &priced,
                &currency,
                headline_cadence(&priced.price_components, period),
                &units,
                &metrics,
            )?;
            options.push(AvailableOption {
                id: option.id.as_proto(),
                name: option.name.clone(),
                alias: option.alias.clone(),
                price: Some(price),
                is_current: is_current && current == Some(option.alias.as_str()),
                currency: currency.clone(),
            });
        }

        // The plan's own price: in their option when offered, else its first; a current plan not
        // offered in their currency is priced as they pay it.
        let offered_refs: Vec<&PlanOption> = offered.iter().collect();
        let shown: Option<PlanOption> = kept_option(&offered_refs, current)
            .or_else(|| {
                current.and_then(|alias| catalog.version.options.iter().find(|o| o.alias == alias))
            })
            .cloned();
        let mut plan = catalog;
        if let Some(shown) = &shown {
            pricing_of(shown, &currency).narrow(&mut plan.price_components);
        }
        let units = self.plan_credit_units(tenant_id, &plan).await?;
        let headline_fee = pick_plan_headline_fee(&plan, &currency, &units);
        let price = crate::portal::pricing::plan_price(
            &plan,
            &currency,
            headline_cadence(&plan.price_components, period),
            &units,
            &metrics,
        )?;
        Ok(Some(AvailablePlan {
            plan_id: plan.plan.id.as_proto(),
            plan_version_id: plan_version_id.as_proto(),
            plan_name: plan.plan.name.clone(),
            description: plan.plan.description.clone(),
            self_service_rank: rank,
            is_current,
            headline_fee,
            price: Some(price),
            options,
        }))
    }

    /// The subscription's plan when the customer may self-serve it, else why not.
    async fn self_service_plan(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<Result<meteroid_domain::Plan, SelfServiceRefusal>, Status> {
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
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(if plan.plan.self_service_rank.is_some() {
            Ok(plan.plan)
        } else {
            Err(SelfServiceRefusal::NotOnOffer)
        })
    }

    /// Whether the subscription is open to the customer's changes: active, no change pending.
    async fn self_service_open(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<Result<(), SelfServiceRefusal>, Status> {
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
            &self.store,
            tenant_id,
            details.subscription.id,
        )
        .await
        .map_err(Into::<PortalSubscriptionApiError>::into)?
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

    /// Refuses to complete a plan-change or add-on checkout (only the customer starts one, here)
    /// when what starting it checked no longer holds: the portal's self-service, the subscription
    /// open to their changes, the plan change still offered, and their portal policy.
    pub(crate) async fn ensure_checkout_allowed(
        &self,
        tenant_id: common_domain::ids::TenantId,
        session: &meteroid_domain::checkout_sessions::CheckoutSession,
    ) -> Result<(), Status> {
        use meteroid_domain::checkout_sessions::CheckoutType as DomainCheckoutType;

        if !matches!(
            session.checkout_type,
            DomainCheckoutType::PlanChange | DomainCheckoutType::AddonPurchase
        ) || !session.can_complete()
        {
            return Ok(());
        }
        let subscription_id = session
            .subscription_id
            .ok_or_else(|| Status::internal("Checkout session has no linked subscription"))?;
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if session.checkout_type == DomainCheckoutType::AddonPurchase {
            self.quantity_self_service(tenant_id, &details).await??;
            self.policies
                .ensure(tenant_id, subscription_id, PortalAction::BuyAddOns)
                .await?;
            return Ok(());
        }

        ensure_portal_self_service(self.feature_resolver.as_ref(), &self.store, tenant_id).await?;
        let new_plan_version_id = session
            .subscription_plan_version_id()
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let (target, offer, _) = self
            .self_service_target(
                tenant_id,
                &details,
                new_plan_version_id,
                session.option.clone(),
            )
            .await?;
        let direction = self
            .services
            .preview_plan_change(
                subscription_id,
                tenant_id,
                target,
                session.component_params(),
                None,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .change_direction;
        self.policies
            .ensure(
                tenant_id,
                subscription_id,
                plan_change_action(&offer, direction),
            )
            .await?;
        Ok(())
    }

    /// Creates a checkout session for add-on purchase and returns the appropriate response.
    async fn create_addon_purchase_checkout_response(
        &self,
        tenant_id: common_domain::ids::TenantId,
        delegated: bool,
        subscription_id: SubscriptionId,
        details: &meteroid_domain::SubscriptionDetails,
        addon: &meteroid_domain::add_ons::AddOn,
    ) -> Result<Response<PurchaseAddOnResponse>, tonic::Status> {
        use meteroid_domain::checkout_sessions::{
            CheckoutType as DomainCheckoutType, CreateCheckoutSession,
        };
        use meteroid_domain::subscription_add_ons::{
            CreateSubscriptionAddOn, CreateSubscriptionAddOns, SubscriptionAddOnCustomization,
        };
        use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;

        let session_input = CreateCheckoutSession {
            tenant_id,
            customer_id: details.subscription.customer_id,
            plan_version_id: details.subscription.plan_version_id,
            billing_start_date: None,
            billing_day_anchor: None,
            net_terms: None,
            offer: Default::default(),
            trial: Default::default(),
            end_date: None,
            auto_advance_invoices: true,
            charge_automatically: true,
            invoice_memo: None,
            purchase_order: None,
            payment_methods_config: details.subscription.payment_methods_config.clone(),
            components: None,
            add_ons: Some(CreateSubscriptionAddOns {
                add_ons: vec![CreateSubscriptionAddOn {
                    add_on_id: addon.id,
                    customization: SubscriptionAddOnCustomization::None,
                    quantity: 1,
                }],
            }),
            coupon_code: None,
            coupon_ids: vec![],
            expires_in_hours: Some(24),
            metadata: None,
            checkout_type: DomainCheckoutType::AddonPurchase,
            subscription_id: Some(subscription_id),
            change_date: Some(common_clock::now().date_naive()),
            success_url: None,
            cancel_url: None,
            option: None,
            resource_id: None,
        };

        let session = self
            .store
            .create_checkout_session(session_input)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let token = self
            .store
            .checkout_portal_token(tenant_id, session.id, delegated)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(PurchaseAddOnResponse {
            status: AddOnPurchaseStatus::AddonPurchaseCheckoutRequired.into(),
            checkout_token: Some(token),
            add_on_name: Some(addon.name.clone()),
            invoice_pending: false,
        }))
    }

    /// Names each fee's credit unit as the customer reads it; its code is internal.
    /// The customer reads a credit unit by its names, never its code.
    async fn name_pack_units(
        &self,
        tenant_id: common_domain::ids::TenantId,
        lines: &mut [sub_proto::PlanChangePackLine],
    ) -> Result<(), Status> {
        let ids = lines
            .iter()
            .filter_map(|line| line.credit_unit.as_ref())
            .map(|unit| CreditUnitId::from_proto(&unit.credit_unit_id))
            .collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Ok(());
        }
        let units = self
            .store
            .get_credit_units_by_ids(tenant_id, ids)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        for unit in lines
            .iter_mut()
            .filter_map(|line| line.credit_unit.as_mut())
        {
            if let Some(found) = units.get(&CreditUnitId::from_proto(&unit.credit_unit_id)?) {
                unit.name = Some(found.name.clone());
                unit.plural_name = Some(found.plural_name.clone());
            }
        }
        Ok(())
    }

    async fn label_fee_units(
        &self,
        tenant_id: common_domain::ids::TenantId,
        fees: Vec<&mut ComponentFee>,
    ) -> Result<(), Status> {
        let ids = fees
            .iter()
            .filter_map(|fee| fee.credit_unit.as_ref())
            .map(|unit| CreditUnitId::from_proto(&unit.credit_unit_id))
            .collect::<Result<Vec<_>, _>>()?;
        if ids.is_empty() {
            return Ok(());
        }
        let units = self
            .store
            .get_credit_units_by_ids(tenant_id, ids)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        for fee in fees {
            label_fee_unit(fee, &units)?;
        }
        Ok(())
    }

    /// The credit units a plan's own prices reference, for resolving a capacity price's
    /// overage denomination (code/precision) when the plan has not been subscribed to yet.
    async fn plan_credit_units(
        &self,
        tenant_id: common_domain::ids::TenantId,
        plan: &FullPlan,
    ) -> Result<meteroid_domain::credit_units::CreditUnitsById, Status> {
        let ids: Vec<_> = plan
            .price_components
            .iter()
            .flat_map(|c| c.credit_unit_ids())
            .collect();
        Ok(self
            .store
            .get_credit_units_by_ids(tenant_id, ids)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?)
    }

    /// Resolves an enriched add-on's subscription fee using its own structure and
    /// eagerly-loaded price, so callers can inspect the fee (e.g. whether it bills up front).
    async fn resolve_addon_fee(
        &self,
        tenant_id: common_domain::ids::TenantId,
        addon: &meteroid_domain::add_ons::AddOn,
    ) -> Result<meteroid_domain::price_components::ResolvedFee, tonic::Status> {
        let mut prices_map = HashMap::new();

        if let Some(price) = &addon.price {
            prices_map.insert(addon.price_id, price.clone());
        }

        let units = self
            .store
            .get_credit_units_by_ids(
                tenant_id,
                addon
                    .price
                    .iter()
                    .flat_map(meteroid_domain::Price::credit_unit_ids)
                    .collect(),
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        addon
            .resolve_subscription_fee(&prices_map, &units, None)
            .map_err(|e| PortalSubscriptionApiError::InvalidArgument(e.to_string()).into())
    }

    /// Creates a checkout session for plan change and returns the appropriate response.
    #[allow(clippy::too_many_arguments)]
    async fn create_plan_change_checkout_response(
        &self,
        tenant_id: common_domain::ids::TenantId,
        delegated: bool,
        subscription_id: SubscriptionId,
        target: PlanTarget,
        component_params: Vec<ComponentParameterization>,
        details: &meteroid_domain::SubscriptionDetails,
        direction: DomainChangeDirection,
    ) -> Result<Response<ConfirmPlanChangeResponse>, tonic::Status> {
        let session = self
            .services
            .create_plan_change_checkout_session_with(
                tenant_id,
                subscription_id,
                target,
                component_params,
                details.subscription.customer_id,
                details.subscription.payment_methods_config.clone(),
                common_clock::now().date_naive(),
                None,
                None,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let token = self
            .store
            .checkout_portal_token(tenant_id, session.id, delegated)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let today = common_clock::now().date_naive();

        Ok(Response::new(ConfirmPlanChangeResponse {
            effective_date: today.as_proto(),
            change_direction: map_change_direction(direction),
            scheduled_event_id: None,
            adjustment_invoice_id: None,
            status: PlanChangeStatus::PlanChangeCheckoutRequired.into(),
            checkout_token: Some(token),
            invoice_pending: false,
        }))
    }
}

/// What a customer may move to: their subscription's policy and their currency's prices.
#[derive(Clone)]
struct CustomerOffer {
    policy: meteroid_domain::portal_policy::PortalPolicy,
    /// The subscription's currency: a plan change keeps it, unless provisional (ADR-0028).
    currency: String,
    /// Whether the change resolved moves to another option of the same plan.
    period_switch: bool,
}

impl CustomerOffer {
    /// Other options of a plan are offered unless switching is hidden.
    fn switches_options(&self) -> bool {
        self.policy.access(PortalAction::SwitchOption) != PortalAccess::Hidden
    }

    fn self_serve_downgrade(&self) -> bool {
        self.policy.allows(PortalAction::Downgrade)
    }
}

/// The currency the plans a subscription may move to are listed in: its own, fixed; a
/// provisional one (ADR-0028) its customer's, else any.
fn listing_currency(details: &meteroid_domain::SubscriptionDetails) -> Option<&str> {
    if details.subscription.currency_provisional {
        details.customer.currency.as_deref()
    } else {
        Some(details.subscription.currency.as_str())
    }
}

/// The alias of the option the subscription bought; none for one made before options.
fn current_alias(details: &meteroid_domain::SubscriptionDetails) -> Option<&str> {
    details
        .plan_option
        .as_ref()
        .map(|option| option.alias.as_str())
}

fn pricing_of(option: &PlanOption, currency: &str) -> OptionPricing {
    OptionPricing::new(option.id, currency)
}

/// The options of a plan offered in the customer's currency: every one sold there when they may
/// switch, else only the one a change keeps them on. Empty: not offered. A hidden option never
/// is, but the one they are on of their own plan (`own`). A plan billing nothing (`free`) sells
/// all its options in every currency (ADR-0028).
fn offered_options<'a>(
    offer: &CustomerOffer,
    current: Option<&str>,
    own: bool,
    options: &'a [PlanOption],
    components: &[meteroid_domain::price_components::PriceComponent],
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
fn kept_option<'a>(offered: &[&'a PlanOption], current: Option<&str>) -> Option<&'a PlanOption> {
    current
        .and_then(|alias| offered.iter().copied().find(|o| o.alias == alias))
        .or_else(|| offered.first().copied())
}

/// The period a plan's price reads on: the shortest its fixed recurring fees bill on, else the
/// subscription's.
fn headline_cadence(
    components: &[meteroid_domain::price_components::PriceComponent],
    fallback: BillingPeriodEnum,
) -> BillingPeriodEnum {
    components
        .iter()
        .flat_map(|c| c.prices.iter())
        .filter(|p| !cadence_free(&p.pricing))
        .map(|p| p.cadence)
        .min()
        .unwrap_or(fallback)
}

/// Whether the customer may get a plan of `rule` by themselves.
fn admits(
    rule: Option<&meteroid_domain::eligibility::Eligibility>,
    details: &meteroid_domain::SubscriptionDetails,
) -> Result<(), String> {
    let Some(rule) = rule else {
        return Ok(());
    };
    let facts = meteroid_domain::eligibility::CustomerFacts::of(&details.customer);
    meteroid_domain::eligibility::check(rule, &facts).map_err(|e| e.message())
}

fn portal_trial_to_proto(
    trial: meteroid_domain::trials::CustomerTrial,
) -> meteroid_grpc::meteroid::portal::subscription::v1::PortalTrial {
    use meteroid_grpc::meteroid::portal::subscription::v1::{
        PortalAfterTrial, PortalAfterTrialAmount, PortalTrial, PortalTrialInvoice,
    };
    PortalTrial {
        ends_on: trial.ends_on.as_proto(),
        status: crate::subscriptions::trial::status_to_proto(trial.status) as i32,
        after_trial: trial.after_trial.map(|after| PortalAfterTrial {
            currency: after.currency,
            starts_on: after.starts_on.as_proto(),
            recurring: after
                .recurring
                .into_iter()
                .map(|entry| PortalAfterTrialAmount {
                    amount: entry.amount,
                    interval: crate::domain_mapping::billing_period::to_proto(entry.period) as i32,
                })
                .collect(),
        }),
        has_payment_method: trial.has_payment_method,
        payment_method: trial.payment_method,
        ended_on: trial.ended_on.map(|on| on.as_proto()),
        invoice_to_pay: trial.invoice_to_pay.map(|invoice| PortalTrialInvoice {
            invoice_id: invoice.invoice_id.as_proto(),
            invoice_number: invoice.invoice_number,
            amount_due: invoice.amount_due,
            currency: invoice.currency,
            due_date: invoice.due_at.map(|at| at.date().as_proto()),
        }),
    }
}

/// The count the seat changes of `quantity` waiting for their day (a decrease at the period's
/// end) leave from the last of them, and that day; None when none waits.
/// The policy action a seat count needs, counted from the seats held now. Back to that count, it
/// withdraws the change waiting, which needs what the change reversed would.
fn seat_target_action(
    target: i64,
    current: i64,
    scheduled: Option<&ScheduledSeats>,
) -> Result<PortalAction, Status> {
    let reference = match (target == current, scheduled) {
        (false, _) => current,
        (true, Some(scheduled)) => scheduled.count,
        (true, None) => {
            return Err(PortalSubscriptionApiError::InvalidArgument(
                "Seat count is unchanged".to_string(),
            )
            .into());
        }
    };
    Ok(if target > reference {
        PortalAction::AddSeats
    } else {
        PortalAction::RemoveSeats
    })
}

/// Withdrawing a waiting seat change: nothing billed, in force at once.
fn scheduled_change_withdrawn(currency: String) -> QuantityChangePreview {
    QuantityChangePreview {
        change_direction: map_change_direction(DomainChangeDirection::Lateral),
        effective_date: common_clock::now().date_naive().as_proto(),
        immediate: true,
        currency,
        immediate_subtotal_cents: 0,
        immediate_tax_cents: 0,
        immediate_total_cents: 0,
        immediate_amount_due_cents: 0,
        proration: None,
    }
}

async fn scheduled_seats(
    store: &meteroid_store::Store,
    tenant_id: common_domain::ids::TenantId,
    subscription_id: SubscriptionId,
    quantity: common_domain::ids::ManagedQuantityId,
    current: i64,
) -> Result<Option<ScheduledSeats>, Status> {
    use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;

    let now = common_clock::now().naive_utc();
    let last = store
        .list_slot_transactions(
            tenant_id,
            subscription_id,
            Some(quantity),
            Some(meteroid_domain::SlotTransactionStatusEnum::Active),
        )
        .await
        .map_err(Into::<PortalSubscriptionApiError>::into)?
        .into_iter()
        .filter(|row| row.delta != 0 && row.invoice_id.is_none() && row.effective_at > now)
        .map(|row| row.effective_at)
        .max();
    let Some(at) = last else {
        return Ok(None);
    };
    let count = store
        .get_active_slots_value(tenant_id, subscription_id, quantity, Some(at))
        .await
        .map_err(Into::<PortalSubscriptionApiError>::into)? as i64;
    Ok((count != current).then(|| ScheduledSeats {
        count,
        effective_date: at.date().as_proto(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meteroid_domain::subscription_changes::{
        PlanChangePreview as DomainPreview, PlanChangePreviewExtended,
    };

    fn preview(
        direction: DomainChangeDirection,
        immediate_allowed: bool,
    ) -> PlanChangePreviewExtended {
        PlanChangePreviewExtended {
            preview: DomainPreview {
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
        assert!(applies_now(&preview(DomainChangeDirection::Upgrade, true)));
        assert!(!applies_now(&preview(
            DomainChangeDirection::Upgrade,
            false
        )));
        assert!(!applies_now(&preview(
            DomainChangeDirection::Downgrade,
            true
        )));
        assert!(!applies_now(&preview(DomainChangeDirection::Lateral, true)));
    }
}
