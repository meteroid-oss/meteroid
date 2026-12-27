//! Invoices, credit, catalog, quotes, minimums and payment reminders.
//! The integration tests are four binaries that compile in parallel; a module and the modules
//! it borrows from share one.

use meteroid_testkit::{data, harness, helpers, metering_it, meteroid_it};

mod test_add_ons;
mod test_billable_metric;
mod test_billing;
mod test_billing_cycle_reset;
mod test_cadence_change;
mod test_catalog_codes;
mod test_change_draft_deletion;
mod test_coupon;
mod test_coupon_ending;
mod test_credit_business_time;
mod test_credit_cost_basis;
mod test_credit_inputs;
mod test_credit_note;
mod test_credit_note_give_back;
mod test_credit_paid_bonus;
mod test_credit_product_scope;
mod test_credit_promotional;
mod test_credit_promotional_tax;
mod test_credit_tax_documents;
mod test_credit_unit_sales;
mod test_credit_unrecovered;
mod test_credit_usage_schema;
mod test_customer_credit;
mod test_customer_credit_topup;
mod test_customer_payment_notices;
mod test_einvoicing_fields;
mod test_einvoicing_settings;
mod test_einvoicing_visibility;
mod test_entitlement_credit_balance;
mod test_entitlement_credit_grants;
mod test_entitlement_credit_limits;
mod test_finance_exports;
mod test_fixed_quantity_models;
mod test_free_plan_editor;
mod test_future_start_cycles;
mod test_invoice_auto_collection;
mod test_invoice_computation;
mod test_invoice_deletion;
mod test_invoice_edits;
mod test_invoice_usage_snapshot;
mod test_invoicing_entity;
mod test_mains_cancellations_migrated;
mod test_manual_invoice_net_terms;
mod test_minimum_tax;
mod test_minimum_true_up;
mod test_one_off_invoice_tax;
mod test_payment_method_fingerprint;
mod test_payment_method_removal;
mod test_payment_reminder_gates;
mod test_payment_reminder_send;
mod test_payment_reminders;
mod test_pending_changes_conversion;
mod test_plan;
mod test_plan_minimum;
mod test_plan_version_immutability;
mod test_product;
mod test_product_family;
mod test_purchase_links;
mod test_rate_cards;
mod test_resource_attribution;
mod test_resources;
mod test_rest_credit_unit_wallets;
mod test_rest_wallets;
mod test_sandbox_credits;
mod test_slots;
mod test_subscription;
mod test_terminal_events_stay_dead;
mod test_volume_agreements;
mod test_wallet_guards;
mod subscription {
    mod cancelled_return;
    mod signup_backfill;
}
