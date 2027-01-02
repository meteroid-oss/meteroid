use meteroid_domain as domain;
use meteroid_domain::billable_metrics::MetricFilters;
use meteroid_rest_common::datetime::ApiDateTime;

use super::model::*;

/// REST filter list → domain. Empty maps to `None` so nothing is persisted.
pub fn rest_filters_to_domain(filters: Vec<MetricFilter>) -> Option<MetricFilters> {
    if filters.is_empty() {
        None
    } else {
        Some(MetricFilters(filters.into_iter().map(Into::into).collect()))
    }
}

fn domain_filters_to_rest(filters: Option<MetricFilters>) -> Vec<MetricFilter> {
    filters
        .map(|MetricFilters(list)| list.into_iter().map(Into::into).collect())
        .unwrap_or_default()
}

pub fn metric_to_rest(metric: domain::BillableMetric) -> Metric {
    let attributed_to = metric.attribution().into();
    let (measures, amounts_in) = super::measure::api_measure(metric.measure);
    Metric {
        id: metric.id,
        name: metric.name,
        code: metric.code,
        description: metric.description,
        aggregation_type: metric.aggregation_type.into(),
        aggregation_key: metric.aggregation_key,
        unit_conversion: match (
            metric.unit_conversion_factor,
            metric.unit_conversion_rounding,
        ) {
            (Some(factor), Some(rounding)) => Some(UnitConversion {
                factor,
                rounding: rounding.into(),
            }),
            _ => None,
        },
        segmentation_matrix: metric.segmentation_matrix.map(Into::into),
        filters: domain_filters_to_rest(metric.filters),
        usage_group_key: metric.usage_group_key,
        usage_breakdown_key: metric.usage_breakdown_key,
        unit_singular: metric.unit_singular,
        unit_plural: metric.unit_plural,
        product_family_id: metric.product_family_id,
        product_id: metric.product_id,
        attributed_to,
        measures,
        amounts_in,
        created_at: ApiDateTime::utc(metric.created_at),
        archived_at: metric.archived_at.map(ApiDateTime::utc),
    }
}

pub fn metric_meta_to_rest(meta: domain::BillableMetricMeta) -> MetricSummary {
    let attributed_to = meta.attribution().into();
    let (measures, amounts_in) = super::measure::api_measure(meta.measure);
    MetricSummary {
        id: meta.id,
        name: meta.name,
        code: meta.code,
        description: meta.description,
        aggregation_type: meta.aggregation_type.into(),
        aggregation_key: meta.aggregation_key,
        unit_singular: meta.unit_singular,
        attributed_to,
        unit_plural: meta.unit_plural,
        measures,
        amounts_in,
        created_at: ApiDateTime::utc(meta.created_at),
        archived_at: meta.archived_at.map(ApiDateTime::utc),
    }
}

impl From<Option<domain::MetricAttribution>> for AttributedTo {
    fn from(attribution: Option<domain::MetricAttribution>) -> Self {
        attribution.map_or(AttributedTo::Customer, |a| AttributedTo::Type {
            type_id: a.type_id,
            property: a.property,
        })
    }
}

impl From<AttributedTo> for Option<domain::MetricAttribution> {
    fn from(attributed_to: AttributedTo) -> Self {
        match attributed_to {
            AttributedTo::Customer => None,
            AttributedTo::Type { type_id, property } => {
                Some(domain::MetricAttribution { type_id, property })
            }
        }
    }
}
