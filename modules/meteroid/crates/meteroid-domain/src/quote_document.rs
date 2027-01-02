//! The content a quote's signers see, in a canonical form whose SHA-256 identifies it. A signature
//! records the hash it was given; a quote edited since then no longer matches.

use std::collections::HashMap;

use chrono::{Months, NaiveDate, NaiveDateTime};
use common_domain::ids::{AddOnId, CouponId, FeatureId, OfferGrantId, OfferId, ProductId};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::coupons::{Coupon, CouponCreditScope, CouponDiscount};
use crate::customers::Address;
use crate::entitlement_fold::{GrantValue, LimitValue};
use crate::offers::{
    AddOnEnd, GrantAnchor, GrantDefinition, GrantDuration, GrantKind, GrantWindow, OfferGrant,
};
use crate::plan_minimums::MinimumScope;
use crate::price_components::{RatingModel, UsagePricingModel};
use crate::quotes::{
    DetailedQuote, QuoteAttachment, QuoteCountersigner, QuoteDisplayOptions, QuoteSection,
    QuoteTrialEnd, RecipientDetails,
};
use crate::subscription_phases::PhaseMinimum;
use crate::trial_offers::PlanPhaseTemplate;
use crate::{SubscriptionFee, SubscriptionFeeBillingPeriod};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteDocument {
    pub quote_number: String,
    pub revision: i32,
    pub currency: String,
    pub seller: QuoteDocumentParty,
    pub customer: QuoteDocumentParty,
    pub billing_start_date: Option<NaiveDate>,
    pub billing_end_date: Option<NaiveDate>,
    pub trial_duration_days: Option<i32>,
    // The trial's freeness and trial plan, signed with it; skipped when unset so a document
    // recorded before keeps its hash (R-155).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial_free: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial_plan_id: Option<common_domain::ids::PlanId>,
    // What the trial does at its end; skipped when it converts so a document recorded before keeps
    // its hash.
    #[serde(default, skip_serializing_if = "QuoteTrialEnd::is_convert")]
    pub trial_end_action: QuoteTrialEnd,
    pub billing_day_anchor: Option<i32>,
    pub expires_at: Option<NaiveDateTime>,
    pub net_terms: i32,
    pub overview: Option<String>,
    pub terms_and_services: Option<String>,
    pub sections: Vec<QuoteSection>,
    pub display_options: QuoteDisplayOptions,
    pub lines: Vec<QuoteDocumentLine>,
    pub coupon_ids: Vec<CouponId>,
    // Absent from documents recorded before the terms were; skipped when empty so a document
    // without coupons keeps the hash it had.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coupons: Vec<QuoteDocumentCoupon>,
    // The offer it gives (R-187); skipped when none so a document without one keeps its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<QuoteDocumentOffer>,
    pub minimum: Option<QuoteDocumentMinimum>,
    // A quote's ramp is part of what is signed; skipped when empty so a document without phases
    // keeps the hash it had (R-155).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<PlanPhaseTemplate>,
    // The contract term signed; skipped when unset so a document without one keeps its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<crate::subscription_phases::QuoteTerm>,
    // The payment schedule signed (R-197); skipped when empty so a document without one keeps its
    // hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub milestones: Vec<crate::subscription_phases::QuoteMilestone>,
    // The volume agreement its subscription joins; skipped when none so a document without one
    // keeps its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_agreement: Option<crate::quotes::QuoteVolumeAgreement>,
    pub recipients: Vec<RecipientDetails>,
    pub countersigners: Vec<QuoteCountersigner>,
    /// Their content's hash is part of the document's: a signature covers the files it was given.
    pub attachments: Vec<QuoteAttachment>,
    pub consent_text: Option<String>,
    // What it sells beyond its lines; skipped when unset so a document recorded before keeps
    // its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sale: Option<QuoteDocumentSale>,
    // The names of the features the phases' promotions give, as signed; skipped when none so a
    // document recorded before keeps its hash.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub feature_names: std::collections::BTreeMap<common_domain::ids::FeatureId, String>,
}

/// What a signature sells besides the document's lines: the plan, to whom, and how it is
/// collected. A change to any of them is a new document to sign.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuoteDocumentSale {
    pub plan_version_id: common_domain::ids::PlanVersionId,
    pub plan_option: Option<String>,
    pub customer_id: common_domain::ids::CustomerId,
    pub resource_id: Option<common_domain::ids::ResourceId>,
    pub activation_condition: crate::enums::SubscriptionActivationCondition,
    pub charge_automatically: bool,
    pub payment_methods_config: Option<crate::subscriptions::PaymentMethodsConfig>,
}

/// A phase of a quote's price schedule, as its signers read it.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceStep {
    pub offset_months: u32,
    pub starts_on: Option<NaiveDate>,
    pub label: Option<String>,
    pub prices: Vec<PriceStepLine>,
    /// The least seats billed, by quantity code.
    pub seats: Vec<(String, u32)>,
    pub minimum: PhaseMinimum,
    /// The plan switched to from this phase on, by name.
    pub plan: Option<String>,
    /// What the phase gives besides its prices: a discount, credit or features for its months.
    pub promotions: Vec<crate::subscription_phases::PhasePromotion>,
    /// The names of the features `promotions` give.
    pub feature_names: Vec<(common_domain::ids::FeatureId, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PriceStepLine {
    pub name: String,
    pub price: Decimal,
    pub period: Option<SubscriptionFeeBillingPeriod>,
    /// Set when the price is per seat of this unit.
    pub unit: Option<String>,
}

/// The quote's phases with each fee named as the document's lines name it: what is signed reads
/// on its own.
fn named_phases(quote: &DetailedQuote) -> Vec<PlanPhaseTemplate> {
    let mut phases = quote.phases.clone();
    for component in phases
        .iter_mut()
        .flat_map(|p| p.terms.components.iter_mut())
    {
        if let Some(found) = quote.components.iter().find(|c| {
            c.price_component_id.is_some() && c.price_component_id == component.plan_component
        }) {
            component.name = Some(found.name.clone());
        }
    }
    phases
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteDocumentParty {
    pub name: String,
    pub address: Option<Address>,
    pub vat_number: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteDocumentLine {
    pub name: String,
    pub description: Option<String>,
    pub period: SubscriptionFeeBillingPeriod,
    pub fee: SubscriptionFee,
    pub list_fee: Option<SubscriptionFee>,
    pub discount_percent: Option<Decimal>,
    pub quantity: Option<i32>,
    // The usage a usage line is shown priced at, illustrative only; skipped when none so a
    // document recorded before keeps its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example_usage_quantity: Option<Decimal>,
}

/// A coupon's terms as the signers read them; applied to the subscription on conversion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteDocumentCoupon {
    pub code: String,
    pub description: Option<String>,
    /// `None`: a code giving an offer. Serialized as before for a discount, so hashes hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discount: Option<CouponDiscount>,
    /// Billing periods the discount applies to; neither this nor `duration_months`: every period.
    pub recurring_value: Option<i32>,
    /// Billing periods starting within this many months of the first paid period. Skipped when
    /// none, so a document recorded before keeps its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_months: Option<i32>,
    /// A code giving an offer: that offer and its grants (R-187). Skipped otherwise, so a
    /// document recorded before keeps its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<QuoteDocumentOffer>,
}

impl From<&Coupon> for QuoteDocumentCoupon {
    fn from(coupon: &Coupon) -> Self {
        let description = coupon.description.trim();
        QuoteDocumentCoupon {
            code: coupon.code.clone(),
            description: (!description.is_empty()).then(|| description.to_string()),
            discount: coupon.discount.clone(),
            recurring_value: coupon.recurring_value,
            duration_months: coupon.duration_months,
            offer: None,
        }
    }
}

/// The offer a quote gives, as its signers read it: as it is until published, frozen then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteDocumentOffer {
    pub offer_id: OfferId,
    pub name: String,
    pub grants: Vec<QuoteDocumentGrant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteDocumentGrant {
    pub grant_id: OfferGrantId,
    pub kind: QuoteGrantKind,
    pub window: QuoteGrantWindow,
    /// What it gives, as the app reads it: "20% off", "€25 credit", "SSO · enabled".
    pub label: String,
    /// The same, for a document worded in its own language.
    pub gives: QuoteGrantGives,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteGrantKind {
    Discount,
    Credit,
    Entitlement,
    AddOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteGrantWindow {
    pub from: QuoteGrantFrom,
    pub duration: QuoteGrantDuration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuoteGrantFrom {
    Start,
    BillingStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuoteGrantDuration {
    Forever,
    Days { days: u32 },
    Months { months: u32 },
    UntilBillingStarts,
    Invoices { invoices: u32 },
}

/// Amounts in major units of their currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuoteGrantGives {
    /// `add_ons`: how many add-ons it is limited to, none the whole invoice.
    PercentOff { percent: Decimal, add_ons: u32 },
    AmountOff {
        amount: Decimal,
        currency: String,
        add_ons: u32,
    },
    Credit {
        amount: Decimal,
        currency: String,
        subscription_only: bool,
    },
    Entitlement {
        feature: String,
        value: QuoteGrantValue,
    },
    /// `kept`: it stays at its price once its free window ends.
    AddOn {
        add_on: String,
        quantity: u32,
        kept: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QuoteGrantValue {
    Enabled,
    Disabled,
    Unlimited,
    Number { number: Decimal },
    Text { text: String },
}

/// The names of the features and add-ons grants refer to; one unknown reads as its kind.
#[derive(Debug, Clone, Default)]
pub struct GrantNames {
    pub features: HashMap<FeatureId, String>,
    pub add_ons: HashMap<AddOnId, String>,
}

impl QuoteDocumentOffer {
    /// The grants a quote in `currency` gives, in their order: one that cannot be given in it
    /// (credit in another currency, a fixed discount with no amount in it) is left out (R-189).
    pub fn of(
        offer_id: OfferId,
        name: &str,
        grants: &[OfferGrant],
        currency: &str,
        names: &GrantNames,
    ) -> Self {
        let mut ordered: Vec<&OfferGrant> = grants.iter().collect();
        ordered.sort_by_key(|grant| grant.seq);
        QuoteDocumentOffer {
            offer_id,
            name: name.to_owned(),
            grants: ordered
                .into_iter()
                .filter_map(|grant| QuoteDocumentGrant::of(grant, currency, names))
                .collect(),
        }
    }

    pub fn grant_ids(&self) -> Vec<OfferGrantId> {
        self.grants.iter().map(|grant| grant.grant_id).collect()
    }
}

impl QuoteDocumentGrant {
    fn of(grant: &OfferGrant, currency: &str, names: &GrantNames) -> Option<Self> {
        let gives = QuoteGrantGives::of(&grant.definition, currency, names)?;
        Some(QuoteDocumentGrant {
            grant_id: grant.id,
            kind: match grant.kind() {
                GrantKind::Discount => QuoteGrantKind::Discount,
                GrantKind::Credit => QuoteGrantKind::Credit,
                GrantKind::Entitlement => QuoteGrantKind::Entitlement,
                GrantKind::AddOn => QuoteGrantKind::AddOn,
            },
            window: QuoteGrantWindow::of(&grant.window),
            label: gives.label(),
            gives,
        })
    }
}

impl QuoteGrantWindow {
    fn of(window: &GrantWindow) -> Self {
        QuoteGrantWindow {
            from: match window.anchor {
                GrantAnchor::Start => QuoteGrantFrom::Start,
                GrantAnchor::BillingStart => QuoteGrantFrom::BillingStart,
            },
            duration: match window.duration {
                GrantDuration::Forever => QuoteGrantDuration::Forever,
                GrantDuration::Days(days) => QuoteGrantDuration::Days { days },
                GrantDuration::Months(months) => QuoteGrantDuration::Months { months },
                GrantDuration::UntilBillingStarts => QuoteGrantDuration::UntilBillingStarts,
                GrantDuration::Invoices(invoices) => QuoteGrantDuration::Invoices { invoices },
            },
        }
    }
}

impl QuoteGrantGives {
    fn of(definition: &GrantDefinition, currency: &str, names: &GrantNames) -> Option<Self> {
        Some(match definition {
            GrantDefinition::Discount(discount) => {
                let add_ons = u32::try_from(discount.add_on_ids.len()).unwrap_or(u32::MAX);
                match &discount.discount {
                    CouponDiscount::Percentage(percent) => QuoteGrantGives::PercentOff {
                        percent: *percent,
                        add_ons,
                    },
                    CouponDiscount::Fixed {
                        currency: own,
                        amount,
                    } => QuoteGrantGives::AmountOff {
                        amount: if own == currency {
                            *amount
                        } else {
                            *discount.fixed_amounts.get(currency)?
                        },
                        currency: currency.to_owned(),
                        add_ons,
                    },
                    // A discount grant never gives credit.
                    CouponDiscount::Credit { .. } => return None,
                }
            }
            GrantDefinition::Credit(credit) if credit.currency == currency => {
                QuoteGrantGives::Credit {
                    amount: credit.amount,
                    currency: credit.currency.clone(),
                    subscription_only: credit.scope == CouponCreditScope::Subscription,
                }
            }
            GrantDefinition::Credit(_) => return None,
            GrantDefinition::Entitlement(entitlement) => QuoteGrantGives::Entitlement {
                feature: names
                    .features
                    .get(&entitlement.feature_id)
                    .cloned()
                    .unwrap_or_else(|| "Feature".to_owned()),
                value: QuoteGrantValue::of(&entitlement.value),
            },
            GrantDefinition::AddOn(add_on) => QuoteGrantGives::AddOn {
                add_on: names
                    .add_ons
                    .get(&add_on.add_on_id)
                    .cloned()
                    .unwrap_or_else(|| "Add-on".to_owned()),
                quantity: add_on.quantity,
                kept: add_on.at_end == AddOnEnd::Convert,
            },
        })
    }

    /// "20% off · 1 add-on", "€25 credit · this subscription", "SSO · enabled", "AI × 2 · free".
    pub fn label(&self) -> String {
        let scoped = |off: String, add_ons: u32| match add_ons {
            0 => off,
            1 => format!("{off} · 1 add-on"),
            n => format!("{off} · {n} add-ons"),
        };
        match self {
            QuoteGrantGives::PercentOff { percent, add_ons } => {
                scoped(format!("{}% off", percent.normalize()), *add_ons)
            }
            QuoteGrantGives::AmountOff {
                amount,
                currency,
                add_ons,
            } => scoped(format!("{} off", money_label(*amount, currency)), *add_ons),
            QuoteGrantGives::Credit {
                amount,
                currency,
                subscription_only,
            } => {
                let credit = format!("{} credit", money_label(*amount, currency));
                if *subscription_only {
                    format!("{credit} · this subscription")
                } else {
                    credit
                }
            }
            QuoteGrantGives::Entitlement { feature, value } => {
                format!("{feature} · {}", value.label())
            }
            QuoteGrantGives::AddOn {
                add_on,
                quantity,
                kept,
            } => {
                let quantity = if *quantity > 1 {
                    format!(" × {quantity}")
                } else {
                    String::new()
                };
                let then = if *kept { ", then paid" } else { "" };
                format!("{add_on}{quantity} · free{then}")
            }
        }
    }
}

impl QuoteGrantValue {
    fn of(value: &GrantValue) -> Self {
        match value {
            GrantValue::Boolean(true) => QuoteGrantValue::Enabled,
            GrantValue::Boolean(false) | GrantValue::Limit(LimitValue::Off) => {
                QuoteGrantValue::Disabled
            }
            GrantValue::Limit(LimitValue::Unlimited) => QuoteGrantValue::Unlimited,
            GrantValue::Limit(LimitValue::Amount(number)) | GrantValue::Number(number) => {
                QuoteGrantValue::Number { number: *number }
            }
            GrantValue::Text(text) => QuoteGrantValue::Text { text: text.clone() },
            GrantValue::Json(serde_json::Value::Bool(true)) => QuoteGrantValue::Enabled,
            GrantValue::Json(serde_json::Value::Bool(false)) => QuoteGrantValue::Disabled,
            GrantValue::Json(serde_json::Value::String(text)) => {
                QuoteGrantValue::Text { text: text.clone() }
            }
            GrantValue::Json(json) => QuoteGrantValue::Text {
                text: json.to_string(),
            },
        }
    }

    pub fn label(&self) -> String {
        match self {
            QuoteGrantValue::Enabled => "enabled".to_owned(),
            QuoteGrantValue::Disabled => "disabled".to_owned(),
            QuoteGrantValue::Unlimited => "unlimited".to_owned(),
            QuoteGrantValue::Number { number } => number.normalize().to_string(),
            QuoteGrantValue::Text { text } => text.clone(),
        }
    }
}

/// "€25", "€72,50"; a currency of unknown precision reads as its code.
fn money_label(amount: Decimal, currency: &str) -> String {
    let exponent = meteroid_money::iso::find(currency).map_or(2, |found| found.exponent);
    (amount * Decimal::from(10_i64.pow(exponent)))
        .round_dp_with_strategy(0, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
        .to_i64()
        .map_or_else(
            || format!("{} {currency}", amount.normalize()),
            |minor| crate::utils::money::format_money(minor, currency),
        )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteDocumentMinimum {
    pub amount_subunit: i64,
    pub product_ids: Option<Vec<ProductId>>,
    pub pending_product_names: Vec<String>,
}

impl QuoteDocument {
    pub fn from_detailed(quote: &DetailedQuote) -> Self {
        let started = quote.at_start();
        let quote = &started;
        let q = &quote.quote;
        let entity = &quote.invoicing_entity;

        // In the order the document shows them: the components, then the add-ons.
        let mut components: Vec<_> = quote.components.iter().collect();
        components.sort_by_key(|c| c.sort_order);
        let mut add_ons: Vec<_> = quote.add_ons.iter().collect();
        add_ons.sort_by_key(|a| a.sort_order);
        let lines = components
            .into_iter()
            .map(|c| QuoteDocumentLine {
                name: c.name.clone(),
                description: c.description.clone(),
                period: c.period,
                fee: c.fee.clone(),
                list_fee: c.list_fee.clone(),
                discount_percent: c.discount_percent,
                quantity: None,
                example_usage_quantity: c.example_usage_quantity,
            })
            .chain(add_ons.into_iter().map(|a| QuoteDocumentLine {
                name: a.name.clone(),
                description: a.description.clone(),
                period: a.period,
                fee: a.fee.clone(),
                list_fee: a.list_fee.clone(),
                discount_percent: a.discount_percent,
                quantity: Some(a.quantity),
                example_usage_quantity: None,
            }))
            .collect();

        QuoteDocument {
            quote_number: q.quote_number.clone(),
            revision: q.revision,
            currency: q.currency.clone(),
            seller: QuoteDocumentParty {
                name: entity.legal_name.clone(),
                address: Some(Address {
                    line1: entity.address_line1.clone(),
                    line2: entity.address_line2.clone(),
                    city: entity.city.clone(),
                    country: Some(entity.country.clone()),
                    state: entity.state.clone(),
                    zip_code: entity.zip_code.clone(),
                }),
                vat_number: entity.vat_number.clone(),
            },
            customer: QuoteDocumentParty {
                name: quote.customer.name.clone(),
                address: quote.customer.billing_address.clone(),
                vat_number: quote.customer.vat_number.clone(),
            },
            billing_start_date: q.billing_start_date,
            billing_end_date: q.billing_end_date,
            trial_duration_days: q.trial_duration_days,
            trial_free: q
                .trial_free
                .filter(|_| q.trial_duration_days.unwrap_or(0) > 0),
            trial_plan_id: q
                .trial_plan_id
                .filter(|_| q.trial_duration_days.unwrap_or(0) > 0),
            trial_end_action: if q.trial_duration_days.unwrap_or(0) > 0 {
                q.trial_end_action
            } else {
                QuoteTrialEnd::Convert
            },
            billing_day_anchor: q.billing_day_anchor,
            expires_at: q.expires_at,
            net_terms: q.net_terms,
            overview: q.overview.clone(),
            terms_and_services: q.terms_and_services.clone(),
            sections: q.sections.clone(),
            display_options: q.display_options.clone(),
            lines,
            coupon_ids: quote.coupons.iter().map(|c| c.coupon_id).collect(),
            coupons: quote.coupon_terms(),
            offer: quote
                .offer
                .as_ref()
                .and_then(|offer| offer.document.clone()),
            phases: named_phases(quote),
            term: quote.term.clone(),
            milestones: quote.milestones.clone(),
            volume_agreement: quote.volume_agreement.clone(),
            minimum: quote.minimum.as_ref().map(|m| QuoteDocumentMinimum {
                amount_subunit: m.amount_subunit,
                product_ids: match &m.scope {
                    MinimumScope::AllComponents => None,
                    MinimumScope::Products(ids) => Some(ids.clone()),
                },
                pending_product_names: m.pending_extra_product_names.clone(),
            }),
            recipients: q.recipients.clone(),
            countersigners: q.countersigners.clone(),
            attachments: q.attachments.clone(),
            consent_text: q.consent_text.clone(),
            sale: Some(QuoteDocumentSale {
                plan_version_id: q.plan_version_id,
                plan_option: q.plan_option.clone(),
                customer_id: q.customer_id,
                resource_id: q.resource_id,
                activation_condition: q.activation_condition.clone(),
                charge_automatically: q.charge_automatically,
                payment_methods_config: q.payment_methods_config.clone(),
            }),
            feature_names: quote.feature_names.clone(),
        }
    }

    /// The ramp as signed: each phase from its day, or its offset when the quote has no start.
    pub fn price_schedule(&self) -> Vec<PriceStep> {
        self.phases
            .iter()
            .map(|phase| {
                PriceStep {
                    offset_months: phase.offset_months,
                    // A free trial may move the billing start the months count from: no date then.
                    starts_on: self
                        .billing_start_date
                        .filter(|_| {
                            self.trial_duration_days.unwrap_or(0) == 0
                                || self.trial_free == Some(false)
                        })
                        .and_then(|start| {
                            start.checked_add_months(Months::new(phase.offset_months))
                        }),
                    label: phase.label.clone(),
                    prices: phase
                        .terms
                        .components
                        .iter()
                        .filter_map(|component| {
                            let price = component.price?;
                            let name = component.name.clone().unwrap_or_default();
                            let line = self.lines.iter().find(|line| line.name == name);
                            Some(PriceStepLine {
                                price,
                                period: line.map(|line| line.period),
                                unit: line.and_then(|line| match &line.fee {
                                    SubscriptionFee::Slot { unit, .. } => Some(unit.clone()),
                                    _ => None,
                                }),
                                name,
                            })
                        })
                        .collect(),
                    seats: phase
                        .terms
                        .min_seats
                        .iter()
                        .map(|seats| (seats.code.clone(), seats.slots))
                        .collect(),
                    minimum: phase.terms.minimum.clone(),
                    plan: phase.terms.plan.as_ref().map(|plan| {
                        let name = plan.name.clone().unwrap_or_default();
                        match &plan.option {
                            Some(option) => format!("{name} ({option})"),
                            None => name,
                        }
                    }),
                    promotions: phase.terms.promotions.clone(),
                    feature_names: crate::quotes::promoted_features(std::slice::from_ref(phase))
                        .into_iter()
                        .filter_map(|id| self.feature_names.get(&id).map(|name| (id, name.clone())))
                        .collect(),
                }
            })
            .collect()
    }

    pub fn hash(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("a quote document always serializes");
        hex_sha256(&bytes)
    }
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The largest discount the quote grants, in percent: line discounts, percentage coupons and
/// the percentage discounts of its offer and of its coupons' offers.
pub fn max_discount_percent(quote: &DetailedQuote, coupons: &[Coupon]) -> Option<Decimal> {
    let offer_grants = quote
        .offer
        .iter()
        .filter_map(|offer| offer.document.as_ref())
        .chain(quote.coupons.iter().filter_map(|c| c.offer.as_ref()))
        .flat_map(|offer| offer.grants.iter());
    quote
        .components
        .iter()
        .filter_map(|c| c.discount_percent)
        .chain(quote.add_ons.iter().filter_map(|a| a.discount_percent))
        .chain(coupons.iter().filter_map(|c| match &c.discount {
            Some(CouponDiscount::Percentage(p)) => Some(*p),
            _ => None,
        }))
        .chain(offer_grants.filter_map(|grant| match grant.gives {
            QuoteGrantGives::PercentOff { percent, .. } => Some(percent),
            _ => None,
        }))
        .max()
}

/// Whether a line discount can take down `fee`'s prices: a price from events has none of its own.
pub fn takes_discount(fee: &SubscriptionFee) -> bool {
    !matches!(
        fee,
        SubscriptionFee::Usage {
            model: UsagePricingModel::Dynamic,
            ..
        }
    )
}

/// The fee with every price taken down by `percent`, rounded half away from zero. Amounts billed
/// once (rates, capacity bases, tier flat fees and caps) round to the currency's precision; rates
/// a quantity multiplies keep at least 8 decimals and two more than their own, and the line rounds once.
pub fn discount_fee(fee: &SubscriptionFee, percent: Decimal, precision: u32) -> SubscriptionFee {
    let factor = (Decimal::ONE_HUNDRED - percent) / Decimal::ONE_HUNDRED;
    let half_up = |d: Decimal, dp: u32| {
        d.round_dp_with_strategy(dp, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
            .normalize()
    };
    let flat = |d: &Decimal| half_up(d * factor, precision);
    let unit = |d: &Decimal| half_up(d * factor, crate::price_components::unit_rate_decimals(*d));

    let discount_model = |model: &mut RatingModel| match model {
        RatingModel::PerUnit { rate } => *rate = unit(rate),
        RatingModel::Package { rate, .. } => *rate = unit(rate),
        RatingModel::Tiered { tiers } | RatingModel::Volume { tiers } => {
            for tier in tiers {
                tier.rate = unit(&tier.rate);
                tier.flat_fee = tier.flat_fee.as_ref().map(flat);
                tier.flat_cap = tier.flat_cap.as_ref().map(flat);
            }
        }
    };

    let mut fee = fee.clone();
    match &mut fee {
        SubscriptionFee::OneTime { rate, model, .. }
        | SubscriptionFee::Recurring { rate, model, .. } => match model {
            // The rate only heads a modelled fee: it follows the discounted model.
            Some(model) => {
                discount_model(model);
                *rate = model.headline_rate();
            }
            None => *rate = unit(rate),
        },
        SubscriptionFee::Rate { rate } => *rate = flat(rate),
        SubscriptionFee::Credit { rate, .. } => *rate = unit(rate),
        SubscriptionFee::Capacity {
            rate, overage_rate, ..
        } => {
            *rate = flat(rate);
            *overage_rate = unit(overage_rate);
        }
        SubscriptionFee::Slot { model, .. } => discount_model(model),
        SubscriptionFee::Usage { model, .. } => match model {
            UsagePricingModel::PerUnit { rate } => *rate = unit(rate),
            UsagePricingModel::Package { rate, .. } => *rate = unit(rate),
            UsagePricingModel::Tiered { tiers, .. } | UsagePricingModel::Volume { tiers, .. } => {
                for tier in tiers {
                    tier.rate = unit(&tier.rate);
                    tier.flat_fee = tier.flat_fee.as_ref().map(flat);
                    tier.flat_cap = tier.flat_cap.as_ref().map(flat);
                }
            }
            UsagePricingModel::DimensionRates(rates) => {
                for rate in &mut rates.rates {
                    rate.rate = unit(&rate.rate);
                }
            }
            UsagePricingModel::RateCard { multiplier, .. } => {
                *multiplier = Some(unit(&multiplier.unwrap_or(Decimal::ONE)));
            }
            UsagePricingModel::Percentage { percent } => *percent = unit(percent),
            // Refused by `takes_discount`.
            UsagePricingModel::Dynamic => {}
        },
    }
    fee
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::timezone::UtcDay;
    use rust_decimal_macros::dec;

    fn document(coupons: Vec<QuoteDocumentCoupon>) -> QuoteDocument {
        let party = || QuoteDocumentParty {
            name: "Acme".to_string(),
            address: None,
            vat_number: None,
        };
        QuoteDocument {
            quote_number: "Q-1".to_string(),
            revision: 1,
            currency: "EUR".to_string(),
            seller: party(),
            customer: party(),
            billing_start_date: None,
            billing_end_date: None,
            trial_duration_days: None,
            trial_free: None,
            trial_plan_id: None,
            trial_end_action: QuoteTrialEnd::Convert,
            billing_day_anchor: None,
            expires_at: None,
            net_terms: 30,
            overview: None,
            terms_and_services: None,
            sections: vec![],
            display_options: QuoteDisplayOptions::default(),
            lines: vec![],
            coupon_ids: vec![CouponId::default()],
            coupons,
            offer: None,
            minimum: None,
            phases: vec![],
            term: None,
            milestones: Vec::new(),
            volume_agreement: None,
            recipients: vec![],
            countersigners: vec![],
            attachments: vec![],
            consent_text: None,
            sale: None,
            feature_names: Default::default(),
        }
    }

    /// A document recorded before the sale was part of it keeps its hash; one re-pointed to
    /// another plan is another document.
    #[test]
    fn the_sale_is_signed_and_a_document_without_it_keeps_its_hash() {
        let before = document(vec![]);
        let json = serde_json::to_value(&before).expect("serializes");
        assert!(json.get("sale").is_none());
        let sale = |plan| QuoteDocumentSale {
            plan_version_id: plan,
            plan_option: None,
            customer_id: Default::default(),
            resource_id: None,
            activation_condition: Default::default(),
            charge_automatically: false,
            payment_methods_config: None,
        };
        let on = |plan| QuoteDocument {
            sale: Some(sale(plan)),
            ..document(vec![])
        };
        let v2 = common_domain::ids::PlanVersionId::from(uuid::Uuid::from_u128(2));
        let v3 = common_domain::ids::PlanVersionId::from(uuid::Uuid::from_u128(3));
        assert_ne!(before.hash(), on(v2).hash());
        assert_ne!(on(v2).hash(), on(v3).hash());
    }

    #[test]
    fn a_volume_agreement_is_signed_and_absent_before() {
        let before = document(vec![]);
        let json = serde_json::to_value(&before).expect("serializes");
        assert!(json.get("volume_agreement").is_none());
        let joined = QuoteDocument {
            volume_agreement: Some(crate::quotes::QuoteVolumeAgreement {
                id: Default::default(),
                name: "Group deal".into(),
                metrics: vec!["SMS".into()],
            }),
            ..document(vec![])
        };
        assert_ne!(before.hash(), joined.hash());
        let read: QuoteDocument =
            serde_json::from_value(serde_json::to_value(&joined).unwrap()).unwrap();
        assert_eq!(read.hash(), joined.hash());
    }

    #[test]
    fn a_ramp_reads_from_its_days_with_its_fees_periods_and_seats() {
        use crate::price_components::RatingModel;
        use crate::scheduled_events::PhaseSeats;
        use crate::subscription_phases::{PhaseComponent, PhaseTerms};
        let phase = |offset_months, price, slots, minimum| PlanPhaseTemplate {
            offset_months,
            label: None,
            terms: PhaseTerms {
                components: vec![PhaseComponent {
                    price: Some(price),
                    name: Some("Seats".to_string()),
                    ..Default::default()
                }],
                min_seats: vec![PhaseSeats {
                    quantity_id: Default::default(),
                    code: "seat".to_string(),
                    slots,
                }],
                minimum,
                ..Default::default()
            },
        };
        let mut doc = document(vec![]);
        doc.billing_start_date = NaiveDate::from_ymd_opt(2026, 12, 1);
        doc.lines = vec![QuoteDocumentLine {
            name: "Seats".to_string(),
            description: None,
            period: SubscriptionFeeBillingPeriod::Monthly,
            fee: SubscriptionFee::Slot {
                unit: "seat".to_string(),
                quantity_id: None,
                model: RatingModel::PerUnit { rate: dec!(10) },
                min_slots: None,
                max_slots: None,
                initial_slots: 100,
            },
            list_fee: None,
            discount_percent: None,
            quantity: None,
            example_usage_quantity: None,
        }];
        doc.phases = vec![
            phase(0, dec!(10), 100, PhaseMinimum::Kept),
            phase(12, dec!(10.70), 150, PhaseMinimum::Ended),
        ];

        let schedule = doc.price_schedule();
        assert_eq!(schedule.len(), 2);
        assert_eq!(schedule[1].starts_on, NaiveDate::from_ymd_opt(2027, 12, 1));
        assert_eq!(
            schedule[1].prices,
            vec![PriceStepLine {
                name: "Seats".to_string(),
                price: dec!(10.70),
                period: Some(SubscriptionFeeBillingPeriod::Monthly),
                unit: Some("seat".to_string()),
            }]
        );
        assert_eq!(schedule[1].seats, vec![("seat".to_string(), 150)]);
        assert_eq!(schedule[1].minimum, PhaseMinimum::Ended);
        doc.trial_duration_days = Some(14);
        assert_eq!(doc.price_schedule()[1].starts_on, None);
        doc.trial_duration_days = None;
        doc.billing_start_date = None;
        assert_eq!(doc.price_schedule()[1].starts_on, None);
    }

    #[test]
    fn a_document_recorded_before_coupon_terms_still_reads() {
        let old = serde_json::to_value(document(vec![])).unwrap();
        assert!(old.get("coupons").is_none(), "no terms key without coupons");
        assert_eq!(old["coupon_ids"].as_array().map(Vec::len), Some(1));

        let read: QuoteDocument = serde_json::from_value(old).unwrap();
        assert_eq!(read.coupon_ids.len(), 1);
        assert!(read.coupons.is_empty());
    }

    #[test]
    fn a_trial_deciding_at_the_end_is_part_of_the_hash() {
        let converting = document(vec![]);
        let old = serde_json::to_value(&converting).unwrap();
        assert!(
            old.get("trial_end_action").is_none(),
            "no key when it converts"
        );
        let mut manual = document(vec![]);
        manual.trial_duration_days = Some(14);
        manual.trial_end_action = QuoteTrialEnd::Manual;
        let mut converts = manual.clone();
        converts.trial_end_action = QuoteTrialEnd::Convert;
        assert_ne!(manual.hash(), converts.hash());
        let read: QuoteDocument =
            serde_json::from_value(serde_json::to_value(&manual).unwrap()).unwrap();
        assert_eq!(read.trial_end_action, QuoteTrialEnd::Manual);
    }

    #[test]
    fn coupon_terms_are_part_of_the_hash() {
        let terms = QuoteDocumentCoupon {
            code: "WELCOME20".to_string(),
            description: None,
            discount: Some(CouponDiscount::Percentage(dec!(20))),
            recurring_value: Some(3),
            duration_months: None,
            offer: None,
        };
        let with_terms = document(vec![terms.clone()]);
        assert_ne!(with_terms.hash(), document(vec![]).hash());

        let read: QuoteDocument =
            serde_json::from_value(serde_json::to_value(&with_terms).unwrap()).unwrap();
        assert_eq!(read.coupons, vec![terms]);
        assert_eq!(read.hash(), with_terms.hash());
    }

    #[test]
    fn an_attachment_content_is_part_of_the_hash() {
        let without = document(vec![]);
        assert_eq!(
            serde_json::to_value(&without).unwrap()["attachments"],
            serde_json::json!([])
        );

        let file = |sha256: &str| QuoteAttachment {
            id: common_domain::ids::QuoteAttachmentId::default(),
            filename: "MSA.pdf".to_string(),
            content_type: "application/pdf".to_string(),
            size_bytes: 1024,
            sha256: sha256.to_string(),
        };
        let mut with_msa = without.clone();
        with_msa.attachments = vec![file("aa")];
        let mut with_other_msa = with_msa.clone();
        with_other_msa.attachments = vec![file("bb")];
        assert_ne!(with_msa.hash(), without.hash());
        assert_ne!(with_msa.hash(), with_other_msa.hash());
    }

    #[test]
    fn a_coupons_months_are_part_of_its_terms_and_absent_before() {
        let counted = QuoteDocumentCoupon {
            code: "YC26".to_string(),
            description: None,
            discount: Some(CouponDiscount::Percentage(dec!(50))),
            recurring_value: None,
            duration_months: None,
            offer: None,
        };
        let json = serde_json::to_value(&counted).unwrap();
        assert!(
            json.get("duration_months").is_none(),
            "an older document's hash holds"
        );

        let year = QuoteDocumentCoupon {
            duration_months: Some(12),
            ..counted.clone()
        };
        assert_ne!(
            document(vec![year.clone()]).hash(),
            document(vec![counted]).hash()
        );
        let read: QuoteDocumentCoupon =
            serde_json::from_value(serde_json::to_value(&year).unwrap()).unwrap();
        assert_eq!(read, year);
    }

    /// Rules: R-187
    #[test]
    fn a_document_without_an_offer_hashes_as_before() {
        let without = document(vec![]);
        let json = serde_json::to_value(&without).unwrap();
        assert!(json.get("offer").is_none(), "no offer key without an offer");
        let read: QuoteDocument = serde_json::from_value(json).unwrap();
        assert!(read.offer.is_none());
        assert_eq!(read.hash(), without.hash());
    }

    /// The expiry is signed as its instant alone: the customer's day it falls on is read when
    /// shown, so a document recorded before the customer's timezone was stored keeps its hash.
    #[test]
    fn an_expiry_is_hashed_as_its_instant_alone() {
        let mut expiring = document(vec![]);
        expiring.expires_at = Some(
            chrono::NaiveDate::from_ymd_opt(2027, 3, 1)
                .unwrap()
                .utc_and_hms_opt(21, 0, 0)
                .unwrap(),
        );
        let json = serde_json::to_value(&expiring).unwrap();
        let keys: Vec<&String> = json
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| k.starts_with("expires"))
            .collect();
        assert_eq!(keys, vec!["expires_at"]);
    }

    fn grant(seq: u32, definition: GrantDefinition) -> OfferGrant {
        OfferGrant {
            id: <OfferGrantId as common_domain::ids::BaseId>::new(),
            offer_id: OfferId::default(),
            seq,
            window: GrantWindow {
                anchor: GrantAnchor::BillingStart,
                duration: GrantDuration::Months(3),
            },
            definition,
            coupon_id: None,
            removed_at: None,
        }
    }

    /// Rules: R-187, R-189
    #[test]
    fn an_offers_grants_read_in_the_quotes_currency_and_are_part_of_the_hash() {
        use crate::offers::{GrantCredit, GrantDiscount};
        let percent = grant(
            1,
            GrantDefinition::Discount(GrantDiscount {
                discount: CouponDiscount::Percentage(dec!(20)),
                fixed_amounts: Default::default(),
                add_on_ids: vec![],
            }),
        );
        let fixed = grant(
            0,
            GrantDefinition::Discount(GrantDiscount {
                discount: CouponDiscount::Fixed {
                    currency: "USD".to_string(),
                    amount: dec!(12),
                },
                fixed_amounts: [("EUR".to_string(), dec!(10))].into(),
                add_on_ids: vec![],
            }),
        );
        let dollars = grant(
            2,
            GrantDefinition::Credit(GrantCredit {
                currency: "USD".to_string(),
                amount: dec!(25),
                scope: CouponCreditScope::Customer,
                amounts: Default::default(),
            }),
        );
        let offer = QuoteDocumentOffer::of(
            OfferId::default(),
            "Winter 2026",
            &[percent.clone(), dollars, fixed.clone()],
            "EUR",
            &GrantNames::default(),
        );
        assert_eq!(offer.grant_ids(), vec![fixed.id, percent.id]);
        assert_eq!(
            offer
                .grants
                .iter()
                .map(|g| g.label.as_str())
                .collect::<Vec<_>>(),
            vec!["€10 off", "20% off"]
        );
        assert_eq!(
            offer.grants[1].window,
            QuoteGrantWindow {
                from: QuoteGrantFrom::BillingStart,
                duration: QuoteGrantDuration::Months { months: 3 },
            }
        );

        let mut with_offer = document(vec![]);
        with_offer.offer = Some(offer.clone());
        assert_ne!(with_offer.hash(), document(vec![]).hash());
        let read: QuoteDocument =
            serde_json::from_value(serde_json::to_value(&with_offer).unwrap()).unwrap();
        assert_eq!(read.offer, Some(offer));
        assert_eq!(read.hash(), with_offer.hash());
    }

    /// Rules: R-187
    #[test]
    fn only_a_coupon_giving_an_offer_carries_one_in_its_terms() {
        let discount = QuoteDocumentCoupon {
            code: "WELCOME20".to_string(),
            description: None,
            discount: Some(CouponDiscount::Percentage(dec!(20))),
            recurring_value: Some(3),
            duration_months: None,
            offer: None,
        };
        let json = serde_json::to_value(&discount).unwrap();
        assert!(
            json.get("offer").is_none(),
            "an older document's hash holds"
        );

        let launch = QuoteDocumentCoupon {
            code: "LAUNCH".to_string(),
            discount: None,
            recurring_value: None,
            offer: Some(QuoteDocumentOffer {
                offer_id: OfferId::default(),
                name: "Launch".to_string(),
                grants: vec![],
            }),
            ..discount.clone()
        };
        assert_ne!(
            document(vec![launch.clone()]).hash(),
            document(vec![QuoteDocumentCoupon {
                offer: None,
                ..launch.clone()
            }])
            .hash()
        );
        let read: QuoteDocumentCoupon =
            serde_json::from_value(serde_json::to_value(&launch).unwrap()).unwrap();
        assert_eq!(read, launch);
    }

    /// 10.125 EUR reads as the invoice bills it (R-001).
    #[test]
    fn a_money_label_rounds_half_away_from_zero() {
        assert_eq!(money_label(dec!(10.125), "EUR"), "€10,13");
        assert_eq!(
            money_label(dec!(-10.125), "EUR"),
            money_label(dec!(-10.13), "EUR")
        );
    }

    #[test]
    fn a_flat_fee_rounds_to_the_currency() {
        let fee = discount_fee(&SubscriptionFee::Rate { rate: dec!(99.99) }, dec!(12.5), 2);
        assert!(matches!(fee, SubscriptionFee::Rate { rate } if rate == dec!(87.49)));
    }

    #[test]
    fn a_half_cent_rounds_away_from_zero() {
        let fee = discount_fee(&SubscriptionFee::Rate { rate: dec!(10.05) }, dec!(50), 2);
        assert!(matches!(fee, SubscriptionFee::Rate { rate } if rate == dec!(5.03)));
    }

    /// 15% off a 10.70 quantity fee, the dated discount's rule too: 9.095 a unit, so 1,000 units
    /// bill 9,095.00, not the 9,100.00 of a unit rounded to the cent.
    #[test]
    fn a_dated_discount_on_a_quantity_fee_keeps_its_unit_rate() {
        let fee = discount_fee(
            &SubscriptionFee::Recurring {
                rate: dec!(10.70),
                quantity: 1000,
                billing_type: crate::enums::BillingType::Advance,
                model: None,
            },
            dec!(15),
            2,
        );
        let SubscriptionFee::Recurring { rate, quantity, .. } = fee else {
            panic!("still a quantity fee");
        };
        assert_eq!(rate, dec!(9.095));
        assert_eq!((rate * Decimal::from(quantity)).round_dp(2), dec!(9095.00));
    }

    /// A third off a 0.10 seat is 0.06666667, at the catalog's 8 decimals.
    #[test]
    fn a_unit_rate_rounds_at_eight_decimals() {
        let fee = discount_fee(
            &SubscriptionFee::Slot {
                unit: "seat".into(),
                quantity_id: None,
                model: RatingModel::PerUnit { rate: dec!(0.10) },
                min_slots: None,
                max_slots: None,
                initial_slots: 3,
            },
            dec!(33.333333),
            2,
        );
        assert!(matches!(
            fee,
            SubscriptionFee::Slot { model: RatingModel::PerUnit { rate }, .. }
                if rate == dec!(0.06666667)
        ));
    }

    #[test]
    fn a_unit_rate_keeps_its_precision() {
        let fee = discount_fee(
            &SubscriptionFee::Usage {
                metric_id: common_domain::ids::BillableMetricId::default(),
                model: UsagePricingModel::PerUnit { rate: dec!(0.0015) },
                credit_unit: None,
            },
            dec!(10),
            2,
        );
        match fee {
            SubscriptionFee::Usage {
                model: UsagePricingModel::PerUnit { rate },
                ..
            } => assert_eq!(rate, dec!(0.00135)),
            _ => panic!("still a per-unit usage fee"),
        }
    }

    fn usage(model: UsagePricingModel) -> SubscriptionFee {
        SubscriptionFee::Usage {
            metric_id: common_domain::ids::BillableMetricId::default(),
            model,
            credit_unit: None,
        }
    }

    /// 10% off 2.9% is 2.61%.
    #[test]
    fn a_percentage_discount_lowers_the_percent() {
        let fee = discount_fee(
            &usage(UsagePricingModel::Percentage { percent: dec!(2.9) }),
            dec!(10),
            2,
        );
        match fee {
            SubscriptionFee::Usage {
                model: UsagePricingModel::Percentage { percent },
                ..
            } => assert_eq!(percent, dec!(2.61)),
            _ => panic!("still a percentage"),
        }
    }

    #[test]
    fn only_a_price_from_events_takes_no_discount() {
        assert!(!takes_discount(&usage(UsagePricingModel::Dynamic)));
        assert!(takes_discount(&usage(UsagePricingModel::Percentage {
            percent: dec!(2.9)
        })));
        assert!(takes_discount(&usage(UsagePricingModel::PerUnit {
            rate: dec!(1)
        })));
    }

    #[test]
    fn a_tier_rate_keeps_its_precision() {
        let tier = |first_unit: u64, rate: Decimal| crate::price_components::TierRow {
            first_unit,
            rate,
            flat_fee: None,
            flat_cap: None,
        };
        let fee = discount_fee(
            &SubscriptionFee::Recurring {
                rate: dec!(0.045),
                quantity: 1000,
                billing_type: crate::enums::BillingType::Advance,
                model: Some(RatingModel::Tiered {
                    tiers: vec![tier(0, dec!(0.045)), tier(500, dec!(0.03))],
                }),
            },
            dec!(10),
            2,
        );
        match fee {
            SubscriptionFee::Recurring {
                rate,
                model: Some(RatingModel::Tiered { tiers }),
                ..
            } => {
                assert_eq!(tiers[0].rate, dec!(0.0405));
                assert_eq!(tiers[1].rate, dec!(0.027));
                assert_eq!(rate, dec!(0.027), "headed by its lowest paid tier");
            }
            _ => panic!("still a tiered recurring fee"),
        }
    }

    #[test]
    fn a_package_rate_keeps_its_unit_rate() {
        let fee = discount_fee(
            &SubscriptionFee::OneTime {
                rate: dec!(30),
                quantity: 25,
                model: Some(RatingModel::Package {
                    block_size: 10,
                    rate: dec!(30.05),
                }),
            },
            dec!(50),
            2,
        );
        assert!(matches!(
            fee,
            SubscriptionFee::OneTime { model: Some(RatingModel::Package { rate, .. }), .. }
                if rate == dec!(15.025)
        ));
    }

    /// 15% off packages of 10 seats at 10.70: 100 packages bill 909.50, not 910.00.
    #[test]
    fn a_seat_package_rate_is_multiplied_before_it_rounds() {
        let fee = discount_fee(
            &SubscriptionFee::Slot {
                unit: "seat".into(),
                quantity_id: None,
                model: RatingModel::Package {
                    block_size: 10,
                    rate: dec!(10.70),
                },
                min_slots: None,
                max_slots: None,
                initial_slots: 1000,
            },
            dec!(15),
            2,
        );
        let SubscriptionFee::Slot {
            model: RatingModel::Package { rate, .. },
            ..
        } = fee
        else {
            panic!("still a seat package");
        };
        assert_eq!(rate, dec!(9.095));
        assert_eq!((rate * dec!(100)).round_dp(2), dec!(909.50));
    }

    /// 15% off a 10.70 credit pack bought 1,000 times bills 9,095.00, not 9,100.00.
    #[test]
    fn a_credit_pack_rate_is_multiplied_before_it_rounds() {
        let fee = discount_fee(
            &SubscriptionFee::Credit {
                rate: dec!(10.70),
                quantity: 1000,
                credit_amount: dec!(10),
                expiry: None,
                credit_unit: None,
                rollover: None,
                once: false,
                pays_for: vec![],
            },
            dec!(15),
            2,
        );
        let SubscriptionFee::Credit { rate, quantity, .. } = fee else {
            panic!("still a credit pack");
        };
        assert_eq!(rate, dec!(9.095));
        assert_eq!((rate * Decimal::from(quantity)).round_dp(2), dec!(9095.00));
    }

    /// A per-token rate keeps two decimals more than its own: 10B tokens bill 637.50, not 600.00.
    #[test]
    fn a_sub_micro_usage_rate_keeps_its_precision() {
        let rate_of = |rate: Decimal| match discount_fee(
            &usage(UsagePricingModel::PerUnit { rate }),
            dec!(15),
            2,
        ) {
            SubscriptionFee::Usage {
                model: UsagePricingModel::PerUnit { rate },
                ..
            } => rate,
            _ => panic!("still a per-unit usage fee"),
        };
        let rate = rate_of(dec!(0.000000075));
        assert_eq!(rate, dec!(0.00000006375));
        assert_eq!(rate * dec!(10000000000), dec!(637.50));
        assert_eq!(rate_of(dec!(0.000000125)), dec!(0.00000010625));
    }

    #[test]
    fn a_full_discount_makes_the_line_free() {
        let fee = discount_fee(
            &SubscriptionFee::Slot {
                unit: "seat".into(),
                quantity_id: None,
                model: crate::price_components::RatingModel::PerUnit { rate: dec!(25) },
                min_slots: None,
                max_slots: None,
                initial_slots: 3,
            },
            dec!(100),
            2,
        );
        assert!(matches!(fee, SubscriptionFee::Slot { model, .. } if !model.charges()));
    }
}
