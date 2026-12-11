use super::enums::{BillingMetricAggregateEnum, UnitConversionRoundingEnum};
use crate::errors::StoreErrorReport;
use chrono::NaiveDateTime;
use std::collections::HashMap;

use crate::json_value_serde;
use common_domain::ids::{BillableMetricId, ProductFamilyId, ProductId, ResourceTypeId, TenantId};
use diesel_models::billable_metrics::{BillableMetricMetaRow, BillableMetricRow};
use o2o::o2o;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, o2o)]
#[try_map_owned(BillableMetricRow, StoreErrorReport)]
#[ghosts(money_in_minor_units: {@.measure.in_minor_units()})]
pub struct BillableMetric {
    pub id: BillableMetricId,
    pub name: String,
    pub description: Option<String>,
    /// The code its usage events carry; several metrics may read one.
    pub code: String,
    /// The code API v2 names it by: unique per tenant, immutable.
    pub catalog_code: String,
    #[map(~.into())]
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    #[map(~.map(| x | x.into()))]
    pub unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
    #[map(~.map(| x | x.try_into()).transpose()?)]
    pub segmentation_matrix: Option<SegmentationMatrix>,
    #[map(~.map(| x | x.try_into()).transpose()?)]
    pub filters: Option<MetricFilters>,
    pub usage_group_key: Option<String>,
    /// A property whose values break the metric's invoice lines down, leaving what they bill unchanged.
    pub usage_breakdown_key: Option<String>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub archived_at: Option<NaiveDateTime>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub product_id: Option<ProductId>,
    /// `None`: attributed to the customer only; see [`BillableMetric::attribution`].
    pub attributed_to_type_id: Option<ResourceTypeId>,
    pub attribution_property: Option<String>,
    #[from(Measure::from_columns(@.counts_money, @.money_in_minor_units))]
    #[into(counts_money, ~.is_money())]
    pub measure: Measure,
    /// The events of the customer the metric counts when read for a subscription.
    #[ghost({crate::usage_attribution::UsageScope::default()})]
    pub usage_scope: crate::usage_attribution::UsageScope,
    /// The dimensions the rate cards rating this metric read its usage by, grouped without
    /// filtering on their values.
    #[ghost({Vec::new()})]
    pub rated_dimensions: Vec<String>,
}

/// A metric attributed to a resource type: an event's resource is read from `property`, else
/// from the first of the type's keys the event has, canonical first (§3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricAttribution {
    pub type_id: ResourceTypeId,
    pub property: Option<String>,
}

impl BillableMetric {
    /// The factor dividing its usage into what is priced in a currency of `precision` decimals.
    pub fn conversion_factor(&self, precision: u8) -> Option<i32> {
        self.measure
            .conversion_factor(self.unit_conversion_factor, precision)
    }

    pub fn attribution(&self) -> Option<MetricAttribution> {
        self.attributed_to_type_id.map(|type_id| MetricAttribution {
            type_id,
            property: self.attribution_property.clone(),
        })
    }
}

/// What metering aggregates for a metric: a saved billable metric, or a draft from the editor.
#[derive(Clone, Debug)]
pub struct MetricDefinition {
    pub code: String,
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    pub segmentation_matrix: Option<SegmentationMatrix>,
    pub filters: Option<MetricFilters>,
}

impl From<&BillableMetric> for MetricDefinition {
    fn from(metric: &BillableMetric) -> Self {
        Self {
            code: metric.code.clone(),
            aggregation_type: metric.aggregation_type,
            aggregation_key: metric.aggregation_key.clone(),
            unit_conversion_factor: metric.unit_conversion_factor,
            segmentation_matrix: metric.segmentation_matrix.clone(),
            filters: metric.filters.clone(),
        }
    }
}

impl MetricDefinition {
    /// Raw usage in the metric's billed unit, before the rounding that applies to a period total.
    pub fn unrounded_units(&self, units: rust_decimal::Decimal) -> rust_decimal::Decimal {
        billing_core::pricing::unrounded_units(self.unit_conversion_factor, units)
    }

    /// The matrix as a filter, once every dimension lists values: an editor draft with a
    /// dimension still empty restricts nothing yet.
    pub fn complete_segmentation_matrix(&self) -> Option<&SegmentationMatrix> {
        self.segmentation_matrix
            .as_ref()
            .filter(|matrix| matrix.is_complete())
    }
}

impl BillableMetric {
    /// The matrix as a filter, once every dimension lists values: values are optional, a
    /// dimension declared without them filters nothing.
    pub fn complete_segmentation_matrix(&self) -> Option<&SegmentationMatrix> {
        self.segmentation_matrix
            .as_ref()
            .filter(|matrix| matrix.is_complete())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dimension {
    pub key: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SegmentationMatrix {
    Single(Dimension),
    Double {
        dimension1: Dimension,
        dimension2: Dimension,
    },
    Linked {
        dimension1_key: String,
        dimension2_key: String,
        values: HashMap<String, Vec<String>>,
    },
}

json_value_serde!(SegmentationMatrix);

impl SegmentationMatrix {
    /// Whether every dimension lists values.
    pub fn is_complete(&self) -> bool {
        match self {
            SegmentationMatrix::Single(dimension) => !dimension.values.is_empty(),
            SegmentationMatrix::Double {
                dimension1,
                dimension2,
            } => !dimension1.values.is_empty() && !dimension2.values.is_empty(),
            SegmentationMatrix::Linked { values, .. } => !values.is_empty(),
        }
    }

    pub fn keys(&self) -> Vec<&str> {
        match self {
            SegmentationMatrix::Single(dimension) => vec![dimension.key.as_str()],
            SegmentationMatrix::Double {
                dimension1,
                dimension2,
            } => vec![dimension1.key.as_str(), dimension2.key.as_str()],
            SegmentationMatrix::Linked {
                dimension1_key,
                dimension2_key,
                ..
            } => vec![dimension1_key.as_str(), dimension2_key.as_str()],
        }
    }
}

/// A blank breakdown key is no breakdown key.
pub fn normalize_usage_breakdown_key(key: Option<String>) -> Option<String> {
    key.map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
}

/// Breaking down by a property the metric already prices apart would only repeat its lines.
pub fn validate_usage_breakdown_key(
    usage_breakdown_key: Option<&str>,
    usage_group_key: Option<&str>,
    segmentation_matrix: Option<&SegmentationMatrix>,
) -> Result<(), String> {
    let Some(breakdown_key) = usage_breakdown_key else {
        return Ok(());
    };
    if usage_group_key == Some(breakdown_key) {
        return Err("the breakdown key cannot be the metric's group key".to_owned());
    }
    if segmentation_matrix.is_some_and(|matrix| matrix.keys().contains(&breakdown_key)) {
        return Err(
            "the breakdown key cannot be a segmentation dimension of the metric".to_owned(),
        );
    }
    Ok(())
}

/// UI-facing operator of a [`MetricFilter`]. `Equal`/`NotEqual` are the single-value
/// forms of `In`/`NotIn`; all four collapse to In/NotIn at the query-engine boundary.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MetricFilterOp {
    Equal,
    NotEqual,
    In,
    NotIn,
}

impl MetricFilterOp {
    /// True for the negation operators (`NotEqual`/`NotIn`) — those whose engine semantics
    /// are presence-required (an event missing the property is excluded).
    pub fn is_negation(self) -> bool {
        matches!(self, MetricFilterOp::NotEqual | MetricFilterOp::NotIn)
    }
}

/// A pre-aggregation filter on an event property. Restricts which raw events feed the
/// metric's aggregation (a WHERE-only condition), it does NOT split the result the way a
/// segmentation dimension does. Filters are ANDed together.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MetricFilter {
    pub property: String,
    pub op: MetricFilterOp,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct MetricFilters(pub Vec<MetricFilter>);

json_value_serde!(MetricFilters);

impl MetricFilters {
    /// Whether an event with these properties feeds the metric, as metering's ClickHouse query
    /// decides: a filter without values is skipped, an absent property reads as `""`, and a
    /// negation needs the property.
    pub fn admits(&self, properties: &HashMap<String, String>) -> bool {
        self.0
            .iter()
            .filter(|filter| !filter.values.is_empty())
            .all(|filter| match properties.get(&filter.property) {
                Some(value) => filter.values.contains(value) != filter.op.is_negation(),
                None => !filter.op.is_negation() && filter.values.iter().any(String::is_empty),
            })
    }
}

#[derive(Clone, Debug)]
pub struct BillableMetricNew {
    pub name: String,
    pub description: Option<String>,
    /// The code its usage events carry.
    pub code: String,
    /// Its own code, unique per tenant; the event code's, made unique, when none.
    pub catalog_code: Option<String>,
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    pub unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
    pub segmentation_matrix: Option<SegmentationMatrix>,
    pub filters: Option<MetricFilters>,
    pub usage_group_key: Option<String>,
    pub usage_breakdown_key: Option<String>,
    pub unit_label: Option<MetricUnitLabel>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub product_id: Option<ProductId>,
    /// `None`: the customer only.
    pub attributed_to: Option<MetricAttribution>,
    pub measure: Measure,
}

#[derive(Clone, Debug)]
pub struct BillableMetricUpdate {
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub unit_conversion_factor: Option<Option<i32>>,
    pub unit_conversion_rounding: Option<Option<UnitConversionRoundingEnum>>,
    pub segmentation_matrix: Option<Option<SegmentationMatrix>>,
    pub filters: Option<Option<MetricFilters>>,
    pub unit_label: Option<Option<MetricUnitLabel>>,
    pub usage_breakdown_key: Option<Option<String>>,
    /// `Some(None)`: back to the customer only. Applies to unfinalized periods.
    pub attributed_to: Option<Option<MetricAttribution>>,
    pub measure: Option<Measure>,
}

#[derive(Clone, Debug, o2o)]
#[from_owned(BillableMetricMetaRow)]
#[owned_into(BillableMetricMetaRow)]
#[ghosts(money_in_minor_units: {@.measure.in_minor_units()})]
pub struct BillableMetricMeta {
    pub id: BillableMetricId,
    pub name: String,
    pub code: String,
    pub description: Option<String>,
    #[map(~.into())]
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    /// Raw segmentation matrix JSON; its dimension keys are the properties this
    /// usage metric can be sliced by (surfaced as analytics breakdowns).
    pub segmentation_matrix: Option<serde_json::Value>,
    /// Raw filters JSON (array of `MetricFilter`); echoed into the analytics
    /// custom-metric so a saved metric explored in Reports is filtered like billing.
    pub filters: Option<serde_json::Value>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    pub created_at: NaiveDateTime,
    pub archived_at: Option<NaiveDateTime>,
    pub attributed_to_type_id: Option<ResourceTypeId>,
    pub attribution_property: Option<String>,
    #[from(Measure::from_columns(@.counts_money, @.money_in_minor_units))]
    #[into(counts_money, ~.is_money())]
    pub measure: Measure,
}

impl BillableMetricMeta {
    pub fn attribution(&self) -> Option<MetricAttribution> {
        self.attributed_to_type_id.map(|type_id| MetricAttribution {
            type_id,
            property: self.attribution_property.clone(),
        })
    }
}

pub const MAX_UNIT_LABEL_LEN: usize = 32;

/// What a metric's usage is: a quantity, or an amount of money in the subscription's currency.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Measure {
    #[default]
    Quantity,
    Money(AmountsIn),
}

/// How events write amounts of money: 19.99, or 1999 in the currency's minor unit (cents, yen,
/// fils), whatever its number of decimals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmountsIn {
    #[default]
    WholeUnits,
    MinorUnits,
}

impl Measure {
    pub fn from_columns(counts_money: bool, money_in_minor_units: bool) -> Self {
        match (counts_money, money_in_minor_units) {
            (false, _) => Measure::Quantity,
            (true, false) => Measure::Money(AmountsIn::WholeUnits),
            (true, true) => Measure::Money(AmountsIn::MinorUnits),
        }
    }

    /// What a patch leaves: a column it does not name keeps its stored value.
    pub fn patched(self, counts_money: Option<bool>, minor_units: Option<bool>) -> Self {
        Self::from_columns(
            counts_money.unwrap_or(self.is_money()),
            minor_units.unwrap_or(self.in_minor_units()),
        )
    }

    pub fn is_money(self) -> bool {
        matches!(self, Measure::Money(_))
    }

    pub fn in_minor_units(self) -> bool {
        self == Measure::Money(AmountsIn::MinorUnits)
    }

    /// The factor dividing its usage into what is priced, in a currency of `precision` decimals.
    pub fn conversion_factor(
        self,
        unit_conversion_factor: Option<i32>,
        precision: u8,
    ) -> Option<i32> {
        if self.in_minor_units() {
            (precision > 0).then(|| 10_i32.pow(u32::from(precision)))
        } else {
            unit_conversion_factor
        }
    }
}

/// A metric of money sums, or reads the least, most, mean or latest of, amounts: a count is no
/// amount. Their unit is the currency's, so they carry no conversion of their own.
pub fn validate_measure(
    measure: Measure,
    aggregation_type: BillingMetricAggregateEnum,
    unit_conversion_factor: Option<i32>,
    unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
) -> Result<(), String> {
    if !measure.is_money() {
        return Ok(());
    }
    if matches!(
        aggregation_type,
        BillingMetricAggregateEnum::Count | BillingMetricAggregateEnum::CountDistinct
    ) {
        return Err("a metric of money reads an amount, not a count of events".to_owned());
    }
    let rounds = !matches!(
        unit_conversion_rounding,
        None | Some(UnitConversionRoundingEnum::None)
    );
    match unit_conversion_factor {
        None | Some(1) if !rounds => Ok(()),
        _ => Err(
            "a metric of money reads amounts in whole units or in the currency's minor unit, not with a conversion factor or rounding"
                .to_owned(),
        ),
    }
}

/// What one unit of a metric is called, e.g. "token" / "tokens".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricUnitLabel {
    singular: String,
    plural: String,
}

impl MetricUnitLabel {
    /// Both or neither; a blank label counts as absent.
    pub fn parse(singular: Option<&str>, plural: Option<&str>) -> Result<Option<Self>, String> {
        fn present(label: Option<&str>) -> Option<&str> {
            label.map(str::trim).filter(|l| !l.is_empty())
        }
        match (present(singular), present(plural)) {
            (None, None) => Ok(None),
            (Some(singular), Some(plural)) => {
                for (field, label) in [("unit_singular", singular), ("unit_plural", plural)] {
                    if label.chars().count() > MAX_UNIT_LABEL_LEN {
                        return Err(format!(
                            "{field} cannot exceed {MAX_UNIT_LABEL_LEN} characters"
                        ));
                    }
                    if label.chars().any(char::is_control) {
                        return Err(format!("{field} cannot contain control characters"));
                    }
                }
                Ok(Some(Self {
                    singular: singular.to_owned(),
                    plural: plural.to_owned(),
                }))
            }
            _ => Err("unit_singular and unit_plural must be set together".to_owned()),
        }
    }

    pub fn singular(&self) -> &str {
        &self.singular
    }

    pub fn plural(&self) -> &str {
        &self.plural
    }

    pub fn into_parts(self) -> (String, String) {
        (self.singular, self.plural)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_metrics_read_amounts_without_a_factor_of_their_own() {
        use BillingMetricAggregateEnum::*;
        let minor = Measure::Money(AmountsIn::MinorUnits);
        assert!(
            validate_measure(
                Measure::Quantity,
                Count,
                Some(1000),
                Some(UnitConversionRoundingEnum::Up)
            )
            .is_ok()
        );
        assert!(validate_measure(minor, Sum, None, None).is_ok());
        assert!(
            validate_measure(
                Measure::Money(AmountsIn::WholeUnits),
                Max,
                Some(1),
                Some(UnitConversionRoundingEnum::None)
            )
            .is_ok()
        );
        assert!(validate_measure(minor, Sum, Some(100), None).is_err());
        assert!(validate_measure(minor, Count, None, None).is_err());
        assert!(validate_measure(minor, CountDistinct, None, None).is_err());
        assert!(
            validate_measure(minor, Sum, Some(1), Some(UnitConversionRoundingEnum::Up)).is_err()
        );
    }

    /// 1999 is 19.99 USD, 1999 JPY, 1.999 BHD and 0.1999 CLF.
    #[test]
    fn a_patch_keeps_the_column_it_does_not_name() {
        let minor = Measure::Money(AmountsIn::MinorUnits);
        let whole = Measure::Money(AmountsIn::WholeUnits);
        assert_eq!(whole.patched(None, Some(true)), minor);
        assert_eq!(minor.patched(Some(true), None), minor);
        assert_eq!(Measure::Quantity.patched(Some(true), None), whole);
        assert_eq!(minor.patched(Some(false), None), Measure::Quantity);
    }

    #[test]
    fn minor_units_follow_the_currency_decimals() {
        let minor = Measure::Money(AmountsIn::MinorUnits);
        assert_eq!(minor.conversion_factor(None, 2), Some(100));
        assert_eq!(minor.conversion_factor(None, 0), None);
        assert_eq!(minor.conversion_factor(None, 3), Some(1000));
        assert_eq!(minor.conversion_factor(None, 4), Some(10_000));
        let whole = Measure::Money(AmountsIn::WholeUnits);
        assert_eq!(whole.conversion_factor(None, 3), None);
        assert_eq!(
            Measure::Quantity.conversion_factor(Some(1000), 2),
            Some(1000)
        );
    }

    #[test]
    fn unit_label_is_both_or_neither_and_trimmed() {
        assert_eq!(MetricUnitLabel::parse(None, None), Ok(None));
        assert_eq!(MetricUnitLabel::parse(Some("  "), Some("")), Ok(None));
        let label = MetricUnitLabel::parse(Some(" token "), Some("tokens\t"))
            .unwrap()
            .unwrap();
        assert_eq!((label.singular(), label.plural()), ("token", "tokens"));
        assert!(MetricUnitLabel::parse(Some("token"), None).is_err());
        assert!(MetricUnitLabel::parse(Some(""), Some("tokens")).is_err());
        assert!(MetricUnitLabel::parse(Some(&"t".repeat(33)), Some("tokens")).is_err());
        assert!(MetricUnitLabel::parse(Some("tok\u{0}en"), Some("tokens")).is_err());
    }
}
