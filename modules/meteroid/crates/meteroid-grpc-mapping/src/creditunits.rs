//! Credit units as the dashboard reads them.
use meteroid_app::conversions::ProtoConv;
use meteroid_domain::credit_units as domain;
use meteroid_grpc::meteroid::api::creditunits::v1 as server;

/// `prices` may hold other units' prices: only this unit's active ones are kept.
pub fn domain_to_proto(
    unit: domain::CreditUnit,
    prices: &[domain::CreditUnitPrice],
) -> server::CreditUnit {
    server::CreditUnit {
        prices: prices
            .iter()
            .filter(|price| price.credit_unit_id == unit.id && price.archived_at.is_none())
            .map(price_to_proto)
            .collect(),
        id: unit.id.as_proto(),
        code: unit.code.into_inner(),
        name: unit.name,
        plural_name: unit.plural_name,
        symbol: unit.symbol,
        precision: i32::from(unit.precision),
        archived: unit.archived_at.is_some(),
        created_at: Some(unit.created_at.as_proto()),
        product_id: unit.product_id.map(|id| id.as_proto()),
    }
}

pub fn price_to_proto(price: &domain::CreditUnitPrice) -> server::CreditUnitPrice {
    server::CreditUnitPrice {
        id: price.id.as_proto(),
        currency: price.currency.clone(),
        unit_price: price.unit_price.normalize().to_string(),
        created_at: price.created_at.as_proto(),
        archived_at: price.archived_at.map(|at| at.as_proto()),
    }
}
