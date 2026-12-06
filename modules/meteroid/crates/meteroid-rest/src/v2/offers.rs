//! What offers read and write in v2: an offer gives a subscription a trial, grants or both beside
//! its plan. Shared by the offer catalog (`/offers`, Enterprise), a plan's start offer, a
//! subscription's `grants` and the `offer` a creation asks for.
use crate::AppState;
use crate::v2::Reader;
use crate::v2::bounds;
use crate::v2::entitlements::model::{EntitlementEffect, EntitlementValue, grant_value};
use crate::v2::ids;
use crate::v2::problem::{Problem, store_message};
use crate::v2::refs::{AddOnRef, CouponRef, FeatureRef, ReferenceIds, Refs};
use crate::v2::vocab::{
    AddOnEnd, AddOnEndInput, AddOnKept, AddOnRemoved, CreditScope, DiscountValue, FixedDiscount,
    PercentageDiscount, TermDuration, TermDurationInput,
};
use chrono::NaiveDate;
use common_domain::ids::{
    AddOnId, AppliedCouponId, CreditGrantId, EntitlementId, OfferGrantId, OfferId,
    SubscriptionAddOnId, SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_app::features::gates;
use meteroid_domain::coupons::CouponDiscount;
use meteroid_domain::entitlement_fold::{Effect, Tier};
use meteroid_domain::enums::FeatureStatusEnum;
use meteroid_domain::offers as domain;
use meteroid_domain::trials::TrialEligibility;
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::CatalogCodesInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use utoipa::ToSchema;

/// The most grants an offer gives.
pub const MAX_GRANTS: usize = 50;
/// The most an add-on grant gives: the store counts quantities as `i32`.
const MAX_QUANTITY: u32 = i32::MAX as u32;

pub const OFFERS_NOT_IN_PLAN: &str = "Offers are not included in your plan";
pub const OFFER_COUPONS_NOT_IN_PLAN: &str = "Coupons giving an offer are not included in your plan";
pub const RUNNING_OFFERS_NOT_IN_PLAN: &str =
    "Applying offers to running subscriptions is not included in your plan";
pub const PAID_TRIAL_SWITCH_NOT_IN_PLAN: &str =
    "Switching a trial to a paid plan is not included in your plan";

/// Whether the tenant's plan includes offers beyond a plan's own start offer.
pub async fn offers_included(state: &AppState, auth: &AuthorizedAsTenant) -> bool {
    state
        .feature_resolver
        .resolve_tenant(auth.organization_id, auth.tenant_id)
        .await
        .is_enabled(gates::OFFERS)
}

// ── Naming an offer ─────────────────────────────────────────────────

/// An offer named by another resource.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct OfferRef {
    /// The offer's id.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferId,
    /// The offer's code; its id when the code cannot be read.
    pub code: String,
    /// The offer's name.
    pub name: String,
}

pub fn offer_ref(offer_id: OfferId, code: impl Into<String>, name: impl Into<String>) -> OfferRef {
    OfferRef {
        id: offer_id,
        code: code.into(),
        name: name.into(),
    }
}

/// An offer no longer read: its code and name read as its id.
pub fn unread_offer_ref(offer_id: OfferId) -> OfferRef {
    offer_ref(offer_id, offer_id.to_string(), offer_id.to_string())
}

/// The offers of `ids` as references, in one read; one no longer found reads by its id.
pub async fn offer_refs(
    reader: &impl Reader,
    tenant_id: TenantId,
    ids: &[OfferId],
) -> Result<HashMap<OfferId, OfferRef>, Problem> {
    let keys = reader.services().offer_keys(tenant_id, ids).await?;
    // An offer named twice (an offer giving several grants) reads the same both times.
    Ok(ids
        .iter()
        .map(|&id| {
            let offer = match keys.get(&id) {
                Some(keys) => offer_ref(id, keys.code.clone(), keys.name.clone()),
                None => unread_offer_ref(id),
            };
            (id, offer)
        })
        .collect())
}

// ── Who is given an offer once ──────────────────────────────────────

/// Whom an offer is given once: once per `offer`, per `plan`, per `product_family` (a customer's
/// subscriptions to any plan of the family), or `unlimited`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OfferOncePer {
    Offer,
    Plan,
    ProductFamily,
    Unlimited,
}

/// Who may be given the offer: its trial and every grant, once per what `once_per` says.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OfferEligibility {
    pub once_per: OfferOncePer,
}

impl OfferEligibility {
    pub fn of(eligibility: TrialEligibility) -> Self {
        OfferEligibility {
            once_per: match eligibility {
                TrialEligibility::Offer => OfferOncePer::Offer,
                TrialEligibility::Plan => OfferOncePer::Plan,
                TrialEligibility::ProductFamily => OfferOncePer::ProductFamily,
                TrialEligibility::None => OfferOncePer::Unlimited,
            },
        }
    }

    pub fn to_domain(self) -> TrialEligibility {
        match self.once_per {
            OfferOncePer::Offer => TrialEligibility::Offer,
            OfferOncePer::Plan => TrialEligibility::Plan,
            OfferOncePer::ProductFamily => TrialEligibility::ProductFamily,
            OfferOncePer::Unlimited => TrialEligibility::None,
        }
    }
}

// ── The offer a creation asks for ───────────────────────────────────

/// The plan's start offer, asked explicitly: refused when the customer already had it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct OfferOfThePlan {}

/// No offer: no grants, and a trial only when `trial` asks one.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct NoOffer {}

/// A catalog offer in place of the plan's (Enterprise): refused when the customer already had it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NamedOffer {
    /// The offer, by code or id.
    pub offer: String,
}

/// What a new subscription is given beside its plan: the plan's start offer, none, or a catalog
/// offer. Left out: the plan's start offer, nothing when the customer already had it. Its trial
/// is the offer's unless `trial` asks none or its own.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = SubscriptionOfferInput)]
pub enum OfferInput {
    Plan(OfferOfThePlan),
    None(NoOffer),
    Offer(NamedOffer),
}

/// The offer asked at `pointer`: the plan's by default when left out, asked explicitly when sent.
/// A catalog offer is Enterprise.
pub async fn offer_request(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    input: Option<&OfferInput>,
    pointer: &str,
) -> Result<domain::OfferRequest, Problem> {
    Ok(match input {
        None => domain::OfferRequest::Plan,
        Some(OfferInput::Plan(_)) => domain::OfferRequest::PlanAsked,
        Some(OfferInput::None(_)) => domain::OfferRequest::None,
        Some(OfferInput::Offer(named)) => {
            if !offers_included(state, auth).await {
                return Err(Problem::feature_not_available(OFFERS_NOT_IN_PLAN));
            }
            let id = ids::offer_in(
                &state.store,
                auth.tenant_id,
                &named.offer,
                &format!("{pointer}/offer"),
            )
            .await?;
            domain::OfferRequest::Offer(id)
        }
    })
}

/// An offer request as it was asked, read back; none when it was left out.
pub fn offer_input(request: domain::OfferRequest) -> Option<OfferInput> {
    match request {
        domain::OfferRequest::Plan => None,
        domain::OfferRequest::PlanAsked => Some(OfferInput::Plan(OfferOfThePlan {})),
        domain::OfferRequest::None => Some(OfferInput::None(NoOffer {})),
        domain::OfferRequest::Offer(id) => Some(OfferInput::Offer(NamedOffer {
            offer: id.to_string(),
        })),
        domain::OfferRequest::Frozen(snapshot) => Some(OfferInput::Offer(NamedOffer {
            offer: snapshot.offer_id.to_string(),
        })),
    }
}

// ── Windows ─────────────────────────────────────────────────────────

/// What a grant's window counts from: `start` the subscription's start, its trial's first day
/// when it has one; `billing_start` when billing starts, a free trial's end.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OfferGrantFrom {
    Start,
    BillingStart,
}

impl From<domain::GrantAnchor> for OfferGrantFrom {
    fn from(anchor: domain::GrantAnchor) -> Self {
        match anchor {
            domain::GrantAnchor::Start => OfferGrantFrom::Start,
            domain::GrantAnchor::BillingStart => OfferGrantFrom::BillingStart,
        }
    }
}

impl From<OfferGrantFrom> for domain::GrantAnchor {
    fn from(from: OfferGrantFrom) -> Self {
        match from {
            OfferGrantFrom::Start => domain::GrantAnchor::Start,
            OfferGrantFrom::BillingStart => domain::GrantAnchor::BillingStart,
        }
    }
}

/// When a grant applies on a subscription: from `from`, for `duration`. `invoices` is how the
/// grants of coupons made before durations in months read.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct OfferGrantWindow {
    pub from: OfferGrantFrom,
    pub duration: TermDuration,
}

/// When a grant applies, as written. A discount counts from `billing_start`, for `months` or
/// `forever`; credit from either, for `days`, `months` or `forever`; an entitlement from either,
/// for any duration; an add-on from `start`, `until_billing_starts` or for `months`.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OfferGrantWindowInput {
    pub from: OfferGrantFrom,
    pub duration: TermDurationInput,
}

fn window_out(window: domain::GrantWindow) -> OfferGrantWindow {
    OfferGrantWindow {
        from: window.anchor.into(),
        duration: TermDuration::of_grant(window.duration),
    }
}

fn window_in(
    window: &OfferGrantWindowInput,
    kind: domain::GrantKind,
    at: &str,
) -> Result<domain::GrantWindow, Problem> {
    if let Some((pointer, message)) = window
        .duration
        .out_of_bounds(&format!("{at}/window/duration"))
    {
        return Err(Problem::field(pointer, "invalid", message));
    }
    let window = domain::GrantWindow {
        anchor: window.from.into(),
        duration: window.duration.to_grant(),
    };
    window.validate(kind).map_err(|error| {
        Problem::field(format!("{at}/window"), "invalid", store_message(&error))
    })?;
    Ok(window)
}

// ── An offer's grants, read ─────────────────────────────────────────

/// A discount on each invoice in its window, on the whole invoice or only on some add-ons' lines.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferDiscountGrant {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    pub discount: DiscountValue,
    /// Only these add-ons' lines; the whole invoice when empty.
    pub add_ons: Vec<AddOnRef>,
}

/// Promotional credit, spendable for the window.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferCreditGrant {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    /// In the major unit of `currency`.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "25")]
    pub amount: Decimal,
    /// ISO 4217. A subscription in another currency is not given it when the offer is its plan's
    /// asked by default, and refused it when the offer is named or given by a code.
    pub currency: String,
    pub scope: CreditScope,
}

/// A feature's value given for the window.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferEntitlementGrant {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    pub feature: FeatureRef,
    pub value: EntitlementValue,
    /// How the value combines with the plan's: a subscription's row replaces it (`set`).
    pub effect: EntitlementEffect,
}

/// An add-on given free for the window (Enterprise).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferAddOnGrant {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    pub add_on: AddOnRef,
    pub quantity: u32,
    pub at_end: AddOnEnd,
}

/// What an offer gives, for a window: a `discount`, promotional `credit`, an `entitlement` or an
/// `add_on`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OfferGrant {
    Discount(OfferDiscountGrant),
    Credit(OfferCreditGrant),
    Entitlement(OfferEntitlementGrant),
    AddOn(OfferAddOnGrant),
}

impl OfferGrant {
    pub fn id(&self) -> OfferGrantId {
        match self {
            OfferGrant::Discount(grant) => grant.id,
            OfferGrant::Credit(grant) => grant.id,
            OfferGrant::Entitlement(grant) => grant.id,
            OfferGrant::AddOn(grant) => grant.id,
        }
    }
}

// ── An offer's grants, written ──────────────────────────────────────

/// A discount on each invoice in its window, as written.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OfferDiscountGrantInput {
    pub window: OfferGrantWindowInput,
    pub discount: DiscountValue,
    /// Only these add-ons' lines, by code or id; the whole invoice when left out.
    #[serde(default)]
    pub add_ons: Vec<String>,
}

/// Promotional credit for the window, as written.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OfferCreditGrantInput {
    pub window: OfferGrantWindowInput,
    /// Positive, in the major unit of `currency`.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "25")]
    pub amount: Decimal,
    /// ISO 4217.
    pub currency: String,
    /// `customer` when left out.
    #[serde(default)]
    pub scope: Option<CreditScope>,
}

/// A feature's value for the window, as written.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OfferEntitlementGrantInput {
    pub window: OfferGrantWindowInput,
    /// The feature, by code or id.
    pub feature: String,
    pub value: EntitlementValue,
    /// `set`, the only effect a subscription's row takes, when left out.
    #[serde(default)]
    pub effect: Option<EntitlementEffect>,
}

/// An add-on given free for the window, as written (Enterprise).
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OfferAddOnGrantInput {
    pub window: OfferGrantWindowInput,
    /// The add-on, by code or id.
    pub add_on: String,
    /// 1 when left out.
    #[serde(default = "one")]
    #[schema(minimum = 1, maximum = 2147483647, default = 1)]
    pub quantity: u32,
    /// `remove` when left out; `keep` stays at its catalog price (`price` is not taken here).
    #[serde(default)]
    pub at_end: AddOnEndInput,
}

fn one() -> u32 {
    1
}

/// A grant written: a `discount`, promotional `credit`, an `entitlement` or an `add_on`, naming
/// features and add-ons by code or id.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OfferGrantInput {
    Discount(OfferDiscountGrantInput),
    Credit(OfferCreditGrantInput),
    Entitlement(OfferEntitlementGrantInput),
    AddOn(OfferAddOnGrantInput),
}

fn currency_in(raw: &str, pointer: &str) -> Result<String, Problem> {
    let code = raw.trim().to_ascii_uppercase();
    if meteroid_domain::constants::Currencies::resolve_currency(&code).is_some() {
        Ok(code)
    } else {
        Err(Problem::field(
            pointer,
            "invalid",
            format!("`{}` is not an ISO 4217 currency", raw.trim()),
        ))
    }
}

async fn add_on_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
    pointer: &str,
) -> Result<AddOnId, Problem> {
    let raw = raw.trim();
    let found = match ids::parse_id::<AddOnId>(raw) {
        Some(id) => reader.store().get_add_on_by_id(tenant_id, id).await,
        None => match reader.store().find_add_on_id_by_code(tenant_id, raw).await {
            Ok(id) => reader.store().get_add_on_by_id(tenant_id, id).await,
            Err(error) => Err(error),
        },
    };
    let add_on = found
        .map_err(|_| Problem::field(pointer, "not_found", format!("add-on {raw} not found")))?;
    if add_on.archived_at.is_some() {
        return Err(Problem::field(
            pointer,
            "archived",
            format!("The add-on {} is archived", add_on.code),
        ));
    }
    Ok(add_on.id)
}

/// The discount of `value` and, for a fixed one, its amounts in other currencies, checked at
/// `at`.
pub fn discount_value_in(
    value: &DiscountValue,
    at: &str,
) -> Result<(CouponDiscount, BTreeMap<String, Decimal>), Problem> {
    match value {
        DiscountValue::Percentage(discount) => {
            if discount.percentage <= Decimal::ZERO || discount.percentage > Decimal::ONE_HUNDRED {
                return Err(Problem::field(
                    format!("{at}/percent"),
                    "invalid",
                    "A percentage is above 0 and at most 100",
                ));
            }
            Ok((
                CouponDiscount::Percentage(discount.percentage),
                BTreeMap::new(),
            ))
        }
        DiscountValue::Fixed(discount) => {
            let own = currency_in(&discount.currency, &format!("{at}/currency"))?;
            if discount.amount <= Decimal::ZERO {
                return Err(Problem::field(
                    format!("{at}/amount_decimal"),
                    "invalid",
                    "The amount is positive",
                ));
            }
            let mut amounts = BTreeMap::new();
            for (code, amount) in &discount.amounts {
                let pointer = format!("{at}/amounts_decimal/{code}");
                let code = currency_in(code, &pointer)?;
                if code == own {
                    return Err(Problem::field(
                        pointer,
                        "invalid",
                        format!("The discount is already in {own}: `amount_decimal`"),
                    ));
                }
                if *amount <= Decimal::ZERO {
                    return Err(Problem::field(pointer, "invalid", "The amount is positive"));
                }
                amounts.insert(code, *amount);
            }
            Ok((
                CouponDiscount::Fixed {
                    currency: own,
                    amount: discount.amount,
                },
                amounts,
            ))
        }
    }
}

/// A discount as v2 reads it, its amounts in other currencies beside a fixed one.
pub fn discount_value_out(
    discount: &CouponDiscount,
    amounts: &BTreeMap<String, Decimal>,
) -> DiscountValue {
    match discount {
        CouponDiscount::Percentage(percentage) => DiscountValue::Percentage(PercentageDiscount {
            percentage: percentage.normalize(),
        }),
        // A discount grant is never credit; a credit amount reads as the amount it takes off.
        CouponDiscount::Fixed { currency, amount }
        | CouponDiscount::Credit {
            currency, amount, ..
        } => DiscountValue::Fixed(FixedDiscount {
            currency: currency.clone(),
            amount: amount.normalize(),
            amounts: amounts
                .iter()
                .map(|(currency, amount)| (currency.clone(), amount.normalize()))
                .collect(),
        }),
    }
}

/// A discount on the whole invoice, or on `add_ons`' lines (by code or id).
pub async fn discount_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    value: &DiscountValue,
    add_ons: &[String],
    at: &str,
) -> Result<domain::GrantDiscount, Problem> {
    let (discount, fixed_amounts) = discount_value_in(value, &format!("{at}/discount"))?;
    bounds::count(
        add_ons.len(),
        bounds::MAX_ADD_ONS,
        &format!("{at}/add_ons"),
        "add-ons",
    )?;
    let mut add_on_ids = Vec::with_capacity(add_ons.len());
    for (index, raw) in add_ons.iter().enumerate() {
        let id = add_on_in(reader, tenant_id, raw, &format!("{at}/add_ons/{index}")).await?;
        if !add_on_ids.contains(&id) {
            add_on_ids.push(id);
        }
    }
    Ok(domain::GrantDiscount {
        discount,
        fixed_amounts,
        add_on_ids,
    })
}

/// Promotional credit of `amount` in `currency`, for `scope` (the customer's by default).
pub fn credit_in(
    amount: Decimal,
    currency: &str,
    scope: Option<CreditScope>,
    at: &str,
) -> Result<domain::GrantCredit, Problem> {
    if amount <= Decimal::ZERO {
        return Err(Problem::field(
            format!("{at}/amount_decimal"),
            "invalid",
            "The amount is positive",
        ));
    }
    Ok(domain::GrantCredit {
        currency: currency_in(currency, &format!("{at}/currency"))?,
        amount,
        scope: scope.unwrap_or_default().into(),
    })
}

/// `feature`'s (by code or id) `value`, with `effect` (`set` by default).
pub async fn entitlement_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    feature: &str,
    value: &EntitlementValue,
    effect: Option<EntitlementEffect>,
    at: &str,
) -> Result<domain::GrantEntitlement, Problem> {
    let raw = feature.trim();
    let pointer = format!("{at}/feature");
    let feature = ids::feature_in(reader.store(), tenant_id, raw)
        .await
        .map_err(|_| Problem::field(&pointer, "not_found", format!("No feature '{raw}'")))?;
    if feature.status == FeatureStatusEnum::Archived {
        return Err(Problem::field(
            pointer,
            "archived",
            format!("The feature '{}' is archived", feature.code),
        ));
    }
    let value = grant_value(value, &feature.kind)
        .map_err(|message| Problem::field(format!("{at}/value"), "invalid", message))?;
    let effect = effect.map(Effect::from);
    if let Some(effect) = effect
        && !Tier::Subscription
            .allowed_effects(&feature.value_order())
            .contains(&effect)
    {
        return Err(Problem::field(
            format!("{at}/effect"),
            "invalid",
            "A subscription's row replaces the plan's value: its effect is `set`",
        ));
    }
    Ok(domain::GrantEntitlement {
        feature_id: feature.id,
        value,
        effect,
    })
}

async fn add_on_grant_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    input: &OfferAddOnGrantInput,
    at: &str,
) -> Result<domain::GrantAddOn, Problem> {
    if !(1..=MAX_QUANTITY).contains(&input.quantity) {
        return Err(Problem::field(
            format!("{at}/quantity"),
            "invalid",
            format!("An add-on is given 1 to {MAX_QUANTITY} times"),
        ));
    }
    if input.at_end.price().is_some() {
        return Err(Problem::not_expressible(
            format!("{at}/at_end/price"),
            "An add-on an offer gives stays at its catalog price",
        ));
    }
    Ok(domain::GrantAddOn {
        add_on_id: add_on_in(reader, tenant_id, &input.add_on, &format!("{at}/add_on")).await?,
        quantity: input.quantity,
        at_end: match input.at_end {
            AddOnEndInput::Remove(_) => domain::AddOnEnd::Revert,
            AddOnEndInput::Keep(_) => domain::AddOnEnd::Convert,
        },
    })
}

async fn grant_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    input: &OfferGrantInput,
    at: &str,
) -> Result<domain::OfferGrantNew, Problem> {
    let (definition, window) = match input {
        OfferGrantInput::Discount(grant) => (
            domain::GrantDefinition::Discount(
                discount_in(reader, tenant_id, &grant.discount, &grant.add_ons, at).await?,
            ),
            &grant.window,
        ),
        OfferGrantInput::Credit(grant) => (
            domain::GrantDefinition::Credit(credit_in(
                grant.amount,
                &grant.currency,
                grant.scope,
                at,
            )?),
            &grant.window,
        ),
        OfferGrantInput::Entitlement(grant) => (
            domain::GrantDefinition::Entitlement(
                entitlement_in(
                    reader,
                    tenant_id,
                    &grant.feature,
                    &grant.value,
                    grant.effect,
                    at,
                )
                .await?,
            ),
            &grant.window,
        ),
        OfferGrantInput::AddOn(grant) => (
            domain::GrantDefinition::AddOn(add_on_grant_in(reader, tenant_id, grant, at).await?),
            &grant.window,
        ),
    };
    let window = window_in(window, definition.kind(), at)?;
    Ok(domain::OfferGrantNew { window, definition })
}

/// The grants written at `pointer`, each checked at its index.
pub async fn grants_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    inputs: &[OfferGrantInput],
    pointer: &str,
) -> Result<Vec<domain::OfferGrantNew>, Problem> {
    bounds::count(inputs.len(), MAX_GRANTS, pointer, "grants")?;
    let mut grants = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        grants.push(grant_in(reader, tenant_id, input, &format!("{pointer}/{index}")).await?);
    }
    Ok(grants)
}

// ── A subscription's grants ─────────────────────────────────────────

/// Where a subscription's grant stands: `scheduled` its window, or the subscription, has not
/// started; `active`; `ended` its window is over, it was ended early, or it ended with the
/// subscription; `withdrawn` the subscription never started.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionGrantStatus {
    Scheduled,
    Active,
    Ended,
    Withdrawn,
}

impl From<domain::GrantStatus> for SubscriptionGrantStatus {
    fn from(status: domain::GrantStatus) -> Self {
        match status {
            domain::GrantStatus::Scheduled => SubscriptionGrantStatus::Scheduled,
            domain::GrantStatus::Active => SubscriptionGrantStatus::Active,
            domain::GrantStatus::Ended => SubscriptionGrantStatus::Ended,
            domain::GrantStatus::Withdrawn => SubscriptionGrantStatus::Withdrawn,
        }
    }
}

/// How an offer came to the subscription: `plan` its plan's start offer; `catalog` a catalog
/// offer named for it; `coupon` a coupon's code; `retention` the cancel flow; `quote` the quote
/// it was converted from.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schema(as = OfferGrantSourceType)]
pub enum GrantSourceType {
    Plan,
    Catalog,
    Coupon,
    Retention,
    Quote,
    /// A promotion of one of the subscription's phases, given by an offer of its own.
    Phase,
}

impl From<domain::OfferSource> for GrantSourceType {
    fn from(source: domain::OfferSource) -> Self {
        match source {
            domain::OfferSource::Plan => GrantSourceType::Plan,
            domain::OfferSource::Operator | domain::OfferSource::Api => GrantSourceType::Catalog,
            domain::OfferSource::Coupon => GrantSourceType::Coupon,
            domain::OfferSource::Retention => GrantSourceType::Retention,
            domain::OfferSource::Quote => GrantSourceType::Quote,
        }
    }
}

impl GrantSourceType {
    /// The source an event names, as the store writes it.
    pub fn named(raw: &str) -> Option<Self> {
        if raw == PHASE_SOURCE {
            return Some(GrantSourceType::Phase);
        }
        [
            domain::OfferSource::Plan,
            domain::OfferSource::Operator,
            domain::OfferSource::Coupon,
            domain::OfferSource::Retention,
            domain::OfferSource::Quote,
            domain::OfferSource::Api,
        ]
        .into_iter()
        .find(|source| source.as_str() == raw)
        .map(Into::into)
    }
}

/// The source an `offer.applied` event names for a phase's promotions.
pub const PHASE_SOURCE: &str = meteroid_domain::usage_alert_events::PHASE_OFFER_SOURCE;

/// Where a subscription's grant came from: the offer applied, and the coupon whose code gave it.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[schema(as = OfferGrantSource)]
pub struct GrantSource {
    #[serde(rename = "type")]
    pub kind: GrantSourceType,
    pub offer: OfferRef,
    /// The coupon redeemed; null when no code gave it.
    #[schema(required)]
    pub coupon: Option<CouponRef>,
}

/// A grant's dates on the subscription.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct GrantDates {
    /// Its first day.
    pub start_date: NaiveDate,
    /// Exclusive; null when it lasts as long as the subscription or counts invoices.
    #[schema(required)]
    pub end_date: Option<NaiveDate>,
}

/// A discount grant on the subscription, billed through its coupon redemption.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionDiscountGrant {
    /// The offer's grant.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    pub discount: DiscountValue,
    /// Only these add-ons' lines; the whole invoice when empty.
    pub add_ons: Vec<AddOnRef>,
    pub status: SubscriptionGrantStatus,
    pub dates: GrantDates,
    pub source: GrantSource,
    pub applied_at: ApiDateTime,
    /// The coupon redemption it bills through.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub applied_coupon: AppliedCouponId,
}

/// A credit grant on the subscription.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionCreditGrant {
    /// The offer's grant.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    /// In the major unit of `currency`.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "25")]
    pub amount: Decimal,
    /// ISO 4217.
    pub currency: String,
    pub scope: CreditScope,
    pub status: SubscriptionGrantStatus,
    pub dates: GrantDates,
    pub source: GrantSource,
    pub applied_at: ApiDateTime,
    /// The credit grant funded; null until the subscription starts.
    #[serde(serialize_with = "common_domain::ids::string_serde_opt::serialize")]
    #[schema(required)]
    pub credit_grant: Option<CreditGrantId>,
}

/// An entitlement grant on the subscription.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionEntitlementGrant {
    /// The offer's grant.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    pub feature: FeatureRef,
    pub value: EntitlementValue,
    /// How the value combines with the plan's: a subscription's row replaces it (`set`).
    pub effect: EntitlementEffect,
    pub status: SubscriptionGrantStatus,
    pub dates: GrantDates,
    pub source: GrantSource,
    pub applied_at: ApiDateTime,
    /// The entitlement row; null until the subscription starts.
    #[serde(serialize_with = "common_domain::ids::string_serde_opt::serialize")]
    #[schema(required)]
    pub entitlement: Option<EntitlementId>,
}

/// An add-on grant on the subscription (Enterprise).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionAddOnGrant {
    /// The offer's grant.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: OfferGrantId,
    pub window: OfferGrantWindow,
    pub add_on: AddOnRef,
    pub quantity: u32,
    pub at_end: AddOnEnd,
    pub status: SubscriptionGrantStatus,
    pub dates: GrantDates,
    pub source: GrantSource,
    pub applied_at: ApiDateTime,
    /// The add-on given; null once withdrawn before it started.
    #[serde(serialize_with = "common_domain::ids::string_serde_opt::serialize")]
    #[schema(required)]
    pub subscription_add_on: Option<SubscriptionAddOnId>,
}

/// A grant of an offer applied to the subscription: what it gives (as its offer's grant), its
/// dates there, where it came from and the row it wrote.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubscriptionGrant {
    Discount(SubscriptionDiscountGrant),
    Credit(SubscriptionCreditGrant),
    Entitlement(SubscriptionEntitlementGrant),
    AddOn(SubscriptionAddOnGrant),
}

impl SubscriptionGrant {
    pub fn id(&self) -> OfferGrantId {
        match self {
            SubscriptionGrant::Discount(grant) => grant.id,
            SubscriptionGrant::Credit(grant) => grant.id,
            SubscriptionGrant::Entitlement(grant) => grant.id,
            SubscriptionGrant::AddOn(grant) => grant.id,
        }
    }

    pub fn source(&self) -> &GrantSource {
        match self {
            SubscriptionGrant::Discount(grant) => &grant.source,
            SubscriptionGrant::Credit(grant) => &grant.source,
            SubscriptionGrant::Entitlement(grant) => &grant.source,
            SubscriptionGrant::AddOn(grant) => &grant.source,
        }
    }
}

// ── Rendering ───────────────────────────────────────────────────────

/// The keys of what grants name (features, add-ons, coupons) and their offers, read once.
#[derive(Default)]
pub struct GrantNames {
    refs: Refs,
    offers: HashMap<OfferId, OfferRef>,
}

fn grant_ids(grant: &domain::OfferGrant, ids: &mut ReferenceIds) {
    definition_ids(&grant.definition, ids)
}

fn definition_ids(definition: &domain::GrantDefinition, ids: &mut ReferenceIds) {
    match definition {
        domain::GrantDefinition::Discount(discount) => ids.add_ons.extend(&discount.add_on_ids),
        domain::GrantDefinition::Entitlement(entitlement) => {
            ids.features.push(entitlement.feature_id)
        }
        domain::GrantDefinition::AddOn(add_on) => ids.add_ons.push(add_on.add_on_id),
        domain::GrantDefinition::Credit(_) => {}
    }
}

fn is_empty(ids: &ReferenceIds) -> bool {
    ids.add_ons.is_empty() && ids.features.is_empty() && ids.coupons.is_empty()
}

/// What a subscription's entitlement grant takes when it names no effect: a subscription's row
/// replaces the plan's value.
pub fn effect_out(effect: Option<Effect>) -> EntitlementEffect {
    effect.map_or(EntitlementEffect::Set, Into::into)
}

fn add_on_end_out(end: domain::AddOnEnd) -> AddOnEnd {
    match end {
        domain::AddOnEnd::Revert => AddOnEnd::Remove(AddOnRemoved {}),
        domain::AddOnEnd::Convert => AddOnEnd::Keep(AddOnKept { price: None }),
    }
}

impl GrantNames {
    /// The names an offer's grants need.
    pub async fn load<'a>(
        reader: &impl Reader,
        tenant_id: TenantId,
        grants: impl IntoIterator<Item = &'a domain::OfferGrant>,
    ) -> Result<Self, Problem> {
        let mut ids = ReferenceIds::default();
        for grant in grants {
            grant_ids(grant, &mut ids);
        }
        if is_empty(&ids) {
            return Ok(GrantNames::default());
        }
        Ok(GrantNames {
            refs: Refs::load(reader.store(), tenant_id, &ids).await?,
            offers: HashMap::new(),
        })
    }

    /// The names grant definitions need, without their offers.
    pub async fn load_definitions<'a>(
        reader: &impl Reader,
        tenant_id: TenantId,
        definitions: impl IntoIterator<Item = &'a domain::GrantDefinition>,
    ) -> Result<Self, Problem> {
        let mut ids = ReferenceIds::default();
        for definition in definitions {
            definition_ids(definition, &mut ids);
        }
        if is_empty(&ids) {
            return Ok(GrantNames::default());
        }
        Ok(GrantNames {
            refs: Refs::load(reader.store(), tenant_id, &ids).await?,
            offers: HashMap::new(),
        })
    }

    pub fn feature(&self, id: common_domain::ids::FeatureId) -> FeatureRef {
        self.refs.feature(id)
    }

    /// The names a subscription's grants need, their offers' and coupons' too.
    pub async fn load_given<'a>(
        reader: &impl Reader,
        tenant_id: TenantId,
        given: impl IntoIterator<Item = &'a domain::SubscriptionGrant>,
    ) -> Result<Self, Problem> {
        let mut ids = ReferenceIds::default();
        let mut offers = Vec::new();
        for grant in given {
            grant_ids(&grant.grant, &mut ids);
            ids.coupons.extend(grant.application.coupon_id);
            offers.push(grant.application.offer_id);
        }
        let refs = if is_empty(&ids) {
            Refs::default()
        } else {
            Refs::load(reader.store(), tenant_id, &ids).await?
        };
        Ok(GrantNames {
            refs,
            offers: offer_refs(reader, tenant_id, &offers).await?,
        })
    }

    pub fn grant(&self, grant: &domain::OfferGrant) -> OfferGrant {
        let id = grant.id;
        let window = window_out(grant.window);
        match &grant.definition {
            domain::GrantDefinition::Discount(discount) => {
                OfferGrant::Discount(OfferDiscountGrant {
                    id,
                    window,
                    discount: discount_value_out(&discount.discount, &discount.fixed_amounts),
                    add_ons: self.add_ons(&discount.add_on_ids),
                })
            }
            domain::GrantDefinition::Credit(credit) => OfferGrant::Credit(OfferCreditGrant {
                id,
                window,
                amount: credit.amount.normalize(),
                currency: credit.currency.clone(),
                scope: credit.scope.into(),
            }),
            domain::GrantDefinition::Entitlement(entitlement) => {
                OfferGrant::Entitlement(OfferEntitlementGrant {
                    id,
                    window,
                    feature: self.refs.feature(entitlement.feature_id),
                    value: EntitlementValue::from(&entitlement.value),
                    effect: effect_out(entitlement.effect),
                })
            }
            domain::GrantDefinition::AddOn(add_on) => OfferGrant::AddOn(OfferAddOnGrant {
                id,
                window,
                add_on: self.refs.add_on(add_on.add_on_id),
                quantity: add_on.quantity,
                at_end: add_on_end_out(add_on.at_end),
            }),
        }
    }

    pub fn add_ons(&self, ids: &[AddOnId]) -> Vec<AddOnRef> {
        ids.iter().map(|id| self.refs.add_on(*id)).collect()
    }

    fn source(&self, application: &domain::OfferApplication) -> GrantSource {
        GrantSource {
            kind: if application.phase_id.is_some() {
                GrantSourceType::Phase
            } else {
                application.source.into()
            },
            offer: self
                .offers
                .get(&application.offer_id)
                .cloned()
                .unwrap_or_else(|| unread_offer_ref(application.offer_id)),
            coupon: application.coupon_id.map(|id| self.refs.coupon(id)),
        }
    }

    /// A subscription's grant as v2 reads it; none for a discount grant without its coupon
    /// redemption, which every application writes with it (I40).
    pub fn subscription_grant(
        &self,
        given: &domain::SubscriptionGrant,
    ) -> Option<SubscriptionGrant> {
        let mut applied_coupon = None;
        let mut credit_grant = None;
        let mut entitlement = None;
        let mut subscription_add_on = None;
        for target in &given.targets {
            match *target {
                domain::GrantTarget::AppliedCoupon(id) => {
                    applied_coupon.get_or_insert(id);
                }
                domain::GrantTarget::CreditGrant(id) => {
                    credit_grant.get_or_insert(id);
                }
                domain::GrantTarget::Entitlement(id) => {
                    entitlement.get_or_insert(id);
                }
                domain::GrantTarget::AddOn {
                    add_on: Some(id), ..
                } => {
                    subscription_add_on.get_or_insert(id);
                }
                domain::GrantTarget::AddOn { add_on: None, .. } => {}
            }
        }
        let id = given.grant.id;
        let window = window_out(given.grant.window);
        let status = given.status.into();
        let dates = GrantDates {
            start_date: given.from,
            end_date: given.until,
        };
        let source = self.source(&given.application);
        let applied_at = given.application.applied_at.into();
        Some(match &given.grant.definition {
            domain::GrantDefinition::Discount(discount) => {
                let Some(applied_coupon) = applied_coupon else {
                    log::error!(
                        "Grant {id} of application {} has no coupon redemption",
                        given.application.id
                    );
                    return None;
                };
                SubscriptionGrant::Discount(SubscriptionDiscountGrant {
                    id,
                    window,
                    discount: discount_value_out(&discount.discount, &discount.fixed_amounts),
                    add_ons: self.add_ons(&discount.add_on_ids),
                    status,
                    dates,
                    source,
                    applied_at,
                    applied_coupon,
                })
            }
            domain::GrantDefinition::Credit(credit) => {
                SubscriptionGrant::Credit(SubscriptionCreditGrant {
                    id,
                    window,
                    amount: credit.amount.normalize(),
                    currency: credit.currency.clone(),
                    scope: credit.scope.into(),
                    status,
                    dates,
                    source,
                    applied_at,
                    credit_grant,
                })
            }
            domain::GrantDefinition::Entitlement(granted) => {
                SubscriptionGrant::Entitlement(SubscriptionEntitlementGrant {
                    id,
                    window,
                    feature: self.refs.feature(granted.feature_id),
                    value: EntitlementValue::from(&granted.value),
                    effect: effect_out(granted.effect),
                    status,
                    dates,
                    source,
                    applied_at,
                    entitlement,
                })
            }
            domain::GrantDefinition::AddOn(add_on) => {
                SubscriptionGrant::AddOn(SubscriptionAddOnGrant {
                    id,
                    window,
                    add_on: self.refs.add_on(add_on.add_on_id),
                    quantity: add_on.quantity,
                    at_end: add_on_end_out(add_on.at_end),
                    status,
                    dates,
                    source,
                    applied_at,
                    subscription_add_on,
                })
            }
        })
    }
}

/// `given` as v2 reads them, in their order, the names they need read once.
pub async fn subscription_grants_out(
    reader: &impl Reader,
    tenant_id: TenantId,
    given: &[domain::SubscriptionGrant],
) -> Result<Vec<SubscriptionGrant>, Problem> {
    if given.is_empty() {
        return Ok(Vec::new());
    }
    let names = GrantNames::load_given(reader, tenant_id, given).await?;
    Ok(given
        .iter()
        .filter_map(|grant| names.subscription_grant(grant))
        .collect())
}

/// The grants of each of `subscriptions`, read in one round.
pub async fn subscriptions_grants(
    reader: &impl Reader,
    tenant_id: TenantId,
    subscriptions: &[SubscriptionId],
) -> Result<HashMap<SubscriptionId, Vec<SubscriptionGrant>>, Problem> {
    if subscriptions.is_empty() {
        return Ok(HashMap::new());
    }
    let given = reader
        .services()
        .subscriptions_grants(tenant_id, subscriptions)
        .await?;
    if given.is_empty() {
        return Ok(HashMap::new());
    }
    let names = GrantNames::load_given(reader, tenant_id, given.values().flatten()).await?;
    Ok(given
        .into_iter()
        .map(|(id, grants)| {
            (
                id,
                grants
                    .iter()
                    .filter_map(|grant| names.subscription_grant(grant))
                    .collect(),
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;
    use serde_json::json;

    fn window(written: serde_json::Value) -> OfferGrantWindowInput {
        serde_json::from_value(written).unwrap()
    }

    #[test]
    fn a_window_reads_as_written() {
        for (written, kind) in [
            (
                json!({"from": "billing_start", "duration": {"type": "months", "months": 3}}),
                domain::GrantKind::Discount,
            ),
            (
                json!({"from": "start", "duration": {"type": "days", "days": 30}}),
                domain::GrantKind::Credit,
            ),
            (
                json!({"from": "start", "duration": {"type": "until_billing_starts"}}),
                domain::GrantKind::AddOn,
            ),
            (
                json!({"from": "billing_start", "duration": {"type": "forever"}}),
                domain::GrantKind::Entitlement,
            ),
        ] {
            let parsed = window_in(&window(written.clone()), kind, "/grants/0").unwrap();
            assert_eq!(serde_json::to_value(window_out(parsed)).unwrap(), written);
        }
    }

    #[test]
    fn a_window_a_kind_does_not_take_is_refused_at_its_pointer() {
        let refused = window_in(
            &window(json!({"from": "start", "duration": {"type": "months", "months": 3}})),
            domain::GrantKind::Discount,
            "/grants/1",
        )
        .unwrap_err();
        assert_eq!(refused.errors[0].path, "/grants/1/window");
        let long = window_in(
            &window(json!({"from": "start", "duration": {"type": "days", "days": 4000}})),
            domain::GrantKind::Credit,
            "/grants/0",
        )
        .unwrap_err();
        assert_eq!(long.errors[0].path, "/grants/0/window/duration/days");
    }

    #[test]
    fn a_grant_is_a_tagged_union_without_id_or_kind() {
        let grant: OfferGrantInput = serde_json::from_value(json!({
            "type": "discount",
            "window": {"from": "billing_start", "duration": {"type": "months", "months": 3}},
            "discount": {"type": "percentage", "percent": "20"}
        }))
        .unwrap();
        assert!(matches!(grant, OfferGrantInput::Discount(_)));
        let add_on: OfferGrantInput = serde_json::from_value(json!({
            "type": "add_on",
            "window": {"from": "start", "duration": {"type": "months", "months": 1}},
            "add_on": "assistant"
        }))
        .unwrap();
        match add_on {
            OfferGrantInput::AddOn(add_on) => {
                assert_eq!(add_on.quantity, 1);
                assert_eq!(add_on.at_end, AddOnEndInput::Remove(AddOnRemoved {}));
            }
            other => panic!("{other:?}"),
        }
        for refused in [
            json!({"type": "credit", "id": "ofg_1", "amount_decimal": "10", "currency": "EUR",
                   "window": {"from": "start", "duration": {"type": "forever"}}}),
            json!({"kind": "credit", "amount_decimal": "10", "currency": "EUR",
                   "window": {"from": "start", "duration": {"type": "forever"}}}),
            json!({"type": "credit", "amount_decimal": "10", "currency": "EUR",
                   "window": {"from": "start", "duration": {"type": "invoices", "invoices": 2}}}),
        ] {
            assert!(
                serde_json::from_value::<OfferGrantInput>(refused.clone()).is_err(),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_grant_reads_as_its_type() {
        let grant = domain::OfferGrant {
            id: OfferGrantId::new(),
            offer_id: OfferId::new(),
            seq: 0,
            window: domain::GrantWindow {
                anchor: domain::GrantAnchor::BillingStart,
                duration: domain::GrantDuration::Months(3),
            },
            definition: domain::GrantDefinition::Discount(domain::GrantDiscount {
                discount: CouponDiscount::Percentage(Decimal::from(20)),
                fixed_amounts: BTreeMap::new(),
                add_on_ids: Vec::new(),
            }),
            coupon_id: None,
            removed_at: None,
        };
        let read = serde_json::to_value(GrantNames::default().grant(&grant)).unwrap();
        assert_eq!(
            read,
            json!({
                "type": "discount",
                "id": grant.id.to_string(),
                "window": {"from": "billing_start", "duration": {"type": "months", "months": 3}},
                "discount": {"type": "percentage", "percent": "20"},
                "add_ons": []
            })
        );
    }

    #[test]
    fn a_source_reads_as_the_public_vocabulary() {
        assert_eq!(
            GrantSourceType::named(domain::OfferSource::Quote.as_str()),
            Some(GrantSourceType::Quote)
        );
        for internal in [domain::OfferSource::Api, domain::OfferSource::Operator] {
            assert_eq!(
                GrantSourceType::named(internal.as_str()),
                Some(GrantSourceType::Catalog)
            );
        }
        assert_eq!(GrantSourceType::named("NOPE"), None);
    }

    #[test]
    fn eligibility_reads_unlimited_for_no_limit() {
        let unlimited = OfferEligibility::of(TrialEligibility::None);
        assert_eq!(
            serde_json::to_value(unlimited).unwrap(),
            json!({"once_per": "unlimited"})
        );
        assert_eq!(unlimited.to_domain(), TrialEligibility::None);
        for eligibility in [
            TrialEligibility::Offer,
            TrialEligibility::Plan,
            TrialEligibility::ProductFamily,
        ] {
            assert_eq!(OfferEligibility::of(eligibility).to_domain(), eligibility);
        }
        assert!(serde_json::from_value::<OfferEligibility>(json!({"once_per": "none"})).is_err());
    }

    #[test]
    fn a_creation_offer_reads_back_as_asked() {
        let id = OfferId::new();
        let named = serde_json::to_value(offer_input(domain::OfferRequest::Offer(id))).unwrap();
        assert_eq!(named, json!({"type": "offer", "offer": id.to_string()}));
        assert_eq!(offer_input(domain::OfferRequest::Plan), None);
        assert_eq!(
            offer_input(domain::OfferRequest::PlanAsked),
            Some(OfferInput::Plan(OfferOfThePlan {}))
        );
        let none: OfferInput = serde_json::from_value(json!({"type": "none"})).unwrap();
        assert_eq!(none, OfferInput::None(NoOffer {}));
        assert!(
            serde_json::from_value::<OfferInput>(json!({"type": "plan", "offer": "x"})).is_err()
        );
    }

    #[test]
    fn gate_texts_name_the_feature() {
        for text in [
            OFFERS_NOT_IN_PLAN,
            OFFER_COUPONS_NOT_IN_PLAN,
            RUNNING_OFFERS_NOT_IN_PLAN,
            PAID_TRIAL_SWITCH_NOT_IN_PLAN,
        ] {
            assert!(text.ends_with("not included in your plan"), "{text}");
            assert!(!text.contains(gates::MULTIPLE_PHASES.as_str()), "{text}");
        }
    }
}
