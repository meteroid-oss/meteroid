mod account_credit;
mod changes;
pub mod credit_traffic;
mod credits;
mod history_usage;
mod preconditions;
mod replay;
mod runner;
pub mod scenarios;
mod usage_wait;

use common_domain::timezone::Timezone;

pub use preconditions::check_scenario;
pub use replay::set_default_payment_method;
pub use runner::{enqueue_preset, run_preset, run_preset_at, seed_queued};
pub use scenarios::domain::Scenario;

/// Customers whose current-cycle usage a template stages for a detector: Pulse's, then the
/// hybrid SaaS template's. Sandbox maintenance leaves their usage alone.
pub const STAGED_USAGE_CUSTOMERS: &[&str] = &[
    "Cedar Foundry",
    "Batchline GmbH",
    "Pinewood Interactive",
    "Northwind Collective",
    "Parcelpoint Logistics",
    "Harborview Hotels",
    "Fable & Finch",
    "Orbital Bikes",
];

/// "Pulse", a Slack-style team-collaboration SaaS: the default sandbox before Beacon, kept as a
/// template.
pub fn default_scenario() -> scenarios::domain::Scenario {
    // Resolve the scenario's relative dates against today, so the demo always spans
    // the trailing 12 months whenever the sandbox is created.
    let now = Timezone::UTC.day_of(chrono::Utc::now());
    scenarios::pulse::pulse_scenario(now)
}

/// Beacon, the hybrid SaaS sandbox, without what Enterprise gates: core's default sandbox.
pub fn beacon_core_scenario() -> scenarios::domain::Scenario {
    scenarios::beacon::core_scenario(Timezone::UTC.day_of(chrono::Utc::now()))
}

/// Core's templates by code, as the seed queue rebuilds them.
pub fn scenario_by_code(code: &str) -> Option<scenarios::domain::Scenario> {
    use meteroid_store::hooks::{AI_CREDITS_TEMPLATE, CURRENCIES_TEMPLATE, PULSE_TEMPLATE};
    match code {
        c if c == scenarios::beacon::CORE_TEMPLATE.code => Some(beacon_core_scenario()),
        c if c == PULSE_TEMPLATE.code => Some(default_scenario()),
        c if c == AI_CREDITS_TEMPLATE.code => Some(ai_credits_scenario()),
        c if c == CURRENCIES_TEMPLATE.code => Some(currencies_scenario()),
        _ => None,
    }
}

/// "Halyard AI", an LLM API provider billed from prepaid credit, with live usage. A separate
/// tenant from Pulse: nothing in it is shared with the default sandbox.
pub fn ai_credits_scenario() -> scenarios::domain::Scenario {
    scenarios::ai_credits::ai_credits_scenario()
}

/// "Acme Analytics", a product-analytics SaaS selling one ladder of plans in USD, EUR and BRL,
/// with two coupons, an LLM rate card and a sales-led Enterprise plan; its customers subscribe
/// in their own currency. The `CURRENCIES_AND_COUPONS` sandbox preset.
pub fn currencies_scenario() -> scenarios::domain::Scenario {
    let now = Timezone::UTC.day_of(chrono::Utc::now());
    scenarios::currencies::currencies_scenario(now)
}
