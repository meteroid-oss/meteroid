use meteroid_domain::billable_metrics::{AmountsIn as DomainAmountsIn, Measure};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What a metric's usage is: a quantity, or an amount of money in the subscription's currency.
/// The portal and pricing pages show money as amounts; a percentage or a price from events bills
/// the sum as an amount either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricMeasure {
    #[default]
    Quantity,
    Money,
}

/// How events write amounts of money: in whole units (`19.99`), or in the minor unit of the
/// subscription's currency, whatever its number of decimals (`1999` is 19.99 USD, 1999 JPY or
/// 1.999 BHD).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AmountsIn {
    WholeUnits,
    MinorUnits,
}

impl From<DomainAmountsIn> for AmountsIn {
    fn from(value: DomainAmountsIn) -> Self {
        match value {
            DomainAmountsIn::WholeUnits => AmountsIn::WholeUnits,
            DomainAmountsIn::MinorUnits => AmountsIn::MinorUnits,
        }
    }
}

impl From<AmountsIn> for DomainAmountsIn {
    fn from(value: AmountsIn) -> Self {
        match value {
            AmountsIn::WholeUnits => DomainAmountsIn::WholeUnits,
            AmountsIn::MinorUnits => DomainAmountsIn::MinorUnits,
        }
    }
}

/// `measures` and `amounts_in` as the API shows them; `amounts_in` only for money.
pub fn api_measure(measure: Measure) -> (MetricMeasure, Option<AmountsIn>) {
    match measure {
        Measure::Quantity => (MetricMeasure::Quantity, None),
        Measure::Money(amounts_in) => (MetricMeasure::Money, Some(amounts_in.into())),
    }
}

/// What a create or a merge patch makes the metric measure, from `current`; `None` when it asks
/// nothing. `amounts_in` alone keeps a metric of money one, in the amounts it names.
pub fn requested_measure(
    measures: Option<MetricMeasure>,
    amounts_in: Option<AmountsIn>,
    current: Measure,
) -> Result<Option<Measure>, String> {
    let measures = match (measures, current) {
        (None, _) if amounts_in.is_none() => return Ok(None),
        (Some(measures), _) => measures,
        (None, Measure::Money(_)) => MetricMeasure::Money,
        (None, Measure::Quantity) => MetricMeasure::Quantity,
    };
    match (measures, amounts_in) {
        (MetricMeasure::Quantity, Some(_)) => {
            Err("amounts_in applies to a metric of money: send measures `money`".to_owned())
        }
        (MetricMeasure::Quantity, None) => Ok(Some(Measure::Quantity)),
        (MetricMeasure::Money, Some(amounts_in)) => Ok(Some(Measure::Money(amounts_in.into()))),
        (MetricMeasure::Money, None) => Ok(Some(match current {
            Measure::Money(amounts_in) => Measure::Money(amounts_in),
            Measure::Quantity => Measure::Money(DomainAmountsIn::WholeUnits),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINOR: Measure = Measure::Money(DomainAmountsIn::MinorUnits);
    const WHOLE: Measure = Measure::Money(DomainAmountsIn::WholeUnits);

    #[test]
    fn a_patch_keeps_what_it_does_not_name() {
        assert_eq!(requested_measure(None, None, MINOR), Ok(None));
        assert_eq!(
            requested_measure(Some(MetricMeasure::Money), None, MINOR),
            Ok(Some(MINOR))
        );
        assert_eq!(
            requested_measure(None, Some(AmountsIn::WholeUnits), MINOR),
            Ok(Some(WHOLE))
        );
        assert_eq!(
            requested_measure(Some(MetricMeasure::Quantity), None, MINOR),
            Ok(Some(Measure::Quantity))
        );
    }

    #[test]
    fn money_is_read_in_whole_units_unless_told() {
        assert_eq!(
            requested_measure(Some(MetricMeasure::Money), None, Measure::Quantity),
            Ok(Some(WHOLE))
        );
        assert_eq!(
            requested_measure(
                Some(MetricMeasure::Money),
                Some(AmountsIn::MinorUnits),
                Measure::Quantity
            ),
            Ok(Some(MINOR))
        );
    }

    #[test]
    fn amounts_in_needs_money() {
        assert!(requested_measure(None, Some(AmountsIn::MinorUnits), Measure::Quantity).is_err());
        assert!(
            requested_measure(
                Some(MetricMeasure::Quantity),
                Some(AmountsIn::MinorUnits),
                MINOR
            )
            .is_err()
        );
    }
}
