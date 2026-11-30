//! Trial offers, offers and coupons: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{DbResult, PgConn, debug_sql, enums, errors, extend, lock, schema};

pub mod applied_coupons;
pub mod coupon_add_ons;
pub mod coupon_plans;
pub mod coupons;
pub mod offers;
pub mod query;
pub mod trial_offers;
