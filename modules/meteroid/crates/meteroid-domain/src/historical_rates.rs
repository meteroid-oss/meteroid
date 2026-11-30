use crate::StoreResult;
use crate::errors::StoreError;
use chrono::{NaiveDate, NaiveDateTime};
use diesel_models::historical_rates_from_usd::{
    HistoricalRatesFromUsdRow, HistoricalRatesFromUsdRowNew,
};
use error_stack::Report;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct HistoricalRatesFromUsd {
    pub id: Uuid,
    pub date: NaiveDate,
    pub updated_at: NaiveDateTime,
    pub rates: BTreeMap<String, f64>,
}

impl HistoricalRatesFromUsd {
    /// `cents` of `from` in `to`'s minor units through the day's rates from USD, by the store's one
    /// conversion rule (Decimal, rescaled by the minor-unit exponents, half away from zero);
    /// `None` without a positive rate for either currency.
    pub fn convert(&self, cents: i64, from: &str, to: &str) -> Option<i64> {
        use rust_decimal::Decimal;
        if from == to || cents == 0 {
            return Some(cents);
        }
        let rate = |currency: &str| match currency {
            "USD" => Some(Decimal::ONE),
            _ => self
                .rates
                .get(currency)
                .and_then(|r| Decimal::try_from(*r).ok())
                .filter(|r| r.is_sign_positive() && !r.is_zero()),
        };
        let cross = rate(to)?.checked_div(rate(from)?)?;
        convert_amount_with_rate(cents, cross, from, to).ok()
    }
}

pub struct HistoricalRate {
    pub id: Uuid,
    pub date: NaiveDate,
    pub updated_at: NaiveDateTime,
    pub from_currency: String,
    pub to_currency: String,
    pub rate: f64,
}

impl TryFrom<HistoricalRatesFromUsdRow> for HistoricalRatesFromUsd {
    type Error = Report<StoreError>;

    fn try_from(value: HistoricalRatesFromUsdRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            date: value.date,
            updated_at: value.updated_at,
            rates: serde_json::from_value::<BTreeMap<String, f64>>(value.rates).map_err(|e| {
                StoreError::SerdeError("Failed to deserialize currency rates".to_string(), e)
            })?,
        })
    }
}

pub struct HistoricalRatesFromUsdNew {
    pub date: NaiveDate,
    pub rates: BTreeMap<String, f64>,
}

impl TryInto<HistoricalRatesFromUsdRowNew> for HistoricalRatesFromUsdNew {
    type Error = Report<StoreError>;

    fn try_into(self) -> Result<HistoricalRatesFromUsdRowNew, Self::Error> {
        Ok(HistoricalRatesFromUsdRowNew {
            id: Uuid::now_v7(),
            date: self.date,
            updated_at: common_clock::now().naive_utc(),
            rates: serde_json::to_value::<BTreeMap<String, f64>>(self.rates).map_err(|e| {
                StoreError::SerdeError("Failed to serialize currency rates".to_string(), e)
            })?,
        })
    }
}

/// `rate` is major-unit while `amount_cents` is source minor units, so the product is rescaled
/// by the exponent delta; checked arithmetic, since an overflow must surface as an error. The
/// one conversion rule of money in the store.
pub fn convert_amount_with_rate(
    amount_cents: i64,
    rate: Decimal,
    from_currency: &str,
    to_currency: &str,
) -> StoreResult<i64> {
    let out_of_range = || {
        Report::new(StoreError::InvalidArgument(format!(
            "Converted amount out of range converting {from_currency} -> {to_currency}"
        )))
    };
    let product = Decimal::from(amount_cents)
        .checked_mul(rate)
        .ok_or_else(out_of_range)?;
    let converted = rescale_to_target_minor_units(product, from_currency, to_currency)
        .ok_or_else(out_of_range)?;
    round_to_minor_units(converted).ok_or_else(out_of_range)
}

/// Minor-unit exponent for a currency (digits after the decimal point), defaulting to 2 for
/// currencies without ISO data. Uses the shared precision source so FX rescaling matches how
/// amounts are stored and rendered elsewhere.
pub fn minor_unit_exponent(currency: &str) -> i32 {
    crate::constants::Currencies::resolve_currency_precision(currency)
        .map(i32::from)
        .unwrap_or(2)
}

/// Shifts `source_minor_units * major_unit_rate` by the exponent delta (EUR 2, JPY 0, KWD 3) into
/// the target currency's minor units.
pub fn rescale_to_target_minor_units(
    product: Decimal,
    from_currency: &str,
    to_currency: &str,
) -> Option<Decimal> {
    let delta = minor_unit_exponent(to_currency) - minor_unit_exponent(from_currency);
    match delta.cmp(&0) {
        std::cmp::Ordering::Equal => Some(product),
        std::cmp::Ordering::Greater => product.checked_mul(Decimal::from(10i64.pow(delta as u32))),
        std::cmp::Ordering::Less => product.checked_div(Decimal::from(10i64.pow((-delta) as u32))),
    }
}

/// Round a minor-unit amount to a whole integer, half away from zero (matching `ToSubunit`, the
/// rest of the money code). Returns `None` if the value doesn't fit in `i64`.
pub fn round_to_minor_units(amount: Decimal) -> Option<i64> {
    amount
        .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
        .to_i64()
}

#[cfg(test)]
mod convert_tests {
    use super::HistoricalRatesFromUsd;
    use chrono::NaiveDate;
    use std::collections::BTreeMap;

    #[test]
    fn amounts_convert_through_usd_in_minor_units_half_away_from_zero() {
        let rates = HistoricalRatesFromUsd {
            id: uuid::Uuid::nil(),
            date: NaiveDate::from_ymd_opt(2026, 11, 3).unwrap(),
            updated_at: Default::default(),
            rates: BTreeMap::from([
                ("EUR".to_string(), 0.5),
                ("JPY".to_string(), 150.0),
                ("KWD".to_string(), 0.25),
            ]),
        };
        assert_eq!(
            rates.convert(45, "USD", "EUR"),
            Some(23),
            "22.5 rounds away"
        );
        assert_eq!(rates.convert(-45, "USD", "EUR"), Some(-23));
        assert_eq!(rates.convert(10_000, "USD", "JPY"), Some(15_000));
        assert_eq!(rates.convert(15_000, "JPY", "EUR"), Some(5_000));
        assert_eq!(
            rates.convert(1_000, "EUR", "KWD"),
            Some(5_000),
            "three decimals"
        );
        assert_eq!(rates.convert(100, "GBP", "EUR"), None);
        assert_eq!(rates.convert(100, "GBP", "GBP"), Some(100));
    }
}

#[cfg(test)]
mod amount_conversion_tests {
    use super::{convert_amount_with_rate, rescale_to_target_minor_units, round_to_minor_units};
    use rust_decimal::Decimal;

    #[test]
    fn converts_eur_to_jpy_dropping_two_minor_digits() {
        // €50.00 (5000 cents) at 163 JPY/EUR -> ¥8150 (JPY has 0 minor digits).
        assert_eq!(
            convert_amount_with_rate(5000, Decimal::from(163), "EUR", "JPY").unwrap(),
            8150
        );
    }

    #[test]
    fn converts_jpy_to_eur_adding_two_minor_digits() {
        // ¥8150 at 0.006 EUR/JPY -> €48.90 (4890 cents).
        assert_eq!(
            convert_amount_with_rate(8150, Decimal::new(6, 3), "JPY", "EUR").unwrap(),
            4890
        );
    }

    #[test]
    fn iqd_is_treated_as_two_minor_digits() {
        // Guards the deliberate IQD-at-2 choice through conversion: $10.00 at 1300 IQD/USD ->
        // 1_300_000 IQD minor units. If IQD were ever "corrected" to ISO exp 3 this would be 10x.
        assert_eq!(
            convert_amount_with_rate(1000, Decimal::from(1300), "USD", "IQD").unwrap(),
            1_300_000
        );
    }

    #[test]
    fn out_of_range_product_errors_instead_of_panicking() {
        // Huge amount * huge rate overflows Decimal's range: must be an error, never a panic or 0.
        assert!(convert_amount_with_rate(i64::MAX, Decimal::from(i64::MAX), "USD", "JPY").is_err());
    }

    #[test]
    fn rounds_half_away_from_zero() {
        // 81.5 -> 82 (away from zero), not 80 (banker's). Cross-exponent rescales produce
        // fractional minor units routinely, so this tie must match the rest of the money code.
        assert_eq!(round_to_minor_units(Decimal::new(815, 1)), Some(82));
        assert_eq!(round_to_minor_units(Decimal::new(-815, 1)), Some(-82));
        assert_eq!(round_to_minor_units(Decimal::new(825, 1)), Some(83));
    }

    #[test]
    fn out_of_range_amount_is_none_not_zero() {
        // Beyond i64: must not silently collapse to 0 (caller turns None into an error).
        let huge = Decimal::MAX;
        assert_eq!(round_to_minor_units(huge), None);
    }

    #[test]
    fn same_exponent_is_identity() {
        // EUR(2) -> USD(2): 50 cents * 1.08 = 54, already in USD cents.
        assert_eq!(
            rescale_to_target_minor_units(Decimal::from(54), "EUR", "USD"),
            Some(Decimal::from(54))
        );
    }

    #[test]
    fn to_fewer_minor_digits_divides() {
        // EUR(2) -> JPY(0): 50 cents * 163 = 8150 must become ¥81.5 (the raw product is 100x off).
        assert_eq!(
            rescale_to_target_minor_units(Decimal::from(8150), "EUR", "JPY"),
            Some(Decimal::new(815, 1))
        );
    }

    #[test]
    fn to_more_minor_digits_multiplies() {
        // EUR(2) -> BHD(3): one extra minor-unit digit, so scale up by 10.
        assert_eq!(
            rescale_to_target_minor_units(Decimal::from(21), "EUR", "BHD"),
            Some(Decimal::from(210))
        );
    }

    #[test]
    fn from_fewer_minor_digits_multiplies() {
        // JPY(0) -> EUR(2): the product is in whole yen, so scale up by 100 to reach EUR cents.
        assert_eq!(
            rescale_to_target_minor_units(Decimal::from(5), "JPY", "EUR"),
            Some(Decimal::from(500))
        );
    }

    #[test]
    fn unknown_currency_falls_back_to_exponent_two() {
        // An unrecognized code is treated as exponent 2, matching EUR -> identity here.
        assert_eq!(
            rescale_to_target_minor_units(Decimal::from(42), "EUR", "XZZ"),
            Some(Decimal::from(42))
        );
    }
}
