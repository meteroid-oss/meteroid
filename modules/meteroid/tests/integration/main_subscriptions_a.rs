//! Subscription lifecycle and billing tests, first half.
//! The integration tests are four binaries that compile in parallel; a module and the modules
//! it borrows from share one.

use meteroid_testkit::{data, harness, helpers, meteroid_it};

mod test_mrr_tax_inclusive;
mod subscription {
    mod activation;
    mod addon_cadence;
    mod amendment;
    mod capacity_levels;
    mod changes_replaced;
    mod checkout;
    mod checkout_terminal_invoice;
    mod checkout_with_credit;
    mod consolidation;
    mod controller_on_facts;
    mod coupon_terms;
    mod coupons;
    mod credit_scope_previews;
    mod currency_portal;
    mod currency_pricing;
    mod currency_signup;
    mod dated_prices;
    mod derived_state;
    mod emission_date;
    mod free_plan_currency;
    mod free_plan_every_currency;
    mod free_plan_leaving;
    mod free_plan_upgrade;
    mod grpc_creation;
    mod hosted_invoice_payment;
    mod invoice_deadlines;
    mod level_choices;
    mod migration;
    mod negative_prices;
    mod notices;
    mod offer_codes;
    mod offers;
    mod payment_hard_decline;
    mod payment_methods_config;
    mod payment_webhook_settlement;
    mod pending_facts;
    mod phase_sources;
    mod phases;
    mod phases_rewrite;
    mod phases_v2;
    mod plan_change;
    mod plan_change_addons;
    mod plan_change_checkout;
    mod portal_add_ons;
    mod portal_plan_change;
    mod previews_from_facts;
    mod priced_at_nothing;
    mod promo_credit;
    mod promotion_code_on_change;
    mod quote_offers;
    mod quote_value;
    mod rate_card_prices;
    mod regenerate;
    mod renewals;
    mod seat_quantities;
    mod signup_eligibility;
    mod term_end_changes;
    mod trial_journeys;
    mod trial_offers;
    mod trial_resolution;
    mod trials;
    mod two_invoices_after_a_change;
}
