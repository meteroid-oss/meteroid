//! A plan's recurring price as the portal shows it, from its price components (never MRR).
use chrono::NaiveDate;
use common_domain::ids::{BillableMetricId, CreditUnitId, ProductId};
use common_utils::decimals::ToSubunit;
use meteroid_domain::BillableMetric;
use meteroid_domain::constants::Currencies;
use meteroid_domain::credit_units::{CreditUnit, CreditUnitsById};
use meteroid_domain::enums::{BillingPeriodEnum, SubscriptionFeeBillingPeriod};
use meteroid_domain::plans::FullPlan;
use meteroid_domain::portal_credit::PortalPlanInputs;
use meteroid_domain::price_components::UsagePricingModel;
use meteroid_domain::price_components::{CreditExpiry, CreditRollover, fixed_quantity_amount};
use meteroid_domain::prices::FeeStructure;
use meteroid_domain::prices::Pricing;
use meteroid_domain::subscription_components::{SubscriptionFee, SubscriptionFeeInterface};
use meteroid_domain::subscription_coupons::AppliedCouponDetailed;
use meteroid_grpc::meteroid::api::billablemetrics::v1::MetricUnitLabel;
use meteroid_grpc::meteroid::api::subscriptions::v1 as sub_proto;
use meteroid_grpc::meteroid::portal::subscription::v1::{
    CreditRolloverTerms, CreditTerm, IncludedCredit, PlanDiscount, PlanPrice, RecurringAmount,
    UsageRates,
};
use meteroid_grpc::meteroid::portal::wallets::v1::CreditUnitLabel;
use meteroid_store::services::invoice_lines::discount::apply_discounts;
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};
use tonic::Status;

pub fn cadence_to_proto(period: SubscriptionFeeBillingPeriod) -> i32 {
    match period {
        SubscriptionFeeBillingPeriod::OneTime => sub_proto::SubscriptionFeeBillingPeriod::OneTime,
        SubscriptionFeeBillingPeriod::Monthly => sub_proto::SubscriptionFeeBillingPeriod::Monthly,
        SubscriptionFeeBillingPeriod::Quarterly => {
            sub_proto::SubscriptionFeeBillingPeriod::Quarterly
        }
        SubscriptionFeeBillingPeriod::Semiannual => {
            sub_proto::SubscriptionFeeBillingPeriod::Semiannual
        }
        SubscriptionFeeBillingPeriod::Annual => sub_proto::SubscriptionFeeBillingPeriod::Yearly,
    }
    .into()
}

pub fn credit_unit_label(unit: &CreditUnit) -> CreditUnitLabel {
    CreditUnitLabel {
        code: unit.code.as_str().to_owned(),
        name: unit.name.clone(),
        plural_name: unit.plural_name.clone(),
        symbol: unit.symbol.clone(),
        precision: u32::from(unit.precision),
    }
}

fn to_minor(amount: Decimal, precision: u8) -> Result<i64, Status> {
    amount
        .to_subunit_opt(precision)
        .ok_or_else(|| Status::out_of_range("a plan amount exceeds the supported range"))
}

fn credit_term(expiry: CreditExpiry) -> CreditTerm {
    match expiry {
        CreditExpiry::Day(days) => CreditTerm {
            days: Some(days),
            ..Default::default()
        },
        CreditExpiry::Month(months) => CreditTerm {
            months: Some(months),
            ..Default::default()
        },
        CreditExpiry::BillingPeriod => CreditTerm {
            period_end: true,
            ..Default::default()
        },
    }
}

/// A credit pack's terms, independent of whether it comes from a plan price or a subscription.
struct Pack<'a> {
    price: Decimal,
    credit: Decimal,
    unit: Option<&'a CreditUnit>,
    expiry: Option<CreditExpiry>,
    rollover: Option<&'a CreditRollover>,
    /// The names of the charges the credit pays; empty pays for any.
    pays_for: Vec<String>,
}

/// The names `pays_for` reads as, among `named` charges: sorted, each once. A product no charge
/// bills is left out, since the credit pays nothing of it here.
fn charge_names(pays_for: &[ProductId], named: &HashMap<ProductId, String>) -> Vec<String> {
    let mut names: Vec<String> = pays_for
        .iter()
        .filter_map(|id| named.get(id).cloned())
        .collect();
    names.sort();
    names.dedup();
    names
}

struct Builder {
    currency: String,
    precision: u8,
    cadence: SubscriptionFeeBillingPeriod,
    /// In minor units, each line rounded as an invoice bills it.
    amount: i64,
    others: Vec<(SubscriptionFeeBillingPeriod, i64)>,
    credits: Vec<IncludedCredit>,
    usage_based: bool,
    usage: UsageCollector,
}

/// The per-unit rates of a plan's usage. Rates of different metrics' units, or in different
/// denominations, are not comparable: the range is then left out.
#[derive(Default)]
struct UsageCollector {
    rates: Vec<Decimal>,
    metrics: HashSet<BillableMetricId>,
    unit_sizes: HashSet<u64>,
    denominations: HashSet<Option<CreditUnitId>>,
    names: HashMap<BillableMetricId, String>,
    unit_labels: HashMap<BillableMetricId, MetricUnitLabel>,
}

impl UsageCollector {
    fn add(
        &mut self,
        metric_id: BillableMetricId,
        metric: Option<&BillableMetric>,
        model: &UsagePricingModel,
        credit_unit: Option<CreditUnitId>,
    ) {
        let factor = metric
            .and_then(|metric| metric.unit_conversion_factor)
            .and_then(|factor| u64::try_from(factor).ok())
            .filter(|factor| *factor > 0)
            .unwrap_or(1);
        let (rates, block) = match model {
            UsagePricingModel::PerUnit { rate } => (vec![*rate], 1),
            UsagePricingModel::Tiered { tiers, block_size }
            | UsagePricingModel::Volume { tiers, block_size } => (
                tiers.iter().map(|tier| tier.rate).collect(),
                (*block_size).unwrap_or(1).max(1),
            ),
            UsagePricingModel::Package { block_size, rate } => (vec![*rate], (*block_size).max(1)),
            UsagePricingModel::DimensionRates(rates) => (
                rates.rates.iter().map(|rate| rate.rate).collect(),
                // Rates per 1M units read per 1M.
                rust_decimal::prelude::ToPrimitive::to_u64(&rates.unit_size)
                    .filter(|size| *size > 0)
                    .unwrap_or(1),
            ),
            // No rate per unit to show: a share of an amount, or the price each event carries.
            UsagePricingModel::RateCard { .. }
            | UsagePricingModel::Percentage { .. }
            | UsagePricingModel::Dynamic => (Vec::new(), 1),
        };
        self.rates.extend(rates);
        self.metrics.insert(metric_id);
        self.unit_sizes.insert(factor.saturating_mul(block));
        self.denominations.insert(credit_unit);
        if let Some(metric) = metric {
            self.names.insert(metric_id, metric.name.clone());
            if let Some(label) = crate::billablemetrics::mapping::metric::unit_label_to_server(
                metric.unit_singular.clone(),
                metric.unit_plural.clone(),
            ) {
                self.unit_labels.insert(metric_id, label);
            }
        }
    }

    fn build(self, currency: &str, units: &CreditUnitsById) -> Option<UsageRates> {
        let [unit_size] = self.unit_sizes.into_iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let [denomination] = self.denominations.into_iter().collect::<Vec<_>>()[..] else {
            return None;
        };
        let min = self.rates.iter().min()?;
        let max = self.rates.iter().max()?;
        let credit_unit = match denomination {
            Some(id) => Some(units.get(&id)?),
            None => None,
        };
        let (metric_name, unit_label) = match self.metrics.into_iter().collect::<Vec<_>>()[..] {
            [metric] => (
                self.names.get(&metric).cloned(),
                self.unit_labels.get(&metric).cloned(),
            ),
            _ => (None, None),
        };
        Some(UsageRates {
            min_rate: min.normalize().to_string(),
            max_rate: max.normalize().to_string(),
            currency: credit_unit
                .map_or_else(|| currency.to_owned(), |unit| unit.code.as_str().to_owned()),
            credit_unit: credit_unit.map(credit_unit_label),
            metric_name,
            unit_size,
            unit_label,
        })
    }
}

impl Builder {
    fn new(currency: &str, cadence: SubscriptionFeeBillingPeriod) -> Result<Self, Status> {
        let precision = Currencies::resolve_currency_precision(currency)
            .ok_or_else(|| Status::internal(format!("unknown currency {currency}")))?;
        Ok(Self {
            currency: currency.to_owned(),
            precision,
            cadence,
            amount: 0,
            others: Vec::new(),
            credits: Vec::new(),
            usage_based: false,
            usage: UsageCollector::default(),
        })
    }

    fn add(
        &mut self,
        cadence: SubscriptionFeeBillingPeriod,
        amount: Decimal,
    ) -> Result<(), Status> {
        if cadence == SubscriptionFeeBillingPeriod::OneTime {
            return Ok(());
        }
        let amount = to_minor(amount, self.precision)?;
        if cadence == self.cadence {
            self.amount = self.amount.saturating_add(amount);
        } else if let Some((_, total)) = self.others.iter_mut().find(|(c, _)| *c == cadence) {
            *total = total.saturating_add(amount);
        } else {
            self.others.push((cadence, amount));
        }
        Ok(())
    }

    fn add_pack(
        &mut self,
        cadence: SubscriptionFeeBillingPeriod,
        pack: Pack,
    ) -> Result<(), Status> {
        if cadence == SubscriptionFeeBillingPeriod::OneTime {
            return Ok(());
        }
        self.add(cadence, pack.price)?;
        let credit_precision = pack.unit.map_or(self.precision, |unit| unit.precision);
        let rollover = pack
            .rollover
            .map(|rollover| {
                Ok::<_, Status>(CreditRolloverTerms {
                    max_amount: rollover
                        .max_amount
                        .map(|max| to_minor(max, credit_precision))
                        .transpose()?,
                    expiry: Some(credit_term(rollover.expiry)),
                })
            })
            .transpose()?;
        self.credits.push(IncludedCredit {
            amount: to_minor(pack.credit, credit_precision)?,
            currency: pack.unit.map_or_else(
                || self.currency.clone(),
                |unit| unit.code.as_str().to_owned(),
            ),
            credit_unit: pack.unit.map(credit_unit_label),
            cadence: cadence_to_proto(cadence),
            purchased: pack.price > Decimal::ZERO,
            expiry: pack.expiry.map(credit_term),
            rollover,
            pays_for: pack.pays_for,
        });
        Ok(())
    }

    fn build(
        self,
        minimum: Option<i64>,
        coupons: &[AppliedCouponDetailed],
        period: Option<(NaiveDate, NaiveDate)>,
        units: &CreditUnitsById,
    ) -> Result<PlanPrice, Status> {
        let list_amount = self.amount;
        let (amount, discounts) = apply_discounts(list_amount, &self.currency, coupons, period);
        Ok(PlanPrice {
            amount,
            list_amount: (!discounts.is_empty()).then_some(list_amount),
            discounts: discounts
                .into_iter()
                .map(|discount| PlanDiscount {
                    code: discount.code,
                    percentage: discount.percentage.map(|pct| pct.normalize().to_string()),
                    amount: discount.amount_minor,
                })
                .collect(),
            other_cadences: self
                .others
                .into_iter()
                .map(|(cadence, amount)| RecurringAmount {
                    amount,
                    cadence: cadence_to_proto(cadence),
                })
                .collect(),
            usage_rates: self.usage.build(&self.currency, units),
            currency: self.currency,
            cadence: cadence_to_proto(self.cadence),
            included_credits: self.credits,
            usage_based: self.usage_based,
            minimum,
        })
    }
}

fn resolve_unit(
    units: &CreditUnitsById,
    id: Option<common_domain::ids::CreditUnitId>,
) -> Result<Option<&CreditUnit>, Status> {
    id.map(|id| {
        units
            .get(&id)
            .ok_or_else(|| Status::internal(format!("credit unit {id} is not loaded")))
    })
    .transpose()
}

/// The subscription's own price: its components and add-ons as they stand, seats in use and its
/// minimum, its coupons as they discount the period from `period_start` (R-089).
pub fn subscription_plan_price(
    currency: &str,
    period: BillingPeriodEnum,
    period_start: NaiveDate,
    inputs: &PortalPlanInputs,
    units: &CreditUnitsById,
) -> Result<PlanPrice, Status> {
    let mut builder = Builder::new(currency, period.as_subscription_billing_period())?;
    let named: HashMap<ProductId, String> = inputs
        .components
        .iter()
        .filter_map(|c| c.product_id.map(|id| (id, c.name.clone())))
        .collect();
    // An add-on bills its fee once per instance bought, a seat fee by the seats held.
    let fees = inputs
        .components
        .iter()
        .map(|c| (&c.fee, c.period, Decimal::ONE))
        .chain(
            inputs
                .add_ons
                .iter()
                .map(|a| (&a.fee, a.period, a.instance_quantity())),
        );
    for (fee, cadence, instances) in fees {
        match fee {
            SubscriptionFee::Rate { rate } => builder.add(cadence, rate * instances)?,
            SubscriptionFee::Recurring {
                rate,
                quantity,
                model,
                ..
            } => builder.add(
                cadence,
                fixed_quantity_amount(*rate, Decimal::from(*quantity), model.as_ref()) * instances,
            )?,
            SubscriptionFee::Slot {
                quantity_id,
                model,
                initial_slots,
                ..
            } => {
                // The seats its quantity holds, shared by every charge counting it.
                let seats = quantity_id
                    .and_then(|quantity| inputs.slots.get(&quantity).copied())
                    .unwrap_or(*initial_slots);
                builder.add(cadence, model.exact_amount(Decimal::from(seats)))?;
            }
            SubscriptionFee::Capacity { rate, .. } => {
                builder.usage_based = true;
                builder.add(cadence, rate * instances)?;
            }
            // A pack granted once at start is not part of the recurring price, like a one-time fee.
            SubscriptionFee::Credit { once: true, .. } => {}
            SubscriptionFee::Credit {
                rate,
                quantity,
                credit_amount,
                expiry,
                credit_unit,
                rollover,
                once: false,
                pays_for,
            } => builder.add_pack(
                cadence,
                Pack {
                    price: rate * Decimal::from(*quantity) * instances,
                    credit: credit_amount * Decimal::from(*quantity) * instances,
                    unit: resolve_unit(units, credit_unit.as_ref().map(|unit| unit.unit_id))?,
                    expiry: *expiry,
                    rollover: rollover.as_ref(),
                    pays_for: charge_names(pays_for, &named),
                },
            )?,
            SubscriptionFee::Usage {
                metric_id,
                model,
                credit_unit,
            } => {
                builder.usage_based = true;
                builder.usage.add(
                    *metric_id,
                    inputs.metrics.get(metric_id),
                    model,
                    credit_unit.as_ref().map(|unit| unit.unit_id),
                );
            }
            SubscriptionFee::OneTime { .. } => {}
        }
    }
    let billed = period_start
        .checked_add_months(chrono::Months::new(period.as_months()))
        .map(|end| (period_start, end));
    builder.build(inputs.minimum_minor, &inputs.coupons, billed, units)
}

/// The metric a plan price's usage is measured by, from its product.
struct PlanUsage<'a> {
    metric: Option<(BillableMetricId, Option<&'a BillableMetric>)>,
    credit_unit: Option<CreditUnitId>,
}

fn add_plan_pricing(
    builder: &mut Builder,
    cadence: SubscriptionFeeBillingPeriod,
    pricing: &Pricing,
    usage: PlanUsage,
    units: &CreditUnitsById,
    named: &HashMap<ProductId, String>,
) -> Result<(), Status> {
    match pricing {
        Pricing::Rate { rate } => builder.add(cadence, *rate)?,
        Pricing::Slot {
            model, min_slots, ..
        } => builder.add(
            cadence,
            model.exact_amount(Decimal::from(min_slots.unwrap_or(1).max(1))),
        )?,
        Pricing::Capacity { rate, .. } => {
            builder.usage_based = true;
            builder.add(cadence, *rate)?;
        }
        Pricing::ExtraRecurring {
            unit_price,
            quantity,
            model,
        } => builder.add(
            cadence,
            fixed_quantity_amount(*unit_price, Decimal::from(*quantity), model.as_ref()),
        )?,
        Pricing::Credit { once: true, .. } => {}
        Pricing::Credit {
            unit_price,
            quantity,
            credit_amount,
            expiry,
            credit_unit_id,
            rollover,
            once: false,
            pays_for,
        } => builder.add_pack(
            cadence,
            Pack {
                price: unit_price * Decimal::from(*quantity),
                credit: credit_amount * Decimal::from(*quantity),
                unit: resolve_unit(units, *credit_unit_id)?,
                expiry: *expiry,
                rollover: rollover.as_ref(),
                pays_for: charge_names(pays_for, named),
            },
        )?,
        Pricing::Usage(model) => {
            builder.usage_based = true;
            if let Some((metric_id, metric)) = usage.metric {
                builder
                    .usage
                    .add(metric_id, metric, model, usage.credit_unit);
            } else {
                // A usage price without a metric cannot be put on a common unit.
                builder.usage.unit_sizes.insert(0);
            }
        }
        Pricing::OneTime { .. } => {}
    }
    Ok(())
}

/// A plan's price in `currency` on `cadence`, for a customer considering it. A component without a
/// price on `cadence` counts at the cadence it has. Seats count at their minimum.
pub fn plan_price(
    plan: &FullPlan,
    currency: &str,
    cadence: BillingPeriodEnum,
    units: &CreditUnitsById,
    metrics: &HashMap<BillableMetricId, BillableMetric>,
) -> Result<PlanPrice, Status> {
    let mut builder = Builder::new(currency, cadence.as_subscription_billing_period())?;
    let named: HashMap<ProductId, String> = plan
        .price_components
        .iter()
        .filter_map(|c| c.product_id.map(|id| (id, c.name.clone())))
        .collect();
    for component in &plan.price_components {
        // The charge's own structure (a v1 component's included).
        let metric_id = component.structure().and_then(FeeStructure::metric_id);
        let metric = metric_id.map(|id| (id, metrics.get(&id)));
        let prices = component
            .prices
            .iter()
            .filter(|price| price.currency.eq_ignore_ascii_case(currency))
            .collect::<Vec<_>>();
        if let Some(price) = prices
            .iter()
            .find(|price| price.cadence == cadence)
            .or_else(|| prices.first())
        {
            add_plan_pricing(
                &mut builder,
                price.cadence.as_subscription_billing_period(),
                &price.pricing,
                PlanUsage {
                    metric,
                    credit_unit: price.credit_unit.as_ref().map(|unit| unit.unit_id),
                },
                units,
                &named,
            )?;
            continue;
        }
        if let Some(legacy) = &component.legacy_pricing
            && legacy.currency.eq_ignore_ascii_case(currency)
            && let Some((entry_cadence, pricing)) = legacy
                .pricing_entries
                .iter()
                .find(|(entry_cadence, _)| *entry_cadence == cadence)
                .or_else(|| legacy.pricing_entries.first())
        {
            add_plan_pricing(
                &mut builder,
                entry_cadence.as_subscription_billing_period(),
                pricing,
                PlanUsage {
                    metric,
                    credit_unit: None,
                },
                units,
                &named,
            )?;
        }
    }
    builder.build(None, &[], None, units)
}

/// The metrics a plan's usage prices are measured by.
pub fn plan_metric_ids(plan: &FullPlan) -> Vec<BillableMetricId> {
    plan.price_components
        .iter()
        .filter_map(|component| component.structure().and_then(FeeStructure::metric_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect()
}

/// The credit units a subscription's price refers to: what its packs fund, what usage is priced in.
pub fn plan_credit_unit_ids(inputs: &PortalPlanInputs) -> Vec<CreditUnitId> {
    inputs
        .components
        .iter()
        .map(|component| &component.fee)
        .chain(inputs.add_ons.iter().map(|add_on| &add_on.fee))
        .filter_map(|fee| match fee {
            SubscriptionFee::Credit {
                credit_unit: Some(unit),
                ..
            } => Some(unit.unit_id),
            SubscriptionFee::Usage {
                credit_unit: Some(unit),
                ..
            }
            | SubscriptionFee::Capacity {
                credit_unit: Some(unit),
                ..
            } => Some(unit.unit_id),
            _ => None,
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[test]
    fn a_pack_names_the_charges_it_pays_and_skips_products_billed_elsewhere() {
        let (bandwidth, storage, elsewhere) =
            (ProductId::new(), ProductId::new(), ProductId::new());
        let named = HashMap::from([
            (bandwidth, "Bandwidth".to_owned()),
            (storage, "Storage".to_owned()),
        ]);
        assert_eq!(
            charge_names(&[storage, elsewhere, bandwidth], &named),
            vec!["Bandwidth".to_owned(), "Storage".to_owned()]
        );
        assert!(charge_names(&[], &named).is_empty());
    }

    /// Two 10.005 fees show 20.02, each rounded as its invoice line is, not 20.01 of their sum.
    #[test]
    fn a_plan_price_rounds_each_line_as_the_invoice_does() {
        let mut builder = Builder::new("USD", SubscriptionFeeBillingPeriod::Monthly).unwrap();
        builder
            .add(
                SubscriptionFeeBillingPeriod::Monthly,
                Decimal::new(10_005, 3),
            )
            .unwrap();
        builder
            .add(
                SubscriptionFeeBillingPeriod::Monthly,
                Decimal::new(10_005, 3),
            )
            .unwrap();
        let price = builder
            .build(None, &[], None, &CreditUnitsById::new())
            .unwrap();
        assert_eq!(price.amount, 2_002);
    }

    /// Tiers at 5.00 per block of 1000 read per 1000 units, not 5.00 a unit.
    #[test]
    fn tiered_usage_rates_read_per_block() {
        use meteroid_domain::price_components::TierRow;
        let mut usage = UsageCollector::default();
        usage.add(
            BillableMetricId::new(),
            None,
            &UsagePricingModel::Tiered {
                tiers: vec![TierRow {
                    first_unit: 0,
                    rate: Decimal::from(5),
                    flat_fee: None,
                    flat_cap: None,
                }],
                block_size: Some(1_000),
            },
            None,
        );
        assert_eq!(usage.unit_sizes, HashSet::from([1_000]));
    }
}
