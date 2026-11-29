//! Plan phase templates (R-154) and their generators (R-155). Trials: `domain::trials`.

/// A phase of a plan version's template, at `offset_months` from a subscription's billing start
/// (R-154). Its fees are named by plan component.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlanPhaseTemplate {
    pub offset_months: u32,
    pub label: Option<String>,
    pub terms: crate::domain::subscription_phases::PhaseTerms,
}

/// A fee a generator prices: a plan's component, or a subscription's fee by its lineage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratedFee {
    Plan(common_domain::ids::PriceComponentId),
    Lineage(common_domain::ids::SubscriptionPriceComponentId),
}

impl From<common_domain::ids::PriceComponentId> for GeneratedFee {
    fn from(id: common_domain::ids::PriceComponentId) -> Self {
        GeneratedFee::Plan(id)
    }
}

impl From<common_domain::ids::SubscriptionPriceComponentId> for GeneratedFee {
    fn from(id: common_domain::ids::SubscriptionPriceComponentId) -> Self {
        GeneratedFee::Lineage(id)
    }
}

/// Each price times `factor`: at `precision` (R-001) for flat prices, at `unit_rate_decimals` for
/// list rates and `unit_rates` (seats, quantity fees), whose lines round once.
fn priced<K: Copy + PartialEq + Into<GeneratedFee>>(
    prices: &[(K, rust_decimal::Decimal)],
    factor: rust_decimal::Decimal,
    precision: Option<u32>,
    unit_rates: &[K],
) -> crate::domain::subscription_phases::PhaseTerms {
    crate::domain::subscription_phases::PhaseTerms {
        components: prices
            .iter()
            .map(
                |(component, price)| crate::domain::subscription_phases::PhaseComponent {
                    plan_component: match (*component).into() {
                        GeneratedFee::Plan(id) => Some(id),
                        GeneratedFee::Lineage(_) => None,
                    },
                    lineage: match (*component).into() {
                        GeneratedFee::Lineage(id) => Some(id),
                        GeneratedFee::Plan(_) => None,
                    },
                    price: Some(
                        match precision.filter(|_| !unit_rates.contains(component)) {
                            Some(precision) => crate::domain::subscription_phases::scaled_price(
                                *price, factor, precision,
                            ),
                            None => crate::domain::price_components::scaled_amount(*price, factor),
                        },
                    ),
                    ..Default::default()
                },
            )
            .collect(),
        ..Default::default()
    }
}

/// An escalator: `prices` from the start, then `percent` more, compounded, every `every_months`
/// for `steps` steps (R-155), at the currency's decimals or, for list rates (None) and
/// `unit_rates`, at `unit_rate_decimals`.
pub fn escalator<K: Copy + PartialEq + Into<GeneratedFee>>(
    prices: &[(K, rust_decimal::Decimal)],
    percent: rust_decimal::Decimal,
    every_months: u32,
    steps: u32,
    precision: Option<u32>,
    unit_rates: &[K],
) -> Vec<PlanPhaseTemplate> {
    let step = (rust_decimal::Decimal::ONE_HUNDRED + percent) / rust_decimal::Decimal::ONE_HUNDRED;
    let mut factor = rust_decimal::Decimal::ONE;
    (0..=steps)
        .map(|n| {
            let phase = PlanPhaseTemplate {
                offset_months: n * every_months,
                label: Some(if n == 0 {
                    "Start".to_string()
                } else {
                    format!("+{percent}% ({n})")
                }),
                terms: priced(prices, factor, precision, unit_rates),
            };
            factor *= step;
            phase
        })
        .collect()
}

/// `months` free: every listed fee at zero from the start, then at its price (R-155).
pub fn free_months<K: Copy + PartialEq + Into<GeneratedFee>>(
    prices: &[(K, rust_decimal::Decimal)],
    months: u32,
) -> Vec<PlanPhaseTemplate> {
    vec![
        PlanPhaseTemplate {
            offset_months: 0,
            label: Some(format!("{months} months free")),
            terms: priced(prices, rust_decimal::Decimal::ZERO, None, &[]),
        },
        PlanPhaseTemplate {
            offset_months: months,
            label: Some("Paid".to_string()),
            terms: priced(prices, rust_decimal::Decimal::ONE, None, &[]),
        },
    ]
}

#[cfg(test)]
mod escalator_tests {
    use super::escalator;
    use rust_decimal::Decimal;
    use rust_decimal_macros::dec;

    fn prices_of(phases: &[super::PlanPhaseTemplate]) -> Vec<Decimal> {
        phases
            .iter()
            .map(|phase| phase.terms.components[0].price.expect("priced"))
            .collect()
    }

    #[test]
    fn an_escalator_rounds_each_step_half_away_from_zero() {
        use common_domain::ids::BaseId;
        let component = common_domain::ids::PriceComponentId::new();
        let priced = escalator(&[(component, dec!(10.10))], dec!(5), 12, 2, Some(2), &[]);
        assert_eq!(
            prices_of(&priced),
            vec![dec!(10.10), dec!(10.61), dec!(11.14)]
        );
        let yen = escalator(&[(component, dec!(1010))], dec!(5), 12, 1, Some(0), &[]);
        assert_eq!(prices_of(&yen), vec![dec!(1010), dec!(1061)]);
        let rates = escalator(&[(component, Decimal::ONE)], dec!(5), 12, 2, None, &[]);
        assert_eq!(prices_of(&rates), vec![dec!(1), dec!(1.05), dec!(1.1025)]);
    }

    /// A subscription's fee is named by its lineage, a plan's by its component.
    #[test]
    fn a_subscription_fee_is_generated_by_its_lineage() {
        use common_domain::ids::BaseId;
        let lineage = common_domain::ids::SubscriptionPriceComponentId::new();
        let phases = escalator(&[(lineage, dec!(10.10))], dec!(5), 12, 1, Some(2), &[]);
        let component = &phases[1].terms.components[0];
        assert_eq!(
            (component.lineage, component.plan_component, component.price),
            (Some(lineage), None, Some(dec!(10.61)))
        );
    }

    /// A 2.50 seat +5% is 2.625 a seat, so 1,000 seats bill 2,625.00, not 2,630.00.
    #[test]
    fn an_escalated_unit_rate_keeps_its_decimals() {
        use common_domain::ids::BaseId;
        let seat = common_domain::ids::PriceComponentId::new();
        let phases = escalator(&[(seat, dec!(2.50))], dec!(5), 12, 1, Some(2), &[seat]);
        assert_eq!(prices_of(&phases), vec![dec!(2.50), dec!(2.625)]);
        assert_eq!(
            (prices_of(&phases)[1] * Decimal::from(1000)).round_dp(2),
            dec!(2625.00)
        );
    }
}
