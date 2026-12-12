//! A billable metric's definition hash: SHA-256 of a canonical JSON of exactly what of the metric
//! changes the usage metering returns or the quantity billed from it. Keys sorted, absent fields
//! left out, so a field added later keeps the hashes of the metrics without it. A read's other
//! parameters (its rate cards' dimensions, its subscription's attribution) are not the metric's.

use crate::billable_metrics::{
    BillableMetric, Dimension, MetricFilterOp, MetricFilters, SegmentationMatrix,
};
use crate::enums::{BillingMetricAggregateEnum, UnitConversionRoundingEnum};
use common_domain::ids::BaseId;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Bumped when the encoding below changes meaning: every hash changes with it.
const ENCODING_VERSION: i64 = 1;

enum Canon {
    Int(i64),
    Str(String),
    List(Vec<Canon>),
    Object(BTreeMap<&'static str, Canon>),
}

impl Canon {
    fn encoded(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Canon::Int(value) => out.push_str(&value.to_string()),
            Canon::Str(value) => out.push_str(&json_string(value)),
            Canon::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Canon::Object(fields) => {
                out.push('{');
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_string(key));
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{}\"", value.escape_default()))
}

fn str(value: &str) -> Canon {
    Canon::Str(value.to_owned())
}

/// A set: sorted by encoding, duplicates dropped, since metering reads it as a set.
fn set_of(items: impl IntoIterator<Item = Canon>) -> Canon {
    let mut items: Vec<(String, Canon)> = items.into_iter().map(|c| (c.encoded(), c)).collect();
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items.dedup_by(|a, b| a.0 == b.0);
    Canon::List(items.into_iter().map(|(_, item)| item).collect())
}

fn set<'a>(values: impl IntoIterator<Item = &'a String>) -> Canon {
    set_of(values.into_iter().map(|value| str(value)))
}

fn aggregation(aggregation: BillingMetricAggregateEnum) -> &'static str {
    match aggregation {
        BillingMetricAggregateEnum::Count => "count",
        BillingMetricAggregateEnum::Latest => "latest",
        BillingMetricAggregateEnum::Max => "max",
        BillingMetricAggregateEnum::Min => "min",
        BillingMetricAggregateEnum::Mean => "mean",
        BillingMetricAggregateEnum::Sum => "sum",
        BillingMetricAggregateEnum::CountDistinct => "count_distinct",
    }
}

fn rounding(rounding: &UnitConversionRoundingEnum) -> &'static str {
    match rounding {
        UnitConversionRoundingEnum::Up => "up",
        UnitConversionRoundingEnum::Down => "down",
        UnitConversionRoundingEnum::Nearest => "nearest",
        UnitConversionRoundingEnum::NearestHalf => "nearest_half",
        UnitConversionRoundingEnum::NearestDecile => "nearest_decile",
        UnitConversionRoundingEnum::None => "none",
    }
}

/// The filters metering applies: one without values filters nothing, `equal` is a one-value `in`,
/// and filters are ANDed, so their order is not kept.
fn filters(filters: &MetricFilters) -> Option<Canon> {
    let applied: Vec<Canon> = filters
        .0
        .iter()
        .filter(|filter| !filter.values.is_empty())
        .map(|filter| {
            let op = match filter.op {
                MetricFilterOp::Equal | MetricFilterOp::In => "in",
                MetricFilterOp::NotEqual | MetricFilterOp::NotIn => "not_in",
            };
            Canon::Object(BTreeMap::from([
                ("property", str(&filter.property)),
                ("op", str(op)),
                ("values", set(&filter.values)),
            ]))
        })
        .collect();
    (!applied.is_empty()).then(|| set_of(applied))
}

fn dimension(dimension: &Dimension) -> Canon {
    Canon::Object(BTreeMap::from([
        ("key", str(&dimension.key)),
        ("values", set(&dimension.values)),
    ]))
}

fn matrix(matrix: &SegmentationMatrix) -> Canon {
    match matrix {
        SegmentationMatrix::Single(single) => Canon::Object(BTreeMap::from([
            ("kind", str("single")),
            ("dimension1", dimension(single)),
        ])),
        SegmentationMatrix::Double {
            dimension1,
            dimension2,
        } => Canon::Object(BTreeMap::from([
            ("kind", str("double")),
            ("dimension1", dimension(dimension1)),
            ("dimension2", dimension(dimension2)),
        ])),
        SegmentationMatrix::Linked {
            dimension1_key,
            dimension2_key,
            values,
        } => {
            let linked = values
                .iter()
                .map(|(value, linked)| Canon::List(vec![str(value), set(linked)]));
            Canon::Object(BTreeMap::from([
                ("kind", str("linked")),
                ("dimension1_key", str(dimension1_key)),
                ("dimension2_key", str(dimension2_key)),
                ("values", set_of(linked)),
            ]))
        }
    }
}

impl BillableMetric {
    /// The canonical form [`Self::definition_hash`] hashes.
    pub fn canonical_definition(&self) -> String {
        let mut fields: BTreeMap<&'static str, Canon> = BTreeMap::from([
            ("v", Canon::Int(ENCODING_VERSION)),
            ("code", str(&self.code)),
            ("aggregation", str(aggregation(self.aggregation_type))),
        ]);
        let mut optional = |key: &'static str, value: Option<Canon>| {
            if let Some(value) = value {
                fields.insert(key, value);
            }
        };
        // Metering counts events whatever their value: a count reads no key.
        optional(
            "aggregation_key",
            self.aggregation_key
                .as_deref()
                .filter(|_| self.aggregation_type != BillingMetricAggregateEnum::Count)
                .map(str),
        );
        optional("filters", self.filters.as_ref().and_then(filters));
        // An incomplete matrix neither filters nor groups: metering is not given it.
        optional("matrix", self.complete_segmentation_matrix().map(matrix));
        optional("group_key", self.usage_group_key.as_deref().map(str));
        optional(
            "unit_conversion_factor",
            self.unit_conversion_factor
                .filter(|factor| *factor != 1)
                .map(|factor| Canon::Int(i64::from(factor))),
        );
        optional(
            "unit_conversion_rounding",
            self.unit_conversion_rounding
                .as_ref()
                .filter(|_| self.unit_conversion_factor.is_some_and(|f| f != 1))
                .map(|r| str(rounding(r))),
        );
        // Money in minor units bills its amounts divided by the currency's minor unit.
        optional(
            "amounts_in",
            self.measure.in_minor_units().then(|| str("minor_units")),
        );
        optional(
            "attributed_to_type_id",
            self.attributed_to_type_id
                .map(|id| Canon::Str(id.as_uuid().as_hyphenated().to_string())),
        );
        optional(
            "attribution_property",
            self.attribution_property
                .as_deref()
                .filter(|_| self.attributed_to_type_id.is_some())
                .map(str),
        );
        Canon::Object(fields).encoded()
    }

    /// SHA-256 (lowercase hex) of [`Self::canonical_definition`]: equal across processes,
    /// machines and Rust versions for metrics that compute the same usage.
    pub fn definition_hash(&self) -> String {
        hex::encode(Sha256::digest(self.canonical_definition().as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billable_metrics::{AmountsIn, Measure, MetricFilter};
    use chrono::NaiveDateTime;
    use common_domain::ids::{
        BillableMetricId, ProductFamilyId, ProductId, ResourceTypeId, TenantId,
    };
    use std::collections::HashMap;

    fn metric() -> BillableMetric {
        BillableMetric {
            id: BillableMetricId::new(),
            name: "API calls".to_owned(),
            description: Some("Calls to the public API".to_owned()),
            code: "api_call".to_owned(),
            catalog_code: "api_calls".to_owned(),
            aggregation_type: BillingMetricAggregateEnum::Sum,
            aggregation_key: Some("tokens".to_owned()),
            unit_conversion_factor: Some(1000),
            unit_conversion_rounding: Some(UnitConversionRoundingEnum::Up),
            segmentation_matrix: Some(SegmentationMatrix::Single(Dimension {
                key: "region".to_owned(),
                values: vec!["eu".to_owned(), "us".to_owned()],
            })),
            filters: Some(MetricFilters(vec![
                MetricFilter {
                    property: "env".to_owned(),
                    op: MetricFilterOp::Equal,
                    values: vec!["prod".to_owned()],
                },
                MetricFilter {
                    property: "model".to_owned(),
                    op: MetricFilterOp::NotIn,
                    values: vec!["b".to_owned(), "a".to_owned()],
                },
            ])),
            usage_group_key: Some("project".to_owned()),
            usage_breakdown_key: None,
            unit_singular: None,
            unit_plural: None,
            created_at: NaiveDateTime::default(),
            updated_at: None,
            archived_at: None,
            tenant_id: TenantId::new(),
            product_family_id: ProductFamilyId::new(),
            product_id: None,
            attributed_to_type_id: None,
            attribution_property: None,
            measure: Measure::Quantity,
            usage_scope: Default::default(),
            rated_dimensions: Vec::new(),
        }
    }

    /// Pinned: a change to this value changes every stored hash, so it needs a new encoding
    /// version rather than an edit of the expectation.
    #[test]
    fn the_hash_is_pinned() {
        let metric = metric();
        assert_eq!(
            metric.canonical_definition(),
            r#"{"aggregation":"sum","aggregation_key":"tokens","code":"api_call","filters":[{"op":"in","property":"env","values":["prod"]},{"op":"not_in","property":"model","values":["a","b"]}],"group_key":"project","matrix":{"dimension1":{"key":"region","values":["eu","us"]},"kind":"single"},"unit_conversion_factor":1000,"unit_conversion_rounding":"up","v":1}"#
        );
        assert_eq!(
            metric.definition_hash(),
            "167dbc86c26de6a8c0c57581217d4920f0e2cf250d41ad1a7500c4856feb6a55"
        );
        let bare = BillableMetric {
            aggregation_type: BillingMetricAggregateEnum::Count,
            aggregation_key: None,
            unit_conversion_factor: None,
            unit_conversion_rounding: None,
            segmentation_matrix: None,
            filters: None,
            usage_group_key: None,
            ..metric
        };
        assert_eq!(
            bare.canonical_definition(),
            r#"{"aggregation":"count","code":"api_call","v":1}"#
        );
        assert_eq!(
            bare.definition_hash(),
            "6d0bd0951f876644d810c394259efeafd0db7edcea766492e2dc5f32535c1046"
        );
    }

    #[test]
    fn what_does_not_change_the_usage_does_not_change_the_hash() {
        let base = metric();
        let hash = base.definition_hash();
        let relabelled = BillableMetric {
            id: BillableMetricId::new(),
            name: "Renamed".to_owned(),
            description: None,
            catalog_code: "other".to_owned(),
            unit_singular: Some("call".to_owned()),
            unit_plural: Some("calls".to_owned()),
            created_at: NaiveDateTime::MAX,
            updated_at: Some(NaiveDateTime::MAX),
            archived_at: Some(NaiveDateTime::MAX),
            tenant_id: TenantId::new(),
            product_family_id: ProductFamilyId::new(),
            product_id: Some(ProductId::new()),
            usage_breakdown_key: Some("team".to_owned()),
            measure: Measure::Money(AmountsIn::WholeUnits),
            ..base.clone()
        };
        assert_eq!(relabelled.definition_hash(), hash);
        let in_cents = BillableMetric {
            measure: Measure::Money(AmountsIn::MinorUnits),
            ..base.clone()
        };
        assert_ne!(in_cents.definition_hash(), hash);

        let count = BillableMetric {
            aggregation_type: BillingMetricAggregateEnum::Count,
            ..base.clone()
        };
        assert_eq!(
            BillableMetric {
                aggregation_key: None,
                ..count.clone()
            }
            .definition_hash(),
            count.definition_hash(),
            "a count reads no key"
        );

        let reordered = BillableMetric {
            filters: Some(MetricFilters(vec![
                MetricFilter {
                    property: "model".to_owned(),
                    op: MetricFilterOp::NotIn,
                    values: vec!["a".to_owned(), "b".to_owned(), "a".to_owned()],
                },
                MetricFilter {
                    property: "env".to_owned(),
                    op: MetricFilterOp::In,
                    values: vec!["prod".to_owned()],
                },
                MetricFilter {
                    property: "ignored".to_owned(),
                    op: MetricFilterOp::In,
                    values: vec![],
                },
            ])),
            segmentation_matrix: Some(SegmentationMatrix::Single(Dimension {
                key: "region".to_owned(),
                values: vec!["us".to_owned(), "eu".to_owned()],
            })),
            ..base.clone()
        };
        assert_eq!(reordered.definition_hash(), hash);

        let unconverted = BillableMetric {
            unit_conversion_factor: None,
            unit_conversion_rounding: None,
            ..base.clone()
        };
        assert_eq!(
            BillableMetric {
                unit_conversion_factor: Some(1),
                unit_conversion_rounding: Some(UnitConversionRoundingEnum::Nearest),
                ..base.clone()
            }
            .definition_hash(),
            unconverted.definition_hash()
        );
        assert_eq!(
            BillableMetric {
                attribution_property: Some("key".to_owned()),
                ..base.clone()
            }
            .definition_hash(),
            hash
        );
    }

    #[test]
    fn each_field_that_changes_the_usage_changes_the_hash() {
        let base = metric();
        let hash = base.definition_hash();
        let variants: Vec<(&str, BillableMetric)> = vec![
            (
                "code",
                BillableMetric {
                    code: "api_calls".to_owned(),
                    ..base.clone()
                },
            ),
            (
                "aggregation",
                BillableMetric {
                    aggregation_type: BillingMetricAggregateEnum::Max,
                    ..base.clone()
                },
            ),
            (
                "aggregation key",
                BillableMetric {
                    aggregation_key: Some("bytes".to_owned()),
                    ..base.clone()
                },
            ),
            (
                "no aggregation key",
                BillableMetric {
                    aggregation_key: None,
                    ..base.clone()
                },
            ),
            (
                "filter value",
                BillableMetric {
                    filters: Some(MetricFilters(vec![MetricFilter {
                        property: "env".to_owned(),
                        op: MetricFilterOp::Equal,
                        values: vec!["staging".to_owned()],
                    }])),
                    ..base.clone()
                },
            ),
            (
                "filter op",
                BillableMetric {
                    filters: Some(MetricFilters(vec![
                        MetricFilter {
                            property: "env".to_owned(),
                            op: MetricFilterOp::NotEqual,
                            values: vec!["prod".to_owned()],
                        },
                        MetricFilter {
                            property: "model".to_owned(),
                            op: MetricFilterOp::NotIn,
                            values: vec!["a".to_owned(), "b".to_owned()],
                        },
                    ])),
                    ..base.clone()
                },
            ),
            (
                "no filters",
                BillableMetric {
                    filters: None,
                    ..base.clone()
                },
            ),
            (
                "matrix values",
                BillableMetric {
                    segmentation_matrix: Some(SegmentationMatrix::Single(Dimension {
                        key: "region".to_owned(),
                        values: vec!["eu".to_owned()],
                    })),
                    ..base.clone()
                },
            ),
            (
                "matrix shape",
                BillableMetric {
                    segmentation_matrix: Some(SegmentationMatrix::Linked {
                        dimension1_key: "region".to_owned(),
                        dimension2_key: "zone".to_owned(),
                        values: HashMap::from([("eu".to_owned(), vec!["a".to_owned()])]),
                    }),
                    ..base.clone()
                },
            ),
            (
                "group key",
                BillableMetric {
                    usage_group_key: Some("team".to_owned()),
                    ..base.clone()
                },
            ),
            (
                "conversion factor",
                BillableMetric {
                    unit_conversion_factor: Some(100),
                    ..base.clone()
                },
            ),
            (
                "conversion rounding",
                BillableMetric {
                    unit_conversion_rounding: Some(UnitConversionRoundingEnum::Down),
                    ..base.clone()
                },
            ),
            (
                "attribution",
                BillableMetric {
                    attributed_to_type_id: Some(ResourceTypeId::new()),
                    ..base.clone()
                },
            ),
        ];
        let mut seen = std::collections::HashSet::from([hash]);
        for (field, variant) in variants {
            assert!(
                seen.insert(variant.definition_hash()),
                "a change of {field} keeps the hash"
            );
        }
    }

    #[test]
    fn strings_are_escaped_so_no_two_definitions_collide() {
        let base = BillableMetric {
            filters: None,
            segmentation_matrix: None,
            ..metric()
        };
        let quoted = BillableMetric {
            code: "a\",\"code\":\"b".to_owned(),
            ..base.clone()
        };
        assert!(
            quoted
                .canonical_definition()
                .contains(r#""code":"a\",\"code\":\"b""#)
        );
        assert_ne!(quoted.definition_hash(), base.definition_hash());
        let accented = BillableMetric {
            code: "appel_\u{e9}t\u{e9}".to_owned(),
            ..base
        };
        assert!(accented.canonical_definition().contains("appel_été"));
    }
}
