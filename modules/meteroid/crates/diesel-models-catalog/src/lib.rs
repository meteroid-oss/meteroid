//! Products, plans, prices and the rest of the catalog: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{
    DbResult, PgConn, debug_sql, enums, errors, extend, plan_versions, schema,
};

pub mod add_ons;
pub mod billable_metrics;
pub mod contract_milestones;
pub mod credit_units;
pub mod managed_quantities;
pub mod plan_component_prices;
pub mod plan_version_add_ons;
pub mod plan_version_adjustments;
pub mod plan_version_options;
pub mod plans;
pub mod portal_policies;
pub mod price_components;
pub mod prices;
pub mod product_families;
pub mod product_family_journeys;
pub mod products;
pub mod query;
pub mod rate_cards;
pub mod subscription_phases;
pub mod tax_categories;
pub mod volume_agreements;
