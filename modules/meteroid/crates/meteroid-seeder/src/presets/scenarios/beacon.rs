//! **Beacon**, an AI-native customer-support platform: the "hybrid SaaS" sandbox template, its
//! revenue part seats, part AI. Every plan sells agent seats; the AI agent's resolutions draw AI
//! credits each plan includes monthly, billed past them; the Beacon API is billed per million LLM
//! tokens by a rate card, which a cost card mirrors with what the models cost Beacon; another
//! costs each resolution by channel.
//!
//! - Starter and Growth are self-serve, Growth the popular one; Enterprise is sold by sales.
//! - Startup Program is unlisted, for approved startups: Growth's prices reached in three phases,
//!   no platform fee and half-price seats for six months, SAML SSO for the first three of them,
//!   then half the fee and seats at three quarters for six more.
//! - Two quote templates: the Enterprise annual agreement, and a Growth team rollout. Enterprise
//!   sells a twelve-month term renewing with an uplift by default.
//! - Starter v2 raised the seat price; its accounts stay on v1.
//!
//! Twelve months of customers: new logos, an upgrade, a downgrade, a churn, trials, a quote won
//! (signed by two of the customer's executives with a confirmed code, then countersigned) and two
//! open, a seat expansion and a contraction in the last weeks, a prepaid commitment, a
//! welcome credit, a credit pack topped up by card and a spend limit. Every built-in account signal has a
//! staged example: an account near its AI limit and one past it, a usage collapse, a minimum short,
//! a notice given, a failed payment, the Starter accounts on v1, and one gone dark.
//!
//! Renewals ahead: the anchor's annual agreement with an uplift, two six-month commitments and a
//! pilot ending unrenewed. Each customer came through a channel, most from one of the year's
//! campaigns. Enterprise adds the cancel flow and the cards its payment recovery charges.

use std::sync::Arc;

use crate::presets::scenarios::common::{add_on, customer, metric, org};
use crate::presets::scenarios::domain::{
    AcquisitionSpec, AutoTopUpAmount, AutoTopUpSpec, CardBehavior, CardSpec, ChangeTo, Collection,
    CountersignerSpec, CouponSpec, CreditUnitSpec, Customer, CustomerPropertySpec, EventProperty,
    FeatureKind, FeatureSpec, FeeType, HighlightSpec, OfferSpec, PhasePrice, PhaseSpec, Plan,
    PriceComponent, PromoCodeSpec, QuoteSpec, QuoteTemplateSpec, QuoteTemplateWriter, RateCardSpec,
    RateSpec, Scenario, SignerSpec, SpendLimitSpec, Subscription, TermSpec, UnitLabel, UnitPricing,
    UsageSample,
};
use crate::presets::scenarios::timeline::{Action, Event, When};
use chrono::{Datelike, Days, Duration, Months, NaiveDate};
use common_domain::timezone::Timezone;
use meteroid_domain::credit_exhausted::{CreditExhaustedRule, UsageAtZero};
use meteroid_domain::customer_acquisition::{AcquisitionCapture as Via, AcquisitionMotion};
use meteroid_domain::eligibility::{Eligibility, PropertyMatch};
use meteroid_domain::enums::TaxResolverEnum;
use meteroid_domain::price_components::{CreditExpiry, CreditRollover};
use meteroid_domain::rate_cards::RateCardPurpose;
use meteroid_domain::{
    BillingMetricAggregateEnum, BillingPeriodEnum, DowngradePolicy, PlanTypeEnum, TermRate,
    TierRow, UpgradePolicy, UsagePricingModel,
};
use meteroid_store::hooks::{SandboxTemplate, SignalPlans};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal_macros::dec;

use HighlightSpec::{Feature, Text};

/// The template's code, as the tenant API names it.
pub const HYBRID_SAAS: &str = "hybrid_saas";
/// Bump the version when the seed changes enough to offer existing sandboxes a fresh one.
pub const TEMPLATE: SandboxTemplate = SandboxTemplate::new(HYBRID_SAAS, 5);
/// Beacon without what Enterprise gates: core's default sandbox.
pub const CORE_TEMPLATE: SandboxTemplate = SandboxTemplate::new("beacon_core", 4);
const USD: &str = "USD";

pub const STARTER: &str = "Starter";
pub const GROWTH: &str = "Growth";
pub const ENTERPRISE: &str = "Enterprise";
pub const STARTUP_PROGRAM: &str = "Startup Program";

pub const PLATFORM_FEE: &str = "Platform fee";
pub const SEATS: &str = "Seats";
const INCLUDED_CREDITS: &str = "Included AI credits";
const RESOLUTIONS: &str = "AI resolutions";
pub const API_TOKENS: &str = "API tokens";
const ONBOARDING: &str = "Onboarding";

const VOICE: &str = "Voice & phone channel";
const HIPAA: &str = "HIPAA & data residency";

pub const RESOLUTIONS_METRIC: &str = "ai_resolutions";
pub const LLM_METRIC: &str = "llm_tokens";
pub const PRICE_CARD: &str = "api-token-prices";
pub const COST_CARD: &str = "llm-costs";
pub const RESOLUTION_COST_CARD: &str = "resolution-costs";
const MODEL: &str = "model";
const TOKEN_CLASS: &str = "token_class";
const PER_MILLION: Decimal = dec!(1000000);

pub const AI_CREDITS: &str = "BEACON_CREDITS";
/// What an AI resolution past the included credit bills at, list and on Enterprise.
const OVERAGE: Decimal = dec!(0.99);
const ENTERPRISE_OVERAGE: Decimal = dec!(0.79);
/// The API's Enterprise discount on the rate card.
const ENTERPRISE_API_MULTIPLIER: Decimal = dec!(0.8);

const RESOLUTIONS_FEATURE: &str = "ai_resolutions_per_month";
pub const SSO: &str = "sso";
const AUDIT_LOG: &str = "audit_log";

const STARTUP_PROPERTY: &str = "startup_program";
const APPROVED: &str = "approved";
const APPLIED: &str = "applied";
const SWITCH_CODE: &str = "SWITCH25";
const WELCOME_CODE: &str = "WELCOME100";
/// What the cancel flow offers a customer leaving over price.
pub const STAY_CODE: &str = "STAY25";
/// A catalog offer of credit, which the cancel flow also offers a customer switching away.
pub const WEBINAR_CREDIT: &str = "Webinar attendee credit";

pub const ENTERPRISE_AGREEMENT: &str = "Enterprise annual agreement";
/// Enterprise's committed spend a month, which its agreements state.
const ENTERPRISE_MINIMUM: Decimal = dec!(6000);
/// Signs Beacon's Enterprise agreements once the customer has.
const BEACON_COUNTERSIGNER: CountersignerSpec = CountersignerSpec {
    name: "Elena Ruiz",
    title: "VP of Sales",
    email: "elena.ruiz@beacon.test",
};
pub const GROWTH_ROLLOUT: &str = "Growth team rollout";
const CONTACT_SALES: &str = "https://example.com/beacon/contact-sales";

fn monthly(name: &str, price: Decimal) -> PriceComponent {
    PriceComponent {
        name: name.to_string(),
        fee: FeeType::Rate {
            rates: vec![TermRate {
                price,
                term: BillingPeriodEnum::Monthly,
            }],
        },
    }
}

/// Agent seats, the first `included` free.
fn seats(price: Decimal, included: Option<u32>) -> PriceComponent {
    PriceComponent {
        name: SEATS.to_string(),
        fee: FeeType::Slot {
            rates: vec![TermRate {
                price,
                term: BillingPeriodEnum::Monthly,
            }],
            slot_unit_name: "agent".to_string(),
            upgrade_policy: UpgradePolicy::Prorated,
            downgrade_policy: DowngradePolicy::RemoveAtEndOfPeriod,
            minimum_count: Some(1),
            quota: None,
            included,
        },
    }
}

/// AI credits granted with each period, part of them rolling over into the next month.
fn included_credits(credits: Decimal, rollover: Option<Decimal>) -> PriceComponent {
    PriceComponent {
        name: INCLUDED_CREDITS.to_string(),
        fee: FeeType::Credit {
            unit_price: Decimal::ZERO,
            quantity: 1,
            credit_amount: credits,
            expiry: Some(CreditExpiry::BillingPeriod),
            credit_unit: Some(AI_CREDITS.to_string()),
            rollover: rollover.map(|max| CreditRollover {
                max_amount: Some(max),
                expiry: CreditExpiry::Month(1),
            }),
            once: false,
        },
    }
}

/// One AI credit per resolution; past the credit, each bills at `overage`.
fn resolutions(overage: Decimal) -> PriceComponent {
    PriceComponent {
        name: RESOLUTIONS.to_string(),
        fee: FeeType::Usage {
            metric_code: RESOLUTIONS_METRIC.to_string(),
            pricing: UsagePricingModel::PerUnit { rate: Decimal::ONE },
            cadence: BillingPeriodEnum::Monthly,
            credit_unit: Some(UnitPricing {
                credit_unit: AI_CREDITS.to_string(),
                rate: overage,
            }),
        },
    }
}

fn api_tokens(multiplier: Option<Decimal>) -> PriceComponent {
    PriceComponent {
        name: API_TOKENS.to_string(),
        fee: FeeType::RateCard {
            metric_code: LLM_METRIC.to_string(),
            rate_card: PRICE_CARD.to_string(),
            multiplier,
            cadence: BillingPeriodEnum::Monthly,
        },
    }
}

/// A conversation the AI agent closes, by the channel it came in on.
fn resolutions_usage() -> UsageSample {
    UsageSample {
        min: 1,
        max: 1,
        properties: vec![EventProperty {
            key: "channel",
            values: vec![("chat", 55), ("email", 35), ("voice", 10)],
        }],
    }
}

/// API calls by model and token class. `mistral-small` has no rate of its own: the `*` row
/// prices it, and the cost card leaves it uncosted.
fn llm_usage() -> UsageSample {
    UsageSample {
        min: 2_000,
        max: 60_000,
        properties: vec![
            EventProperty {
                key: MODEL,
                values: vec![
                    ("gpt-4.1", 35),
                    ("claude-sonnet-4", 25),
                    ("gemini-2.5-flash", 25),
                    ("beacon-small", 10),
                    ("mistral-small", 5),
                ],
            },
            EventProperty {
                key: TOKEN_CLASS,
                values: vec![("input", 70), ("output", 30)],
            },
        ],
    }
}

fn token_rate(model: &'static str, token_class: &'static str, rate: Decimal) -> RateSpec {
    RateSpec {
        key: vec![model, token_class],
        label: None,
        rates: vec![(USD, rate)],
    }
}

/// What the API is priced at per 1M tokens.
fn price_card(effective_from: NaiveDate) -> RateCardSpec {
    RateCardSpec {
        code: PRICE_CARD,
        name: "API token prices",
        purpose: RateCardPurpose::Price,
        metric_code: LLM_METRIC,
        dimensions: vec![MODEL, TOKEN_CLASS],
        unit_size: PER_MILLION,
        effective_from,
        rates: vec![
            token_rate("gpt-4.1", "input", dec!(2.50)),
            token_rate("gpt-4.1", "output", dec!(10)),
            token_rate("claude-sonnet-4", "input", dec!(3.75)),
            token_rate("claude-sonnet-4", "output", dec!(18.75)),
            token_rate("gemini-2.5-flash", "input", dec!(0.45)),
            token_rate("gemini-2.5-flash", "output", dec!(3.50)),
            token_rate("beacon-small", "*", dec!(0.40)),
            token_rate("*", "*", dec!(5)),
        ],
    }
}

/// What each model costs Beacon per 1M tokens: list prices for the third-party ones, GPU time
/// for the model it hosts.
fn cost_card(effective_from: NaiveDate) -> RateCardSpec {
    RateCardSpec {
        code: COST_CARD,
        name: "LLM costs",
        purpose: RateCardPurpose::Cost,
        metric_code: LLM_METRIC,
        dimensions: vec![MODEL, TOKEN_CLASS],
        unit_size: PER_MILLION,
        effective_from,
        rates: vec![
            token_rate("gpt-4.1", "input", dec!(2)),
            token_rate("gpt-4.1", "output", dec!(8)),
            token_rate("claude-sonnet-4", "input", dec!(3)),
            token_rate("claude-sonnet-4", "output", dec!(15)),
            token_rate("gemini-2.5-flash", "input", dec!(0.30)),
            token_rate("gemini-2.5-flash", "output", dec!(2.50)),
            token_rate("beacon-small", "*", dec!(0.12)),
        ],
    }
}

/// What a resolution costs Beacon in model calls and telephony, by channel.
fn resolution_cost_card(effective_from: NaiveDate) -> RateCardSpec {
    let channel = |name: &'static str, cost: Decimal| RateSpec {
        key: vec![name],
        label: None,
        rates: vec![(USD, cost)],
    };
    RateCardSpec {
        code: RESOLUTION_COST_CARD,
        name: "Resolution costs",
        purpose: RateCardPurpose::Cost,
        metric_code: RESOLUTIONS_METRIC,
        dimensions: vec!["channel"],
        unit_size: Decimal::ONE,
        effective_from,
        rates: vec![
            channel("chat", dec!(0.16)),
            channel("email", dec!(0.21)),
            channel("voice", dec!(0.48)),
        ],
    }
}

fn features() -> Vec<FeatureSpec> {
    vec![
        FeatureSpec {
            code: RESOLUTIONS_FEATURE.to_string(),
            name: "AI resolutions per month".to_string(),
            kind: FeatureKind::Metered {
                metric_code: RESOLUTIONS_METRIC.to_string(),
                unlimited_by_default: true,
            },
            product: Some(RESOLUTIONS),
        },
        FeatureSpec {
            code: SSO.to_string(),
            name: "SAML SSO".to_string(),
            kind: FeatureKind::Boolean {
                default_enabled: false,
            },
            product: Some(SEATS),
        },
        FeatureSpec {
            code: AUDIT_LOG.to_string(),
            name: "Audit log".to_string(),
            kind: FeatureKind::Boolean {
                default_enabled: false,
            },
            product: Some(SEATS),
        },
    ]
}

fn starter_components(seat_price: Decimal) -> Vec<PriceComponent> {
    vec![
        seats(seat_price, None),
        included_credits(dec!(500), None),
        resolutions(OVERAGE),
        api_tokens(None),
    ]
}

fn plans() -> Vec<Plan> {
    let card = Collection::ChargeAutomatically;
    vec![
        Plan::new(
            STARTER,
            USD,
            PlanTypeEnum::Standard,
            starter_components(dec!(29)),
        )
        .with_revision(starter_components(dec!(35)))
        .with_payment(0, card)
        .with_credit_exhausted_rule(CreditExhaustedRule::Invoice)
        .with_self_service_rank(1)
        .with_pricing_page(
            "For small teams putting AI on their first inbox",
            false,
            vec![
                Text("500 AI resolutions a month included"),
                Text("Email and chat channels"),
                Text("Pay-as-you-go API"),
            ],
        ),
        Plan::new(
            GROWTH,
            USD,
            PlanTypeEnum::Standard,
            vec![
                monthly(PLATFORM_FEE, dec!(199)),
                seats(dec!(49), Some(3)),
                included_credits(dec!(1000), Some(dec!(500))),
                resolutions(OVERAGE),
                api_tokens(None),
            ],
        )
        .with_payment(0, card)
        .with_credit_exhausted_rule(CreditExhaustedRule::Invoice)
        .with_self_service_rank(2)
        .with_cycle_limit(RESOLUTIONS_FEATURE, dec!(1500), 80)
        .with_feature(AUDIT_LOG, true)
        .with_pricing_page(
            "For support teams scaling with an AI agent",
            true,
            vec![
                Text("3 agents and 1,000 AI resolutions a month included"),
                Text("Unused credits roll over"),
                Feature(AUDIT_LOG),
            ],
        ),
        Plan::new(
            ENTERPRISE,
            USD,
            PlanTypeEnum::Standard,
            vec![
                PriceComponent {
                    name: ONBOARDING.to_string(),
                    fee: FeeType::OneTime {
                        unit_price: dec!(5000),
                        quantity: 1,
                    },
                },
                monthly(PLATFORM_FEE, dec!(2500)),
                seats(dec!(45), None),
                included_credits(dec!(8000), Some(dec!(4000))),
                resolutions(ENTERPRISE_OVERAGE),
                api_tokens(Some(ENTERPRISE_API_MULTIPLIER)),
            ],
        )
        .with_minimum(ENTERPRISE_MINIMUM)
        .with_default_term(annual_agreement())
        .with_credit_exhausted_rule(CreditExhaustedRule::Invoice)
        .with_self_service_rank(3)
        .with_payment(
            30,
            Collection::SendInvoice {
                bank_transfer: true,
            },
        )
        .with_feature(SSO, true)
        .with_feature(AUDIT_LOG, true)
        .with_pricing_page(
            "For support organizations with security and scale needs",
            false,
            vec![
                Feature(SSO),
                Text("Volume AI pricing and a committed spend"),
                Text("Dedicated success manager"),
            ],
        )
        .sold_by_sales("Talk to sales", CONTACT_SALES, true),
        // Unlisted: never on the pricing page nor offered in the portal, sold to approved startups.
        // Its list prices are Growth's, which its phases ramp up to.
        Plan::new(
            STARTUP_PROGRAM,
            USD,
            PlanTypeEnum::Standard,
            vec![
                monthly(PLATFORM_FEE, dec!(199)),
                seats(dec!(49), Some(3)),
                included_credits(dec!(1000), Some(dec!(500))),
                resolutions(OVERAGE),
                api_tokens(None),
            ],
        )
        .with_payment(0, card)
        .with_credit_exhausted_rule(CreditExhaustedRule::Invoice)
        .with_feature(AUDIT_LOG, true)
        .with_eligibility(Eligibility {
            countries: vec![],
            properties: vec![PropertyMatch {
                key: STARTUP_PROPERTY.to_string(),
                values: vec![APPROVED.to_string()],
            }],
        })
        .with_phases(vec![
            PhaseSpec {
                offset_months: 0,
                label: "Launch",
                prices: vec![
                    (PLATFORM_FEE, PhasePrice::Amount(Decimal::ZERO)),
                    // A share: the seats' price has free seats included.
                    (SEATS, PhasePrice::Share(dec!(0.5))),
                ],
                features: vec![(SSO, Some(3))],
            },
            PhaseSpec {
                offset_months: 6,
                label: "Ramp",
                prices: vec![
                    (PLATFORM_FEE, PhasePrice::Amount(dec!(99))),
                    (SEATS, PhasePrice::Share(dec!(0.75))),
                ],
                features: vec![],
            },
            PhaseSpec {
                offset_months: 12,
                label: "Standard",
                prices: vec![
                    (PLATFORM_FEE, PhasePrice::Amount(dec!(199))),
                    (SEATS, PhasePrice::Share(Decimal::ONE)),
                ],
                features: vec![],
            },
        ]),
    ]
}

fn coupons(now: NaiveDate) -> Vec<CouponSpec> {
    let a_year_ago = now.checked_sub_days(Days::new(365));
    vec![
        CouponSpec {
            code: SWITCH_CODE,
            name: "Switch from another help desk",
            percent_off: dec!(25),
            plans: vec![GROWTH],
            months: Some(3),
            eligibility: None,
            valid_from: a_year_ago,
            expires_on: None,
            redemption_limit: Some(200),
        },
        CouponSpec {
            code: STAY_CODE,
            name: "Stay with Beacon",
            percent_off: dec!(25),
            plans: vec![STARTER, GROWTH],
            months: Some(3),
            eligibility: None,
            valid_from: a_year_ago,
            expires_on: None,
            redemption_limit: None,
        },
    ]
}

/// What sales can give: a longer trial, a webinar's credit, and the annual prepay discount.
fn offers() -> Vec<OfferSpec> {
    vec![
        OfferSpec {
            name: "30-day evaluation",
            description: "For teams putting the AI agent on live tickets before they commit.",
            trial_days: Some(30),
            percent_off: None,
            credit: None,
        },
        OfferSpec {
            name: WEBINAR_CREDIT,
            description: "$150 of credit for teams who joined an AI support webinar.",
            trial_days: None,
            percent_off: None,
            credit: Some((USD, dec!(150))),
        },
        OfferSpec {
            name: "Annual prepay",
            description: "15% off the first year, paid upfront.",
            trial_days: None,
            percent_off: Some((dec!(15), 12)),
            credit: None,
        },
    ]
}

fn quote_templates() -> Vec<QuoteTemplateSpec> {
    vec![
        QuoteTemplateSpec {
            name: ENTERPRISE_AGREEMENT,
            description: "Twelve-month Enterprise agreement with onboarding, SSO and a committed spend.",
            plan_name: ENTERPRISE,
            net_terms: 30,
            expires_after_days: 30,
            sections: vec![
                (
                    "Overview",
                    "Beacon resolves your customers' questions with an AI agent trained on your \
                     help center, and hands the rest to your team with full context.",
                ),
                (
                    "Scope",
                    "- Onboarding: knowledge-base import, workflow design and agent training\n\
                     - SAML SSO, audit log and role-based access\n\
                     - A dedicated success manager and quarterly business reviews",
                ),
                (
                    "Terms & services",
                    "Twelve-month term, billed monthly, net 30 by bank transfer. The monthly \
                     minimum commitment applies from the first month; usage past the included \
                     AI credits is billed at the rates above.",
                ),
            ],
        },
        QuoteTemplateSpec {
            name: GROWTH_ROLLOUT,
            description: "Growth for a support team rolling Beacon out, priced per agent.",
            plan_name: GROWTH,
            net_terms: 0,
            expires_after_days: 14,
            sections: vec![
                (
                    "Overview",
                    "Growth includes three agents and 1,000 AI resolutions every month; unused \
                     credits roll over.",
                ),
                (
                    "Terms & services",
                    "Monthly subscription charged to your card, cancel anytime.",
                ),
            ],
        },
    ]
}

/// Eleven months on Enterprise: its twelve-month agreement renews next month.
pub const BRIGHTLINE_STARTED_DAYS_AGO: u64 = 330;
/// Copperleaf's agreement was signed long enough ago that its first month is billed with usage.
const COPPERLEAF_SIGNED_DAYS_AGO: u64 = 45;
/// Fewer agents than its platform fee and seats need to reach the Enterprise minimum: it is short.
pub const COPPERLEAF_SEATS: u32 = 40;

fn quotes(now: NaiveDate) -> Vec<QuoteSpec> {
    let ago = |days: u64| now.checked_sub_days(Days::new(days)).unwrap_or(now);
    vec![
        // Signed by its CFO and its head of operations, each with a confirmed code, countersigned
        // by Beacon's VP of Sales: the annual agreement converted into its subscription, with its
        // term and committed spend.
        QuoteSpec {
            customer: "Copperleaf Insurance".to_string(),
            plan_name: ENTERPRISE.to_string(),
            convert: true,
            template: Some(ENTERPRISE_AGREEMENT),
            starts_on: Some(ago(COPPERLEAF_SIGNED_DAYS_AGO)),
            seats: Some(COPPERLEAF_SEATS),
            signers: vec![
                SignerSpec {
                    name: "Dana Whitfield",
                    title: "Chief Financial Officer",
                    mailbox: "dana.whitfield",
                },
                SignerSpec {
                    name: "Marcus Bell",
                    title: "Head of Customer Operations",
                    mailbox: "marcus.bell",
                },
            ],
            countersigners: vec![BEACON_COUNTERSIGNER],
            verified: true,
            term: Some(annual_agreement()),
            minimum: Some(ENTERPRISE_MINIMUM),
        },
        // Out for signature to its COO and its head of support: Parcelpoint outgrew Growth's AI
        // limit.
        QuoteSpec {
            customer: "Parcelpoint Logistics".to_string(),
            plan_name: ENTERPRISE.to_string(),
            convert: false,
            template: Some(ENTERPRISE_AGREEMENT),
            starts_on: None,
            seats: Some(30),
            signers: vec![
                SignerSpec {
                    name: "Priya Natarajan",
                    title: "Chief Operating Officer",
                    mailbox: "priya.natarajan",
                },
                SignerSpec {
                    name: "Tom Ashworth",
                    title: "Head of Customer Support",
                    mailbox: "tom.ashworth",
                },
            ],
            countersigners: vec![BEACON_COUNTERSIGNER],
            verified: true,
            term: Some(annual_agreement()),
            minimum: Some(ENTERPRISE_MINIMUM),
        },
        QuoteSpec {
            customer: "Pinecrest Dental".to_string(),
            plan_name: GROWTH.to_string(),
            convert: false,
            template: Some(GROWTH_ROLLOUT),
            starts_on: None,
            seats: Some(6),
            signers: vec![],
            countersigners: vec![],
            verified: false,
            term: None,
            minimum: None,
        },
    ]
}

fn promo_codes() -> Vec<PromoCodeSpec> {
    vec![PromoCodeSpec {
        code: WELCOME_CODE,
        name: "Welcome credit for new support teams",
        amount: dec!(100),
        currency: USD,
        expires_after_days: 90,
    }]
}

fn days_ago(days: i64) -> When {
    When::Ago(Duration::days(days))
}

/// A pack of AI credits bought when the team ran short, then topped up by card automatically.
fn credit_pack(bought_days_ago: i64) -> Vec<Event> {
    let bought = days_ago(bought_days_ago);
    vec![
        Event::new(
            bought,
            Action::AddCard {
                card: "visa",
                spec: CardSpec {
                    brand: "visa",
                    last4: "4242",
                    behavior: CardBehavior::Approved,
                    expires_in_months: 28,
                },
                make_default: true,
            },
        ),
        Event::new(
            bought.plus_minutes(20),
            Action::Purchase {
                purchase: "pack",
                denomination: AI_CREDITS,
                amount: dec!(2000),
                expires_in_months: Some(12),
            },
        ),
        Event::new(
            bought.plus_minutes(40),
            Action::BankTransfer { payable: "pack" },
        ),
        Event::new(
            bought.plus_minutes(60),
            Action::ConfigureWallet {
                denomination: AI_CREDITS,
                low_balance_thresholds: vec![dec!(400)],
                usage_at_zero: UsageAtZero::NeverPause,
                auto_top_up: Some(AutoTopUpSpec {
                    threshold: dec!(200),
                    amount: AutoTopUpAmount::Fixed(dec!(1000)),
                    daily_cap: None,
                    monthly_cap: Some(dec!(2400)),
                }),
            },
        ),
    ]
}

/// A year of platform fees and seats prepaid by bank transfer, drawn down by every invoice since.
fn prepaid_commitment(paid_days_ago: i64) -> Vec<Event> {
    vec![
        Event::new(
            days_ago(paid_days_ago),
            Action::Purchase {
                purchase: "commitment",
                denomination: USD,
                amount: dec!(60000),
                expires_in_months: Some(12),
            },
        ),
        Event::new(
            days_ago(paid_days_ago).plus_minutes(60),
            Action::BankTransfer {
                payable: "commitment",
            },
        ),
    ]
}

fn startup(name: &str, country: &str, city: &str, subscriptions: Vec<Subscription>) -> Customer {
    let mut startup = customer(name, USD, country, city, subscriptions);
    startup.custom_properties = serde_json::json!({ STARTUP_PROPERTY: APPROVED });
    startup
}

/// A card on the test gateway, saved when the customer signed up; a declining one fails every
/// charge, which Enterprise's payment recovery stages. An expired one expired two months ago.
fn card(
    handle: &'static str,
    saved_days_ago: i64,
    brand: &'static str,
    last4: &'static str,
    behavior: CardBehavior,
    make_default: bool,
) -> Event {
    Event::new(
        days_ago(saved_days_ago),
        Action::AddCard {
            card: handle,
            spec: CardSpec {
                brand,
                last4,
                behavior,
                expires_in_months: if behavior == CardBehavior::Expired {
                    -2
                } else {
                    26
                },
            },
            make_default,
        },
    )
}

/// A card that declines, and the one the customer replaced it with once a charge failed.
fn declining_then_replaced(
    saved_days_ago: i64,
    declining: &'static str,
    decline: CardBehavior,
) -> Vec<Event> {
    vec![
        card(
            "declining",
            saved_days_ago,
            "visa",
            declining,
            decline,
            true,
        ),
        card(
            "replacement",
            saved_days_ago,
            "mastercard",
            "5454",
            CardBehavior::Approved,
            false,
        ),
    ]
}

/// Enterprise's agreement: a year, renewing yearly with 30 days' notice and a 5% uplift.
fn annual_agreement() -> TermSpec {
    commitment(12, 30, Some(dec!(5)))
}

/// An annual or six-month commitment, renewing for as long with `notice_days` to opt out.
fn commitment(months: u32, notice_days: u32, uplift_percent: Option<Decimal>) -> TermSpec {
    TermSpec {
        months,
        auto_renew: true,
        renewal_months: months,
        notice_days,
        uplift_percent,
    }
}

const LAUNCH_CAMPAIGN: &str = "beacon-ai-agent-launch";
const WEBINAR_CAMPAIGN: &str = "ai-support-webinar";
const SEARCH_CAMPAIGN: &str = "ai-helpdesk-search";
const PARTNER: &str = "Launchpad Accelerator";

/// Bought at checkout after the AI agent's launch on Product Hunt.
fn from_launch(days_before: u32) -> AcquisitionSpec {
    AcquisitionSpec {
        source: Some("producthunt"),
        medium: Some("referral"),
        campaign: Some(LAUNCH_CAMPAIGN),
        landing_page: Some("/launch"),
        referrer: Some("https://www.producthunt.com/"),
        touched_days_before: days_before,
        ..AcquisitionSpec::via(Via::Checkout)
    }
}

/// Came from the AI support webinar's follow-up email, then bought at checkout or through the team.
fn from_webinar(via: Via, days_before: u32) -> AcquisitionSpec {
    AcquisitionSpec {
        source: Some("webinar"),
        medium: Some("email"),
        campaign: Some(WEBINAR_CAMPAIGN),
        content: Some("follow-up"),
        landing_page: Some("/webinars/ai-support-agents"),
        touched_days_before: days_before,
        ..AcquisitionSpec::via(via)
    }
}

/// Clicked a paid search ad for `term`.
fn from_search(via: Via, term: &'static str, days_before: u32) -> AcquisitionSpec {
    AcquisitionSpec {
        source: Some("google"),
        medium: Some("cpc"),
        campaign: Some(SEARCH_CAMPAIGN),
        term: Some(term),
        landing_page: Some("/pricing"),
        touched_days_before: days_before,
        ..AcquisitionSpec::via(via)
    }
}

/// Found Beacon through a search, then talked to sales.
fn from_organic(landing_page: &'static str, days_before: u32) -> AcquisitionSpec {
    AcquisitionSpec {
        source: Some("google"),
        medium: Some("organic"),
        landing_page: Some(landing_page),
        touched_days_before: days_before,
        ..AcquisitionSpec::via(Via::App)
    }
}

/// Referred by the accelerator whose startups get the program.
fn from_partner(days_before: u32) -> AcquisitionSpec {
    AcquisitionSpec {
        source: Some("launchpad"),
        medium: Some("partner"),
        landing_page: Some("/startups"),
        touched_days_before: days_before,
        motion: Some(AcquisitionMotion::Partner),
        partner: Some(PARTNER),
        ..AcquisitionSpec::via(Via::App)
    }
}

fn customers(now: NaiveDate) -> Vec<Customer> {
    let ago = |days: u64| now.checked_sub_days(Days::new(days)).unwrap_or(now);
    let in_days = |days: u64| now.checked_add_days(Days::new(days)).unwrap_or(now);
    // Kept inside this month while it has days left, so the month's close has changes to show;
    // on its last day, in the next.
    let month_end = now
        .with_day(1)
        .and_then(|first| first.checked_add_months(Months::new(1)))
        .and_then(|next| next.pred_opt())
        .unwrap_or(now);
    let before_close = |days: u64| {
        let day = in_days(days);
        if day > month_end && month_end > now {
            month_end
        } else {
            day
        }
    };

    let months_after =
        |day: NaiveDate, months: u32| day.checked_add_months(Months::new(months)).unwrap_or(day);
    // Each change removing something waits for a renewal: it falls on one.
    let lumio_start = ago(236);
    let lumio_downgrade = months_after(lumio_start, 4); // ~4 months ago
    let quayside_start = ago(142);
    let quayside_cut = months_after(quayside_start, 4); // ~3 weeks ago

    vec![
        // The anchor: a hospital network on Enterprise for eleven months, with HIPAA, which
        // prepaid its year; its annual agreement renews next month with an uplift.
        customer(
            "Brightline Health",
            USD,
            "US",
            "Boston",
            vec![
                Subscription::active(ENTERPRISE, ago(BRIGHTLINE_STARTED_DAYS_AGO))
                    .with_seats(85)
                    .with_add_on(HIPAA, 1)
                    .with_term(annual_agreement()),
            ],
        )
        .with_credit(prepaid_commitment(80))
        .with_acquisition(from_webinar(Via::App, 40)),
        // Won through the Enterprise agreement quote: its subscription comes from the quote.
        customer("Copperleaf Insurance", USD, "US", "Hartford", vec![])
            .with_acquisition(from_organic("/enterprise", 25)),
        // Added eight agents a few weeks ago, a live expansion. Its card had expired by that
        // invoice and was replaced; the retry paid it.
        customer(
            "Northpeak Outdoor",
            USD,
            "US",
            "Denver",
            vec![
                Subscription::active(GROWTH, ago(321))
                    .with_seats(18)
                    .with_add_on(VOICE, 1)
                    .seats_from(ago(24), 26),
            ],
        )
        .with_credit(declining_then_replaced(321, "0341", CardBehavior::Expired))
        .with_acquisition(from_search(
            Via::Checkout,
            "ai customer support software",
            6,
        )),
        // Outgrew Starter and moved to Growth for six months, renewing; nearing Growth's AI limit
        // this month.
        customer(
            "Fable & Finch",
            USD,
            "US",
            "Portland",
            vec![
                Subscription::active(STARTER, ago(287))
                    .with_seats(6)
                    .upgraded(ago(141), GROWTH, 14)
                    .signed_with_change(commitment(6, 30, None)),
            ],
        )
        .with_cycle_usage(RESOLUTIONS_METRIC, 92)
        .with_acquisition(from_launch(2)),
        // Churned mid-year; migrated from the billing tool Beacon used before.
        customer(
            "Ridgeway Telecom",
            USD,
            "CA",
            "Toronto",
            vec![
                Subscription::churned(GROWTH, ago(262), ago(97))
                    .with_seats(22)
                    .with_end_reason("Chose another help desk"),
            ],
        )
        .with_acquisition(AcquisitionSpec::via(Via::Import)),
        // Downgraded to Starter after a quiet season.
        customer(
            "Lumio Home",
            USD,
            "US",
            "Chicago",
            vec![
                Subscription::active(GROWTH, lumio_start)
                    .with_seats(9)
                    .downgraded(lumio_downgrade, STARTER, 5),
            ],
        )
        .with_acquisition(from_launch(4)),
        // Already past its Growth AI limit this month, against a spend limit on its overage; an
        // Enterprise quote is out. A card short of funds declined twice a couple of months ago, then
        // was replaced.
        customer(
            "Parcelpoint Logistics",
            USD,
            "GB",
            "Manchester",
            vec![Subscription::active(GROWTH, ago(204)).with_seats(26)],
        )
        .with_cycle_usage(RESOLUTIONS_METRIC, 118)
        .with_credit(
            declining_then_replaced(204, "1881", CardBehavior::InsufficientFunds)
                .into_iter()
                .chain([Event::new(
                    days_ago(30),
                    Action::SetSpendLimit(SpendLimitSpec {
                        amount: dec!(750),
                        stop: false,
                    }),
                )])
                .collect(),
        )
        .with_acquisition(from_webinar(Via::Checkout, 10)),
        // A startup since month one: its six launch months are over, it pays half the fee.
        startup(
            "Saltmarsh Games",
            "US",
            "Austin",
            vec![Subscription::active(STARTUP_PROGRAM, ago(231)).with_seats(7)],
        )
        .with_acquisition(from_partner(14)),
        // Its AI agent now closes a fifth of what it did, and its card declines for lack of funds.
        customer(
            "Orbital Bikes",
            USD,
            "DE",
            "Munich",
            vec![
                Subscription::active(STARTER, ago(176))
                    .with_seats(6)
                    .with_trial(14),
            ],
        )
        .with_usage_collapse(0.2)
        .with_credit(vec![card(
            "declining",
            176,
            "visa",
            "0119",
            CardBehavior::InsufficientFunds,
            true,
        )])
        .with_acquisition(AcquisitionSpec {
            content: Some("eu"),
            ..from_search(Via::Checkout, "helpdesk ai agent", 3)
        }),
        // Switched from another help desk with the coupon; cut six agents a few weeks ago.
        customer(
            "Quayside Travel",
            USD,
            "GB",
            "Bristol",
            vec![
                Subscription::active(GROWTH, quayside_start)
                    .with_seats(16)
                    .with_coupon(SWITCH_CODE)
                    .seats_from(quayside_cut, 10),
            ],
        )
        .with_acquisition(AcquisitionSpec {
            content: Some("switch-offer"),
            ..from_search(Via::Checkout, "zendesk alternative", 1)
        }),
        // Ran short of AI credits on Starter: bought a pack, now topped up by card. Committed to
        // six months, renewing with an uplift towards the new seat price.
        customer(
            "Vellum Legal",
            USD,
            "US",
            "New York",
            vec![
                Subscription::active(STARTER, ago(128))
                    .with_seats(8)
                    .with_term(commitment(6, 30, Some(dec!(10)))),
            ],
        )
        .with_credit(credit_pack(70))
        .with_acquisition(from_webinar(Via::Checkout, 7)),
        // Paying Growth for 42 agents on a four-month pilot it is not renewing, but its AI agent
        // has gone quiet and its bank now declines renewals that are not authenticated.
        customer(
            "Harborview Hotels",
            USD,
            "US",
            "Miami",
            vec![
                Subscription::active(GROWTH, ago(83))
                    .with_seats(42)
                    .with_term(TermSpec {
                        months: 4,
                        auto_renew: false,
                        renewal_months: 4,
                        notice_days: 30,
                        uplift_percent: None,
                    }),
            ],
        )
        .without_usage()
        .with_credit(vec![card(
            "declining",
            83,
            "amex",
            "1005",
            CardBehavior::AuthenticationRequired,
            true,
        )])
        .with_acquisition(from_search(Via::App, "ai agent for hotels", 20)),
        // A startup in its launch months: no platform fee, half-price seats and, its first three, SSO.
        startup(
            "Tandem Robotics",
            "US",
            "Pittsburgh",
            vec![Subscription::active(STARTUP_PROGRAM, ago(64)).with_seats(4)],
        )
        .with_acquisition(from_partner(9)),
        customer(
            "Wildgrain Bakery Co",
            USD,
            "US",
            "Seattle",
            vec![Subscription::active(STARTER, ago(41)).with_seats(3)],
        )
        .with_acquisition(AcquisitionSpec {
            source: Some("g2"),
            medium: Some("referral"),
            referrer: Some("https://www.g2.com/"),
            landing_page: Some("/"),
            touched_days_before: 5,
            ..AcquisitionSpec::via(Via::Checkout)
        }),
        // Gave notice: it leaves before the month closes. An invoice its bank declined at every
        // retry was written off. Created through the API by a reseller's integration.
        customer(
            "Kitebird Studio",
            USD,
            "CA",
            "Vancouver",
            vec![
                Subscription::ending(STARTER, ago(190), before_close(6))
                    .with_seats(4)
                    .with_end_reason("Moving support in-house"),
            ],
        )
        .with_credit(vec![card(
            "declining",
            190,
            "mastercard",
            "0068",
            CardBehavior::DoNotHonor,
            true,
        )])
        .with_acquisition(AcquisitionSpec::via(Via::Api)),
        // A fresh Growth trial after the webinar; its first invoice draws the welcome credit.
        customer(
            "Junction Fitness",
            USD,
            "US",
            "San Diego",
            vec![
                Subscription::active(GROWTH, ago(9))
                    .with_seats(8)
                    .with_trial(14),
            ],
        )
        .with_credit(vec![Event::new(
            days_ago(9),
            Action::RedeemPromoCode { code: WELCOME_CODE },
        )])
        .with_acquisition(from_webinar(Via::Checkout, 2)),
        // Signed last week after a demo, starting in a few days.
        customer(
            "Ashgrove Analytics",
            USD,
            "US",
            "Raleigh",
            vec![Subscription::active(GROWTH, before_close(3)).with_seats(11)],
        )
        .with_acquisition(from_search(Via::App, "ai support platform", 18)),
        // A prospect with an open Growth quote.
        customer("Pinecrest Dental", USD, "US", "Phoenix", vec![])
            .with_acquisition(from_organic("/pricing", 12)),
    ]
}

/// The template as of today: the history spans the trailing year whenever it is created.
pub fn scenario(quote_templates: Arc<dyn QuoteTemplateWriter>) -> Scenario {
    hybrid_saas_scenario(
        Timezone::UTC.day_of(chrono::Utc::now()),
        Some(quote_templates),
    )
}

pub fn hybrid_saas_scenario(
    now: NaiveDate,
    quote_template_writer: Option<Arc<dyn QuoteTemplateWriter>>,
) -> Scenario {
    let mut resolutions_metric = metric(
        RESOLUTIONS_METRIC,
        "AI resolutions",
        BillingMetricAggregateEnum::Sum,
        "value",
    );
    resolutions_metric.unit_label = Some(UnitLabel {
        singular: "resolution",
        plural: "resolutions",
    });
    resolutions_metric.usage = Some(resolutions_usage());
    let mut llm_metric = metric(
        LLM_METRIC,
        "LLM tokens",
        BillingMetricAggregateEnum::Sum,
        "tokens",
    );
    llm_metric.unit_label = Some(UnitLabel {
        singular: "token",
        plural: "tokens",
    });
    llm_metric.usage = Some(llm_usage());
    // Before the oldest subscription, so every period it bills is rated and costed.
    let rates_from = now.checked_sub_days(Days::new(365)).unwrap_or(now);

    let mut beacon = org("US-BEACON-SUPPORT", "San Francisco", "94105");
    beacon.country = Some("US");
    beacon.state = Some("CA");
    beacon.tax_resolver = Some(TaxResolverEnum::Manual);
    beacon.invoice_footer_info =
        Some("Questions about this invoice: billing@beacon.test".to_string());

    Scenario {
        template: TEMPLATE,
        name: "Beacon".to_string(),
        metrics: vec![resolutions_metric, llm_metric],
        rate_cards: vec![
            price_card(rates_from),
            cost_card(rates_from),
            resolution_cost_card(rates_from),
        ],
        features: features(),
        plans: plans(),
        customers: customers(now),
        organization: Some(beacon),
        add_ons: vec![add_on(VOICE, dec!(299)), add_on(HIPAA, dec!(500))],
        quotes: quotes(now),
        credits: None,
        credit_units: vec![CreditUnitSpec {
            code: AI_CREDITS,
            name: "AI credit",
            plural_name: "AI credits",
            symbol: None,
            precision: 0,
            // Bought in packs below the $0.99 a resolution bills at past the credit.
            selling_prices: vec![(USD, dec!(0.80))],
        }],
        promo_codes: promo_codes(),
        coupons: coupons(now),
        offers: offers(),
        customer_properties: vec![CustomerPropertySpec {
            key: STARTUP_PROPERTY,
            name: "Startup program",
            options: vec![APPROVED, APPLIED],
        }],
        reporting_currency: Some(USD.to_string()),
        quote_templates: quote_templates(),
        quote_template_writer,
        signal_plans: SignalPlans {
            paid: vec![STARTER, GROWTH, ENTERPRISE, STARTUP_PROGRAM],
            entry: vec![STARTER, GROWTH],
            // More than Growth includes a month.
            heavy_usage: 1000,
        },
        edition_warmup: None,
    }
}

/// Beacon as core seeds it, without what Enterprise gates: the AI credits plans include become a
/// free tier of resolutions, past which each bills at the overage rate; the Startup Program has no
/// phases, selling at its ramp's prices for good, nor Enterprise a minimum; no contract terms, cost cards, quote templates, credit on
/// account, cards nor spend limits; a quote has one signer, no countersigner and no code.
pub fn core_scenario(now: NaiveDate) -> Scenario {
    let mut scenario = hybrid_saas_scenario(now, None);
    scenario.template = CORE_TEMPLATE;
    scenario.credit_units.clear();
    scenario.promo_codes.clear();
    // Offered by the cancel flow only, which is Enterprise's.
    scenario.coupons.retain(|coupon| coupon.code != STAY_CODE);
    scenario
        .rate_cards
        .retain(|card| card.purpose != RateCardPurpose::Cost);
    scenario.quote_templates.clear();
    for quote in &mut scenario.quotes {
        quote.template = None;
        quote.signers.truncate(1);
        quote.countersigners.clear();
        quote.verified = false;
        quote.term = None;
        quote.minimum = None;
    }
    for plan in &mut scenario.plans {
        plan.minimum = None;
        plan.default_term = None;
        plan.credit_exhausted_rule = None;
        // No phases: a plan that ramps sells at its prices after the launch, for good.
        if let Some(after_launch) = plan.phases.get(1) {
            reprice(&mut plan.components, &after_launch.prices);
        }
        plan.phases.clear();
        plan.components = without_credit(std::mem::take(&mut plan.components));
        plan.revision = plan.revision.take().map(without_credit);
        if let Some(page) = &mut plan.pricing_page {
            page.highlights
                .retain(|h| !matches!(h, Text(text) if text.contains("roll over") || text.contains("committed")));
        }
    }
    for customer in &mut scenario.customers {
        customer.credit.clear();
        customer.history = None;
        for subscription in &mut customer.subscriptions {
            subscription.minimum = None;
            subscription.term = None;
            subscription.overrides = without_credit(std::mem::take(&mut subscription.overrides));
            for change in &mut subscription.changes {
                match &mut change.to {
                    ChangeTo::Plan { term, .. } => *term = None,
                    ChangeTo::Prices(components) => {
                        *components = without_credit(std::mem::take(components));
                    }
                    ChangeTo::Seats(_) => {}
                }
            }
        }
    }
    scenario
}

/// Each monthly fee or seat named priced as given.
fn reprice(components: &mut [PriceComponent], prices: &[(&str, PhasePrice)]) {
    for component in components {
        let Some((_, price)) = prices.iter().find(|(name, _)| *name == component.name) else {
            continue;
        };
        if let FeeType::Rate { rates } | FeeType::Slot { rates, .. } = &mut component.fee {
            for rate in rates {
                rate.price = price.of(rate.price);
            }
        }
    }
}

/// The credit a plan includes becomes free units of the usage drawing it, each past them billed
/// at the rate it bills past the credit.
fn without_credit(components: Vec<PriceComponent>) -> Vec<PriceComponent> {
    let included = components.iter().find_map(|c| match &c.fee {
        FeeType::Credit { credit_amount, .. } => Some(*credit_amount),
        _ => None,
    });
    components
        .into_iter()
        .filter_map(|mut component| {
            match &mut component.fee {
                FeeType::Credit { .. } => return None,
                FeeType::Usage {
                    pricing,
                    credit_unit,
                    ..
                } => {
                    if let Some(unit) = credit_unit.take() {
                        let free = included.and_then(|credits| credits.to_u64()).unwrap_or(0);
                        *pricing = UsagePricingModel::Tiered {
                            tiers: vec![
                                TierRow {
                                    first_unit: 0,
                                    rate: Decimal::ZERO,
                                    flat_fee: None,
                                    flat_cap: None,
                                },
                                TierRow {
                                    first_unit: free,
                                    rate: unit.rate,
                                    flat_fee: None,
                                    flat_cap: None,
                                },
                            ],
                            block_size: None,
                        };
                    }
                }
                _ => {}
            }
            Some(component)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::check_scenario;
    use common_domain::timezone::UtcDay;

    fn scenario() -> Scenario {
        hybrid_saas_scenario(NaiveDate::from_ymd_opt(2026, 11, 29).unwrap(), None)
    }

    fn plan(name: &str) -> Plan {
        scenario()
            .plans
            .into_iter()
            .find(|p| p.name == name)
            .expect(name)
    }

    /// A monthly fee's or a seat's price.
    fn list_price(component: &PriceComponent) -> Option<Decimal> {
        match &component.fee {
            FeeType::Rate { rates } | FeeType::Slot { rates, .. } => {
                rates.first().map(|rate| rate.price)
            }
            _ => None,
        }
    }

    /// Core's cut passes the seed preconditions, with nothing Enterprise gates, the credit a plan
    /// included being free resolutions.
    #[test]
    fn the_core_cut_keeps_nothing_enterprise_gates() {
        let core = core_scenario(NaiveDate::from_ymd_opt(2026, 11, 29).unwrap());
        check_scenario(
            &core,
            NaiveDate::from_ymd_opt(2026, 11, 29)
                .unwrap()
                .utc_and_hms_opt(0, 0, 0)
                .unwrap(),
        )
        .expect("the core cut passes the preconditions");
        assert_eq!(core.template, CORE_TEMPLATE);
        let startup = core
            .plans
            .iter()
            .find(|p| p.name == STARTUP_PROGRAM)
            .unwrap();
        assert_eq!(
            [PLATFORM_FEE, SEATS].map(|name| startup
                .components
                .iter()
                .find(|c| c.name == name)
                .and_then(list_price)),
            [Some(dec!(99)), Some(dec!(36.75))],
            "the startups keep their ramp's prices"
        );
        assert!(core.credit_units.is_empty());
        assert!(core.quote_templates.is_empty());
        assert!(
            core.rate_cards
                .iter()
                .all(|c| c.purpose != RateCardPurpose::Cost)
        );
        for plan in &core.plans {
            assert!(
                plan.phases.is_empty() && plan.minimum.is_none() && plan.default_term.is_none(),
                "{}",
                plan.name
            );
            assert!(
                plan.components
                    .iter()
                    .all(|c| !matches!(c.fee, FeeType::Credit { .. })),
                "{}",
                plan.name
            );
        }
        assert!(core.customers.iter().all(|c| c.credit.is_empty()));
        for quote in &core.quotes {
            assert!(
                quote.signers.len() <= 1
                    && quote.countersigners.is_empty()
                    && !quote.verified
                    && quote.term.is_none()
                    && quote.minimum.is_none(),
                "{}: one signer, no contract",
                quote.customer
            );
        }
        assert!(
            core.customers
                .iter()
                .flat_map(|c| &c.subscriptions)
                .all(|s| s.terms().next().is_none()),
            "contract terms are Enterprise's"
        );

        let starter = core.plans.iter().find(|p| p.name == STARTER).unwrap();
        let resolutions = starter
            .components
            .iter()
            .find(|c| c.name == RESOLUTIONS)
            .unwrap();
        let FeeType::Usage {
            pricing: UsagePricingModel::Tiered { tiers, .. },
            credit_unit: None,
            ..
        } = &resolutions.fee
        else {
            panic!("resolutions bill by tier");
        };
        assert_eq!(
            tiers
                .iter()
                .map(|t| (t.first_unit, t.rate))
                .collect::<Vec<_>>(),
            vec![(0, Decimal::ZERO), (500, OVERAGE)]
        );
    }

    /// Its staged accounts are left alone by sandbox maintenance.
    #[test]
    fn the_staged_accounts_are_kept_from_maintenance() {
        for customer in scenario().customers.iter().filter(|c| c.has_staged_usage()) {
            assert!(
                crate::presets::STAGED_USAGE_CUSTOMERS.contains(&customer.name.as_str()),
                "{}",
                customer.name
            );
        }
    }

    #[test]
    fn the_scenario_passes_the_seed_preconditions() {
        let now = NaiveDate::from_ymd_opt(2026, 11, 29)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap();
        check_scenario(&scenario(), now).unwrap();
    }

    /// A switch changes the one subscription it is made on, never cancelling it for another,
    /// each change falling where it applies whatever the day the sandbox is created: an upgrade
    /// or seats added between renewals, a downgrade or seats removed on one.
    #[test]
    fn a_switch_changes_its_one_subscription_whatever_the_day() {
        let mut day = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        for _ in 0..400 {
            let at = day.utc_and_hms_opt(12, 0, 0).unwrap();
            check_scenario(&hybrid_saas_scenario(day, None), at)
                .unwrap_or_else(|e| panic!("{day}: {e:?}"));
            day += Duration::days(1);
        }
        let scenario = scenario();
        for name in [
            "Northpeak Outdoor",
            "Fable & Finch",
            "Lumio Home",
            "Quayside Travel",
        ] {
            let customer = scenario.customers.iter().find(|c| c.name == name).unwrap();
            let [subscription] = &customer.subscriptions[..] else {
                panic!("{name} keeps one subscription");
            };
            assert!(subscription.end_date.is_none(), "{name} is not cancelled");
            assert_eq!(subscription.changes.len(), 1, "{name}");
        }
    }

    #[test]
    fn two_self_serve_plans_an_enterprise_sold_by_sales_and_one_unlisted() {
        // Ranked: on the pricing page; the sales-led one is shown, never bought there.
        let ranks: Vec<(String, Option<i32>)> = scenario()
            .plans
            .iter()
            .map(|p| (p.name.clone(), p.self_service_rank))
            .collect();
        assert_eq!(
            ranks,
            vec![
                (STARTER.to_string(), Some(1)),
                (GROWTH.to_string(), Some(2)),
                (ENTERPRISE.to_string(), Some(3)),
                (STARTUP_PROGRAM.to_string(), None),
            ]
        );
        let enterprise = plan(ENTERPRISE).pricing_page.expect("on the page");
        assert!(enterprise.sales_led && enterprise.hide_price);
        assert!(plan(STARTUP_PROGRAM).pricing_page.is_none());
        assert!(plan(STARTUP_PROGRAM).eligibility.is_some());
    }

    /// Terms are absolute: every phase prices what the first one does, a whole month later, the
    /// last at the plan's list prices; only the launch grants SSO, for its first three months.
    #[test]
    fn the_startup_program_ramps_up_to_its_list_prices() {
        let startup = plan(STARTUP_PROGRAM);
        let phases = &startup.phases;
        assert_eq!(
            phases.iter().map(|p| p.offset_months).collect::<Vec<_>>(),
            vec![0, 6, 12]
        );
        for phase in phases {
            let names: Vec<&str> = phase.prices.iter().map(|(name, _)| *name).collect();
            assert_eq!(names, vec![PLATFORM_FEE, SEATS]);
        }
        assert_eq!(phases[0].prices[0].1, PhasePrice::Amount(Decimal::ZERO));
        for (name, price) in &phases[2].prices {
            let list = startup
                .components
                .iter()
                .find(|c| c.name == *name)
                .and_then(list_price)
                .expect(name);
            assert_eq!(price.of(list), list, "{name} ends at its list price");
        }
        assert_eq!(phases[0].features, vec![(SSO, Some(3))]);
        assert!(phases[1..].iter().all(|p| p.features.is_empty()));
    }

    /// The price and cost cards rate the same metric by the same dimensions, the AI module's.
    #[test]
    fn the_api_has_a_price_card_and_a_cost_card() {
        let cards: Vec<RateCardSpec> = scenario()
            .rate_cards
            .into_iter()
            .filter(|c| c.metric_code == LLM_METRIC)
            .collect();
        let purposes: Vec<RateCardPurpose> = cards.iter().map(|c| c.purpose).collect();
        assert_eq!(
            purposes,
            vec![RateCardPurpose::Price, RateCardPurpose::Cost]
        );
        for card in &cards {
            assert_eq!(card.dimensions, vec![MODEL, TOKEN_CLASS]);
        }
        let price = |model: &str, token_class: &str, card: &RateCardSpec| {
            card.rates
                .iter()
                .find(|r| r.key == vec![model, token_class] || r.key == vec![model, "*"])
                .map(|r| r.rates[0].1)
        };
        for model in [
            "gpt-4.1",
            "claude-sonnet-4",
            "gemini-2.5-flash",
            "beacon-small",
        ] {
            for token_class in ["input", "output"] {
                let sold = price(model, token_class, &cards[0]).expect(model);
                let cost = price(model, token_class, &cards[1]).expect(model);
                assert!(sold > cost, "{model} {token_class} sells above cost");
            }
        }
    }

    /// Every resolution costs less than the overage it bills at, whatever its channel.
    #[test]
    fn resolutions_cost_less_than_their_overage() {
        let card = resolution_cost_card(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
        for (channel, _) in &resolutions_usage().properties[0].values {
            let cost = card
                .rates
                .iter()
                .find(|r| r.key == vec![*channel])
                .map(|r| r.rates[0].1)
                .expect(channel);
            assert!(cost < ENTERPRISE_OVERAGE, "{channel}");
        }
    }

    /// Kitebird's notice and Ashgrove's start are never today, so they read as upcoming.
    #[test]
    fn the_calendar_changes_are_ahead_even_on_the_last_day_of_the_month() {
        for now in [(2026, 11, 26), (2026, 11, 30)] {
            let now = NaiveDate::from_ymd_opt(now.0, now.1, now.2).unwrap();
            let customers = customers(now);
            let first = |name: &str| {
                customers
                    .iter()
                    .find(|c| c.name == name)
                    .unwrap()
                    .subscriptions[0]
                    .clone()
            };
            assert!(first("Kitebird Studio").end_date.unwrap() > now, "{now}");
            assert!(first("Ashgrove Analytics").start_date > now, "{now}");
        }
    }

    /// Each term's next end, rolled on its renewals past today as the seed sets it: one signed at
    /// creation from the billing start, one signed with a plan change from its day, both on the
    /// billing grid.
    fn term_ends(now: NaiveDate) -> Vec<(String, i64, bool)> {
        let mut ends = Vec::new();
        for customer in customers(now) {
            for sub in &customer.subscriptions {
                let anchor = sub.billing_start().day();
                let at_creation = sub.term.iter().map(|term| (sub.billing_start(), term));
                let with_changes = sub.changes.iter().filter_map(|change| match &change.to {
                    ChangeTo::Plan {
                        term: Some(term), ..
                    } => Some((change.on, term)),
                    _ => None,
                });
                for (from, term) in at_creation.chain(with_changes) {
                    let end = term.end_after(from, anchor, now).expect("a term's end");
                    ends.push((
                        customer.name.clone(),
                        (end - now).num_days(),
                        term.auto_renew,
                    ));
                }
            }
        }
        ends
    }

    /// The retention overview reads 90 days ahead: every term renews or ends in it, whatever
    /// day the sandbox is created, with one ending unrenewed and two renewing with an uplift.
    #[test]
    fn the_contract_terms_renew_within_the_overview_window() {
        let mut day = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        for _ in 0..400 {
            let ends = term_ends(day);
            assert_eq!(ends.len(), 4, "{day}");
            for (name, days, _) in &ends {
                assert!((10..=80).contains(days), "{name} on {day}: {days} days");
            }
            assert_eq!(ends.iter().filter(|(_, _, renews)| !renews).count(), 1);
            day += Duration::days(1);
        }
        let uplifted = scenario()
            .customers
            .iter()
            .flat_map(|c| &c.subscriptions)
            .flat_map(|s| s.terms())
            .filter(|t| t.uplift_percent.is_some())
            .count();
        assert_eq!(uplifted, 2);
    }

    /// Every customer arrived through a channel; one first sold through a quote was created by the
    /// team, a checkout never names a partner, and a few came with nothing to attribute them to.
    #[test]
    fn every_customer_has_an_arrival_its_story_tells() {
        let scenario = scenario();
        let mut partners = 0;
        let mut unattributed = 0;
        for customer in &scenario.customers {
            let arrival = customer.acquisition.as_ref().expect(&customer.name);
            // A quote selling the first subscription is a sales deal; a later one, an expansion.
            let sold_by_quote = customer.subscriptions.is_empty()
                && scenario.quotes.iter().any(|q| q.customer == customer.name);
            if sold_by_quote {
                assert_eq!(arrival.via, Via::App, "{}", customer.name);
            }
            if arrival.via == Via::Checkout {
                assert!(arrival.partner.is_none(), "{}", customer.name);
            }
            if arrival.partner.is_some() {
                partners += 1;
            }
            if arrival.source.is_none() && matches!(arrival.via, Via::Import | Via::Api) {
                unattributed += 1;
            }
        }
        assert_eq!((partners, unattributed), (2, 2));
        let campaigns: std::collections::BTreeSet<_> = scenario
            .customers
            .iter()
            .filter_map(|c| c.acquisition.as_ref()?.campaign)
            .collect();
        assert_eq!(
            campaigns,
            [LAUNCH_CAMPAIGN, SEARCH_CAMPAIGN, WEBINAR_CAMPAIGN].into()
        );
    }

    /// The agreement won shows what CPQ and contracts sell: two of the customer's executives
    /// sign it with a code at its domain, Beacon countersigns, and it states Enterprise's term and
    /// committed spend; an open agreement awaits two signers too.
    #[test]
    fn the_enterprise_agreements_are_signed_by_several_for_a_term_and_a_minimum() {
        let scenario = scenario();
        let enterprise = plan(ENTERPRISE);
        let term = enterprise.default_term.clone().expect("Enterprise's term");
        assert_eq!(
            (
                term.months,
                term.auto_renew,
                term.notice_days,
                term.uplift_percent
            ),
            (12, true, 30, Some(dec!(5)))
        );

        let won: Vec<&QuoteSpec> = scenario.quotes.iter().filter(|q| q.convert).collect();
        let [signed] = won.as_slice() else {
            panic!("one quote won");
        };
        assert_eq!(signed.customer, "Copperleaf Insurance");
        assert!(signed.verified);
        assert_eq!((signed.signers.len(), signed.countersigners.len()), (2, 1));
        assert_eq!(signed.term.as_ref(), Some(&term));
        assert_eq!(signed.minimum, enterprise.minimum);
        let contact = &scenario
            .customers
            .iter()
            .find(|c| c.name == signed.customer)
            .expect("its customer")
            .email;
        let domain = contact.split_once('@').expect("an address").1;
        for signer in &signed.signers {
            let email = signer.email(contact);
            assert_eq!(
                email.split_once('@').map(|(_, d)| d),
                Some(domain),
                "{email}"
            );
            assert_ne!(&email, contact);
        }

        let open_to_several = scenario
            .quotes
            .iter()
            .filter(|q| !q.convert && q.signers.len() > 1)
            .count();
        assert_eq!(open_to_several, 1);
    }

    #[test]
    fn every_quote_names_a_template_on_its_plan() {
        let scenario = scenario();
        for quote in &scenario.quotes {
            let template = scenario
                .quote_templates
                .iter()
                .find(|t| Some(t.name) == quote.template)
                .expect("its template");
            assert_eq!(template.plan_name, quote.plan_name);
        }
    }

    /// Past the AI credit, resolutions bill at the overage rate, never blocked.
    #[test]
    fn every_plan_invoices_resolutions_past_the_credit() {
        for plan in scenario().plans {
            assert_eq!(
                plan.credit_exhausted_rule,
                Some(CreditExhaustedRule::Invoice),
                "{}",
                plan.name
            );
        }
    }

    #[test]
    fn startups_are_approved_for_the_program() {
        for customer in scenario().customers {
            let on_program = customer
                .subscriptions
                .iter()
                .any(|s| s.plan_name == STARTUP_PROGRAM);
            assert_eq!(
                on_program,
                customer.custom_properties[STARTUP_PROPERTY] == APPROVED,
                "{}",
                customer.name
            );
        }
    }
}
