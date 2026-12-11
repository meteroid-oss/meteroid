//! Subscription lifecycle and billing tests, second half, with the reference models and scenarios.
//! The integration tests are four binaries that compile in parallel; a module and the modules
//! it borrows from share one.

use meteroid_testkit::{data, harness, helpers, meteroid_it};

mod model;
mod scenarios;
mod subscription {
    mod addon_currencies;
    mod billed_from_facts;
    mod billing_controller;
    mod carry_forward;
    mod checkout_session;
    mod contract_lock_in;
    mod credit_activity;
    mod credit_dated_usage;
    mod credit_expiry_settlement;
    mod credit_pays_for;
    mod credit_plan_change;
    mod credit_priced_usage;
    mod credit_scope;
    mod credit_subscription_end;
    mod credit_unit_resolution;
    mod credit_unit_wallets;
    mod currency_checkout;
    mod declined_first_payment;
    mod dimension_rates_metric;
    mod final_invoice;
    mod first_volume_free;
    mod grant_end;
    mod hosted_checkout;
    mod hosted_checkout_stancer;
    mod included_products;
    mod lifecycle;
    mod lock_customer_first;
    mod lock_order;
    mod lock_stress;
    mod metering_before_locks;
    mod money_reversals;
    mod offers_running;
    mod past_due_list;
    mod payment_double_charge;
    mod payment_method_binding;
    mod payment_reconciliation;
    mod payment_refunds;
    mod payment_settlement_account;
    mod pricing_page;
    mod pricing_page_checkout;
    mod quote_conversion;
    mod quote_schedule;
    mod rest_credit_contract;
    mod upcoming_preview;
    mod usage;
    mod webhooks;
}
