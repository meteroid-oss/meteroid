//! The one check of a code and the one writer of its redemption (R-181, R-183): every path naming
//! a coupon, by its code or its id, resolves it here, checks it here and redeems it here, as an
//! application of the offer it gives (its own wrapper, or a catalog offer) naming the coupon.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, AppliedCouponId, BaseId, CheckoutSessionId, CouponId, CustomerId, OfferApplicationId,
    OfferGrantId, OfferId, PlanId, PlanVersionId, SubscriptionId, TenantId,
};
use diesel_models::PgConn;
use diesel_models::applied_coupons::{
    AppliedCouponDetailedRow, AppliedCouponRow, AppliedCouponRowNew,
};
use diesel_models::checkout_sessions::CheckoutSessionRow;
use diesel_models::coupons::CouponRow;
use diesel_models::offers::{OfferApplicationItemRow, OfferApplicationRow};
use diesel_models::query::coupons::CodeMatch;
use diesel_models::subscriptions::SubscriptionRow;
use diesel_models::trial_offers::TrialOfferRow;
use error_stack::Report;
use itertools::Itertools;

use super::apply::{
    DiscountStart, Owner, applied_event, insert_application_tx, item, materialize_started_tx,
    write_at_creation_tx,
};
use super::{catalog, db, invalid};
use crate::services::Services;
use crate::services::credit::coupon_grant::{CODE_ALREADY_REDEEMED, has_started};
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::{Coupon, CouponDiscount, CouponShape, CouponValidationError};
use meteroid_domain::eligibility::{self, CustomerFacts};
use meteroid_domain::errors::{NotApplicable, NotRedeemable, OfferRefusal, StoreError};
use meteroid_domain::offers::{GrantDefinition, GrantTarget, Offer, OfferGrant, OfferSource};
use meteroid_domain::trials::TrialEligibility;

/// A coupon asked for: by the code typed, or by its id.
#[derive(Debug, Clone, Copy)]
pub enum CodeAsk<'a> {
    Code(&'a str),
    Id(CouponId),
}

/// Where a code is redeemed, or checked before it is.
#[derive(Debug, Clone, Copy)]
pub enum CodeUse<'a> {
    /// A subscription created in the app or the APIs.
    Create,
    /// A checkout session before payment: `session` is left out of the checkouts holding the
    /// code; `subscription` is the one it activates, when it exists.
    Checkout {
        session: Option<CheckoutSessionId>,
        subscription: Option<SubscriptionId>,
    },
    Preview,
    /// A purchase link's own code: redeemable in every currency it sells in.
    PurchaseLink {
        currencies: &'a [String],
    },
    /// A buyer not yet a customer, as they described themselves (a purchase link).
    Buyer {
        facts: &'a CustomerFacts,
    },
    Running {
        subscription: SubscriptionId,
    },
    /// A paid checkout redeeming what it was charged with.
    Settlement,
    /// A signed quote's conversion.
    SignedQuote,
    /// A sandbox replay redeeming at `at`: the coupon existed then.
    Replay {
        at: DateTime<Utc>,
    },
}

impl CodeUse<'_> {
    /// Paid or signed as checked then: only the same code twice on a subscription is refused.
    fn as_agreed(&self) -> bool {
        matches!(self, CodeUse::Settlement | CodeUse::SignedQuote)
    }

    fn wording(&self) -> Wording {
        match self {
            CodeUse::Create
            | CodeUse::Settlement
            | CodeUse::SignedQuote
            | CodeUse::Replay { .. } => Wording::Creation,
            CodeUse::PurchaseLink { .. } => Wording::PurchaseLink,
            CodeUse::Checkout { .. }
            | CodeUse::Preview
            | CodeUse::Buyer { .. }
            | CodeUse::Running { .. } => Wording::Checkout,
        }
    }
}

/// The words a refusal is given in: each path keeps the ones its API answered before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wording {
    Creation,
    Checkout,
    PurchaseLink,
}

/// What a code is checked against. `customer`: their facts are read for its eligibility.
#[derive(Debug, Clone, Copy)]
pub struct CodeContext<'a> {
    pub tenant_id: TenantId,
    pub customer: Option<CustomerId>,
    pub plan: Option<(PlanId, PlanVersionId)>,
    pub add_on_ids: &'a [AddOnId],
    pub currency: Option<&'a str>,
    pub at: DateTime<Utc>,
    pub use_: CodeUse<'a>,
}

/// A code that may be redeemed, with the offer it gives: its own wrapper, or a catalog offer.
#[derive(Debug, Clone)]
pub struct CheckedCode {
    pub coupon: Coupon,
    pub offer: Offer,
}

/// Why a code is refused, in the words of the path asking; the coupon when it named one.
#[derive(Debug, Clone)]
pub struct CodeRefusal {
    pub refusal: OfferRefusal,
    pub message: String,
    pub coupon: Option<Box<Coupon>>,
}

impl CodeRefusal {
    pub fn report(&self) -> Report<StoreError> {
        self.refusal.report(self.message.clone())
    }
}

/// How a redemption's discounts and grants are dated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchoring {
    /// A subscription not started, or just created: from its start, discounts from its billing
    /// start (the free trial's end), as release 1 writes them (R-089).
    Created,
    /// A running subscription: from today, discounts from `discounts_from` (R-184).
    Running { discounts_from: NaiveDate },
}

pub struct Redemption<'a> {
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub checked: &'a CheckedCode,
    pub source: OfferSource,
    pub anchoring: Anchoring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redeemed {
    pub coupon_id: CouponId,
    pub application_id: OfferApplicationId,
    /// The code's own applied coupon; `None` for a code giving a catalog offer.
    pub applied_coupon_id: Option<AppliedCouponId>,
}

/// What each ask names among the tenant's coupons: a live coupon by its code (`CodeMatch`), any
/// coupon by its id but a grant's own row. Resolution only: nothing is checked.
pub(crate) async fn resolve_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    asks: &[CodeAsk<'_>],
) -> StoreResult<Vec<Result<Coupon, OfferRefusal>>> {
    let (named, rows) = named_rows_tx(conn, tenant_id, asks, false).await?;
    let coupons = scoped(conn, rows).await?;
    Ok(named
        .into_iter()
        .map(|named| named.map(|id| coupons[&id].clone()))
        .collect())
}

/// The coupons `codes` name as [`resolve_tx`] matches them, in order and without repeats; the
/// request refused, naming them, when a code names no live coupon or several, in the words API v1
/// and v2 answered before (`match_coupon_codes`).
pub(crate) async fn resolve_codes_or_refuse_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    codes: &[String],
) -> StoreResult<Vec<Coupon>> {
    if codes.is_empty() {
        return Ok(Vec::new());
    }
    let rows = db(CouponRow::candidates_by_codes(conn, tenant_id, codes).await)?;
    let ids = crate::repositories::coupons::match_coupon_codes(codes, &rows)?;
    let mut coupons = scoped(
        conn,
        rows.into_iter()
            .filter(|row| ids.contains(&row.id))
            .collect(),
    )
    .await?;
    Ok(ids.iter().filter_map(|id| coupons.remove(id)).collect())
}

/// Each ask checked for `ctx` (R-181), first failing check first; `lock`: a redemption's check,
/// the coupons locked in id order until its transaction ends. Nothing is written but the
/// wrapping of a discount coupon an older release created (its offer of its own).
pub(crate) async fn check_tx(
    conn: &mut PgConn,
    ctx: &CodeContext<'_>,
    asks: &[CodeAsk<'_>],
    lock: bool,
) -> StoreResult<Vec<Result<CheckedCode, OfferRefusal>>> {
    Ok(check_explained_tx(conn, ctx, asks, lock)
        .await?
        .into_iter()
        .map(|checked| checked.map_err(|refused| refused.refusal))
        .collect())
}

/// [`check_tx`] answering the first refusal as the path's error.
pub(crate) async fn check_or_refuse_tx(
    conn: &mut PgConn,
    ctx: &CodeContext<'_>,
    asks: &[CodeAsk<'_>],
    lock: bool,
) -> StoreResult<Vec<CheckedCode>> {
    check_explained_tx(conn, ctx, asks, lock)
        .await?
        .into_iter()
        .map(|checked| checked.map_err(|refused| refused.report()))
        .collect()
}

/// [`check_tx`] with each refusal's words and the coupon it named.
pub(crate) async fn check_explained_tx(
    conn: &mut PgConn,
    ctx: &CodeContext<'_>,
    asks: &[CodeAsk<'_>],
    lock: bool,
) -> StoreResult<Vec<Result<CheckedCode, CodeRefusal>>> {
    if asks.is_empty() {
        return Ok(Vec::new());
    }
    let tenant_id = ctx.tenant_id;
    let (named, rows) = named_rows_tx(conn, tenant_id, asks, lock).await?;
    let mut coupons = scoped(conn, rows).await?;
    let offers = offers_of_tx(conn, tenant_id, &mut coupons).await?;
    let mut facts = Facts::default();
    let mut checked: Vec<Result<CheckedCode, CodeRefusal>> = Vec::with_capacity(asks.len());
    for (ask, named) in asks.iter().zip(named) {
        let id = match named {
            Ok(id) => id,
            Err(refusal) => {
                checked.push(Err(CodeRefusal {
                    refusal,
                    message: unresolved_message(refusal, ask, ctx.use_.wording()),
                    coupon: None,
                }));
                continue;
            }
        };
        let coupon = &coupons[&id];
        let offer = coupon
            .offer_id
            .and_then(|offer_id| offers.get(&offer_id))
            .ok_or_else(|| invalid(format!("coupon {} gives no offer", coupon.id)))?;
        let earlier: Vec<&CheckedCode> = checked.iter().filter_map(|c| c.as_ref().ok()).collect();
        let outcome = check_one_tx(conn, ctx, coupon, offer, &earlier, &mut facts).await?;
        checked.push(match outcome {
            None => Ok(CheckedCode {
                coupon: coupon.clone(),
                offer: offer.clone(),
            }),
            Some((refusal, message)) => Err(CodeRefusal {
                refusal,
                message,
                coupon: Some(Box::new(coupon.clone())),
            }),
        });
    }
    Ok(checked)
}

/// What each ask names, and the rows named, locked when asked.
pub(super) async fn named_rows_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    asks: &[CodeAsk<'_>],
    lock: bool,
) -> StoreResult<(Vec<Result<CouponId, OfferRefusal>>, Vec<CouponRow>)> {
    let codes: Vec<String> = asks
        .iter()
        .filter_map(|ask| match ask {
            CodeAsk::Code(code) => Some((*code).to_owned()),
            CodeAsk::Id(_) => None,
        })
        .collect();
    let ids: Vec<CouponId> = asks
        .iter()
        .filter_map(|ask| match ask {
            CodeAsk::Id(id) => Some(*id),
            CodeAsk::Code(_) => None,
        })
        .unique()
        .collect();
    let candidates = if codes.is_empty() {
        Vec::new()
    } else {
        db(CouponRow::candidates_by_codes(conn, tenant_id, &codes).await)?
    };
    let by_id = if ids.is_empty() {
        Vec::new()
    } else {
        db(CouponRow::list_by_ids(conn, &ids, &tenant_id).await)?
    };
    let named: Vec<Result<CouponId, OfferRefusal>> = asks
        .iter()
        .map(|ask| match ask {
            CodeAsk::Code(code) => match CodeMatch::of(code, &candidates) {
                CodeMatch::Found(row) => Ok(row.id),
                CodeMatch::Unknown => Err(OfferRefusal::CodeUnknown),
                CodeMatch::Ambiguous => Err(OfferRefusal::CodeAmbiguous),
            },
            // A grant's own row is no code: it is redeemed through its offer only.
            CodeAsk::Id(id) => by_id
                .iter()
                .find(|row| row.id == *id)
                .filter(|row| {
                    !meteroid_domain::coupons::is_grant_code(
                        row.id,
                        row.code.as_deref().unwrap_or(""),
                    )
                })
                .map(|row| row.id)
                .ok_or(OfferRefusal::CodeUnknown),
        })
        .collect();
    let found: Vec<CouponId> = named
        .iter()
        .filter_map(|named| named.as_ref().ok().copied())
        .unique()
        .collect();
    let rows = if lock {
        db(CouponRow::list_by_ids_for_update(conn, &found, &tenant_id).await)?
    } else {
        candidates
            .into_iter()
            .chain(by_id)
            .filter(|row| found.contains(&row.id))
            .unique_by(|row| row.id)
            .collect()
    };
    // A row deleted between the lookup and the lock names nothing.
    let named = named
        .into_iter()
        .map(|named| {
            named.and_then(|id| {
                rows.iter()
                    .any(|row| row.id == id)
                    .then_some(id)
                    .ok_or(OfferRefusal::CodeUnknown)
            })
        })
        .collect();
    Ok((named, rows))
}

async fn scoped(conn: &mut PgConn, rows: Vec<CouponRow>) -> StoreResult<HashMap<CouponId, Coupon>> {
    Ok(crate::repositories::coupons::coupons_with_scope(conn, rows)
        .await?
        .into_iter()
        .map(|coupon| (coupon.id, coupon))
        .collect())
}

/// The offer each coupon gives, a discount coupon an older release created wrapped first.
async fn offers_of_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    coupons: &mut HashMap<CouponId, Coupon>,
) -> StoreResult<HashMap<OfferId, Offer>> {
    let unwrapped: Vec<CouponId> = coupons
        .values()
        .filter(|coupon| coupon.offer_id.is_none())
        .map(|coupon| coupon.id)
        .collect();
    if !unwrapped.is_empty() {
        for (coupon_id, offer_id) in
            catalog::offers_of_coupons_tx(conn, tenant_id, &unwrapped).await?
        {
            if let Some(coupon) = coupons.get_mut(&coupon_id) {
                coupon.offer_id = Some(offer_id);
            }
        }
    }
    let offer_ids: Vec<OfferId> = coupons
        .values()
        .filter_map(|c| c.offer_id)
        .unique()
        .collect();
    if offer_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = db(TrialOfferRow::list_by_ids(conn, &tenant_id, &offer_ids).await)?;
    Ok(catalog::offers_of_rows(conn, tenant_id, rows)
        .await?
        .into_iter()
        .map(|offer| (offer.id, offer))
        .collect())
}

/// What the checks of one call read once.
#[derive(Default)]
struct Facts {
    customer: Option<CustomerFacts>,
    plan: Option<crate::services::trials::PlanRef>,
    redeemed_on_subscription: Option<Vec<CouponId>>,
}

fn unresolved_message(refusal: OfferRefusal, ask: &CodeAsk<'_>, wording: Wording) -> String {
    match (ask, refusal, wording) {
        (CodeAsk::Id(id), _, _) => format!("coupon {id} not found"),
        (
            CodeAsk::Code(code),
            OfferRefusal::CodeAmbiguous,
            Wording::Creation | Wording::PurchaseLink,
        ) => {
            format!(
                "coupon codes matching several coupons that differ only in case, send the exact code: {}",
                code.trim()
            )
        }
        (CodeAsk::Code(code), OfferRefusal::CodeAmbiguous, Wording::Checkout) => format!(
            "Coupon code '{}' matches several coupons, enter it exactly as you were given it",
            code.trim()
        ),
        (CodeAsk::Code(code), _, Wording::Creation | Wording::PurchaseLink) => {
            format!("unknown coupon codes: {}", code.trim())
        }
        (CodeAsk::Code(code), _, Wording::Checkout) => {
            format!("Coupon code '{}' is not valid", code.trim())
        }
    }
}

/// Whether redeeming it is once per customer: not reusable, or giving credit (R19), its own or
/// its offer's.
fn once_per_customer(coupon: &Coupon, offer: &Offer) -> bool {
    !coupon.reusable
        || coupon.is_credit()
        || (coupon.shape() == CouponShape::Offer
            && offer
                .grants
                .iter()
                .any(|grant| matches!(grant.definition, GrantDefinition::Credit(_))))
}

/// The first check `coupon` fails for `ctx`, with its words; `earlier`: the codes of the same
/// call already checked, redeemed together.
async fn check_one_tx(
    conn: &mut PgConn,
    ctx: &CodeContext<'_>,
    coupon: &Coupon,
    offer: &Offer,
    earlier: &[&CheckedCode],
    facts: &mut Facts,
) -> StoreResult<Option<(OfferRefusal, String)>> {
    let tenant_id = ctx.tenant_id;
    let wording = ctx.use_.wording();
    let code = coupon.code.as_str();
    let at = ctx.at.naive_utc();
    let (session, subscription) = match ctx.use_ {
        CodeUse::Checkout {
            session,
            subscription,
        } => (session, subscription),
        CodeUse::Running { subscription } => (None, Some(subscription)),
        _ => (None, None),
    };
    let refused =
        |refusal: OfferRefusal, message: String| -> StoreResult<Option<(OfferRefusal, String)>> {
            Ok(Some((refusal, message)))
        };

    // The same code, or another giving the same offer, on one subscription (R-173).
    let already_applied = |what: &str| {
        let message = match wording {
            Wording::Checkout | Wording::PurchaseLink => {
                format!("Coupon {code} is already applied to this subscription")
            }
            Wording::Creation => {
                format!("coupon {code} {what} already applied to this subscription")
            }
        };
        (OfferRefusal::AlreadyApplied, message)
    };
    if earlier.iter().any(|c| c.coupon.id == coupon.id) {
        return Ok(Some(already_applied("is")));
    }
    if earlier.iter().any(|c| c.offer.id == offer.id) {
        return Ok(Some(already_applied("gives an offer")));
    }
    if let Some(subscription) = subscription {
        if db(OfferApplicationRow::find(conn, &tenant_id, subscription, offer.id).await)?.is_some()
        {
            return Ok(Some(already_applied("gives an offer")));
        }
        if facts.redeemed_on_subscription.is_none() {
            facts.redeemed_on_subscription = Some(
                db(AppliedCouponDetailedRow::list_by_subscription_id(conn, &subscription).await)?
                    .into_iter()
                    .map(|row| row.applied_coupon.coupon_id)
                    .collect(),
            );
        }
        if facts
            .redeemed_on_subscription
            .as_ref()
            .is_some_and(|redeemed| redeemed.contains(&coupon.id))
        {
            return Ok(Some(already_applied("is")));
        }
    }
    if ctx.use_.as_agreed() {
        return Ok(None);
    }

    // 1. Not redeemable now, whoever asks.
    let creation = |what: &str| format!("coupon {code} {what}");
    if !coupon.is_valid_yet(at)
        || matches!(ctx.use_, CodeUse::Replay { at: replayed } if coupon.created_at > replayed.naive_utc())
    {
        return refused(
            OfferRefusal::NotRedeemable(NotRedeemable::NotYetValid),
            CouponValidationError::NotYetValid.to_error_message(code),
        );
    }
    if coupon.is_expired(at) {
        return refused(
            OfferRefusal::NotRedeemable(NotRedeemable::Expired),
            match wording {
                Wording::Creation => creation("is expired"),
                _ => CouponValidationError::Expired.to_error_message(code),
            },
        );
    }
    if coupon.archived_at.is_some() {
        return refused(
            OfferRefusal::NotRedeemable(NotRedeemable::Archived),
            match wording {
                Wording::Creation => creation("is archived"),
                _ => CouponValidationError::Archived.to_error_message(code),
            },
        );
    }
    if coupon.disabled {
        return refused(
            OfferRefusal::NotRedeemable(NotRedeemable::Disabled),
            match wording {
                Wording::Creation => creation("is disabled"),
                _ => CouponValidationError::Disabled.to_error_message(code),
            },
        );
    }
    if coupon.shape() == CouponShape::Offer && (offer.archived_at.is_some() || !offer.standalone) {
        return refused(
            OfferRefusal::NotRedeemable(NotRedeemable::Archived),
            format!(
                "Coupon '{code}' gives the offer {}, which is archived",
                offer.name
            ),
        );
    }
    if let Some(limit) = coupon.redemption_limit {
        let held = db(CheckoutSessionRow::count_awaiting_payment_with_coupon(
            conn, tenant_id, coupon.id, None, session,
        )
        .await)?;
        if i64::from(coupon.redemption_count) + held >= i64::from(limit) {
            return refused(
                OfferRefusal::NotRedeemable(NotRedeemable::LimitReached),
                match wording {
                    Wording::Creation => creation("has reached its maximum redemptions"),
                    _ => CouponValidationError::RedemptionLimitReached.to_error_message(code),
                },
            );
        }
    }

    // 2. Already redeemed by the customer, when it is once per customer.
    if let Some(customer) = ctx.customer
        && once_per_customer(coupon, offer)
    {
        let redeemed =
            db(CouponRow::redeemed_by_customer(conn, tenant_id, customer, &[coupon.id]).await)?
                .contains(&coupon.id);
        let held = !redeemed
            && db(CheckoutSessionRow::count_awaiting_payment_with_coupon(
                conn,
                tenant_id,
                coupon.id,
                Some(customer),
                session,
            )
            .await)?
                > 0;
        if redeemed || held {
            let message = match wording {
                Wording::Creation => format!(
                    "coupon {code} is not reusable and has already been used by customer {customer}"
                ),
                // A credit code redeemed shows as the portal says it; one held, as the payment does.
                _ if redeemed && coupon.is_credit() => CODE_ALREADY_REDEEMED.to_string(),
                _ => format!("Coupon {code} has already been used by this customer"),
            };
            return refused(OfferRefusal::CodeAlreadyRedeemed, message);
        }
    }

    // 3. Who the customer is, once known.
    if let Some(rule) = coupon.eligibility.as_ref() {
        let customer_facts = match ctx.use_ {
            CodeUse::Buyer { facts } => Some(facts),
            _ => match ctx.customer {
                Some(customer) => {
                    if facts.customer.is_none() {
                        let row = db(diesel_models::customers::CustomerRow::find_by_id(
                            conn, &customer, &tenant_id,
                        )
                        .await)?;
                        let customer: meteroid_domain::Customer = row.try_into()?;
                        facts.customer = Some(CustomerFacts::of(&customer));
                    }
                    facts.customer.as_ref()
                }
                None => None,
            },
        };
        if let Some(customer_facts) = customer_facts
            && let Err(why) = eligibility::check(rule, customer_facts)
        {
            return refused(OfferRefusal::NotEligible, why.message());
        }
    }

    // 4. Not for this subscription: its plan and add-ons, its currencies, a running one.
    if let Some((plan_id, _)) = ctx.plan
        && !coupon.applies_to(Some(plan_id), ctx.add_on_ids)
    {
        let reason = if coupon.add_on_ids.is_empty() {
            NotApplicable::Plan
        } else {
            NotApplicable::AddOns
        };
        return refused(
            OfferRefusal::NotApplicable(reason),
            format!("Coupon {code} cannot be applied to this plan"),
        );
    }
    let currencies: Vec<&str> = match ctx.use_ {
        CodeUse::PurchaseLink { currencies } if !currencies.is_empty() => {
            currencies.iter().map(String::as_str).collect()
        }
        _ => ctx.currency.into_iter().collect(),
    };
    for currency in currencies {
        if let Some((reason, message)) = unpayable_in(coupon, offer, currency, wording) {
            return refused(OfferRefusal::NotApplicable(reason), message);
        }
    }
    if matches!(ctx.use_, CodeUse::Running { .. }) && offer.trial.is_some() {
        return refused(
            OfferRefusal::NotApplicable(NotApplicable::Trial),
            format!(
                "Coupon '{code}' gives the offer {}, whose trial is given when a subscription is created",
                offer.name
            ),
        );
    }

    // 5. The offer once per customer (R-173); wrappers give theirs to anyone.
    if offer.eligibility != TrialEligibility::None
        && let (Some(customer), Some((_, version))) = (ctx.customer, ctx.plan)
    {
        if facts.plan.is_none() {
            facts.plan = Some(
                crate::services::trials::PlanRef::of_version_tx(conn, tenant_id, version).await?,
            );
        }
        if let Some(plan) = facts.plan.as_ref()
            && super::resolve::given_tx(conn, tenant_id, customer, offer, plan).await?
        {
            return refused(
                OfferRefusal::AlreadyGiven,
                format!("the customer has already had this offer ({})", offer.name),
            );
        }
    }
    Ok(None)
}

/// Why the coupon cannot be redeemed in `currency`, if it cannot: a fixed discount or credit with
/// no amount there; for a code giving an offer, one of its grants (R-189).
fn unpayable_in(
    coupon: &Coupon,
    offer: &Offer,
    currency: &str,
    wording: Wording,
) -> Option<(NotApplicable, String)> {
    let code = coupon.code.as_str();
    match &coupon.discount {
        Some(CouponDiscount::Fixed { .. }) if coupon.amount_in(currency).is_none() => {
            Some((
                NotApplicable::NoAmountIn,
                match wording {
                    Wording::PurchaseLink => format!(
                        "Coupon '{code}' has no amount in {currency}, a currency the link sells in: add one to the coupon"
                    ),
                    _ => CouponValidationError::NoAmountIn(currency.to_owned())
                        .to_error_message(code),
                },
            ))
        }
        Some(CouponDiscount::Credit { currency: own, .. })
            if coupon.amount_in(currency).is_none() =>
        {
            Some((
            NotApplicable::Currency,
            CouponValidationError::CurrencyMismatch {
                coupon_currency: own.clone(),
                expected: currency.to_owned(),
            }
            .to_error_message(code),
            ))
        }
        Some(_) => None,
        None => offer.grants.iter().find_map(|grant| {
            super::resolve::not_givable_in(grant, currency).map(|reason| {
                let message = match (&grant.definition, reason) {
                    (GrantDefinition::Credit(_), _) => format!(
                        "Coupon '{code}' gives credit with no amount in {currency}, the subscription's currency"
                    ),
                    _ => format!(
                        "Coupon '{code}' gives a fixed discount with no amount in {currency}"
                    ),
                };
                (reason, message)
            })
        }),
    }
}

/// Each code redeemed (R-183), in the caller's transaction, after its check under the coupons'
/// lock: counted, written as an application of its offer naming it (its own applied coupon for
/// a discount coupon, its offer's grants for a code giving one), `offer.applied` sent, and what
/// a started subscription gets given at once.
pub(in crate::services) async fn redeem_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    redemptions: &[Redemption<'_>],
    at: DateTime<Utc>,
) -> StoreResult<Vec<Redeemed>> {
    if redemptions.is_empty() {
        return Ok(Vec::new());
    }
    let controls = &*services.store.hooks.credit;
    for (coupon_id, count) in redemptions.iter().counts_by(|r| r.checked.coupon.id) {
        db(CouponRow::inc_redemption_count(
            conn,
            coupon_id,
            i32::try_from(count).unwrap_or(i32::MAX),
        )
        .await)?;
    }
    let coupon_ids: Vec<CouponId> = redemptions
        .iter()
        .map(|r| r.checked.coupon.id)
        .unique()
        .collect();
    db(CouponRow::update_last_redemption_at(conn, &coupon_ids, at.naive_utc()).await)?;

    let mut redeemed = Vec::with_capacity(redemptions.len());
    let mut events = Vec::with_capacity(redemptions.len());
    let mut started: Vec<(TenantId, SubscriptionId)> = Vec::new();
    for redemption in redemptions {
        let row = db(SubscriptionRow::get_subscription_by_id(
            conn,
            &redemption.tenant_id,
            redemption.subscription_id,
        )
        .await)?;
        let timezone_history = row.timezone_history()?;
        let row = row.subscription;
        let owner = Owner {
            id: row.id,
            tenant_id: row.tenant_id,
            customer_id: row.customer_id,
            current_period_start: row.current_period_start,
            billing_day_anchor: row.billing_day_anchor.max(0) as u32,
            timezone_history: timezone_history.clone(),
        };
        let (start_on, billing_start_on, discounts) = match redemption.anchoring {
            Anchoring::Created => {
                let billing_start = row.billing_start_date.unwrap_or(row.start_date);
                let billing_start_on =
                    match crate::services::trials::trial_of_tx(conn, row.id).await? {
                        Some(trial) if trial.free => trial.until.max(billing_start),
                        _ => billing_start,
                    };
                (
                    row.start_date,
                    billing_start_on,
                    DiscountStart::BillingStart,
                )
            }
            Anchoring::Running { discounts_from } => (
                timezone_history.day_of(at),
                discounts_from,
                DiscountStart::From(discounts_from),
            ),
        };
        let coupon = &redemption.checked.coupon;
        let offer = &redemption.checked.offer;
        let already_applied = || {
            OfferRefusal::AlreadyApplied.report(format!(
                "Coupon {} is already applied to this subscription",
                coupon.code
            ))
        };
        let (application, applied_coupon_id) = match coupon.shape() {
            CouponShape::Offer => {
                let grants: Vec<OfferGrant> = offer
                    .grants
                    .iter()
                    .filter(|grant| match super::resolve::not_givable_in(grant, &row.currency) {
                        Some(reason) => {
                            log::warn!(
                                "grant {} of offer {} not given to subscription {} by coupon {}: {reason:?} in {}",
                                grant.id,
                                offer.id,
                                row.id,
                                coupon.id,
                                row.currency
                            );
                            false
                        }
                        None => true,
                    })
                    .cloned()
                    .collect();
                let grant_ids: Vec<OfferGrantId> = grants.iter().map(|grant| grant.id).collect();
                let application = insert_application_tx(
                    conn,
                    actor,
                    owner.clone(),
                    offer.id,
                    Some(coupon.id),
                    redemption.source,
                    &grant_ids,
                    start_on,
                    billing_start_on,
                    at.naive_utc(),
                )
                .await?
                .ok_or_else(already_applied)?;
                write_at_creation_tx(
                    services,
                    conn,
                    actor,
                    owner,
                    &application,
                    &grants,
                    discounts,
                )
                .await?;
                (application, None)
            }
            CouponShape::Discount | CouponShape::GrantDefinition => {
                // Credit never discounts: it keeps no day its discounts start from.
                let (effective_from, discounts_from) = match discounts {
                    DiscountStart::BillingStart => (
                        crate::services::subscriptions::coupon_months_from(
                            billing_start_on,
                            row.current_period_start,
                            row.billing_day_anchor.max(0) as u32,
                        ),
                        None,
                    ),
                    DiscountStart::From(day) => (day, (!coupon.is_credit()).then_some(day)),
                };
                let applied = AppliedCouponRowNew {
                    id: AppliedCouponId::new(),
                    coupon_id: coupon.id,
                    customer_id: row.customer_id,
                    subscription_id: row.id,
                    is_active: true,
                    applied_amount: None,
                    applied_count: None,
                    last_applied_at: None,
                    effective_from,
                    discounts_from,
                    discounts_until: None,
                };
                db(AppliedCouponRow::insert_batch(conn, vec![&applied]).await)?;
                // It bills its fixed amount and add-on scope as they are now, whatever edits follow.
                db(AppliedCouponRow::snapshot_terms(conn, &[applied.id]).await)?;
                crate::services::credit::coupon_grant::mint_coupon_credit_tx(
                    conn,
                    controls,
                    redemption.tenant_id,
                    &[&applied],
                    at,
                )
                .await?;
                let given: Vec<&OfferGrant> = offer
                    .grants
                    .iter()
                    .filter(|grant| grant.coupon_id == Some(coupon.id))
                    .collect();
                let application = insert_application_tx(
                    conn,
                    actor,
                    owner,
                    offer.id,
                    Some(coupon.id),
                    redemption.source,
                    &given.iter().map(|grant| grant.id).collect::<Vec<_>>(),
                    start_on,
                    billing_start_on,
                    at.naive_utc(),
                )
                .await?
                .ok_or_else(already_applied)?;
                let items: Vec<OfferApplicationItemRow> = given
                    .iter()
                    .map(|grant| {
                        item(
                            &application,
                            grant.id,
                            GrantTarget::AppliedCoupon(applied.id),
                            grant.window.ends_at(
                                &timezone_history,
                                grant.kind(),
                                application.start_on,
                                application.billing_start_on,
                                None,
                            ),
                        )
                    })
                    .collect();
                db(OfferApplicationItemRow::insert_batch(conn, &items).await)?;
                (application, Some(applied.id))
            }
        };
        events.push(applied_event(&application));
        if has_started(&row) && !started.contains(&(row.tenant_id, row.id)) {
            started.push((row.tenant_id, row.id));
        }
        redeemed.push(Redeemed {
            coupon_id: coupon.id,
            application_id: application.id,
            applied_coupon_id,
        });
    }
    crate::repositories::outbox::publish_outbox_events_tx(conn, events).await?;
    for (tenant_id, subscription_id) in started {
        materialize_started_tx(services, conn, tenant_id, subscription_id, at).await?;
    }
    Ok(redeemed)
}

/// The codes `asks` checked (lock) and redeemed on a subscription just created or not started
/// (`Anchoring::Created`), as `use_` redeems them; source `COUPON`.
#[allow(clippy::too_many_arguments)]
pub(in crate::services) async fn redeem_on_created_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    ctx: &CodeContext<'_>,
    subscription_id: SubscriptionId,
    asks: &[CodeAsk<'_>],
    at: DateTime<Utc>,
) -> StoreResult<Vec<(CheckedCode, Redeemed)>> {
    let checked = check_or_refuse_tx(conn, ctx, asks, true).await?;
    let redeemed = {
        let redemptions: Vec<Redemption<'_>> = checked
            .iter()
            .map(|one| Redemption {
                subscription_id,
                tenant_id: ctx.tenant_id,
                checked: one,
                source: OfferSource::Coupon,
                anchoring: Anchoring::Created,
            })
            .collect();
        redeem_tx(services, conn, actor, &redemptions, at).await?
    };
    Ok(checked.into_iter().zip(redeemed).collect())
}

/// The coupons of `subscription_id` already redeemed there: an applied coupon of its own, or an
/// application naming it. A replayed settlement redeems none of them again.
pub(crate) async fn redeemed_on_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<HashSet<CouponId>> {
    let mut redeemed: HashSet<CouponId> =
        db(AppliedCouponDetailedRow::list_by_subscription_id(conn, &subscription_id).await)?
            .into_iter()
            .map(|row| row.applied_coupon.coupon_id)
            .collect();
    redeemed.extend(
        db(OfferApplicationRow::list_by_subscriptions(conn, &tenant_id, &[subscription_id]).await)?
            .into_iter()
            .filter(|application| application.withdrawn_at.is_none())
            .filter_map(|application| application.coupon_id),
    );
    Ok(redeemed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_and_signed_redemptions_skip_the_checks_of_the_moment() {
        assert!(CodeUse::Settlement.as_agreed());
        assert!(CodeUse::SignedQuote.as_agreed());
        assert!(!CodeUse::Create.as_agreed());
        assert!(!CodeUse::Preview.as_agreed());
        assert_eq!(CodeUse::Create.wording(), Wording::Creation);
        assert_eq!(CodeUse::Preview.wording(), Wording::Checkout);
        assert_eq!(
            CodeUse::PurchaseLink { currencies: &[] }.wording(),
            Wording::PurchaseLink
        );
    }

    #[test]
    fn an_unresolved_code_reads_as_its_path_answered_it() {
        let code = CodeAsk::Code(" nope ");
        assert_eq!(
            unresolved_message(OfferRefusal::CodeUnknown, &code, Wording::Checkout),
            "Coupon code 'nope' is not valid"
        );
        assert_eq!(
            unresolved_message(OfferRefusal::CodeUnknown, &code, Wording::Creation),
            "unknown coupon codes: nope"
        );
        assert_eq!(
            unresolved_message(OfferRefusal::CodeAmbiguous, &code, Wording::Checkout),
            "Coupon code 'nope' matches several coupons, enter it exactly as you were given it"
        );
    }
}
