//! The shapes v2's entitlement reads and writes share (ADR-0013 §25, on ADR-0011's model):
//! values, policies, levels, rows and their owners, and the codes rows are read with.
use crate::v2::Reader;
use crate::v2::bounds;
use crate::v2::charges::{Cadence, Expiry, ExpiryUnit};
use crate::v2::customers::resources::resource_refs;
use crate::v2::ids;
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::rate_cards::{ActorKind, ChangeActor};
use crate::v2::refs::{
    FeatureRef, ProductRef, ReferenceIds, Refs, ResourceRef, ResourceTypeRef, SubscriptionRef,
};
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, EntitlementEntityId, EntitlementId, FeatureId, ResourceId, ResourceTypeId,
    SubscriptionId, TenantId,
};
use meteroid_domain::credit_grants as grants;
use meteroid_domain::entitlement_checks::LevelWindow;
use meteroid_domain::entitlement_fold::{
    Condition, Contribution, Effect, EvalLevel, GrantValue, LimitValue as DomainLimit,
    RowLevel as DomainRowLevel, Tier,
};
use meteroid_domain::entitlement_policy::{
    AtLimit as DomainAtLimit, FeaturePolicy, Period, Resets,
};
use meteroid_domain::entitlements::{
    DefaultReach as DomainReach, Entitlement as DomainEntitlement, EntitlementSpec, Feature,
    FeatureKind as DomainKind, LimitCountedBy, PeriodUnit, ValueType,
};
use meteroid_domain::enums::FeatureStatusEnum;
use meteroid_domain::price_components::CreditExpiry;
use meteroid_domain::resources::{ResourceType, split_path};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::ResourcesInterface;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use utoipa::ToSchema;

// ── Values ──────────────────────────────────────────────────────────

/// The value a row gives, of the feature's type. A boolean takes `on` or `off`. A limit takes
/// `limit`, `unlimited` or `off`: `off` means not entitled at all, while a limit of 0 is
/// entitled to none. A limit counted from credits takes `on` or `off`: its amount is the
/// customer's balance. A value feature takes `number`, `text` (also a select's option) or `json`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntitlementValue {
    On(OnValue),
    Off(OffValue),
    Limit(LimitValue),
    Unlimited(UnlimitedValue),
    Number(NumberValue),
    Text(TextValue),
    Json(JsonValue),
}

/// A boolean feature switched on.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OnValue {}

/// Not entitled: a boolean switched off, or a limit not granted at all.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OffValue {}

/// A limit's value: at most `limit`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LimitValue {
    /// Not negative.
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal", example = "1000")]
    pub limit: Decimal,
}

/// A limit without bound.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct UnlimitedValue {}

/// A number feature's value.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NumberValue {
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal", example = "30")]
    pub number: Decimal,
}

/// A text, or one of a select's options.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextValue {
    pub text: String,
}

/// Any JSON value.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct JsonValue {
    /// The value, any JSON.
    pub json: serde_json::Value,
}

impl From<&GrantValue> for EntitlementValue {
    fn from(value: &GrantValue) -> Self {
        match value {
            GrantValue::Boolean(true) => EntitlementValue::On(OnValue {}),
            GrantValue::Boolean(false) | GrantValue::Limit(DomainLimit::Off) => {
                EntitlementValue::Off(OffValue {})
            }
            GrantValue::Limit(DomainLimit::Amount(limit)) => EntitlementValue::Limit(LimitValue {
                limit: limit.normalize(),
            }),
            GrantValue::Limit(DomainLimit::Unlimited) => {
                EntitlementValue::Unlimited(UnlimitedValue {})
            }
            GrantValue::Number(number) => EntitlementValue::Number(NumberValue {
                number: number.normalize(),
            }),
            GrantValue::Text(text) => EntitlementValue::Text(TextValue { text: text.clone() }),
            GrantValue::Json(json) => EntitlementValue::Json(JsonValue { json: json.clone() }),
        }
    }
}

fn takes(kind: &DomainKind) -> &'static str {
    match kind {
        DomainKind::Boolean => "a boolean feature takes `on` or `off`",
        DomainKind::Limit(LimitCountedBy::Credits(_)) => {
            "a limit counted from credits takes `on` or `off`: its amount is the customer's \
             balance, granted by credit charges. Set the credits on the plan's or the add-on's \
             credit charges (included credits or a credit pack)"
        }
        DomainKind::Limit(_) => "a limit takes `limit`, `unlimited` or `off`",
        DomainKind::Value(ValueType::Number { .. }) => "a number takes `number`",
        DomainKind::Value(ValueType::Text) => "a text takes `text`",
        DomainKind::Value(ValueType::Select { .. }) => "a select takes `text`, one of its options",
        DomainKind::Value(ValueType::Json) => "a json value takes `json`",
    }
}

/// The value as the feature's kind holds it, checked against it (a select's options, a limit
/// not negative).
pub fn grant_value(value: &EntitlementValue, kind: &DomainKind) -> Result<GrantValue, String> {
    let granted = match (value, kind) {
        (EntitlementValue::On(_), DomainKind::Boolean) => GrantValue::Boolean(true),
        (EntitlementValue::Off(_), DomainKind::Boolean) => GrantValue::Boolean(false),
        (EntitlementValue::On(_), DomainKind::Limit(LimitCountedBy::Credits(_))) => {
            GrantValue::Boolean(true)
        }
        (EntitlementValue::Off(_), DomainKind::Limit(LimitCountedBy::Credits(_))) => {
            GrantValue::Boolean(false)
        }
        (_, DomainKind::Limit(LimitCountedBy::Credits(_))) => return Err(takes(kind).to_owned()),
        (EntitlementValue::Off(_), DomainKind::Limit(_)) => GrantValue::Limit(DomainLimit::Off),
        (EntitlementValue::Limit(LimitValue { limit }), DomainKind::Limit(_)) => {
            GrantValue::Limit(DomainLimit::Amount(*limit))
        }
        (EntitlementValue::Unlimited(_), DomainKind::Limit(_)) => {
            GrantValue::Limit(DomainLimit::Unlimited)
        }
        (
            EntitlementValue::Number(NumberValue { number }),
            DomainKind::Value(ValueType::Number { .. }),
        ) => GrantValue::Number(*number),
        (
            EntitlementValue::Text(TextValue { text }),
            DomainKind::Value(ValueType::Text | ValueType::Select { .. }),
        ) => GrantValue::Text(text.clone()),
        (EntitlementValue::Json(JsonValue { json }), DomainKind::Value(ValueType::Json)) => {
            GrantValue::Json(json.clone())
        }
        _ => return Err(takes(kind).to_owned()),
    };
    kind.check_value(&granted)?;
    Ok(granted)
}

// ── Policy ──────────────────────────────────────────────────────────

/// What reaching a limit does. `deny`: a check past the limit plus `grace_percent` answers refused,
/// advice your app enforces: usage it still sends is ingested and billed. `allow_and_bill`: never
/// refused, and bills nothing itself: only a price on the metric does, from its own included units.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AtLimit {
    /// Checks past the limit (plus `grace_percent`) are refused; nothing else stops the usage.
    Deny,
    /// Checks are never refused; only a price on the same metric bills the overage. On a limit
    /// counted from credits: usage goes on past the balance, and the usage priced in the credit
    /// unit is invoiced past zero, at its overage price per credit.
    AllowAndBill,
    /// For a limit your app counts: what exists stays, nothing new is allowed. On a limit
    /// counted from credits: refused past the balance, and the usage priced in the credit unit
    /// stops at zero.
    DenyNew,
}

/// How a limit behaves: when its usage resets and what reaching it does. The feature holds it;
/// a `set` row may give one of its own.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// When the usage counted against the limit starts again from zero. A limit your app counts
    /// never resets. `billing_cycle` follows the subscription; with none, each calendar month.
    pub resets: Reset,
    pub at_limit: AtLimit,
    /// `deny` only: how far past the limit usage is still allowed, a whole percent of the limit
    /// (`"10"`); `"0"` when left out.
    #[serde(
        default,
        rename = "grace_percent",
        with = "crate::v2::vocab::percent_str"
    )]
    #[schema(value_type = String, format = "decimal", example = "10")]
    pub grace_pct: u32,
    /// Whole percents of the limit at which an alert is sent (`["80", "100"]`), at most 10.
    #[serde(
        default,
        rename = "threshold_percents",
        with = "crate::v2::vocab::percent_str::vec"
    )]
    #[schema(value_type = Vec<String>)]
    pub thresholds: Vec<u32>,
}

fn unit(unit: PeriodUnit) -> Unit {
    match unit {
        PeriodUnit::Hour => Unit::Hour,
        PeriodUnit::Day => Unit::Day,
        PeriodUnit::Week => Unit::Week,
        PeriodUnit::Month => Unit::Month,
        PeriodUnit::Year => Unit::Year,
    }
}

fn period_unit(unit: Unit) -> PeriodUnit {
    match unit {
        Unit::Hour => PeriodUnit::Hour,
        Unit::Day => PeriodUnit::Day,
        Unit::Week => PeriodUnit::Week,
        Unit::Month => PeriodUnit::Month,
        Unit::Year => PeriodUnit::Year,
    }
}

impl From<&FeaturePolicy> for Policy {
    fn from(policy: &FeaturePolicy) -> Self {
        let window = |make: fn(Unit, u32) -> Reset| match policy.period {
            Some(Period { unit: u, interval }) => make(unit(u), interval),
            None => Reset::Never(NeverReset {}),
        };
        Policy {
            resets: match policy.resets {
                Resets::BillingCycle => Reset::BillingCycle(BillingCycleReset {}),
                Resets::Never => Reset::Never(NeverReset {}),
                Resets::Calendar => {
                    window(|unit, interval| Reset::Calendar(CalendarReset { unit, interval }))
                }
                Resets::Fixed => {
                    window(|unit, interval| Reset::FixedWindow(FixedWindowReset { unit, interval }))
                }
                Resets::Sliding => window(|unit, interval| {
                    Reset::SlidingWindow(SlidingWindowReset { unit, interval })
                }),
            },
            at_limit: match policy.at_limit {
                DomainAtLimit::Deny => AtLimit::Deny,
                DomainAtLimit::AllowAndBill => AtLimit::AllowAndBill,
                DomainAtLimit::DenyNew => AtLimit::DenyNew,
            },
            grace_pct: policy.grace_pct,
            thresholds: policy.thresholds.clone(),
        }
    }
}

impl From<&Policy> for FeaturePolicy {
    fn from(policy: &Policy) -> Self {
        let period = |u: Unit, interval: u32| {
            Some(Period {
                unit: period_unit(u),
                interval,
            })
        };
        let (resets, period) = match policy.resets {
            Reset::BillingCycle(_) => (Resets::BillingCycle, None),
            Reset::Never(_) => (Resets::Never, None),
            Reset::Calendar(w) => (Resets::Calendar, period(w.unit, w.interval)),
            Reset::FixedWindow(w) => (Resets::Fixed, period(w.unit, w.interval)),
            Reset::SlidingWindow(w) => (Resets::Sliding, period(w.unit, w.interval)),
        };
        let mut thresholds = policy.thresholds.clone();
        thresholds.sort_unstable();
        thresholds.dedup();
        FeaturePolicy {
            resets,
            period,
            at_limit: match policy.at_limit {
                AtLimit::Deny => DomainAtLimit::Deny,
                AtLimit::AllowAndBill => DomainAtLimit::AllowAndBill,
                AtLimit::DenyNew => DomainAtLimit::DenyNew,
            },
            grace_pct: policy.grace_pct,
            thresholds,
        }
    }
}

/// The policy a feature of `kind` would hold, refused at `pointer` when it cannot.
pub fn checked_policy(
    policy: &Policy,
    kind: &DomainKind,
    pointer: &str,
) -> Result<FeaturePolicy, Problem> {
    let Some(counting) = kind.limit_counting() else {
        return Err(Problem::field(
            pointer,
            "invalid",
            "Only a limit has a policy",
        ));
    };
    let policy = FeaturePolicy::from(policy);
    policy
        .validate(counting)
        .map_err(|error| Problem::field(pointer, "invalid", error.to_string()))?;
    Ok(policy)
}

// ── Resets ──────────────────────────────────────────────────────────

/// When the usage counted against a limit starts again from zero.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reset {
    BillingCycle(BillingCycleReset),
    Never(NeverReset),
    Calendar(CalendarReset),
    FixedWindow(FixedWindowReset),
    SlidingWindow(SlidingWindowReset),
}

impl Default for Reset {
    /// A lifetime cap.
    fn default() -> Self {
        Reset::Never(NeverReset {})
    }
}

/// At each renewal of the subscription.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BillingCycleReset {}

/// A lifetime cap: the usage never starts again.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NeverReset {}

/// On calendar boundaries (the 1st of each month…), every `interval` calendar `unit`s.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CalendarReset {
    /// The calendar unit counted.
    pub unit: Unit,
    /// At least 1.
    #[schema(minimum = 1)]
    pub interval: u32,
}

/// Every `interval` `unit`s, counted from the subscription's start.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FixedWindowReset {
    /// The unit of the window.
    pub unit: Unit,
    /// At least 1.
    #[schema(minimum = 1)]
    pub interval: u32,
}

/// The usage of the last `interval` `unit`s, up to now. Sends no alerts.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SlidingWindowReset {
    /// The unit of the window.
    pub unit: Unit,
    /// At least 1.
    #[schema(minimum = 1)]
    pub interval: u32,
}

/// A unit of time.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Hour,
    Day,
    Week,
    Month,
    Year,
}

// ── Levels, effects, owners ─────────────────────────────────────────

/// Where a value applies: for the customer as a whole (across all its resources), or for each
/// resource of `resource_type` (per site).
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum LevelKind {
    Customer,
    ResourceType,
}

/// The resource a level is for: its type's code and its key value.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LevelResource {
    /// The resource type's code.
    #[serde(rename = "type")]
    pub resource_type: String,
    pub key: String,
}

/// The resource of a level the store names `site=s1`; none for the customer's (`""`).
pub fn level_resource(path: &str) -> Option<LevelResource> {
    split_path(path).map(|(code, key)| LevelResource {
        resource_type: code.to_owned(),
        key,
    })
}

/// How a row combines with the value of the owners before it: the feature's defaults, then the
/// plan and its version, the subscription, its add-ons and the customer's overrides, in that
/// order.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntitlementEffect {
    /// Replaces the value.
    Set,
    /// An add-on's: adds its value times the instances bought.
    Add,
    /// Raises the value to this one; never lowers it.
    RaiseTo,
    /// Lowers the value to this one; never raises it.
    CapAt,
}

impl From<Effect> for EntitlementEffect {
    fn from(effect: Effect) -> Self {
        match effect {
            Effect::Set => EntitlementEffect::Set,
            Effect::Add => EntitlementEffect::Add,
            Effect::RaiseTo => EntitlementEffect::RaiseTo,
            Effect::CapAt => EntitlementEffect::CapAt,
        }
    }
}

impl From<EntitlementEffect> for Effect {
    fn from(effect: EntitlementEffect) -> Self {
        match effect {
            EntitlementEffect::Set => Effect::Set,
            EntitlementEffect::Add => Effect::Add,
            EntitlementEffect::RaiseTo => Effect::RaiseTo,
            EntitlementEffect::CapAt => Effect::CapAt,
        }
    }
}

/// What a row belongs to, which gives the order rows apply in.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OwnerType {
    /// The feature's defaults where its product is held; every customer's for a feature
    /// without a product.
    Feature,
    /// The feature's defaults that reach every customer, its product held or not.
    FeatureEveryone,
    Plan,
    PlanVersion,
    AddOn,
    Subscription,
    Quote,
    Customer,
}

/// What a row belongs to.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct EntitlementOwner {
    /// What owns the row.
    #[serde(rename = "type")]
    pub kind: OwnerType,
    /// The owner's id, of its `type`'s prefix (`plan_…`, `cus_…`).
    #[schema(format = "MeteroidId")]
    pub id: String,
    /// The plan and version's, the add-on's or the customer's name, where known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

pub fn owner_of(entity: &EntitlementEntityId, name: Option<String>) -> EntitlementOwner {
    let (kind, id) = match entity {
        EntitlementEntityId::Feature(id) => (OwnerType::Feature, id.to_string()),
        EntitlementEntityId::FeatureEveryone(id) => (OwnerType::FeatureEveryone, id.to_string()),
        EntitlementEntityId::Plan(id) => (OwnerType::Plan, id.to_string()),
        EntitlementEntityId::PlanVersion(id) => (OwnerType::PlanVersion, id.to_string()),
        EntitlementEntityId::AddOn(id) => (OwnerType::AddOn, id.to_string()),
        EntitlementEntityId::Subscription(id) => (OwnerType::Subscription, id.to_string()),
        EntitlementEntityId::Quote(id) => (OwnerType::Quote, id.to_string()),
        EntitlementEntityId::Customer(id) => (OwnerType::Customer, id.to_string()),
    };
    EntitlementOwner { kind, id, name }
}

/// Who a feature's default row reaches: `held`, the customers holding the feature's product
/// (every customer for a feature without one); `everyone`, every customer, product held or not.
/// Where both reach a customer, the default where held wins.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum DefaultReach {
    #[default]
    Held,
    Everyone,
}

impl From<DomainReach> for DefaultReach {
    fn from(reach: DomainReach) -> Self {
        match reach {
            DomainReach::Held => DefaultReach::Held,
            DomainReach::Everyone => DefaultReach::Everyone,
        }
    }
}

impl From<DefaultReach> for DomainReach {
    fn from(reach: DefaultReach) -> Self {
        match reach {
            DefaultReach::Held => DomainReach::Held,
            DefaultReach::Everyone => DomainReach::Everyone,
        }
    }
}

/// The row the value comes from.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct Origin {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub entitlement: EntitlementId,
    pub owner: EntitlementOwner,
    pub effect: EntitlementEffect,
}

impl From<&Contribution> for Origin {
    fn from(contribution: &Contribution) -> Self {
        Origin {
            entitlement: contribution.lineage_id,
            owner: owner_of(&contribution.source, contribution.source_name.clone()),
            effect: contribution.effect.into(),
        }
    }
}

/// The period a limit counted from events counts usage over.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct UsageWindow {
    pub start: ApiDateTime,
    /// Exclusive: the next reset. Absent for a limit that never resets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<ApiDateTime>,
}

impl From<&LevelWindow> for UsageWindow {
    fn from(window: &LevelWindow) -> Self {
        UsageWindow {
            start: ApiDateTime::utc(window.start),
            end: window.end.map(ApiDateTime::utc),
        }
    }
}

/// The level and its resource type.
pub fn level_kind(level: EvalLevel, codes: &Codes) -> (LevelKind, Option<ResourceTypeRef>) {
    match level {
        EvalLevel::Customer => (LevelKind::Customer, None),
        EvalLevel::Type(id) => (LevelKind::ResourceType, Some(codes.type_ref(id))),
    }
}

// ── Features as readouts name them ──────────────────────────────────

/// What a feature grants: `boolean` on or off, a `value`, or a `limit` on usage.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FeatureKind {
    Boolean,
    Value,
    Limit,
}

impl From<&DomainKind> for FeatureKind {
    fn from(kind: &DomainKind) -> Self {
        match kind {
            DomainKind::Boolean => FeatureKind::Boolean,
            DomainKind::Value(_) => FeatureKind::Value,
            DomainKind::Limit(_) => FeatureKind::Limit,
        }
    }
}

/// What a read says of its feature beside naming it (`FeatureRef`): its name, type, unit,
/// product and the resource type it applies per.
#[derive(Debug, Clone)]
pub struct FeatureFacts {
    pub feature: FeatureRef,
    pub name: String,
    pub kind: FeatureKind,
    pub unit: Option<String>,
    pub product: Option<ProductRef>,
    pub applies_per: Option<ResourceTypeRef>,
}

// ── Credits a row's owner grants ────────────────────────────────────

/// Why the dashboard does not edit a grant's credits from the grant: they are edited on the
/// credit charges.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CreditsLocked {
    /// A published version's: edit its draft.
    Published,
    /// Several credit charges grant them.
    SeveralCharges,
    /// They differ between the charge's prices (currencies, terms, options).
    Varies,
    /// An add-on is one charge, which does not grant them.
    AddOn,
}

/// What the owner's credit charges of one kind grant of the unit.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct GrantedCreditAmount {
    /// Credits, the charges' sum; absent when it varies.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    #[schema(value_type = Option<String>, format = "decimal", example = "1000")]
    pub amount: Option<Decimal>,
    /// The credits differ between the charge's prices: no single amount.
    pub varies: bool,
    /// A price of the charges is not zero: a credit pack, rather than included credits.
    pub paid: bool,
    /// Why the dashboard does not edit them from the grant; absent, it does. Through the API,
    /// edit the charge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<CreditsLocked>,
    /// How often they are granted, as every price granting them bills; absent for those granted
    /// once, or when the prices differ (`cadence_varies`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cadence: Option<Cadence>,
    pub cadence_varies: bool,
    /// When they expire, as every price granting them says; absent when they never expire, or
    /// when the prices differ (`expiry_varies`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_after: Option<Expiry>,
    pub expiry_varies: bool,
}

/// The overage price per credit in one currency: the usage charges' own, else the credit
/// unit's value there.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CreditOveragePrice {
    pub currency: String,
    /// Absent when none applies (credits past zero are then billed at nothing), or when it
    /// varies.
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    #[schema(value_type = Option<String>, format = "decimal", example = "0.002")]
    pub price: Option<Decimal>,
    /// The usage charges priced in the unit bill different prices.
    pub varies: bool,
}

/// What a plan version's or an add-on's credit charges grant of a limit's credit unit. Read
/// only: the credits are written on the charges.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct GrantedCredits {
    /// The credit unit, by code.
    pub unit: String,
    /// Included credits and credit packs granted every billing period; absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_cycle: Option<GrantedCreditAmount>,
    /// Those granted once, on the subscription's first invoice; absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub once: Option<GrantedCreditAmount>,
    /// A plan version's, when the feature allows overage: one per currency its usage in the
    /// unit is priced in.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overage_prices: Vec<CreditOveragePrice>,
}

fn credit_expiry(expiry: CreditExpiry) -> Expiry {
    match expiry {
        CreditExpiry::Day(days) => Expiry {
            unit: ExpiryUnit::Days,
            value: Some(days),
        },
        CreditExpiry::Month(months) => Expiry {
            unit: ExpiryUnit::Months,
            value: Some(months),
        },
        CreditExpiry::BillingPeriod => Expiry {
            unit: ExpiryUnit::BillingPeriod,
            value: None,
        },
    }
}

fn credit_amount(amount: &grants::CreditAmount) -> Option<GrantedCreditAmount> {
    use grants::{Agreed, NotEditable};
    amount.granted?;
    Some(GrantedCreditAmount {
        cadence: amount.cadence.and_then(Agreed::one).map(Cadence::from),
        cadence_varies: amount.cadence == Some(Agreed::Varies),
        expires_after: amount
            .expiry
            .and_then(Agreed::one)
            .flatten()
            .map(credit_expiry),
        expiry_varies: amount.expiry == Some(Agreed::Varies),
        amount: amount.amount().map(|a| a.normalize()),
        varies: amount.varies(),
        paid: amount.paid,
        locked: amount.not_editable.map(|reason| match reason {
            NotEditable::Published => CreditsLocked::Published,
            NotEditable::SeveralCharges => CreditsLocked::SeveralCharges,
            NotEditable::Varies => CreditsLocked::Varies,
            NotEditable::AddOn => CreditsLocked::AddOn,
        }),
    })
}

impl From<&grants::CreditGrant> for GrantedCredits {
    fn from(grant: &grants::CreditGrant) -> Self {
        GrantedCredits {
            unit: grant.unit_code.clone(),
            per_cycle: credit_amount(&grant.amounts.per_cycle),
            once: credit_amount(&grant.amounts.once),
            overage_prices: grant
                .overage_prices
                .iter()
                .map(|price| CreditOveragePrice {
                    currency: price.currency.clone(),
                    price: price.price.map(|p| p.normalize()),
                    varies: price.varies,
                })
                .collect(),
        }
    }
}

// ── Rows ────────────────────────────────────────────────────────────

/// A value given to a feature by its owner (a plan version, an add-on, a subscription, a
/// customer override or the feature's defaults). Editing a row keeps its id: the edit becomes a
/// new version, and `GET /entitlements/{id}/history` lists them all.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct Entitlement {
    /// The row's id, kept by its edits.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: EntitlementId,
    /// The feature, by code.
    pub feature: String,
    /// What the row gives the feature.
    pub value: EntitlementValue,
    /// How the value combines with the rows before it.
    pub effect: EntitlementEffect,
    /// Where the value applies. A row written without `level` reads at its feature's level
    /// (`applies_per`).
    pub level: LevelKind,
    /// With `level: resource_type`: the type's code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    /// A customer's override for one of its stored resources only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceRef>,
    /// `{"<type>.<attribute>": [values]}`: the row applies only where each attribute holds one
    /// of its values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<BTreeMap<String, Vec<String>>>,
    /// When the row starts applying; absent: from its creation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<ApiDateTime>,
    /// When the row stops applying; absent: it does not end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<ApiDateTime>,
    /// Why the row was written, as its writer said.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// A `set` row's own policy for its limit, in place of the feature's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<Policy>,
    /// A limit counted from credits, in a plan version's or an add-on's list: the credits its
    /// credit charges grant of the unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits: Option<GrantedCredits>,
    /// What the row belongs to.
    pub owner: EntitlementOwner,
    /// A feature's default row: who it reaches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reach: Option<DefaultReach>,
    /// Who wrote this version; absent when it was not recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<ChangeActor>,
    /// When the row was first written.
    pub created_at: ApiDateTime,
    /// When this version was written.
    pub updated_at: ApiDateTime,
    /// When this version stopped applying: replaced by an edit, or revoked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<ApiDateTime>,
    /// Who revoked it, when it was revoked rather than edited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_by: Option<String>,
}

/// A row written on its owner. A row read back can be sent as is: its read-only fields are
/// ignored.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct EntitlementInput {
    /// The feature, by code or id.
    pub feature: String,
    /// What the row gives the feature.
    pub value: EntitlementValue,
    /// Left out, the owner's usual one: `set` on a feature's defaults, a plan version and a
    /// subscription; `add` on an add-on bought in several instances, `raise_to` on another
    /// add-on and on a customer override.
    #[serde(default)]
    pub effect: Option<EntitlementEffect>,
    /// Left out, the feature's level: per resource of its `applies_per` type, else the customer.
    /// Set it for a value at another level, e.g. a cap across all sites on a feature per site;
    /// an on/off feature takes none.
    #[serde(default)]
    pub level: Option<LevelKind>,
    /// With `level: resource_type`: the type, by code or id.
    #[serde(default)]
    pub resource_type: Option<String>,
    /// `{"<type>.<attribute>": [values]}`: the row applies only where each attribute holds one
    /// of its values.
    #[serde(default)]
    pub condition: Option<BTreeMap<String, Vec<String>>>,
    /// When the row starts applying; from its creation when left out.
    #[serde(default)]
    pub valid_from: Option<ApiDateTime>,
    /// When the row stops applying; it does not end when left out.
    #[serde(default)]
    pub valid_until: Option<ApiDateTime>,
    /// Why the row is written, kept with it; 4,096 characters at most.
    #[serde(default)]
    pub reason: Option<String>,
    /// A limit's `set` row only.
    #[serde(default)]
    pub policy: Option<Policy>,
    /// A feature's default row only: who it reaches. Left out, `held`.
    #[serde(default)]
    pub reach: Option<DefaultReach>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only)]
    pub id: Option<EntitlementId>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only, value_type = Option<EntitlementOwner>)]
    pub owner: Option<serde_json::Value>,
    /// Read-only: ignored. Credits are set on the credit charges.
    #[serde(default)]
    #[schema(read_only, value_type = Option<GrantedCredits>)]
    pub credits: Option<serde_json::Value>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only, value_type = Option<ChangeActor>)]
    pub created_by: Option<serde_json::Value>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only)]
    pub created_at: Option<ApiDateTime>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only)]
    pub updated_at: Option<ApiDateTime>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only)]
    pub revoked_at: Option<ApiDateTime>,
    /// Read-only: ignored.
    #[serde(default)]
    #[schema(read_only, value_type = Option<String>)]
    pub revoked_by: Option<serde_json::Value>,
}

impl EntitlementInput {
    pub fn default_reach(&self) -> DomainReach {
        self.reach.map_or(DomainReach::Held, Into::into)
    }
}

pub fn change_actor(actor: &Actor) -> ChangeActor {
    let (kind, id) = match actor {
        Actor::System => (ActorKind::System, None),
        Actor::User { id } => (ActorKind::User, Some(id.to_string())),
        Actor::ApiToken { id } => (ActorKind::ApiKey, Some(id.to_string())),
        Actor::Customer { id } => (ActorKind::Customer, Some(id.to_string())),
        Actor::QuoteRecipient { .. } => (ActorKind::QuoteRecipient, None),
        Actor::OAuthApp { id } => (ActorKind::OauthApp, Some(id.to_string())),
        Actor::Workflow { id } => (ActorKind::Workflow, Some(id.to_string())),
    };
    ChangeActor { kind, id }
}

/// A feature as its rows read: its code, and the level a row without one applies at.
#[derive(Debug, Clone)]
pub struct FeatureKey {
    pub code: String,
    pub applies_per: Option<ResourceTypeId>,
    /// A limit counted from credits: its owners' credit charges grant its amounts.
    pub counted_from_credits: bool,
}

impl From<&Feature> for FeatureKey {
    fn from(feature: &Feature) -> Self {
        FeatureKey {
            code: feature.code.clone(),
            applies_per: feature.level_type_id,
            counted_from_credits: feature.kind.credit_unit_id().is_some(),
        }
    }
}

/// The keys rows and reads are read with: features' codes, resource types', stored resources,
/// and the products and subscriptions reads name (`refs`), each read once per response.
#[derive(Debug, Default, Clone)]
pub struct Codes {
    pub features: HashMap<FeatureId, FeatureKey>,
    pub types: HashMap<ResourceTypeId, String>,
    pub resources: HashMap<ResourceId, ResourceRef>,
    pub refs: Refs,
    /// The credits owners' charges grant, by owner and feature counted from credits.
    pub credits: HashMap<(EntitlementEntityId, FeatureId), GrantedCredits>,
}

impl Codes {
    pub async fn types(state: &impl Reader, tenant_id: TenantId) -> Result<Self, Problem> {
        let types = state.store().list_resource_types(tenant_id, true).await?;
        Ok(Codes {
            types: types.into_iter().map(|t| (t.id, t.code)).collect(),
            ..Codes::default()
        })
    }

    /// The products of `features` and the `subscriptions` a read names, with the tenant's
    /// resource type codes.
    pub async fn of_features<'a>(
        state: &impl Reader,
        tenant_id: TenantId,
        features: impl IntoIterator<Item = &'a Feature>,
        subscriptions: impl IntoIterator<Item = SubscriptionId>,
    ) -> Result<Self, Problem> {
        let mut codes = Codes::types(state, tenant_id).await?;
        let ids = ReferenceIds {
            products: features
                .into_iter()
                .filter_map(|f| f.product.as_ref().map(|p| p.id))
                .collect(),
            subscriptions: subscriptions.into_iter().collect(),
            ..ReferenceIds::default()
        };
        codes.refs = Refs::load(state.store(), tenant_id, &ids).await?;
        Ok(codes)
    }

    /// The feature codes, resource type codes and resources of `rows`.
    pub async fn of_rows(
        state: &impl Reader,
        tenant_id: TenantId,
        rows: &[DomainEntitlement],
    ) -> Result<Self, Problem> {
        let mut codes = Codes::types(state, tenant_id).await?;
        let feature_ids: Vec<FeatureId> = rows
            .iter()
            .map(|r| r.feature_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        codes.features = state
            .store()
            .list_features_by_ids(&feature_ids, tenant_id)
            .await?
            .iter()
            .map(|f| (f.id, FeatureKey::from(f)))
            .collect();
        // Archived features are left out of the list: read one by one.
        for id in feature_ids {
            if let std::collections::hash_map::Entry::Vacant(slot) = codes.features.entry(id) {
                slot.insert(FeatureKey::from(
                    &state.store().get_feature(id, tenant_id).await?,
                ));
            }
        }
        codes.resources =
            resource_refs(state, tenant_id, rows.iter().filter_map(|r| r.resource_id)).await?;
        Ok(codes)
    }

    pub fn type_code(&self, id: ResourceTypeId) -> String {
        self.types
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    pub fn type_ref(&self, id: ResourceTypeId) -> ResourceTypeRef {
        ResourceTypeRef {
            id,
            code: self.type_code(id),
        }
    }

    pub fn subscription(&self, id: SubscriptionId) -> SubscriptionRef {
        self.refs.subscription(id)
    }

    pub fn facts(&self, feature: &Feature) -> FeatureFacts {
        FeatureFacts {
            feature: FeatureRef {
                id: feature.id,
                code: feature.code.clone(),
            },
            name: feature.name.clone(),
            kind: (&feature.kind).into(),
            unit: feature.unit.clone(),
            product: feature.product.as_ref().map(|p| self.refs.product(p.id)),
            applies_per: feature.level_type_id.map(|t| self.type_ref(t)),
        }
    }

    pub fn entitlement(&self, row: DomainEntitlement) -> Entitlement {
        let feature = self.features.get(&row.feature_id);
        let (level, resource_type) = match row.level.eval(feature.and_then(|f| f.applies_per)) {
            EvalLevel::Customer => (LevelKind::Customer, None),
            EvalLevel::Type(id) => (LevelKind::ResourceType, Some(self.type_code(id))),
        };
        Entitlement {
            id: row.id,
            feature: feature.map_or_else(|| row.feature_id.to_string(), |f| f.code.clone()),
            value: (&row.value).into(),
            effect: row.effect.into(),
            level,
            resource_type,
            // A resource an override names is never deleted (`DELETE` refuses it).
            resource: row.resource_id.map(|id| {
                self.resources
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| ResourceRef::of_id(id))
            }),
            condition: row.condition.map(|c| c.0),
            valid_from: row.valid_from.map(ApiDateTime::utc),
            valid_until: row.valid_until.map(ApiDateTime::utc),
            reason: row.reason,
            policy: row.policy_override.as_ref().map(Into::into),
            credits: self.credits.get(&(row.entity, row.feature_id)).cloned(),
            reach: DomainReach::of(&row.entity).map(Into::into),
            owner: owner_of(&row.entity, None),
            created_by: row.created_by.as_ref().map(change_actor),
            created_at: ApiDateTime::utc(row.lineage_created_at),
            updated_at: ApiDateTime::utc(row.created_at),
            revoked_at: row.revoked_at.map(ApiDateTime::utc),
            revoked_by: row.revoked_by.map(|id| id.to_string()),
        }
    }
}

/// The feature a row names, at `pointer`: not found, or archived, is refused there.
pub async fn granted_feature(
    state: &impl crate::v2::Reader,
    tenant_id: TenantId,
    raw: &str,
    pointer: &str,
) -> Result<Feature, Problem> {
    let feature = ids::feature(state, tenant_id, raw)
        .await
        .map_err(|problem| match problem.code {
            ProblemCode::NotFound => {
                Problem::field(pointer, "not_found", format!("No feature '{}'", raw.trim()))
            }
            _ => problem,
        })?;
    if feature.status == FeatureStatusEnum::Archived {
        return Err(Problem::field(
            pointer,
            "archived",
            format!("The feature '{}' is archived", feature.code),
        ));
    }
    Ok(feature)
}

/// What a row's input asks, checked against its feature and its owner's tier at `pointer` (a
/// JSON pointer to the row): a value of the feature's kind, an effect the tier takes, a level
/// and a policy the feature can hold. The store checks conditions and overlaps.
pub fn spec_of(
    input: &EntitlementInput,
    feature: &Feature,
    types: &[ResourceType],
    tier: Tier,
    multi_instance: bool,
    pointer: &str,
) -> Result<EntitlementSpec, Problem> {
    let at = |field: &str| format!("{pointer}/{field}");
    let value = grant_value(&input.value, &feature.kind)
        .map_err(|message| Problem::field(at("value"), "invalid", message))?;
    if input.reach.is_some() && !matches!(tier, Tier::Default | Tier::Everyone) {
        return Err(Problem::field(
            at("reach"),
            "invalid",
            "Only a feature's default rows take `reach`",
        ));
    }

    let level = match (input.level, input.resource_type.as_deref()) {
        (Some(LevelKind::ResourceType), Some(raw)) => {
            let raw = raw.trim();
            let resource_type = types
                .iter()
                .find(|t| {
                    t.code == raw || t.id.to_string() == raw || t.id.as_uuid().to_string() == raw
                })
                .ok_or_else(|| {
                    Problem::field(
                        at("resource_type"),
                        "not_found",
                        format!("No resource type '{raw}'"),
                    )
                })?;
            if resource_type.archived_at.is_some() {
                return Err(Problem::field(
                    at("resource_type"),
                    "archived",
                    format!("The resource type '{}' is archived", resource_type.code),
                ));
            }
            DomainRowLevel::Type(resource_type.id)
        }
        (Some(LevelKind::ResourceType), None) => {
            return Err(Problem::field(
                at("resource_type"),
                "required",
                "A row at `level: resource_type` names its resource type",
            ));
        }
        (_, Some(_)) => {
            return Err(Problem::field(
                at("resource_type"),
                "invalid",
                "Only a row at `level: resource_type` names a resource type",
            ));
        }
        (None, None) => DomainRowLevel::Feature,
        (Some(LevelKind::Customer), None) => DomainRowLevel::Customer,
    }
    .normalised(feature.level_type_id);

    let order = feature.value_order();
    if order.is_unordered() && level != DomainRowLevel::Feature {
        return Err(Problem::field(
            at("level"),
            "invalid",
            "A text, json or unordered select value applies at its feature's level only: leave \
             `level` out",
        ));
    }
    if matches!(feature.kind, DomainKind::Boolean) && level != DomainRowLevel::Feature {
        return Err(Problem::field(
            at("level"),
            "invalid",
            "An on/off feature applies at its feature's level only: leave `level` out. A row \
             without a resource applies to each resource without a row of its own",
        ));
    }
    let effect = input
        .effect
        .map(Effect::from)
        .unwrap_or_else(|| tier.default_effect(&order, multi_instance));
    let allowed = tier.allowed_effects(&order);
    if !allowed.contains(&effect) {
        let names: Vec<&str> = allowed
            .iter()
            .map(|e| match e {
                Effect::Set => "set",
                Effect::Add => "add",
                Effect::RaiseTo => "raise_to",
                Effect::CapAt => "cap_at",
            })
            .collect();
        return Err(Problem::field(
            at("effect"),
            "invalid",
            format!("This owner's rows take {}", names.join(", ")),
        ));
    }
    let policy_override = match &input.policy {
        None => None,
        Some(_) if effect != Effect::Set => {
            return Err(Problem::field(
                at("policy"),
                "invalid",
                "Only a `set` row overrides its limit's policy",
            ));
        }
        Some(policy) => Some(checked_policy(policy, &feature.kind, &at("policy"))?),
    };
    if let (Some(from), Some(until)) = (input.valid_from, input.valid_until)
        && until <= from
    {
        return Err(Problem::field(
            at("valid_until"),
            "invalid",
            "valid_until is after valid_from",
        ));
    }
    bounds::description(input.reason.as_deref(), &at("reason"))?;
    Ok(EntitlementSpec {
        feature_id: feature.id,
        value,
        // Left out, the store gives the tier's default: it knows how an add-on is bought.
        effect: input.effect.map(Effect::from),
        level,
        condition: input
            .condition
            .clone()
            .filter(|c| !c.is_empty())
            .map(Condition),
        valid_from: input.valid_from.map(Into::into),
        valid_until: input.valid_until.map(Into::into),
        reason: input
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned),
        policy_override,
    })
}
