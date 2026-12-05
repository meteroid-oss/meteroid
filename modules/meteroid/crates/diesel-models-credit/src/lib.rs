//! Customer credit and entitlements: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{
    DbResult, PgConn, credit_inputs, debug_sql, enums, errors, extend, lock, schema,
};

pub mod customer_credit;
pub mod entitlement_app_counts;
pub mod entitlements;
pub mod feature_requests;
pub mod payment_reversal_movements;
pub mod query;
