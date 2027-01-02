use meteroid_domain as domain;
use meteroid_domain::prices::FeeStructure;
use meteroid_rest_common::datetime::ApiDateTime;

use super::model::*;

/// A product as REST v1 shows it: its fee type and structure are those of the charges using it
/// when they all bill it one way, else the structure it kept, absent otherwise.
pub fn product_to_rest(product: domain::Product, charge_structures: &[FeeStructure]) -> Product {
    let single = domain::products::single_structure(charge_structures)
        .or(product.legacy_fee_structure.as_ref());
    Product {
        id: product.id,
        name: product.name,
        description: product.description,
        fee_type: single.map(|fs| fs.fee_type().into()),
        fee_structure: single.map(fee_structure_to_rest),
        product_family_id: product.product_family_id,
        catalog: product.catalog,
        created_at: ApiDateTime::utc(product.created_at),
        archived_at: product.archived_at.map(ApiDateTime::utc),
        icon: product.icon,
        color: product.color,
    }
}

fn fee_structure_to_rest(fs: &FeeStructure) -> ProductFeeStructure {
    ProductFeeStructure::from(fs.clone())
}
