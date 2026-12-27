//! The Diesel rows and queries of every table, at one path. Each area is its own crate so the
//! areas type-check in parallel; this crate only re-exports them.

pub use diesel_models_billing::{
    billing_controller, credit_notes, customer_payment_methods, invoice_finalize_failures,
    invoice_usage_snapshots, invoices, payments, subscription_add_ons, subscription_adjustments,
    subscription_components, subscription_events, subscription_facts, subscriptions,
};
pub use diesel_models_catalog::{
    add_ons, billable_metrics, contract_milestones, credit_units, managed_quantities,
    plan_component_prices, plan_version_add_ons, plan_version_adjustments, plan_version_options,
    plans, portal_policies, price_components, prices, product_families, product_family_journeys,
    products, rate_cards, subscription_phases, tax_categories, volume_agreements,
};
pub use diesel_models_core::{DbResult, PgConn, aliases, debug_sql, enums, run, schema};
pub use diesel_models_core::{
    credit_inputs, customer_acquisition, customers, dead_letter, errors, extend, lock,
    outbox_event, pgmq, plan_change_settings, plan_versions, production_revenue, renewals,
};
pub use diesel_models_credit::{
    customer_credit, entitlement_app_counts, entitlements, feature_requests,
    payment_reversal_movements,
};
pub use diesel_models_dunning::{
    invoice_carry_forward, payment_reminders, replay_holds, slot_transactions,
    subscription_changes, subscription_usage_filters,
};
pub use diesel_models_offers::{
    applied_coupons, coupon_add_ons, coupon_plans, coupons, offers, trial_offers,
};
pub use diesel_models_ops::home_figures;
pub use diesel_models_ops::{
    accounting, batch_jobs, bi, custom_property_definitions, dunning_policy, email_kind_audience,
    email_send_claim, entity_activity, entity_list_views, finance_exports,
    historical_rates_from_usd, invoice_annex_templates, promo_code_attempts, resources,
    revenue_stats, sent_email, stats,
};
pub use diesel_models_org::{
    api_idempotency, api_tokens, bank_accounts, connector_sync_issues, connectors,
    customer_connection, instance_telemetry, invoicing_entities, invoicing_entity_email_settings,
    oauth_verifiers, org_security_audit_log, organization_invites, organization_members,
    organizations, passkeys, password_reset_tokens, portal_tokens, roles, sandbox_seed, sso,
    stored_object, tenant_modules, tenants, users, webhooks, webhooks_out,
};
pub use diesel_models_quotes::{
    checkout_sessions, purchase_links, quote_add_ons, quote_adjustments, quote_approvals,
    quote_comments, quote_contract_values, quote_coupons, quote_drafts, quote_lifecycle,
    quote_offers, quote_recipient_engagement, quote_revisions, quote_signing, quote_views, quotes,
};

pub mod query {
    pub use diesel_models_billing::query::{
        billing_controller, credit_forecast, credit_notes, customer_payment_methods, frozen_usage,
        invoice_finalize_failures, invoice_usage_snapshots, invoices, payment_transactions,
        subscription_add_ons, subscription_adjustments, subscription_components,
        subscription_events, subscription_facts, subscriptions, subscriptions_lifecycle,
        tax_reports,
    };
    pub use diesel_models_catalog::query::{
        add_ons, billable_metrics, catalog_codes, contract_milestones, credit_units, eligibility,
        managed_quantities, plan_component_prices, plan_version_add_ons, plan_version_adjustments,
        plan_version_options, plans, portal_policies, price_components, prices, product_families,
        product_family_journeys, products, rate_cards, subscription_phases, tax_categories,
        volume_agreements,
    };
    pub use diesel_models_core::query::{
        advisory_lock, customer_acquisition, customers, dead_letter, encrypted_columns,
        outbox_event, pgmq, plan_change_settings, plan_versions, production_revenue, renewals,
        trial_plans,
    };
    pub use diesel_models_credit::query::{
        credit_inputs, credit_reversal_sweep, credit_rules, credit_usage, customer_credit,
        customer_credit_activity, customer_credit_operation, entitlement_app_counts,
        entitlement_reads, entitlements, feature_filters, feature_requests,
        payment_reversal_movements,
    };
    pub use diesel_models_dunning::query::{
        invoice_claims_moved, lifecycle_notices, one_off_passes, payment_reminders,
        slot_transactions, subscription_changes, subscription_usage_filters,
    };
    pub use diesel_models_offers::query::{
        applied_coupons, coupon_add_ons, coupon_plans, coupons, offers, trial_offers,
    };
    pub use diesel_models_ops::query::home_attention;
    pub use diesel_models_ops::query::home_figures;
    pub use diesel_models_ops::query::{
        account_signals, accounting, alert_settings, batch_jobs, bi, custom_property_definitions,
        dunning_policy, email_kind_audience, email_send_claim, entity_activity, entity_display,
        entity_list_views, finance_exports, historical_rates_from_usd, invoice_annex_templates,
        promo_code_attempts, resources, revenue_stats, sent_email, stats,
    };
    pub use diesel_models_org::query::{
        api_idempotency, api_tokens, bank_accounts, connector_sync_issues, connectors,
        customer_connections, instance_telemetry, invoicing_entities,
        invoicing_entity_email_settings, oauth_verifiers, org_security_audit_log,
        organization_invites, organization_members, organizations, passkeys, password_reset_tokens,
        portal_tokens, roles, sandbox_seed, sso, stored_object, tenant_copy, tenant_modules,
        tenants, users, webhooks, webhooks_out,
    };
    pub use diesel_models_quotes::query::{
        checkout_sessions, customer_hierarchy, purchase_links, quote_add_ons, quote_adjustments,
        quote_approvals, quote_comments, quote_contract_values, quote_coupons, quote_drafts,
        quote_lifecycle, quote_offers, quote_recipient_engagement, quote_revisions, quote_signing,
        quote_views, quotes,
    };
    pub mod home_outlook;
    pub mod portal_credit;
}
