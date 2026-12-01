//! Organizations, tenants, users, connectors, invoicing entities and outgoing webhooks: their rows and queries.

// Diesel queries over the wide tables.
#![recursion_limit = "256"]

use diesel_models_core::{DbResult, PgConn, customers, debug_sql, enums, errors, extend, schema};

pub mod api_idempotency;
pub mod api_tokens;
pub mod bank_accounts;
pub mod connector_sync_issues;
pub mod connectors;
pub mod customer_connection;
pub mod instance_telemetry;
pub mod invoicing_entities;
pub mod invoicing_entity_email_settings;
pub mod oauth_verifiers;
pub mod org_security_audit_log;
pub mod organization_invites;
pub mod organization_members;
pub mod organizations;
pub mod passkeys;
pub mod password_reset_tokens;
pub mod portal_tokens;
pub mod query;
pub mod roles;
pub mod sandbox_seed;
pub mod sso;
pub mod stored_object;
pub mod tenant_modules;
pub mod tenants;
pub mod users;
pub mod webhooks;
pub mod webhooks_out;
