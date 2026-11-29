use crate::errors::StoreError;
use chrono::{NaiveDate, NaiveDateTime};
use diesel_models::historical_rates_from_usd::{
    HistoricalRatesFromUsdRow, HistoricalRatesFromUsdRowNew,
};
use error_stack::Report;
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
        crate::repositories::historical_rates::convert_amount_with_rate(cents, cross, from, to).ok()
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
