//! Batch jobs, activity, stats and the other tables no area owns: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{DbResult, PgConn, debug_sql, enums, errors, extend, lock, schema};

pub mod accounting;
pub mod batch_jobs;
pub mod bi;
pub mod custom_property_definitions;
pub mod dunning_policy;
pub mod email_kind_audience;
pub mod email_send_claim;
pub mod entity_activity;
pub mod entity_list_views;
pub mod finance_exports;
pub mod historical_rates_from_usd;
pub mod home_figures;
pub mod invoice_annex_templates;
pub mod promo_code_attempts;
pub mod query;
pub mod resources;
pub mod revenue_stats;
pub mod sent_email;
pub mod stats;
