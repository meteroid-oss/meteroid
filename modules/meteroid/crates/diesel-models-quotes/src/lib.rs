//! Quotes, checkout sessions and purchase links: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{
    DbResult, PgConn, customers, debug_sql, enums, errors, extend, lock, schema,
};

pub mod checkout_sessions;
pub mod purchase_links;
pub mod query;
pub mod quote_add_ons;
pub mod quote_adjustments;
pub mod quote_approvals;
pub mod quote_comments;
pub mod quote_contract_values;
pub mod quote_coupons;
pub mod quote_drafts;
pub mod quote_lifecycle;
pub mod quote_offers;
pub mod quote_recipient_engagement;
pub mod quote_revisions;
pub mod quote_signing;
pub mod quote_views;
pub mod quotes;
