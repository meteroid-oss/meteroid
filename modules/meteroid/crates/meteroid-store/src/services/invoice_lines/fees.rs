//! The store's price models as `billing_core::pricing` reads them, and its lines back.

use billing_core::pricing;
use error_stack::{Report, ResultExt};
use meteroid_domain::StoreResult;
use meteroid_domain::UsagePricingModel;
use meteroid_domain::errors::StoreError;
use rust_decimal::Decimal;

pub(crate) fn pricing_error(error: pricing::PricingError) -> Report<StoreError> {
    match error {
        pricing::PricingError::OutOfRange => Report::new(StoreError::InvalidDecimal),
        pricing::PricingError::InvalidPackCredit => Report::new(StoreError::InvalidArgument(
            "a credit pack must grant a non-negative amount of credit, with no more decimal places than its currency or credit unit allows".to_owned(),
        )),
        pricing::PricingError::InvalidPrice => Report::new(StoreError::InvalidArgument(
            "a package must hold at least one unit, and no two tiers may start on the same unit"
                .to_owned(),
        )),
        pricing::PricingError::Unrated(unrated) => {
            let hold = meteroid_domain::rate_cards::UsageUnrated::new(&unrated);
            Report::new(StoreError::FailedPrecondition(hold.0.clone()))
                .attach_opaque(hold)
                .attach_opaque(
                    meteroid_domain::invoice_finalize_failures::InvoiceFinalizeFailureReason::Unrated,
                )
        }
    }
}

/// Prices a usage quantity under a pricing model, reusing the invoicing math so
/// the result matches what would be billed. Returns `None` for rates by dimension,
/// which need per-dimension quantities. Display/estimation only.
pub fn compute_usage_price(
    model: &UsagePricingModel,
    usage_units: Decimal,
    currency: &str,
) -> StoreResult<Option<Decimal>> {
    let precision = meteroid_money::iso::find(currency)
        .map(|c| c.exponent as u8)
        .unwrap_or(2);

    pricing::usage_price(&model.into(), usage_units, precision)
        .map_err(pricing_error)
        .attach("Failed to convert usage example amount to subunit")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn prices_in_the_currency_minor_unit() {
        let per_unit = UsagePricingModel::PerUnit { rate: dec!(0.001) };
        assert_eq!(
            compute_usage_price(&per_unit, dec!(100), "USD").unwrap(),
            Some(dec!(0.10))
        );
        assert_eq!(
            compute_usage_price(&per_unit, dec!(400), "JPY").unwrap(),
            Some(dec!(0))
        );
        let rates = UsagePricingModel::DimensionRates(rates(&[(&["*", "*"], dec!(1))]));
        assert_eq!(compute_usage_price(&rates, dec!(100), "USD").unwrap(), None);
    }

    #[test]
    fn a_percentage_is_its_share_of_the_amount() {
        let percentage = UsagePricingModel::Percentage { percent: dec!(2.9) };
        assert_eq!(
            compute_usage_price(&percentage, dec!(1000), "USD").unwrap(),
            Some(dec!(29.00))
        );
        assert_eq!(
            compute_usage_price(&UsagePricingModel::Dynamic, dec!(12.345), "USD").unwrap(),
            Some(dec!(12.35))
        );
    }

    /// The stored JSON of both models, as prices already saved read it back.
    #[test]
    fn percentage_and_dynamic_are_stored_as_they_read_back() {
        let percentage = UsagePricingModel::Percentage { percent: dec!(1.5) };
        assert_eq!(
            serde_json::to_value(&percentage).unwrap(),
            serde_json::json!({"Percentage": {"percent": "1.5"}})
        );
        assert_eq!(
            serde_json::to_value(UsagePricingModel::Dynamic).unwrap(),
            serde_json::json!("Dynamic")
        );
        let read: UsagePricingModel =
            serde_json::from_value(serde_json::json!({"Percentage": {"percent": "2.9"}})).unwrap();
        assert!(matches!(
            read,
            UsagePricingModel::Percentage { percent } if percent == dec!(2.9)
        ));
    }

    fn rates(
        keys: &[(&[&str], rust_decimal::Decimal)],
    ) -> meteroid_domain::price_components::DimensionRates {
        meteroid_domain::price_components::DimensionRates {
            dimensions: vec!["model".to_owned(), "token_type".to_owned()],
            rates: keys
                .iter()
                .map(
                    |(key, rate)| meteroid_domain::price_components::DimensionRate {
                        key: key.iter().map(|p| (*p).to_owned()).collect(),
                        rate: *rate,
                        label: None,
                    },
                )
                .collect(),
            unit_size: dec!(1000000),
            on_unmatched: meteroid_domain::rate_cards::RateCardUnmatched::Hold,
        }
    }

    fn usage(model: &str, kind: &str, project: &str, tokens: i64) -> pricing::GroupedUsage {
        pricing::GroupedUsage {
            value: Decimal::from(tokens),
            dimensions: std::collections::HashMap::from([
                ("model".to_owned(), model.to_owned()),
                ("token_type".to_owned(), kind.to_owned()),
                ("project".to_owned(), project.to_owned()),
            ]),
        }
    }

    /// A price's own rates resolve as a card's: the most specific key wins, a wildcard rates
    /// what no other key does, rates are per `unit_size` units; a subline per usage row, a line
    /// per group of the dimensions not keyed, rounded once.
    /// Rules: R-136, R-131, R-130
    #[test]
    fn rates_in_a_price_resolve_by_specificity_per_unit_size() {
        let model = UsagePricingModel::DimensionRates(rates(&[
            (&["*", "*"], dec!(1)),
            (&["gpt-*", "*"], dec!(2)),
            (&["gpt-5", "*"], dec!(5)),
            (&["gpt-5", "output"], dec!(10)),
        ]));
        let lines = pricing::usage_lines(
            &(&model).into(),
            &[
                // 1M at 10 (exact on both), 1M at 5 (exact model), 2M at 2 (prefix), 0.5M at 1.
                usage("gpt-5", "output", "p1", 1_000_000),
                usage("gpt-5", "input", "p1", 1_000_000),
                usage("gpt-4o", "input", "p1", 2_000_000),
                usage("claude", "input", "p1", 500_000),
                usage("gpt-5", "output", "p2", 100_000),
            ],
            2,
            |_| None,
        )
        .unwrap();
        let p1 = lines
            .iter()
            .find(|line| line.dimensions.as_ref().unwrap()["project"] == "p1")
            .unwrap();
        assert_eq!(p1.total, 10_00 + 5_00 + 4_00 + 50);
        let mut rates: Vec<(String, Decimal)> = p1
            .sublines
            .iter()
            .map(|subline| (subline.name.clone(), subline.unit_price))
            .collect();
        rates.sort();
        assert_eq!(
            rates,
            vec![
                ("claude,input".to_owned(), dec!(0.000001)),
                ("gpt-4o,input".to_owned(), dec!(0.000002)),
                ("gpt-5,input".to_owned(), dec!(0.000005)),
                ("gpt-5,output".to_owned(), dec!(0.00001)),
            ]
        );
        let p2 = lines
            .iter()
            .find(|line| line.dimensions.as_ref().unwrap()["project"] == "p2")
            .unwrap();
        assert_eq!(p2.total, 1_00);
    }

    /// Usage no rate keys holds the invoice, unless the price leaves it unbilled.
    /// Rules: R-136, R-132
    #[test]
    fn usage_no_rate_of_a_price_keys_holds_unless_ignored() {
        let held = rates(&[(&["gpt-*", "*"], dec!(1))]);
        let unmatched = [usage("claude", "input", "p1", 1_000_000)];
        assert_eq!(
            pricing::usage_lines(
                &(&UsagePricingModel::DimensionRates(held.clone())).into(),
                &unmatched,
                2,
                |_| None
            ),
            Err(pricing::PricingError::Unrated(pricing::Unrated {
                charge: None,
                keys: vec![vec![
                    ("model".to_owned(), "claude".to_owned()),
                    ("token_type".to_owned(), "input".to_owned()),
                ]],
            }))
        );
        let ignored = meteroid_domain::price_components::DimensionRates {
            on_unmatched: meteroid_domain::rate_cards::RateCardUnmatched::Ignore,
            ..held
        };
        assert!(
            pricing::usage_lines(
                &(&UsagePricingModel::DimensionRates(ignored)).into(),
                &unmatched,
                2,
                |_| None
            )
            .unwrap()
            .is_empty()
        );
    }
}
