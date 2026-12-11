//! Subscriptions, invoices and payments, which reference one another: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{
    DbResult, PgConn, customers, debug_sql, enums, errors, extend, lock, plan_versions, schema,
};

pub mod billing_controller;
pub mod credit_notes;
pub mod customer_payment_methods;
pub mod invoice_finalize_failures;
pub mod invoice_usage_snapshots;
pub mod invoices;
pub mod payments;
pub mod query;
pub mod subscription_add_ons;
pub mod subscription_adjustments;
pub mod subscription_components;
pub mod subscription_events;
pub mod subscription_facts;
pub mod subscriptions;
