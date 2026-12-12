//! Phase terms and templates (ADR 0015, ADR 0023) between the store and the gRPC API: the phases
//! module's services and a creation's own phases.
use std::str::FromStr;

use common_domain::ids::{
    AddOnId, ManagedQuantityId, PlanOptionId, PlanVersionId, PriceComponentId, ProductId,
    SubscriptionPriceComponentId,
};
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::scheduled_events::PhaseSeats;
use meteroid_domain::subscription_phases::{
    PhaseAddOn, PhaseComponent, PhaseMinimum, PhasePlan, PhaseProduct, PhasePromotion, PhaseTerms,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
use meteroid_domain::{ComponentParameterization, ComponentParameters};
use meteroid_grpc::meteroid::api::subscriptionphases::v1 as proto;
use rust_decimal::Decimal;
use tonic::Status;

use crate::fee_structures::{fee_structure_from_proto, fee_structure_to_proto};
use crate::grants::{grant_definition_from_proto, grant_definition_to_proto};
use crate::price_inputs::{price_entry_from_proto, price_entry_to_proto};

fn decimal(value: &str, what: &str) -> Result<Decimal, Status> {
    Decimal::from_str(value.trim())
        .map_err(|_| Status::invalid_argument(format!("invalid {what} {value}")))
}

fn optional_decimal(value: Option<&str>, what: &str) -> Result<Option<Decimal>, Status> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(|value| decimal(value, what))
        .transpose()
}

pub fn minimum_to_proto(minimum: PhaseMinimum) -> proto::PhaseMinimum {
    use proto::phase_minimum::Mode;
    match minimum {
        PhaseMinimum::Kept => proto::PhaseMinimum::default(),
        PhaseMinimum::Ended => proto::PhaseMinimum {
            mode: Mode::Ended.into(),
            ..Default::default()
        },
        PhaseMinimum::Amount {
            amount_subunit,
            products,
        } => proto::PhaseMinimum {
            mode: Mode::Amount.into(),
            amount_subunit,
            product_ids: products.iter().map(|id| id.as_proto()).collect(),
        },
    }
}

pub fn minimum_from_proto(minimum: Option<proto::PhaseMinimum>) -> Result<PhaseMinimum, Status> {
    use proto::phase_minimum::Mode;
    let Some(minimum) = minimum else {
        return Ok(PhaseMinimum::Kept);
    };
    Ok(match minimum.mode() {
        Mode::Kept => PhaseMinimum::Kept,
        Mode::Ended => PhaseMinimum::Ended,
        Mode::Amount => {
            if minimum.amount_subunit <= 0 {
                return Err(Status::invalid_argument("a minimum is above zero"));
            }
            PhaseMinimum::Amount {
                amount_subunit: minimum.amount_subunit,
                products: minimum
                    .product_ids
                    .iter()
                    .map(ProductId::from_proto)
                    .collect::<Result<Vec<_>, _>>()?,
            }
        }
    })
}

pub fn period_name(period: &BillingPeriodEnum) -> &'static str {
    match period {
        BillingPeriodEnum::Monthly => "MONTHLY",
        BillingPeriodEnum::Quarterly => "QUARTERLY",
        BillingPeriodEnum::Semiannual => "SEMIANNUAL",
        BillingPeriodEnum::Annual => "ANNUAL",
    }
}

pub fn period_from_proto(value: &str) -> Result<BillingPeriodEnum, Status> {
    match value {
        "MONTHLY" => Ok(BillingPeriodEnum::Monthly),
        "QUARTERLY" => Ok(BillingPeriodEnum::Quarterly),
        "SEMIANNUAL" => Ok(BillingPeriodEnum::Semiannual),
        "ANNUAL" => Ok(BillingPeriodEnum::Annual),
        other => Err(Status::invalid_argument(format!(
            "invalid billing period {other}"
        ))),
    }
}

fn plan_to_proto(plan: PhasePlan) -> proto::PhasePlan {
    proto::PhasePlan {
        plan_version_id: plan.plan_version_id.as_proto(),
        option: plan.option,
        component_params: plan
            .component_params
            .into_iter()
            .map(|param| proto::PhaseComponentParams {
                component_id: param.component_id.as_proto(),
                initial_slot_count: param.parameters.initial_slot_count,
                billing_period: param
                    .parameters
                    .billing_period
                    .map(|period| period_name(&period).to_string()),
                committed_capacity: param.parameters.committed_capacity,
            })
            .collect(),
    }
}

pub fn plan_from_proto(plan: proto::PhasePlan) -> Result<PhasePlan, Status> {
    Ok(PhasePlan {
        plan_version_id: PlanVersionId::from_proto(&plan.plan_version_id)?,
        option: plan.option.filter(|alias| !alias.trim().is_empty()),
        component_params: plan
            .component_params
            .into_iter()
            .map(|param| {
                Ok(ComponentParameterization {
                    component_id: PriceComponentId::from_proto(&param.component_id)?,
                    parameters: ComponentParameters {
                        initial_slot_count: param.initial_slot_count,
                        billing_period: param
                            .billing_period
                            .as_deref()
                            .map(period_from_proto)
                            .transpose()?,
                        committed_capacity: param.committed_capacity,
                    },
                })
            })
            .collect::<Result<Vec<_>, Status>>()?,
        name: None,
    })
}

fn component_to_proto(component: PhaseComponent) -> proto::PhaseComponent {
    proto::PhaseComponent {
        lineage_id: component
            .lineage
            .map(|lineage| lineage.as_proto())
            .unwrap_or_default(),
        price: component.price.map(|p| p.to_string()).unwrap_or_default(),
        name: component.name,
        plan_component_id: component.plan_component.map(|id| id.as_proto()),
        list_rate: component.list_rate.map(|rate| rate.to_string()),
        product: component.product.map(|product| proto::PhaseProduct {
            product_id: product
                .product_id
                .map(|id| id.as_proto())
                .unwrap_or_default(),
            fee_structure: Some(fee_structure_to_proto(product.fee_structure)),
            new_product_name: product.new_product_name,
        }),
        price_entry: component.price_entry.as_ref().map(price_entry_to_proto),
        removed: component.removed,
        start_fee: component.start_fee,
        cells: component
            .cells
            .into_iter()
            .map(|cell| proto::PhaseCell {
                option_id: cell.option.as_proto(),
                currency: cell.currency,
                price: Some(price_entry_to_proto(&cell.price)),
            })
            .collect(),
    }
}

fn component_from_proto(component: proto::PhaseComponent) -> Result<PhaseComponent, Status> {
    Ok(PhaseComponent {
        lineage: (!component.lineage_id.is_empty())
            .then(|| SubscriptionPriceComponentId::from_proto(&component.lineage_id))
            .transpose()?,
        plan_component: component
            .plan_component_id
            .as_deref()
            .map(PriceComponentId::from_proto)
            .transpose()?,
        product: component
            .product
            .map(|product| {
                Ok::<_, Status>(PhaseProduct {
                    product_id: (!product.product_id.trim().is_empty())
                        .then(|| ProductId::from_proto(&product.product_id))
                        .transpose()?,
                    fee_structure: fee_structure_from_proto(product.fee_structure.ok_or_else(
                        || Status::invalid_argument("a charge a phase adds says how it bills"),
                    )?)?,
                    new_product_name: product
                        .new_product_name
                        .filter(|name| !name.trim().is_empty()),
                })
            })
            .transpose()?,
        start_fee: component
            .start_fee
            .map(|fee| fee.trim().to_string())
            .filter(|fee| !fee.is_empty()),
        price: optional_decimal(Some(component.price.as_str()), "price")?,
        price_entry: component
            .price_entry
            .map(price_entry_from_proto)
            .transpose()?,
        fee: None,
        list_rate: optional_decimal(component.list_rate.as_deref(), "list rate")?,
        cells: component
            .cells
            .into_iter()
            .map(|cell| {
                Ok(meteroid_domain::subscription_phases::PhaseCell {
                    option: PlanOptionId::from_proto(&cell.option_id)?,
                    currency: cell.currency.trim().to_ascii_uppercase(),
                    price: price_entry_from_proto(
                        cell.price
                            .ok_or_else(|| Status::invalid_argument("a cell has a price"))?,
                    )?,
                })
            })
            .collect::<Result<Vec<_>, Status>>()?,
        removed: component.removed,
        name: component.name.filter(|name| !name.trim().is_empty()),
    })
}

fn add_on_to_proto(add_on: PhaseAddOn) -> proto::PhaseAddOn {
    proto::PhaseAddOn {
        add_on_id: add_on.add_on_id.as_proto(),
        quantity: add_on.quantity,
        price: add_on.price.map(|p| p.to_string()),
        price_entry: add_on.price_entry.as_ref().map(price_entry_to_proto),
        list_rate: add_on.list_rate.map(|rate| rate.to_string()),
        free: add_on.free,
        removed: add_on.removed,
        name: add_on.name,
    }
}

fn add_on_from_proto(add_on: proto::PhaseAddOn) -> Result<PhaseAddOn, Status> {
    Ok(PhaseAddOn {
        add_on_id: AddOnId::from_proto(&add_on.add_on_id)?,
        quantity: add_on.quantity.max(1),
        price: optional_decimal(add_on.price.as_deref(), "price")?,
        price_entry: add_on.price_entry.map(price_entry_from_proto).transpose()?,
        fee: None,
        list_rate: optional_decimal(add_on.list_rate.as_deref(), "list rate")?,
        free: add_on.free,
        removed: add_on.removed,
        name: None,
    })
}

pub fn promotion_to_proto(promotion: PhasePromotion) -> proto::PhasePromotion {
    use meteroid_grpc::meteroid::api::offers::v1::grant_new::Definition;
    use proto::phase_promotion::Definition as Phase;
    proto::PhasePromotion {
        definition: match grant_definition_to_proto(&promotion.definition) {
            Definition::Discount(discount) => Some(Phase::Discount(discount)),
            Definition::Credit(credit) => Some(Phase::Credit(credit)),
            Definition::Entitlement(entitlement) => Some(Phase::Entitlement(entitlement)),
            Definition::AddOn(_) => None,
        },
        months: promotion.months,
    }
}

fn promotion_from_proto(promotion: proto::PhasePromotion) -> Result<PhasePromotion, Status> {
    use meteroid_grpc::meteroid::api::offers::v1::grant_new::Definition;
    use proto::phase_promotion::Definition as Phase;
    let definition = match promotion
        .definition
        .ok_or_else(|| Status::invalid_argument("a promotion gives a discount, credit or access"))?
    {
        Phase::Discount(discount) => Definition::Discount(discount),
        Phase::Credit(credit) => Definition::Credit(credit),
        Phase::Entitlement(entitlement) => Definition::Entitlement(entitlement),
    };
    Ok(PhasePromotion {
        definition: grant_definition_from_proto(definition)?,
        months: promotion.months,
    })
}

pub fn terms_to_proto(terms: PhaseTerms) -> proto::PhaseTerms {
    proto::PhaseTerms {
        components: terms
            .components
            .into_iter()
            .map(component_to_proto)
            .collect(),
        min_seats: terms
            .min_seats
            .into_iter()
            .map(|seats| proto::PhaseSeats {
                quantity_id: seats.quantity_id.as_proto(),
                slots: seats.slots,
                code: seats.code,
            })
            .collect(),
        minimum: Some(minimum_to_proto(terms.minimum)),
        prorated: terms.prorated,
        plan: terms.plan.map(plan_to_proto),
        add_ons: terms.add_ons.into_iter().map(add_on_to_proto).collect(),
        promotions: terms
            .promotions
            .into_iter()
            .map(promotion_to_proto)
            .collect(),
    }
}

pub fn terms_from_proto(terms: proto::PhaseTerms) -> Result<PhaseTerms, Status> {
    Ok(PhaseTerms {
        components: terms
            .components
            .into_iter()
            .map(component_from_proto)
            .collect::<Result<_, _>>()?,
        add_ons: terms
            .add_ons
            .into_iter()
            .map(add_on_from_proto)
            .collect::<Result<_, _>>()?,
        promotions: terms
            .promotions
            .into_iter()
            .map(promotion_from_proto)
            .collect::<Result<_, _>>()?,
        min_seats: terms
            .min_seats
            .into_iter()
            .map(|seats| {
                Ok(PhaseSeats {
                    quantity_id: ManagedQuantityId::from_proto(&seats.quantity_id)?,
                    code: String::new(),
                    slots: seats.slots,
                })
            })
            .collect::<Result<_, Status>>()?,
        minimum: minimum_from_proto(terms.minimum)?,
        plan: terms.plan.map(plan_from_proto).transpose()?,
        prorated: terms.prorated,
    })
}

pub fn template_to_proto(template: PlanPhaseTemplate) -> proto::PlanPhaseTemplate {
    proto::PlanPhaseTemplate {
        offset_months: template.offset_months,
        label: template.label,
        terms: Some(terms_to_proto(template.terms)),
    }
}

pub fn template_from_proto(
    template: proto::PlanPhaseTemplate,
) -> Result<PlanPhaseTemplate, Status> {
    Ok(PlanPhaseTemplate {
        offset_months: template.offset_months,
        label: template.label.filter(|label| !label.trim().is_empty()),
        terms: terms_from_proto(template.terms.unwrap_or_default())?,
    })
}

pub fn quote_term_to_proto(
    term: meteroid_domain::subscription_phases::QuoteTerm,
) -> proto::QuoteTerm {
    proto::QuoteTerm {
        term_months: term.term_months,
        auto_renew: term.auto_renew,
        renewal_months: term.renewal_months,
        notice_days: term.notice_days,
        uplift_percent: term.uplift_percent.map(|p| p.normalize().to_string()),
        cancellation: Some(cancellation_to_proto(term.cancellation)),
    }
}

pub fn quote_term_from_proto(
    term: proto::QuoteTerm,
) -> Result<meteroid_domain::subscription_phases::QuoteTerm, Status> {
    let uplift_percent = term
        .uplift_percent
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.parse::<rust_decimal::Decimal>()
                .map_err(|_| Status::invalid_argument(format!("Invalid uplift percent {p}")))
        })
        .transpose()?;
    Ok(meteroid_domain::subscription_phases::QuoteTerm {
        term_months: term.term_months,
        auto_renew: term.auto_renew,
        renewal_months: term.renewal_months,
        notice_days: term.notice_days,
        uplift_percent,
        cancellation: term
            .cancellation
            .map(cancellation_from_proto)
            .transpose()?
            .unwrap_or_default(),
    })
}

pub fn cancellation_to_proto(
    cancellation: meteroid_domain::subscription_phases::Cancellation,
) -> proto::Cancellation {
    use proto::cancellation::{AtTermEnd, Policy, WithFee, with_fee::Fee};
    let policy = match cancellation {
        meteroid_domain::subscription_phases::Cancellation::Anytime => {
            Policy::Anytime(proto::cancellation::Anytime {})
        }
        meteroid_domain::subscription_phases::Cancellation::AtTermEnd => {
            Policy::AtTermEnd(AtTermEnd {})
        }
        meteroid_domain::subscription_phases::Cancellation::WithFee { fee } => {
            Policy::WithFee(WithFee {
                fee: Some(match fee {
                    meteroid_domain::subscription_phases::TerminationFee::Fixed {
                        amount_subunit,
                    } => Fee::FixedSubunit(amount_subunit),
                    meteroid_domain::subscription_phases::TerminationFee::Remaining { percent } => {
                        Fee::RemainingPercent(percent.normalize().to_string())
                    }
                }),
            })
        }
    };
    proto::Cancellation {
        policy: Some(policy),
    }
}

pub fn cancellation_from_proto(
    cancellation: proto::Cancellation,
) -> Result<meteroid_domain::subscription_phases::Cancellation, Status> {
    use proto::cancellation::{Policy, with_fee::Fee};
    Ok(match cancellation.policy {
        None | Some(Policy::Anytime(_)) => {
            meteroid_domain::subscription_phases::Cancellation::Anytime
        }
        Some(Policy::AtTermEnd(_)) => meteroid_domain::subscription_phases::Cancellation::AtTermEnd,
        Some(Policy::WithFee(with_fee)) => {
            meteroid_domain::subscription_phases::Cancellation::WithFee {
                fee: match with_fee.fee {
                    Some(Fee::FixedSubunit(amount_subunit)) => {
                        meteroid_domain::subscription_phases::TerminationFee::Fixed {
                            amount_subunit,
                        }
                    }
                    Some(Fee::RemainingPercent(percent)) => {
                        meteroid_domain::subscription_phases::TerminationFee::Remaining {
                            percent: Decimal::from_str(&percent).map_err(|_| {
                                Status::invalid_argument(format!("invalid percent {percent}"))
                            })?,
                        }
                    }
                    None => return Err(Status::invalid_argument("a termination fee is required")),
                },
            }
        }
    })
}

pub fn milestone_to_proto(
    milestone: &meteroid_domain::subscription_phases::QuoteMilestone,
) -> proto::Milestone {
    proto::Milestone {
        label: milestone.label.clone(),
        amount_subunit: milestone.amount_subunit,
        due: Some(milestone_due_to_proto(milestone.due)),
    }
}

pub fn milestone_due_to_proto(
    due: meteroid_domain::subscription_phases::MilestoneDue,
) -> proto::milestone::Due {
    use meteroid_domain::subscription_phases::MilestoneDue;
    use proto::milestone::{Due, Event, Signature};
    match due {
        MilestoneDue::Signature => Due::OnSignature(Signature {}),
        MilestoneDue::Date { date } => Due::OnDate(date.to_string()),
        MilestoneDue::Event => Due::OnEvent(Event {}),
    }
}
