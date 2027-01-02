//! `/api/v2/coupons`: codes customers redeem, each giving its own discount or promotional credit,
//! or a catalog offer. A coupon is addressed by its id or its code: the live coupon of that code,
//! else the newest archived one (a code is free again once its coupon is archived).
use crate::AppState;
use crate::v2::Reader;
use crate::v2::extract::{Body, Path, Query};
use crate::v2::idempotency::committed_write;
use crate::v2::ids;
use crate::v2::offers::{
    OfferRef, discount_value_in, discount_value_out, offer_ref, offer_refs, unread_offer_ref,
};
use crate::v2::pagination::{ListQuery, Order, keyset};
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::refs::CouponRef;
use crate::v2::subscriptions::resolve::{not_found_at, option_named, published_version, sale};
use crate::v2::vocab::{
    CreditScope, DiscountValue, FixedDiscount, ForeverDuration, InvoicesDuration, MonthsDuration,
    PercentageDiscount, TermDuration, TermDurationInput,
};
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use common_domain::ids::{
    AddOnId, BaseId, CouponId, OfferId, PlanId, ProductId, SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use error_stack::Report;
use http::StatusCode;
use meteroid_domain::coupons::{
    Coupon as DomainCoupon, CouponCharges, CouponDiscount, CouponDuration, CouponFilter, CouponNew,
    CouponOptions, CouponPatch, CouponShape, CouponStatusPatch, CouponTerms,
    MAX_COUPON_DURATION_MONTHS,
};
use meteroid_domain::eligibility::{
    Eligibility as DomainEligibility, PropertyMatch as DomainPropertyMatch,
};
use meteroid_domain::errors::{NotApplicable, NotRedeemable, OfferRefusal, StoreError};
use meteroid_domain::offers::GrantDefinition;
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::CatalogCodesInterface;
use meteroid_store::repositories::add_ons::AddOnInterfaceAuto;
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::products::ProductInterface;
use meteroid_store::services::{CodeAsk, CodeContext, CodeRefusal, CodeUse};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

// ── Model ───────────────────────────────────────────────────────────

/// Credit added to the customer's balance when the subscription it is redeemed on starts; never
/// an invoice discount. Redeemed once per customer, its code matched whatever the case.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CreditDiscount {
    /// The currency of the subscriptions that may redeem it.
    pub currency: String,
    /// Positive, in the major unit of `currency`.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "25")]
    pub amount: Decimal,
    /// The same credit in other currencies.
    #[serde(
        rename = "amounts_decimal",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    #[schema(schema_with = crate::v2::vocab::other_amounts)]
    pub amounts: BTreeMap<String, Decimal>,
    /// Days the credit stays spendable, 1 to 3660; none: it never expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 3660)]
    pub expires_in_days: Option<u32>,
    /// `customer` when left out.
    #[serde(default)]
    pub scope: CreditScope,
}

/// What a coupon takes off: a `percentage` or a `fixed` amount off each invoice it discounts (the
/// subscription's period invoices, never a change's adjustment invoice: an add-on, seats or a
/// plan change bought mid-period), or promotional `credit` added to the customer's balance.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = CouponDiscount)]
pub enum Discount {
    Percentage(PercentageDiscount),
    Fixed(FixedDiscount),
    Credit(CreditDiscount),
}

/// What a coupon may be redeemed with, and the charges it discounts. Neither plans nor add-ons:
/// anything. Scoped to add-ons only, it discounts their lines alone. A coupon giving an offer is
/// scoped to plans only.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[schema(as = CouponAppliesTo)]
#[serde(deny_unknown_fields)]
pub struct AppliesTo {
    /// By code (id or code on input).
    #[serde(default)]
    pub plans: Vec<String>,
    /// By code (id or code on input).
    #[serde(default)]
    pub add_ons: Vec<String>,
    /// The kinds of charge alone its discount takes off ("fixed fees only"); neither these nor
    /// `products`: every charge. Not with `products`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charge_kinds: Vec<CouponChargeKind>,
    /// The products whose charges alone its discount takes off, by code (id or code on input).
    /// Not with `charge_kinds`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub products: Vec<String>,
}

/// What a charge bills for, as the plan editor names it: a fixed fee (every period or once),
/// seats, usage (its levels and included amounts too), or a credit pack.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CouponChargeKind {
    Fixed,
    Seats,
    Usage,
    Credit,
}

impl From<CouponChargeKind> for meteroid_domain::ChargeKind {
    fn from(kind: CouponChargeKind) -> Self {
        match kind {
            CouponChargeKind::Fixed => Self::Fixed,
            CouponChargeKind::Seats => Self::Seats,
            CouponChargeKind::Usage => Self::Usage,
            CouponChargeKind::Credit => Self::Credit,
        }
    }
}

impl From<meteroid_domain::ChargeKind> for CouponChargeKind {
    fn from(kind: meteroid_domain::ChargeKind) -> Self {
        match kind {
            meteroid_domain::ChargeKind::Fixed => Self::Fixed,
            meteroid_domain::ChargeKind::Seats => Self::Seats,
            meteroid_domain::ChargeKind::Usage => Self::Usage,
            meteroid_domain::ChargeKind::Credit => Self::Credit,
        }
    }
}

/// A merge patch of the scope: a list sent replaces it.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[schema(as = CouponAppliesToPatch)]
#[serde(deny_unknown_fields)]
pub struct AppliesToPatch {
    /// The plans, by id or code; replaces the list.
    #[serde(default)]
    pub plans: Option<Vec<String>>,
    /// The add-ons, by id or code; replaces the list.
    #[serde(default)]
    pub add_ons: Option<Vec<String>>,
    /// Sent alone or with `products`, the charges it discounts are what was sent; past
    /// redemptions keep theirs.
    #[serde(default)]
    pub charge_kinds: Option<Vec<CouponChargeKind>>,
    /// The products, by id or code; see `charge_kinds`.
    #[serde(default)]
    pub products: Option<Vec<String>>,
}

/// The customer's custom property `key` holds one of `values`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[schema(as = CouponPropertyMatch)]
#[serde(deny_unknown_fields)]
pub struct PropertyMatch {
    /// The key of a customer custom property.
    pub key: String,
    /// The values it may hold, one at least.
    pub values: Vec<String>,
}

/// Who may redeem it: every condition set must hold.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[schema(as = CouponEligibility)]
#[serde(deny_unknown_fields)]
pub struct Eligibility {
    /// ISO 3166-1 alpha-2 of the customer's billing address; empty: any country.
    #[serde(default)]
    pub countries: Vec<String>,
    /// Custom property values the customer holds, each condition holding; empty: any.
    #[serde(default)]
    pub properties: Vec<PropertyMatch>,
}

/// A code customers redeem: it gives its own discount or promotional credit, or a catalog offer,
/// fixed when it is created.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct Coupon {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: CouponId,
    /// What customers redeem: exactly, else ignoring the case of ASCII letters when one live
    /// coupon matches so. A promotional credit code is stored upper-case.
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What it takes off; null for a coupon giving an offer.
    #[schema(required)]
    pub discount: Option<Discount>,
    /// How long it discounts a subscription it is redeemed on; null for promotional credit and a
    /// coupon giving an offer (its grants have their windows).
    #[schema(required)]
    pub duration: Option<TermDuration>,
    /// The catalog offer it gives; null for a coupon with a discount of its own.
    #[schema(required)]
    pub offer: Option<OfferRef>,
    /// The plans and add-ons it may be redeemed with.
    pub applies_to: AppliesTo,
    /// Absent: anyone with the code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eligibility: Option<Eligibility>,
    /// Not redeemable before; none: from its creation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<ApiDateTime>,
    /// Not redeemable from then on; its redemptions keep what they were given. Absent: it never
    /// expires.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<ApiDateTime>,
    /// How many subscriptions may redeem it; none: no limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redemption_limit: Option<i32>,
    /// One customer may redeem it more than once.
    pub reusable: bool,
    /// How many times it was redeemed.
    pub redemption_count: i32,
    /// Absent: never redeemed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_redemption_at: Option<ApiDateTime>,
    /// Not redeemable until enabled again; its redemptions keep what they were given.
    pub disabled: bool,
    /// Archived: no longer redeemable, its code free for a new coupon.
    pub archived: bool,
    pub created_at: ApiDateTime,
    pub updated_at: ApiDateTime,
}

crate::v2_list!(CouponList, Coupon);

/// A coupon's state as a list filters it: `active`, redeemable (not disabled, expired, used up
/// or archived); `inactive`, disabled, expired or used up but not archived; `archived`.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CouponStatus {
    /// Redeemable: not disabled, expired, used up or archived.
    Active,
    /// Disabled, expired or used up, not archived.
    Inactive,
    Archived,
}

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct CouponListQuery {
    /// Only the coupons in one of these statuses (repeat the parameter for several); every
    /// coupon not archived when left out.
    #[param(style = Form, explode)]
    pub status: Option<Vec<CouponStatus>>,
    /// The archived coupons too; refused with `status`, which lists `archived` itself.
    #[serde(default)]
    pub include_archived: bool,
    pub limit: Option<u32>,
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<Order>,
}

/// A coupon to create: exactly one of `discount` and `offer`. Its code, what it gives, its
/// redemption limit and `reusable` never change after, but the offer a coupon gives.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateCoupon {
    /// 1 to 64 ASCII letters, digits, `-` or `_`, unique among live coupons ignoring case.
    pub code: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Its own discount or promotional credit.
    #[serde(default)]
    pub discount: Option<Discount>,
    /// With a discount: `forever` when left out, else `months`. Promotional credit and a coupon
    /// giving an offer take none.
    #[serde(default)]
    pub duration: Option<TermDurationInput>,
    /// The catalog offer it gives, by code or id: live, not archived.
    #[serde(default)]
    pub offer: Option<String>,
    /// The plans and add-ons it may be redeemed with; anything when left out. A coupon giving
    /// an offer is scoped to plans only.
    #[serde(default)]
    pub applies_to: AppliesTo,
    /// Who may redeem it; anyone with the code when left out.
    #[serde(default)]
    pub eligibility: Option<Eligibility>,
    /// Not redeemable before; before `expires_at` when both are sent.
    #[serde(default)]
    pub valid_from: Option<ApiDateTime>,
    /// Not redeemable from then on.
    #[serde(default)]
    pub expires_at: Option<ApiDateTime>,
    /// How many subscriptions may redeem it, 1 at least; no limit when left out.
    #[serde(default)]
    #[schema(minimum = 1)]
    pub redemption_limit: Option<i32>,
    /// Never on promotional credit, nor on a coupon giving an offer that gives credit.
    #[serde(default)]
    pub reusable: bool,
}

/// A merge patch: a field left out is unchanged, `null` clears it. The code, the redemption
/// limit and `reusable` never change. A coupon with a discount takes `discount` (replaced whole,
/// never switching between promotional credit and an invoice discount) and `duration`; a coupon
/// giving an offer takes `offer`.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct UpdateCoupon {
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    #[serde(default)]
    pub discount: Option<Discount>,
    /// `forever` or `months`; past redemptions keep theirs.
    #[serde(default)]
    pub duration: Option<TermDurationInput>,
    /// The catalog offer it gives from its next redemption, by code or id; past redemptions keep
    /// what they were given.
    #[serde(default)]
    pub offer: Option<String>,
    #[serde(default)]
    pub applies_to: Option<AppliesToPatch>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<Eligibility>)]
    pub eligibility: Option<Option<Eligibility>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub valid_from: Option<Option<ApiDateTime>>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub expires_at: Option<Option<ApiDateTime>>,
}

/// What a code is checked for. With `subscription`, its redemption on that running subscription;
/// else with `plan`, a new subscription's; else the code alone, and the customer's when named.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct CheckCoupon {
    /// The customer redeeming it, by id or external id: its eligibility and its past
    /// redemptions are checked.
    #[serde(default)]
    pub customer: Option<String>,
    /// A running subscription it would be redeemed on, by id or external id; its customer,
    /// plan, currency and add-ons are the subscription's.
    #[serde(default)]
    pub subscription: Option<String>,
    /// The plan of a new subscription, by code or id.
    #[serde(default)]
    pub plan: Option<String>,
    /// With `plan`: a published version's number; the active one when left out.
    #[serde(default)]
    pub version: Option<i32>,
    /// With `plan`: the option sold, by alias.
    #[serde(default)]
    pub option: Option<String>,
    /// ISO 4217; with `plan`, the currency the subscription would be sold in when left out.
    #[serde(default)]
    pub currency: Option<String>,
    /// The add-ons bought with it, by code or id.
    #[serde(default)]
    pub add_ons: Vec<String>,
}

/// Why a code is refused: `not_found` no live coupon has it; `ambiguous` several match it, none
/// exactly; `not_redeemable` not now (see `reason`); `already_redeemed` the customer already
/// redeemed it, or had its offer; `already_applied` its offer is already the subscription's;
/// `not_eligible` the customer is outside its eligibility; `not_applicable` not for this
/// purchase (see `reason`).
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CouponRefusalCode {
    NotFound,
    Ambiguous,
    NotRedeemable,
    AlreadyRedeemed,
    AlreadyApplied,
    NotEligible,
    NotApplicable,
}

/// What a `not_redeemable` or `not_applicable` refusal is about: `not_yet_valid`, `expired`,
/// `archived` (the coupon or its offer), `disabled`, `limit_reached`; `plan`, `add_ons`,
/// `currency` (credit in another), `no_amount_in` (a fixed amount missing in the currency),
/// `trial` (an offer with a trial on a running subscription), `ends_before` (the subscription
/// ends before its discounts would start).
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CouponRefusalReason {
    NotYetValid,
    Expired,
    Archived,
    Disabled,
    LimitReached,
    Plan,
    AddOns,
    Currency,
    NoAmountIn,
    Trial,
    EndsBefore,
}

/// A code's refusal, as its redemption would answer it.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct CouponRefusal {
    pub code: CouponRefusalCode,
    #[schema(required)]
    pub reason: Option<CouponRefusalReason>,
    /// What is wrong, in English, for a person to read; it may change at any time.
    pub message: String,
}

/// Whether a code would be redeemed, what it names and gives, or why it is refused.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct CouponCheck {
    pub valid: bool,
    /// The coupon the code names; null when it names none.
    #[schema(required)]
    pub coupon: Option<CouponRef>,
    /// The catalog offer the coupon gives; null for a coupon with a discount of its own.
    #[schema(required)]
    pub offer: Option<OfferRef>,
    /// Null when `valid`.
    #[schema(required)]
    pub refusal: Option<CouponRefusal>,
}

// ── Reading ─────────────────────────────────────────────────────────

fn discount_to_api(coupon: &DomainCoupon) -> Option<Discount> {
    Some(match coupon.discount.as_ref()? {
        CouponDiscount::Credit {
            currency,
            amount,
            expires_in_days,
            scope,
        } => Discount::Credit(CreditDiscount {
            currency: currency.clone(),
            amount: amount.normalize(),
            amounts: coupon
                .fixed_amounts
                .iter()
                .map(|(currency, amount)| (currency.clone(), amount.normalize()))
                .collect(),
            expires_in_days: *expires_in_days,
            scope: (*scope).into(),
        }),
        discount => match discount_value_out(discount, &coupon.fixed_amounts) {
            DiscountValue::Percentage(percentage) => Discount::Percentage(percentage),
            DiscountValue::Fixed(fixed) => Discount::Fixed(fixed),
        },
    })
}

/// How long a coupon with an invoice discount discounts; none for credit and a coupon giving an
/// offer.
pub fn duration_out(coupon: &DomainCoupon) -> Option<TermDuration> {
    if coupon.is_credit() || coupon.shape() == CouponShape::Offer {
        return None;
    }
    Some(match coupon.duration() {
        CouponDuration::Forever => TermDuration::Forever(ForeverDuration {}),
        CouponDuration::Months(months) => TermDuration::Months(MonthsDuration { months }),
        CouponDuration::Invoices(invoices) => TermDuration::Invoices(InvoicesDuration { invoices }),
    })
}

/// The catalog offer a coupon gives, its id when not read; none for a coupon with a discount.
fn offer_of(coupon: &DomainCoupon, offers: &HashMap<OfferId, OfferRef>) -> Option<OfferRef> {
    if coupon.shape() != CouponShape::Offer {
        return None;
    }
    coupon.offer_id.map(|id| {
        offers
            .get(&id)
            .cloned()
            .unwrap_or_else(|| unread_offer_ref(id))
    })
}

/// The codes of the plans and add-ons `coupons` are scoped to, and the offers they give.
#[derive(Default)]
struct CouponNames {
    plans: HashMap<PlanId, String>,
    add_ons: HashMap<AddOnId, String>,
    products: HashMap<ProductId, String>,
    offers: HashMap<OfferId, OfferRef>,
}

async fn names(
    state: &impl Reader,
    tenant_id: TenantId,
    coupons: &[DomainCoupon],
) -> Result<CouponNames, Problem> {
    let mut plan_ids: Vec<PlanId> = coupons.iter().flat_map(|c| c.plan_ids.clone()).collect();
    plan_ids.sort_by_key(|id| id.as_uuid());
    plan_ids.dedup();
    let mut add_on_ids: Vec<AddOnId> = coupons.iter().flat_map(|c| c.add_on_ids.clone()).collect();
    add_on_ids.sort_by_key(|id| id.as_uuid());
    add_on_ids.dedup();
    let plans = if plan_ids.is_empty() {
        HashMap::new()
    } else {
        state.store().plan_codes(tenant_id, &plan_ids).await?
    };
    let add_ons = if add_on_ids.is_empty() {
        HashMap::new()
    } else {
        state
            .store()
            .list_add_ons_by_ids(tenant_id, add_on_ids)
            .await?
            .into_iter()
            .map(|add_on| (add_on.id, add_on.code))
            .collect()
    };
    let offer_ids: Vec<OfferId> = coupons
        .iter()
        .filter(|coupon| coupon.shape() == CouponShape::Offer)
        .filter_map(|coupon| coupon.offer_id)
        .collect();
    let offers = offer_refs(state, tenant_id, &offer_ids).await?;
    let mut product_ids: Vec<ProductId> = coupons
        .iter()
        .flat_map(|c| match &c.charges {
            CouponCharges::Products(products) => products.clone(),
            _ => Vec::new(),
        })
        .collect();
    product_ids.sort();
    product_ids.dedup();
    let products = if product_ids.is_empty() {
        HashMap::new()
    } else {
        state
            .store()
            .find_products_by_ids(&product_ids, tenant_id)
            .await?
            .into_iter()
            .map(|product| (product.id, product.code))
            .collect()
    };
    Ok(CouponNames {
        plans,
        add_ons,
        products,
        offers,
    })
}

fn to_api(coupon: DomainCoupon, names: &CouponNames) -> Coupon {
    let discount = discount_to_api(&coupon);
    let duration = duration_out(&coupon);
    let offer = offer_of(&coupon, &names.offers);
    Coupon {
        id: coupon.id,
        applies_to: AppliesTo {
            plans: coupon
                .plan_ids
                .iter()
                .map(|id| {
                    names
                        .plans
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string())
                })
                .collect(),
            add_ons: coupon
                .add_on_ids
                .iter()
                .map(|id| {
                    names
                        .add_ons
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string())
                })
                .collect(),
            charge_kinds: match &coupon.charges {
                CouponCharges::Kinds(kinds) => kinds.iter().map(|k| (*k).into()).collect(),
                _ => Vec::new(),
            },
            products: match &coupon.charges {
                CouponCharges::Products(products) => products
                    .iter()
                    .map(|id| {
                        names
                            .products
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| id.to_string())
                    })
                    .collect(),
                _ => Vec::new(),
            },
        },
        eligibility: coupon.eligibility.map(|rule| Eligibility {
            countries: rule.countries,
            properties: rule
                .properties
                .into_iter()
                .map(|p| PropertyMatch {
                    key: p.key,
                    values: p.values,
                })
                .collect(),
        }),
        code: coupon.code,
        description: Some(coupon.description).filter(|d| !d.is_empty()),
        discount,
        duration,
        offer,
        valid_from: coupon.valid_from.map(ApiDateTime::utc),
        expires_at: coupon.expires_at.map(ApiDateTime::utc),
        redemption_limit: coupon.redemption_limit,
        reusable: coupon.reusable,
        redemption_count: coupon.redemption_count,
        last_redemption_at: coupon.last_redemption_at.map(ApiDateTime::utc),
        disabled: coupon.disabled,
        archived: coupon.archived_at.is_some(),
        created_at: ApiDateTime::utc(coupon.created_at),
        updated_at: ApiDateTime::utc(coupon.updated_at),
    }
}

pub(crate) async fn one(
    state: &impl Reader,
    tenant_id: TenantId,
    coupon: DomainCoupon,
) -> Result<Coupon, Problem> {
    let names = names(state, tenant_id, std::slice::from_ref(&coupon)).await?;
    Ok(to_api(coupon, &names))
}

/// A coupon written, as it reads; its scope and offer by id when their keys are not read back
/// (the write is made all the same: a write committed never answers an error).
async fn written(
    state: &AppState,
    tenant_id: TenantId,
    status: StatusCode,
    coupon: DomainCoupon,
) -> Response {
    let known = coupon.clone();
    committed_write(status, one(state, tenant_id, coupon).await, || {
        to_api(known, &CouponNames::default())
    })
}

fn parse_id(raw: &str) -> Option<CouponId> {
    ids::parse_id(raw)
}

/// The tenant's coupon of an id, else of a code: the live coupon redeemed by it, else the newest
/// archived coupon with exactly that code.
pub async fn coupon(
    state: &AppState,
    tenant_id: TenantId,
    raw: &str,
) -> Result<DomainCoupon, Problem> {
    let raw = raw.trim();
    if let Some(id) = parse_id(raw) {
        match state.store.get_listed_coupon(tenant_id, id).await {
            Ok(coupon) => return Ok(coupon),
            // A code may read as an id: it is tried as a code next.
            Err(error) if matches!(error.current_context(), StoreError::ValueNotFound(_)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    if let Some(live) = state
        .store
        .list_coupons_by_codes(tenant_id, &[raw.to_owned()])
        .await?
        .into_iter()
        .next()
    {
        return Ok(live);
    }
    state
        .store
        .find_archived_coupon_by_code(tenant_id, raw)
        .await?
        .ok_or_else(|| Problem::not_found(format!("coupon {raw}")))
}

// ── Writing ─────────────────────────────────────────────────────────

/// A coupon code's most characters.
pub(crate) const MAX_CODE_CHARS: usize = 64;

/// Refuses the lists of a coupon written (what it applies to, who may redeem it) past their
/// bounds (`v2::bounds`).
fn coupon_lists(
    plans: Option<&Vec<String>>,
    add_ons: Option<&Vec<String>>,
    products: Option<&Vec<String>>,
    eligibility: Option<&Eligibility>,
) -> Result<(), Problem> {
    use crate::v2::bounds::{MAX_ADD_ONS, MAX_COUNTRIES, MAX_PLANS, MAX_VALUES, count};
    if let Some(plans) = plans {
        count(plans.len(), MAX_PLANS, "/applies_to/plans", "plans")?;
    }
    if let Some(add_ons) = add_ons {
        count(add_ons.len(), MAX_ADD_ONS, "/applies_to/add_ons", "add-ons")?;
    }
    if let Some(products) = products {
        count(
            products.len(),
            MAX_PLANS,
            "/applies_to/products",
            "products",
        )?;
    }
    if let Some(eligibility) = eligibility {
        count(
            eligibility.countries.len(),
            MAX_COUNTRIES,
            "/eligibility/countries",
            "countries",
        )?;
        count(
            eligibility.properties.len(),
            MAX_VALUES,
            "/eligibility/properties",
            "properties",
        )?;
        for (index, property) in eligibility.properties.iter().enumerate() {
            count(
                property.values.len(),
                MAX_VALUES,
                &format!("/eligibility/properties/{index}/values"),
                "values",
            )?;
        }
    }
    Ok(())
}

fn check_code(code: &str) -> Result<(), Problem> {
    let valid = (1..=MAX_CODE_CHARS).contains(&code.chars().count())
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if valid {
        Ok(())
    } else {
        Err(Problem::field(
            "/code",
            "invalid",
            "A coupon code is 1 to 64 ASCII letters, digits, `-` or `_`",
        ))
    }
}

fn currency(raw: &str, path: &str) -> Result<String, Problem> {
    let code = raw.trim().to_ascii_uppercase();
    if meteroid_domain::constants::Currencies::resolve_currency(&code).is_some() {
        Ok(code)
    } else {
        Err(Problem::field(
            path,
            "invalid",
            format!("`{}` is not an ISO 4217 currency", raw.trim()),
        ))
    }
}

/// The discount and, for a fixed one, its amounts in other currencies.
fn discount_to_domain(
    discount: &Discount,
    path: &str,
) -> Result<(CouponDiscount, BTreeMap<String, Decimal>), Problem> {
    match discount {
        Discount::Percentage(p) => discount_value_in(&DiscountValue::Percentage(p.clone()), path),
        Discount::Fixed(f) => discount_value_in(&DiscountValue::Fixed(f.clone()), path),
        Discount::Credit(c) => {
            let own = currency(&c.currency, &format!("{path}/currency"))?;
            let amounts = crate::v2::offers::other_amounts_in(&own, &c.amounts, path)?;
            let discount = CouponDiscount::Credit {
                currency: own,
                amount: c.amount,
                expires_in_days: c.expires_in_days,
                scope: c.scope.into(),
            };
            discount
                .validate()
                .map_err(|error| Problem::field(path, "invalid", error.message()))?;
            Ok((discount, amounts))
        }
    }
}

/// A discount's duration: `None` forever, the months otherwise; days and until billing starts
/// are refused.
fn months_of(duration: &TermDurationInput, path: &str) -> Result<Option<i32>, Problem> {
    match duration {
        TermDurationInput::Forever(_) => Ok(None),
        TermDurationInput::Months(m) => {
            let months = i32::try_from(m.months).unwrap_or(i32::MAX);
            if !(1..=MAX_COUPON_DURATION_MONTHS).contains(&months) {
                return Err(Problem::field(
                    format!("{path}/months"),
                    "invalid",
                    format!("A coupon lasts 1 to {MAX_COUPON_DURATION_MONTHS} months"),
                ));
            }
            Ok(Some(months))
        }
        TermDurationInput::Days(_) | TermDurationInput::UntilBillingStarts(_) => {
            Err(Problem::field(
                path,
                "invalid",
                "A coupon lasts `forever` or a number of `months`",
            ))
        }
    }
}

fn eligibility_to_domain(rule: Eligibility, path: &str) -> Result<DomainEligibility, Problem> {
    let rule = DomainEligibility {
        countries: rule.countries,
        properties: rule
            .properties
            .into_iter()
            .map(|p| DomainPropertyMatch {
                key: p.key,
                values: p.values,
            })
            .collect(),
    };
    rule.clone()
        .normalized()
        .validate()
        .map_err(|message| Problem::field(path, "invalid", message))?;
    Ok(rule)
}

async fn plan_ids_of(
    state: &AppState,
    tenant_id: TenantId,
    plans: &[String],
    path: &str,
) -> Result<Vec<PlanId>, Problem> {
    let mut found = Vec::with_capacity(plans.len());
    for (index, plan) in plans.iter().enumerate() {
        let id = ids::plan_id(state, tenant_id, plan)
            .await
            .map_err(not_found_at(format!("{path}/plans/{index}"), "plan", plan))?;
        if !found.contains(&id) {
            found.push(id);
        }
    }
    Ok(found)
}

async fn add_on_ids_of(
    state: &AppState,
    tenant_id: TenantId,
    add_ons: &[String],
    path: &str,
) -> Result<Vec<AddOnId>, Problem> {
    let mut found = Vec::with_capacity(add_ons.len());
    for (index, add_on) in add_ons.iter().enumerate() {
        let id = ids::add_on_id(state, tenant_id, add_on)
            .await
            .map_err(not_found_at(
                format!("{path}/add_ons/{index}"),
                "add-on",
                add_on,
            ))?;
        if !found.contains(&id) {
            found.push(id);
        }
    }
    Ok(found)
}

/// The charges a coupon is limited to, `kinds` or `products` (by code or id) at `path`.
async fn charges_of(
    state: &AppState,
    tenant_id: TenantId,
    kinds: &[CouponChargeKind],
    products: &[String],
    path: &str,
) -> Result<CouponCharges, Problem> {
    if !kinds.is_empty() && !products.is_empty() {
        return Err(Problem::field(
            format!("{path}/products"),
            "invalid",
            "A coupon is limited to kinds of charge or to products, not both",
        ));
    }
    if !kinds.is_empty() {
        return Ok(CouponCharges::Kinds(kinds.iter().map(|k| (*k).into()).collect()).normalized());
    }
    let mut found = Vec::with_capacity(products.len());
    for (index, product) in products.iter().enumerate() {
        let id = ids::product_id(state, tenant_id, product)
            .await
            .map_err(not_found_at(
                format!("{path}/products/{index}"),
                "product",
                product,
            ))?;
        found.push(id);
    }
    Ok(CouponCharges::Products(found).normalized())
}

fn refuse_valid_after_expiry(
    valid_from: Option<chrono::NaiveDateTime>,
    expires_at: Option<chrono::NaiveDateTime>,
) -> Result<(), Problem> {
    if let (Some(from), Some(until)) = (valid_from, expires_at)
        && from >= until
    {
        return Err(Problem::field(
            "/valid_from",
            "invalid",
            "A coupon becomes valid before it expires",
        ));
    }
    Ok(())
}

/// The catalog offer a coupon is made to give, at `/offer`: live, and not giving credit to a
/// reusable code.
async fn offer_given(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    raw: &str,
    reusable: bool,
) -> Result<OfferId, Problem> {
    let raw = raw.trim();
    let id = ids::offer_in(&state.store, auth.tenant_id, raw, "/offer").await?;
    let not_found = || Problem::field("/offer", "not_found", format!("No catalog offer {raw}"));
    let offer = match state.services.find_offer(auth.tenant_id, id).await {
        Ok(offer) => offer,
        Err(error) if matches!(error.current_context(), StoreError::ValueNotFound(_)) => {
            return Err(not_found());
        }
        Err(error) => return Err(error.into()),
    };
    if !offer.standalone {
        return Err(not_found());
    }
    if offer.archived_at.is_some() {
        return Err(Problem::field(
            "/offer",
            "archived",
            format!("The offer {} is archived", offer.name),
        ));
    }
    if reusable
        && offer
            .grants
            .iter()
            .any(|grant| matches!(grant.definition, GrantDefinition::Credit(_)))
    {
        return Err(Problem::field(
            "/reusable",
            "invalid",
            format!(
                "The offer {} gives credit, redeemed once per customer: its code is not reusable",
                offer.name
            ),
        ));
    }
    Ok(offer.id)
}

async fn set_status(
    state: &AppState,
    auth: &AuthorizedAsTenant,
    id_or_code: &str,
    archived_at: Option<Option<chrono::NaiveDateTime>>,
    disabled: Option<bool>,
) -> Result<Response, Problem> {
    let current = coupon(state, auth.tenant_id, id_or_code).await?;
    if archived_at == Some(None) && current.archived_at.is_some() {
        // Its code may have gone to a live coupon since.
        let holder = state
            .store
            .list_coupons_by_codes(auth.tenant_id, std::slice::from_ref(&current.code))
            .await?
            .into_iter()
            .find(|live| live.id != current.id);
        if let Some(holder) = holder {
            return Err(Problem::conflict(
                ProblemCode::CodeTaken,
                format!(
                    "The live coupon {} holds the code '{}': archive it first",
                    holder.id, current.code
                ),
            ));
        }
    }
    let updated = state
        .store
        .update_coupon_status(
            auth.as_actor(),
            CouponStatusPatch {
                id: current.id,
                tenant_id: auth.tenant_id,
                archived_at,
                disabled,
            },
        )
        .await?;
    Ok(written(state, auth.tenant_id, StatusCode::OK, updated).await)
}

// ── Checking a code ─────────────────────────────────────────────────

fn refusal_out(refusal: OfferRefusal, message: String) -> CouponRefusal {
    use CouponRefusalReason as Reason;
    let code = match refusal {
        OfferRefusal::Unavailable | OfferRefusal::CodeUnknown => CouponRefusalCode::NotFound,
        OfferRefusal::CodeAmbiguous => CouponRefusalCode::Ambiguous,
        OfferRefusal::NotRedeemable(_) => CouponRefusalCode::NotRedeemable,
        OfferRefusal::AlreadyGiven | OfferRefusal::CodeAlreadyRedeemed => {
            CouponRefusalCode::AlreadyRedeemed
        }
        OfferRefusal::AlreadyApplied => CouponRefusalCode::AlreadyApplied,
        OfferRefusal::NotEligible => CouponRefusalCode::NotEligible,
        OfferRefusal::NotApplicable(_) | OfferRefusal::TrialNotApplicable => {
            CouponRefusalCode::NotApplicable
        }
    };
    let reason = match refusal {
        OfferRefusal::NotRedeemable(reason) => Some(match reason {
            NotRedeemable::NotYetValid => Reason::NotYetValid,
            NotRedeemable::Expired => Reason::Expired,
            NotRedeemable::Archived => Reason::Archived,
            NotRedeemable::Disabled => Reason::Disabled,
            NotRedeemable::LimitReached => Reason::LimitReached,
        }),
        OfferRefusal::NotApplicable(reason) => match reason {
            NotApplicable::Plan => Some(Reason::Plan),
            NotApplicable::AddOns => Some(Reason::AddOns),
            NotApplicable::Currency => Some(Reason::Currency),
            NotApplicable::NoAmountIn => Some(Reason::NoAmountIn),
            NotApplicable::Trial => Some(Reason::Trial),
            NotApplicable::EndsBefore => Some(Reason::EndsBefore),
            NotApplicable::NothingWritten => None,
        },
        OfferRefusal::TrialNotApplicable => Some(Reason::Trial),
        OfferRefusal::Unavailable
        | OfferRefusal::AlreadyGiven
        | OfferRefusal::AlreadyApplied
        | OfferRefusal::CodeUnknown
        | OfferRefusal::CodeAmbiguous
        | OfferRefusal::CodeAlreadyRedeemed
        | OfferRefusal::NotEligible => None,
    };
    CouponRefusal {
        code,
        reason,
        message,
    }
}

/// What a check answers of `checked`.
async fn check_out(
    state: &AppState,
    tenant_id: TenantId,
    checked: Result<meteroid_store::services::CheckedCode, CodeRefusal>,
) -> Result<CouponCheck, Problem> {
    Ok(match checked {
        Ok(checked) => CouponCheck {
            valid: true,
            coupon: Some(CouponRef {
                id: checked.coupon.id,
                code: checked.coupon.code.clone(),
            }),
            offer: (checked.coupon.shape() == CouponShape::Offer).then(|| {
                offer_ref(
                    checked.offer.id,
                    checked.offer.code.clone(),
                    checked.offer.name.clone(),
                )
            }),
            refusal: None,
        },
        Err(refused) => {
            let offer = match refused.coupon.as_deref() {
                Some(coupon) => {
                    let offer_ids: Vec<OfferId> = coupon
                        .offer_id
                        .filter(|_| coupon.shape() == CouponShape::Offer)
                        .into_iter()
                        .collect();
                    let offers = offer_refs(state, tenant_id, &offer_ids).await?;
                    offer_of(coupon, &offers)
                }
                None => None,
            };
            CouponCheck {
                valid: false,
                coupon: refused.coupon.as_deref().map(|coupon| CouponRef {
                    id: coupon.id,
                    code: coupon.code.clone(),
                }),
                offer,
                refusal: Some(refusal_out(refused.refusal, refused.message)),
            }
        }
    })
}

/// A field a subscription's check takes from the subscription, refused when sent beside it.
fn refuse_beside_subscription(body: &CheckCoupon) -> Result<(), Problem> {
    for (pointer, sent) in [
        ("/customer", body.customer.is_some()),
        ("/plan", body.plan.is_some()),
        ("/version", body.version.is_some()),
        ("/option", body.option.is_some()),
        ("/currency", body.currency.is_some()),
        ("/add_ons", !body.add_ons.is_empty()),
    ] {
        if sent {
            return Err(Problem::field(
                pointer,
                "invalid",
                "A subscription's check reads its customer, plan, currency and add-ons from it",
            ));
        }
    }
    Ok(())
}

/// The code `raw` names: an id names that coupon, anything else a code.
fn ask_of(raw: &str) -> CodeAsk<'_> {
    match parse_id(raw) {
        Some(id) => CodeAsk::Id(id),
        None => CodeAsk::Code(raw),
    }
}

/// `raw` checked in `ctx`; an id naming no coupon is checked as a code, as a path reads it.
async fn run_check(
    state: &AppState,
    tenant_id: TenantId,
    raw: &str,
    ctx: CodeContext<'_>,
) -> Result<Result<meteroid_store::services::CheckedCode, CodeRefusal>, Problem> {
    let first = state
        .services
        .check_coupon_code(tenant_id, ask_of(raw), ctx)
        .await?;
    match (&first, ask_of(raw)) {
        (Err(refused), CodeAsk::Id(_)) if refused.refusal == OfferRefusal::CodeUnknown => Ok(state
            .services
            .check_coupon_code(tenant_id, CodeAsk::Code(raw), ctx)
            .await?),
        _ => Ok(first),
    }
}

/// [`run_check`] on the running subscription `subscription_id`, as `redeem_now` would redeem it.
async fn run_check_now(
    state: &AppState,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    raw: &str,
) -> Result<Result<meteroid_store::services::CheckedCode, CodeRefusal>, Report<StoreError>> {
    let first = state
        .services
        .check_redeem_now(tenant_id, subscription_id, ask_of(raw))
        .await?;
    match (&first, ask_of(raw)) {
        (Err(refused), CodeAsk::Id(_)) if refused.refusal == OfferRefusal::CodeUnknown => {
            state
                .services
                .check_redeem_now(tenant_id, subscription_id, CodeAsk::Code(raw))
                .await
        }
        _ => Ok(first),
    }
}

// ── Handlers ────────────────────────────────────────────────────────

/// List coupons
///
/// The tenant's coupons newest first unless `order=asc`, paged by cursor: every coupon not
/// archived, or those of `status`.
#[utoipa::path(
    get,
    tag = "Coupons",
    path = "/api/v2/coupons",
    params(CouponListQuery),
    responses(
        (status = 200, description = "A page of the tenant's coupons, archived ones left out unless asked", body = CouponList),
        (status = 401, description = "Unauthorized", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_coupons(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<CouponListQuery>,
) -> Result<Json<CouponList>, Problem> {
    const LIST: &str = "coupons";
    let page = ListQuery::new(query.limit, query.after, query.order);
    let limit = page.limit()?;
    let cursor = page.cursor(LIST)?;
    crate::v2::pagination::archived_or_status(&query.status, query.include_archived)?;
    let filter = match query.status {
        None if query.include_archived => Some(vec![
            CouponFilter::ACTIVE,
            CouponFilter::INACTIVE,
            CouponFilter::ARCHIVED,
        ]),
        status => status.map(|statuses| {
            statuses
                .into_iter()
                .map(|status| match status {
                    CouponStatus::Active => CouponFilter::ACTIVE,
                    CouponStatus::Inactive => CouponFilter::INACTIVE,
                    CouponStatus::Archived => CouponFilter::ARCHIVED,
                })
                .collect()
        }),
    };
    let rows = state
        .store
        .list_coupons_after(
            auth.tenant_id,
            filter,
            cursor.map(|cursor| CouponId::from(cursor.0)),
            page.newest_first(),
            limit + 1,
        )
        .await?;
    let paged = keyset(rows, limit, LIST, |coupon| coupon.id.as_uuid());
    let names = names(&state, auth.tenant_id, &paged.data).await?;
    Ok(Json(paged.map(|coupon| to_api(coupon, &names)).into()))
}

/// Get a coupon
///
/// By id, or by code: the live coupon of that code, else the newest archived one.
#[utoipa::path(
    get,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    responses(
        (status = 200, description = "The coupon", body = Coupon),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
) -> Result<Json<Coupon>, Problem> {
    let found = coupon(&state, auth.tenant_id, &id_or_code).await?;
    Ok(Json(one(&state, auth.tenant_id, found).await?))
}

/// Create a coupon
///
/// Creates an enabled coupon giving either a `discount` (or promotional credit) or a catalog
/// `offer`, never both. A code a live coupon holds, ignoring case, is refused
/// (`409 code_taken`). Promotional credit takes no duration and is never `reusable`; an offer
/// takes no duration or add-ons, and is not `reusable` when it gives credit.
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v2/coupons",
    request_body(content = CreateCoupon, examples(
        ("discount" = (summary = "A coupon with a discount of its own", value = json!(examples::create_discount_request()))),
        ("offer" = (summary = "A coupon giving a catalog offer", value = json!(examples::create_offer_request()))),
    )),
    responses(
        (status = 201, description = "Created", body = Coupon, examples(
            ("discount" = (summary = "A coupon with a discount of its own", value = json!(examples::discount_coupon()))),
            ("offer" = (summary = "A coupon giving a catalog offer", value = json!(examples::offer_coupon()))),
        )),
        (status = 409, description = "A live coupon holds the code", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Body(body): Body<CreateCoupon>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let code = body.code.trim().to_owned();
    check_code(&code)?;
    crate::v2::bounds::description(body.description.as_deref(), "/description")?;
    coupon_lists(
        Some(&body.applies_to.plans),
        Some(&body.applies_to.add_ons),
        Some(&body.applies_to.products),
        body.eligibility.as_ref(),
    )?;
    let (terms, fixed_amounts, duration_months) = match (&body.discount, &body.offer) {
        (None, None) => {
            return Err(Problem::field(
                "/discount",
                "required",
                "A coupon gives a discount of its own, or a catalog `offer`",
            ));
        }
        (Some(_), Some(_)) => {
            return Err(Problem::field(
                "/offer",
                "invalid",
                "A coupon gives a discount of its own or a catalog offer, not both",
            ));
        }
        (Some(discount), None) => {
            let (discount, fixed_amounts) = discount_to_domain(discount, "/discount")?;
            let duration_months = match &body.duration {
                None => None,
                Some(duration) => months_of(duration, "/duration")?,
            };
            if discount.is_credit() {
                if body.duration.is_some() {
                    return Err(Problem::field(
                        "/duration",
                        "invalid",
                        "Promotional credit has no duration",
                    ));
                }
                if body.reusable {
                    return Err(Problem::field(
                        "/reusable",
                        "invalid",
                        "Promotional credit is redeemed once per customer: it is never reusable",
                    ));
                }
            }
            (
                CouponTerms::Discount(discount),
                fixed_amounts,
                duration_months,
            )
        }
        (None, Some(raw)) => {
            if body.duration.is_some() {
                return Err(Problem::not_expressible(
                    "/duration",
                    "A coupon giving an offer lasts as its offer's grants do",
                ));
            }
            if !body.applies_to.add_ons.is_empty() {
                return Err(Problem::not_expressible(
                    "/applies_to/add_ons",
                    "A coupon giving an offer is scoped to plans only",
                ));
            }
            let offer_id = offer_given(&state, &auth, raw, body.reusable).await?;
            (CouponTerms::Offer(offer_id), BTreeMap::new(), None)
        }
    };
    if body.redemption_limit.is_some_and(|limit| limit < 1) {
        return Err(Problem::field(
            "/redemption_limit",
            "invalid",
            "A redemption limit is 1 at least",
        ));
    }
    let valid_from = body.valid_from.map(ApiDateTime::naive_utc);
    let expires_at = body.expires_at.map(ApiDateTime::naive_utc);
    refuse_valid_after_expiry(valid_from, expires_at)?;
    let eligibility = body
        .eligibility
        .map(|rule| eligibility_to_domain(rule, "/eligibility"))
        .transpose()?;
    let plan_ids = plan_ids_of(&state, tenant_id, &body.applies_to.plans, "/applies_to").await?;
    let add_on_ids =
        add_on_ids_of(&state, tenant_id, &body.applies_to.add_ons, "/applies_to").await?;
    let charges = charges_of(
        &state,
        tenant_id,
        &body.applies_to.charge_kinds,
        &body.applies_to.products,
        "/applies_to",
    )
    .await?;
    let created = state
        .store
        .create_coupon_with_terms(
            auth.as_actor(),
            CouponNew {
                code: code.clone(),
                description: body.description.unwrap_or_default(),
                tenant_id,
                terms,
                expires_at,
                redemption_limit: body.redemption_limit,
                recurring_value: None,
                reusable: body.reusable,
                plan_ids,
            },
            CouponOptions {
                add_on_ids,
                eligibility,
                valid_from,
                fixed_amounts,
                duration_months,
                charges,
            },
        )
        .await
        .map_err(|error| match OfferRefusal::of(&error) {
            Some(_) => Problem::at("/offer", error),
            None => Problem::from(error).code_taken(&code),
        })?;
    Ok(written(&state, tenant_id, StatusCode::CREATED, created).await)
}

/// Update a coupon
///
/// A JSON merge patch. The code, the redemption limit and `reusable` never change, nor does what
/// a coupon gives: a discount of its own (changed, it reaches later redemptions only, and is
/// refused while an open quote offers the coupon) or a catalog offer (another reaches later
/// redemptions only).
#[utoipa::path(
    patch,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    request_body(content = UpdateCoupon, content_type = "application/merge-patch+json", example = json!(crate::v2::examples::request("update_coupon"))),
    responses(
        (status = 200, description = "Updated", body = Coupon),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "An open quote offers the coupon", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A field is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn update_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
    Body(body): Body<UpdateCoupon>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    crate::v2::bounds::description(
        body.description.as_ref().and_then(|text| text.as_deref()),
        "/description",
    )?;
    coupon_lists(
        body.applies_to.as_ref().and_then(|to| to.plans.as_ref()),
        body.applies_to.as_ref().and_then(|to| to.add_ons.as_ref()),
        body.applies_to.as_ref().and_then(|to| to.products.as_ref()),
        body.eligibility.as_ref().and_then(Option::as_ref),
    )?;
    let current = coupon(&state, tenant_id, &id_or_code).await?;
    let gives_offer = current.shape() == CouponShape::Offer;
    let scope = body.applies_to.clone().unwrap_or_default();
    if gives_offer {
        if body.discount.is_some() {
            return Err(Problem::field(
                "/discount",
                "invalid",
                "A coupon giving an offer has no discount of its own",
            ));
        }
        if body.duration.is_some() {
            return Err(Problem::field(
                "/duration",
                "invalid",
                "A coupon giving an offer lasts as its offer's grants do",
            ));
        }
        if scope
            .add_ons
            .as_ref()
            .is_some_and(|add_ons| !add_ons.is_empty())
        {
            return Err(Problem::not_expressible(
                "/applies_to/add_ons",
                "A coupon giving an offer is scoped to plans only",
            ));
        }
    } else if body.offer.is_some() {
        return Err(Problem::field(
            "/offer",
            "invalid",
            "A coupon with a discount of its own gives no catalog offer",
        ));
    }
    let offer_id = match &body.offer {
        Some(raw) => Some(offer_given(&state, &auth, raw, current.reusable).await?),
        None => None,
    };
    let (discount, fixed_amounts) = match &body.discount {
        None => (None, None),
        Some(discount) => {
            let (discount, amounts) = discount_to_domain(discount, "/discount")?;
            // A fixed discount carries its amounts in other currencies; another clears them.
            let amounts = matches!(discount, CouponDiscount::Fixed { .. }).then_some(amounts);
            (Some(discount), amounts)
        }
    };
    let duration_months = body
        .duration
        .as_ref()
        .map(|duration| months_of(duration, "/duration"))
        .transpose()?;
    let valid_from = body
        .valid_from
        .map(|value| value.map(ApiDateTime::naive_utc));
    let expires_at = body
        .expires_at
        .map(|value| value.map(ApiDateTime::naive_utc));
    refuse_valid_after_expiry(
        valid_from.unwrap_or(current.valid_from),
        expires_at.unwrap_or(current.expires_at),
    )?;
    let eligibility = match body.eligibility {
        None => None,
        Some(None) => Some(None),
        Some(Some(rule)) => Some(Some(eligibility_to_domain(rule, "/eligibility")?)),
    };
    let plan_ids = match &scope.plans {
        None => None,
        Some(plans) => Some(plan_ids_of(&state, tenant_id, plans, "/applies_to").await?),
    };
    let add_on_ids = match &scope.add_ons {
        None => None,
        Some(add_ons) => Some(add_on_ids_of(&state, tenant_id, add_ons, "/applies_to").await?),
    };
    let charges = if scope.charge_kinds.is_some() || scope.products.is_some() {
        Some(
            charges_of(
                &state,
                tenant_id,
                scope.charge_kinds.as_deref().unwrap_or_default(),
                scope.products.as_deref().unwrap_or_default(),
                "/applies_to",
            )
            .await?,
        )
    } else {
        None
    };
    let updated = state
        .store
        .update_coupon(
            auth.as_actor(),
            CouponPatch {
                id: current.id,
                tenant_id,
                description: body
                    .description
                    .map(|description| description.unwrap_or_default()),
                discount,
                plan_ids,
                add_on_ids,
                eligibility,
                valid_from,
                expires_at,
                fixed_amounts,
                duration_months,
                offer_id,
                charges,
            },
        )
        .await
        .map_err(|error| {
            if OfferRefusal::of(&error).is_some() {
                Problem::at("/offer", error)
            } else {
                Problem::from(error)
            }
        })?;
    Ok(written(&state, tenant_id, StatusCode::OK, updated).await)
}

/// Check a code
///
/// Whether the code would be redeemed now, and what it would give; nothing is written or held.
/// Checked on a running `subscription`, a new subscription of a `plan`, or the code alone, with
/// the `customer`'s eligibility if sent. Always `200` for a well-formed request, even
/// for an unknown code (`valid: false`, `not_found`).
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}/check",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    request_body(content = CheckCoupon, example = json!(examples::check_request())),
    responses(
        (status = 200, description = "Whether the code would be redeemed, or why not", body = CouponCheck, examples(
            ("valid" = (summary = "A code that would be redeemed", value = json!(examples::check_valid()))),
            ("refused" = (summary = "A code refused", value = json!(examples::check_refused()))),
        )),
        (status = 409, description = "The subscription has a cancellation or a plan change pending", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The customer, subscription, plan, option or an add-on is unknown, or the subscription is not running", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn check_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
    Body(body): Body<CheckCoupon>,
) -> Result<Json<CouponCheck>, Problem> {
    let tenant_id = auth.tenant_id;
    let raw = id_or_code.trim();
    let at = common_clock::now();
    crate::v2::bounds::count(
        body.add_ons.len(),
        crate::v2::bounds::MAX_ADD_ONS,
        "/add_ons",
        "add-ons",
    )?;

    if let Some(sent) = body.subscription.as_deref() {
        refuse_beside_subscription(&body)?;
        let not_found = not_found_at("/subscription".to_owned(), "subscription", sent);
        let id = ids::subscription_id(&state, tenant_id, sent)
            .await
            .map_err(not_found)?;
        let checked = run_check_now(&state, tenant_id, id, raw)
            .await
            .map_err(|error| {
                not_found_at("/subscription".to_owned(), "subscription", sent)(Problem::at(
                    "/subscription",
                    error,
                ))
            })?;
        return Ok(Json(check_out(&state, tenant_id, checked).await?));
    }

    if body.plan.is_none() {
        for (pointer, sent) in [
            ("/version", body.version.is_some()),
            ("/option", body.option.is_some()),
        ] {
            if sent {
                return Err(Problem::field(
                    pointer,
                    "invalid",
                    "Sent with a `plan` only",
                ));
            }
        }
    }
    let customer = match body.customer.as_deref() {
        Some(sent) => Some(
            ids::customer(&state, tenant_id, sent)
                .await
                .map_err(not_found_at("/customer".to_owned(), "customer", sent))?,
        ),
        None => None,
    };
    let add_on_ids = add_on_ids_of(&state, tenant_id, &body.add_ons, "").await?;
    let sent_currency = body
        .currency
        .as_deref()
        .map(|sent| currency(sent, "/currency"))
        .transpose()?;
    let (plan, currency) = match body.plan.as_deref() {
        Some(sent) => {
            let plan_id = ids::plan_id(&state, tenant_id, sent)
                .await
                .map_err(not_found_at("/plan".to_owned(), "plan", sent))?;
            let fp = published_version(&state, tenant_id, plan_id, body.version, "").await?;
            let named = match body.option.as_deref() {
                Some(alias) => Some(option_named(&fp, alias, "/option")?),
                None => None,
            };
            let currency = match sent_currency {
                Some(currency) => currency,
                None => {
                    let buyer = customer.as_ref().and_then(|c| c.currency.as_deref());
                    let free = crate::v2::subscriptions::resolve::bills_nothing(&fp);
                    let tenant_currency = match buyer {
                        None if free => Some(
                            crate::v2::subscriptions::resolve::reporting_currency(
                                &state, tenant_id,
                            )
                            .await?,
                        ),
                        _ => None,
                    };
                    let free = free.then(|| crate::v2::subscriptions::resolve::FreeSale {
                        tenant_currency: tenant_currency.as_deref().unwrap_or_default(),
                        adds_charge: !add_on_ids.is_empty(),
                    });
                    sale(buyer, &fp, named, free).0
                }
            };
            (Some((plan_id, fp.version.id)), Some(currency))
        }
        None => (None, sent_currency),
    };
    let ctx = CodeContext {
        tenant_id,
        customer: customer.as_ref().map(|customer| customer.id),
        plan,
        add_on_ids: &add_on_ids,
        currency: currency.as_deref(),
        at,
        use_: if plan.is_some() {
            CodeUse::Create
        } else {
            CodeUse::Preview
        },
    };
    let checked = run_check(&state, tenant_id, raw, ctx).await?;
    Ok(Json(check_out(&state, tenant_id, checked).await?))
}

/// Archive a coupon
///
/// It can no longer be redeemed, and its code is free for a new coupon; its redemptions keep
/// what they were given.
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}/archive",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    responses(
        (status = 200, description = "Archived", body = Coupon),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn archive_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
) -> Result<Response, Problem> {
    let now = common_clock::now().naive_utc();
    set_status(&state, &auth, &id_or_code, Some(Some(now)), None).await
}

/// Unarchive a coupon
///
/// Refused while a live coupon holds its code.
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}/unarchive",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    responses(
        (status = 200, description = "Unarchived", body = Coupon),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "A live coupon holds its code", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn unarchive_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
) -> Result<Response, Problem> {
    set_status(&state, &auth, &id_or_code, Some(None), None).await
}

/// Disable a coupon
///
/// Not redeemable until enabled again; its redemptions keep what they were given.
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}/disable",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    responses(
        (status = 200, description = "Disabled", body = Coupon),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn disable_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
) -> Result<Response, Problem> {
    set_status(&state, &auth, &id_or_code, None, Some(true)).await
}

/// Enable a coupon
///
/// Redeemable again, unless it is expired, used up or archived. Enabling an enabled coupon
/// changes nothing.
#[utoipa::path(
    post,
    tag = "Coupons",
    path = "/api/v2/coupons/{id_or_code}/enable",
    params(("id_or_code" = String, Path, description = "Coupon id or code")),
    responses(
        (status = 200, description = "Enabled", body = Coupon),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn enable_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id_or_code): Path<String>,
) -> Result<Response, Problem> {
    set_status(&state, &auth, &id_or_code, None, Some(false)).await
}

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_coupons, create_coupon))
        .routes(routes!(get_coupon, update_coupon))
        .routes(routes!(check_coupon))
        .routes(routes!(archive_coupon))
        .routes(routes!(unarchive_coupon))
        .routes(routes!(disable_coupon))
        .routes(routes!(enable_coupon))
}

/// The examples the coupon operations are shown with: the tenant's `WINTER20` and `LAUNCH`, on
/// the plan `growth`.
mod examples {
    use serde_json::{Value, json};

    const WINTER20: &str = "cou_2Wd8kQ5rT1vX9yZ3bN7cP4";
    const LAUNCH: &str = "cou_6Hj3nP9sV2wB5xM8qL1tR7";
    const OFFER: &str = "ofr_7n42DGM5Tflk9n8mt7Fhc7";
    const AT: &str = "2026-12-01T09:00:00.000Z";

    pub fn create_discount_request() -> Value {
        json!({
            "code": "WINTER20",
            "description": "Winter promotion",
            "discount": {"type": "percentage", "percent": "20"},
            "duration": {"type": "months", "months": 3},
            "applies_to": {"plans": ["growth"]},
            "expires_at": "2027-01-31T23:59:59Z",
            "redemption_limit": 100
        })
    }

    pub fn create_offer_request() -> Value {
        json!({
            "code": "LAUNCH",
            "offer": "launch",
            "applies_to": {"plans": ["growth"]},
            "redemption_limit": 500
        })
    }

    pub fn discount_coupon() -> Value {
        json!({
            "id": WINTER20,
            "code": "WINTER20",
            "description": "Winter promotion",
            "discount": {"type": "percentage", "percent": "20"},
            "duration": {"type": "months", "months": 3},
            "offer": null,
            "applies_to": {"plans": ["growth"], "add_ons": []},
            "expires_at": "2027-01-31T23:59:59.000Z",
            "redemption_limit": 100,
            "reusable": false,
            "redemption_count": 0,
            "disabled": false,
            "archived": false,
            "created_at": AT,
            "updated_at": AT
        })
    }

    pub fn offer_coupon() -> Value {
        json!({
            "id": LAUNCH,
            "code": "LAUNCH",
            "discount": null,
            "duration": null,
            "offer": {"id": OFFER, "code": "launch", "name": "Launch"},
            "applies_to": {"plans": ["growth"], "add_ons": []},
            "redemption_limit": 500,
            "reusable": false,
            "redemption_count": 0,
            "disabled": false,
            "archived": false,
            "created_at": AT,
            "updated_at": AT
        })
    }

    pub fn check_request() -> Value {
        json!({"customer": "northwind", "plan": "growth"})
    }

    pub fn check_valid() -> Value {
        json!({
            "valid": true,
            "coupon": {"id": LAUNCH, "code": "LAUNCH"},
            "offer": {"id": OFFER, "code": "launch", "name": "Launch"},
            "refusal": null
        })
    }

    pub fn check_refused() -> Value {
        json!({
            "valid": false,
            "coupon": {"id": WINTER20, "code": "WINTER20"},
            "offer": null,
            "refusal": {
                "code": "not_redeemable",
                "reason": "limit_reached",
                "message": "Coupon WINTER20 has reached its redemption limit"
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Rules: R-181.
    #[test]
    fn every_refusal_reads_as_its_field_code_and_reason() {
        use NotApplicable as A;
        use NotRedeemable as R;
        let mut all = vec![
            OfferRefusal::Unavailable,
            OfferRefusal::AlreadyGiven,
            OfferRefusal::AlreadyApplied,
            OfferRefusal::TrialNotApplicable,
            OfferRefusal::CodeUnknown,
            OfferRefusal::CodeAmbiguous,
            OfferRefusal::CodeAlreadyRedeemed,
            OfferRefusal::NotEligible,
        ];
        all.extend(
            [
                R::NotYetValid,
                R::Expired,
                R::Archived,
                R::Disabled,
                R::LimitReached,
            ]
            .map(OfferRefusal::NotRedeemable),
        );
        all.extend(
            [
                A::Plan,
                A::AddOns,
                A::Currency,
                A::NoAmountIn,
                A::Trial,
                A::EndsBefore,
                A::NothingWritten,
            ]
            .map(OfferRefusal::NotApplicable),
        );
        for refusal in all {
            let read = serde_json::to_value(refusal_out(refusal, "refused".to_owned())).unwrap();
            assert_eq!(read["code"], refusal.field_code(), "{refusal:?}");
            assert_eq!(
                read["reason"],
                refusal.reason().map_or(json!(null), |reason| json!(reason)),
                "{refusal:?}"
            );
        }
    }

    #[test]
    fn a_coupon_duration_takes_forever_or_months() {
        let months: TermDurationInput =
            serde_json::from_value(json!({"type": "months", "months": 3})).unwrap();
        assert_eq!(months_of(&months, "/duration").unwrap(), Some(3));
        let forever: TermDurationInput =
            serde_json::from_value(json!({"type": "forever"})).unwrap();
        assert_eq!(months_of(&forever, "/duration").unwrap(), None);
        let days: TermDurationInput =
            serde_json::from_value(json!({"type": "days", "days": 30})).unwrap();
        let refused = months_of(&days, "/duration").unwrap_err();
        assert_eq!(refused.errors[0].path, "/duration");
        let long: TermDurationInput =
            serde_json::from_value(json!({"type": "months", "months": 121})).unwrap();
        assert_eq!(
            months_of(&long, "/duration").unwrap_err().errors[0].path,
            "/duration/months"
        );
    }

    #[test]
    fn a_check_names_a_coupon_by_id_or_code() {
        let id = CouponId::new();
        assert!(matches!(ask_of(&id.to_string()), CodeAsk::Id(found) if found == id));
        assert!(matches!(ask_of("WINTER20"), CodeAsk::Code("WINTER20")));
        let body: CheckCoupon = serde_json::from_value(json!({})).unwrap();
        assert!(refuse_beside_subscription(&body).is_ok());
        let both: CheckCoupon =
            serde_json::from_value(json!({"subscription": "sub_1", "plan": "growth"})).unwrap();
        assert_eq!(
            refuse_beside_subscription(&both).unwrap_err().errors[0].path,
            "/plan"
        );
    }
}
