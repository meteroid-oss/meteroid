//! The vocabulary coupons, offers and their grants share in v2 (ADR-0013 §3): what a discount
//! takes off, how long something lasts, what an add-on does at its end and whom credit pays. One
//! schema per concept, so an SDK has one type for each wherever it appears.
use meteroid_domain::coupons::CouponCreditScope;
use meteroid_domain::offers::{GrantDuration, MAX_GRANT_DAYS, MAX_GRANT_MONTHS};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::ToSchema;

/// Whole percents as decimal strings, `"20"` for 20%, where the store keeps whole ones (a
/// limit's grace and alerts, a spend limit's alerts); a JSON integer is read too.
pub mod percent_str {
    use rust_decimal::Decimal;
    use rust_decimal::prelude::ToPrimitive;
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Percent {
        Number(u32),
        Text(String),
    }

    fn read<E: Error>(percent: Percent) -> Result<u32, E> {
        match percent {
            Percent::Number(percent) => Ok(percent),
            Percent::Text(text) => text
                .trim()
                .parse::<Decimal>()
                .ok()
                .filter(|percent| percent.fract().is_zero() && !percent.is_sign_negative())
                .and_then(|percent| percent.to_u32())
                .ok_or_else(|| E::custom(format!("'{text}' is not a whole percent"))),
        }
    }

    pub fn serialize<S: Serializer>(percent: &u32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(percent)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
        read(Percent::deserialize(deserializer)?)
    }

    pub mod opt {
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            percent: &Option<u32>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match percent {
                Some(percent) => serializer.collect_str(percent),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<u32>, D::Error> {
            Option::<super::Percent>::deserialize(deserializer)?
                .map(super::read)
                .transpose()
        }
    }

    pub mod vec {
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            percents: &[u32],
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            serializer.collect_seq(percents.iter().map(u32::to_string))
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Vec<u32>, D::Error> {
            Vec::<super::Percent>::deserialize(deserializer)?
                .into_iter()
                .map(super::read)
                .collect()
        }
    }

    pub mod opt_vec {
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(
            percents: &Option<Vec<u32>>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match percents {
                Some(percents) => super::vec::serialize(percents, serializer),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Vec<u32>>, D::Error> {
            Option::<Vec<super::Percent>>::deserialize(deserializer)?
                .map(|percents| percents.into_iter().map(super::read).collect())
                .transpose()
        }
    }
}

/// A percentage off each invoice it discounts.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PercentageDiscount {
    /// Above 0, at most 100: `"20"` is 20%.
    #[serde(rename = "percent")]
    #[schema(value_type = String, format = "decimal", example = "20")]
    pub percentage: Decimal,
}

/// An amount off each invoice it discounts, in the subscription's currency.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FixedDiscount {
    /// ISO 4217.
    pub currency: String,
    /// Positive, in the major unit of `currency`.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "10")]
    pub amount: Decimal,
    #[serde(
        rename = "amounts_decimal",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    #[schema(schema_with = other_amounts)]
    pub amounts: BTreeMap<String, Decimal>,
}

pub(crate) fn other_amounts() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
    crate::v2::charges::decimal_map(
        "The amount in other currencies, by ISO 4217 code: a subscription in a currency with no \
         amount is not given it.",
        false,
    )
}

/// What a discount takes off each invoice: a `percentage`, or a `fixed` amount.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DiscountValue {
    Percentage(PercentageDiscount),
    Fixed(FixedDiscount),
}

/// For as long as the subscription runs.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct ForeverDuration {}

/// A number of days.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DaysDuration {
    /// 1 to 3,660.
    #[schema(minimum = 1, maximum = 3660)]
    pub days: u32,
}

/// A number of months. A discount lasting them takes a percentage off the days within them of
/// each billing period, a fixed amount once per billing period starting within them.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MonthsDuration {
    #[schema(minimum = 1, maximum = 120)]
    pub months: u32,
}

/// Until billing starts: a free trial's days.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct UntilBillingStartsDuration {}

/// A subscription's first invoices: how coupons made before durations in months last. Read only.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InvoicesDuration {
    /// How many invoices it discounts.
    #[schema(minimum = 1)]
    pub invoices: u32,
}

/// How long something lasts from where it counts: `forever`, `days`, `months`,
/// `until_billing_starts`, or the first `invoices` (coupons made before durations in months).
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = Duration)]
pub enum TermDuration {
    Forever(ForeverDuration),
    Days(DaysDuration),
    Months(MonthsDuration),
    UntilBillingStarts(UntilBillingStartsDuration),
    Invoices(InvoicesDuration),
}

/// How long something lasts, as written: `forever`, `days`, `months` or `until_billing_starts`.
/// Each use takes some of them.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = DurationInput)]
pub enum TermDurationInput {
    Forever(ForeverDuration),
    Days(DaysDuration),
    Months(MonthsDuration),
    UntilBillingStarts(UntilBillingStartsDuration),
}

impl TermDuration {
    pub fn of_grant(duration: GrantDuration) -> Self {
        match duration {
            GrantDuration::Forever => TermDuration::Forever(ForeverDuration {}),
            GrantDuration::Days(days) => TermDuration::Days(DaysDuration { days }),
            GrantDuration::Months(months) => TermDuration::Months(MonthsDuration { months }),
            GrantDuration::UntilBillingStarts => {
                TermDuration::UntilBillingStarts(UntilBillingStartsDuration {})
            }
            GrantDuration::Invoices(invoices) => {
                TermDuration::Invoices(InvoicesDuration { invoices })
            }
        }
    }
}

impl TermDurationInput {
    /// The duration as a grant stores it; its bounds are checked by the grant's window.
    pub fn to_grant(&self) -> GrantDuration {
        match self {
            TermDurationInput::Forever(_) => GrantDuration::Forever,
            TermDurationInput::Days(days) => GrantDuration::Days(days.days),
            TermDurationInput::Months(months) => GrantDuration::Months(months.months),
            TermDurationInput::UntilBillingStarts(_) => GrantDuration::UntilBillingStarts,
        }
    }

    /// The pointer under `at` a bound refuses, with its message: `days` 1 to 3,660, `months` 1
    /// to 120.
    pub fn out_of_bounds(&self, at: &str) -> Option<(String, String)> {
        match self {
            TermDurationInput::Days(days) if !(1..=MAX_GRANT_DAYS).contains(&days.days) => {
                Some((format!("{at}/days"), format!("1 to {MAX_GRANT_DAYS} days")))
            }
            TermDurationInput::Months(months)
                if !(1..=MAX_GRANT_MONTHS).contains(&months.months) =>
            {
                Some((
                    format!("{at}/months"),
                    format!("1 to {MAX_GRANT_MONTHS} months"),
                ))
            }
            _ => None,
        }
    }
}

/// The add-on is removed.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AddOnRemoved {}

/// The add-on stays, paid: at `price`, else at its catalog price.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AddOnKept {
    /// In the subscription's currency, its major unit; the catalog price when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = "decimal", example = "15")]
    pub price: Option<Decimal>,
}

/// What an add-on given for a window does at its end: `remove`, or `keep` it paid.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AddOnEnd {
    Remove(AddOnRemoved),
    Keep(AddOnKept),
}

/// What an add-on given for a window does at its end, as written: `remove`, or `keep` it paid.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AddOnEndInput {
    Remove(AddOnRemoved),
    Keep(AddOnKept),
}

impl Default for AddOnEndInput {
    fn default() -> Self {
        AddOnEndInput::Remove(AddOnRemoved {})
    }
}

impl AddOnEndInput {
    pub fn price(&self) -> Option<Decimal> {
        match self {
            AddOnEndInput::Remove(_) => None,
            AddOnEndInput::Keep(kept) => kept.price,
        }
    }
}

/// Which subscriptions promotional credit pays: any of the `customer`'s, or only the
/// `subscription` it is given on, ending with it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CreditScope {
    #[default]
    Customer,
    Subscription,
}

impl From<CouponCreditScope> for CreditScope {
    fn from(scope: CouponCreditScope) -> Self {
        match scope {
            CouponCreditScope::Customer => CreditScope::Customer,
            CouponCreditScope::Subscription => CreditScope::Subscription,
        }
    }
}

impl From<CreditScope> for CouponCreditScope {
    fn from(scope: CreditScope) -> Self {
        match scope {
            CreditScope::Customer => CouponCreditScope::Customer,
            CreditScope::Subscription => CouponCreditScope::Subscription,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_duration_reads_as_written() {
        for written in [
            json!({"type": "forever"}),
            json!({"type": "days", "days": 30}),
            json!({"type": "months", "months": 3}),
            json!({"type": "until_billing_starts"}),
        ] {
            let input: TermDurationInput = serde_json::from_value(written.clone()).unwrap();
            let read = serde_json::to_value(TermDuration::of_grant(input.to_grant())).unwrap();
            assert_eq!(read, written);
        }
    }

    #[test]
    fn a_duration_written_never_counts_invoices() {
        assert!(
            serde_json::from_value::<TermDurationInput>(json!({"type": "invoices", "invoices": 2}))
                .is_err()
        );
        let read =
            serde_json::to_value(TermDuration::of_grant(GrantDuration::Invoices(2))).unwrap();
        assert_eq!(read, json!({"type": "invoices", "invoices": 2}));
    }

    #[test]
    fn a_duration_out_of_bounds_names_its_field() {
        let days: TermDurationInput =
            serde_json::from_value(json!({"type": "days", "days": 0})).unwrap();
        assert_eq!(
            days.out_of_bounds("/window/duration").map(|(at, _)| at),
            Some("/window/duration/days".to_owned())
        );
        let months: TermDurationInput =
            serde_json::from_value(json!({"type": "months", "months": 121})).unwrap();
        assert!(months.out_of_bounds("/duration").is_some());
        let fine: TermDurationInput =
            serde_json::from_value(json!({"type": "months", "months": 120})).unwrap();
        assert!(fine.out_of_bounds("/duration").is_none());
    }

    #[test]
    fn an_add_on_end_reads_remove_or_keep() {
        let kept: AddOnEndInput =
            serde_json::from_value(json!({"type": "keep", "price": "15"})).unwrap();
        assert_eq!(kept.price(), Some(Decimal::from(15)));
        assert_eq!(
            serde_json::to_value(AddOnEnd::Remove(AddOnRemoved {})).unwrap(),
            json!({"type": "remove"})
        );
        assert!(serde_json::from_value::<AddOnEndInput>(json!({"type": "revert"})).is_err());
    }

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Percents {
        #[serde(with = "percent_str")]
        one: u32,
        #[serde(with = "percent_str::vec")]
        many: Vec<u32>,
    }

    #[test]
    fn a_whole_percent_reads_as_a_decimal_string() {
        let read: Percents =
            serde_json::from_value(serde_json::json!({"one": "10", "many": [80, "100"]})).unwrap();
        assert_eq!(
            read,
            Percents {
                one: 10,
                many: vec![80, 100]
            }
        );
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            serde_json::json!({"one": "10", "many": ["80", "100"]})
        );
        for refused in ["12.5", "-1", "ten"] {
            assert!(
                serde_json::from_value::<Percents>(serde_json::json!({"one": refused, "many": []}))
                    .is_err(),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_discount_value_is_a_percentage_or_fixed() {
        let fixed: DiscountValue = serde_json::from_value(
            json!({"type": "fixed", "currency": "EUR", "amount_decimal": "10", "amounts_decimal": {"USD": "11"}}),
        )
        .unwrap();
        assert!(matches!(fixed, DiscountValue::Fixed(_)));
        assert!(
            serde_json::from_value::<DiscountValue>(
                json!({"type": "fixed", "currency": "EUR", "amount": "10"})
            )
            .is_err(),
            "a decimal is never a plain `amount`"
        );
        assert!(
            serde_json::from_value::<DiscountValue>(
                json!({"type": "credit", "currency": "EUR", "amount_decimal": "10"})
            )
            .is_err()
        );
    }
}
