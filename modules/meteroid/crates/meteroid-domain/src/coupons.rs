use crate::eligibility::Eligibility;
use crate::errors::{StoreError, StoreErrorReport};
use crate::json_value_serde;
use crate::{ChargeKind, CouponLineItem};
use chrono::{Months, NaiveDate, NaiveDateTime};
use common_domain::ids::{AddOnId, BaseId, CouponId, OfferId, PlanId, ProductId, TenantId};
use diesel_models::coupons::{
    CouponFilter as CouponFilterDb, CouponRow, CouponRowNew, CouponRowPatch, CouponStatusRowPatch,
};
use error_stack::Report;
use o2o::o2o;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Coupon {
    pub id: CouponId,
    pub code: String,
    pub description: String,
    pub tenant_id: TenantId,
    /// `None`: the code gives its catalog offer (`offer_id`), never applied itself (R-182).
    pub discount: Option<CouponDiscount>,
    pub expires_at: Option<NaiveDateTime>,
    pub redemption_limit: Option<i32>, // max number of subscriptions it can be applied to
    /// Invoices it discounts on a subscription: what coupons made before `duration_months` count.
    pub recurring_value: Option<i32>,
    /// Discounts the billing periods starting within this many months of the first paid period;
    /// neither this nor `recurring_value`: forever. A redemption keeps the months it was made with.
    pub duration_months: Option<i32>,
    pub reusable: bool, // can it be applied to multiple subscriptions of the same customer
    pub disabled: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub last_redemption_at: Option<NaiveDateTime>,
    pub archived_at: Option<NaiveDateTime>,
    pub redemption_count: i32,
    pub plan_ids: Vec<PlanId>, // restrict coupon to specific plans (empty = all plans)
    /// Redeemable with these add-ons too; neither these nor `plan_ids`: anything.
    pub add_on_ids: Vec<AddOnId>,
    /// Who may redeem it; `None`: anyone with the code.
    pub eligibility: Option<Eligibility>,
    /// Not redeemable before.
    pub valid_from: Option<NaiveDateTime>,
    /// A fixed discount or credit in currencies other than its own, by ISO 4217 code.
    pub fixed_amounts: BTreeMap<String, Decimal>,
    /// The offer the code gives (ADR 0019): its own wrapper, or the catalog offer of a code
    /// without a discount; `None` for a grant's definition, or one not wrapped yet.
    pub offer_id: Option<OfferId>,
    /// The charges it discounts, within its add-ons and periods (R-214).
    pub charges: CouponCharges,
}

/// The charges a coupon discounts (R-214): every one, those of some kinds ("fixed fees only"),
/// or those of some products. Its redemptions keep the scope they were made with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CouponCharges {
    #[default]
    All,
    Kinds(Vec<ChargeKind>),
    Products(Vec<ProductId>),
}

type ChargeColumns = (Option<Vec<Option<String>>>, Option<Vec<Option<ProductId>>>);

impl CouponCharges {
    /// Sorted, without repeats; an empty list is every charge.
    pub fn normalized(self) -> Self {
        match self {
            CouponCharges::Kinds(mut kinds) => {
                kinds.sort();
                kinds.dedup();
                if kinds.is_empty() {
                    CouponCharges::All
                } else {
                    CouponCharges::Kinds(kinds)
                }
            }
            CouponCharges::Products(mut products) => {
                products.sort();
                products.dedup();
                if products.is_empty() {
                    CouponCharges::All
                } else {
                    CouponCharges::Products(products)
                }
            }
            CouponCharges::All => CouponCharges::All,
        }
    }

    pub fn is_all(&self) -> bool {
        *self == CouponCharges::All
    }

    pub fn from_columns(
        kinds: Option<Vec<Option<String>>>,
        products: Option<Vec<Option<ProductId>>>,
    ) -> Result<Self, Report<StoreError>> {
        if let Some(kinds) = kinds {
            let kinds = kinds
                .into_iter()
                .flatten()
                .map(|kind| {
                    ChargeKind::from_db(&kind).ok_or_else(|| {
                        Report::new(StoreError::InvalidArgument(format!(
                            "unknown charge kind {kind}"
                        )))
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(CouponCharges::Kinds(kinds).normalized());
        }
        Ok(match products {
            Some(products) => {
                CouponCharges::Products(products.into_iter().flatten().collect()).normalized()
            }
            None => CouponCharges::All,
        })
    }

    pub fn to_columns(&self) -> ChargeColumns {
        match self {
            CouponCharges::All => (None, None),
            CouponCharges::Kinds(kinds) => (
                Some(
                    kinds
                        .iter()
                        .map(|kind| Some(kind.as_db().to_owned()))
                        .collect(),
                ),
                None,
            ),
            CouponCharges::Products(products) => {
                (None, Some(products.iter().copied().map(Some).collect()))
            }
        }
    }

    pub fn to_core(&self) -> billing_core::assembly::discount::Charges {
        use billing_core::assembly::discount::Charges;
        match self {
            CouponCharges::All => Charges::All,
            CouponCharges::Kinds(kinds) => {
                Charges::Kinds(kinds.iter().copied().map(Into::into).collect())
            }
            CouponCharges::Products(products) => Charges::Products(products.clone()),
        }
    }
}

/// What a coupon row is (ADR 0019 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CouponShape {
    /// A code with its own discount or credit: its redemption is an applied coupon of itself.
    Discount,
    /// An offer grant's own row: no code anyone redeems.
    GrantDefinition,
    /// A code giving a catalog offer, whose grants write their own rows.
    Offer,
}

/// Validation error for coupon usage
#[derive(Debug, Clone)]
pub enum CouponValidationError {
    NotYetValid,
    Expired,
    Archived,
    Disabled,
    RedemptionLimitReached,
    CurrencyMismatch {
        coupon_currency: String,
        expected: String,
    },
    /// A fixed discount with no amount in the subscription's currency.
    NoAmountIn(String),
}

impl CouponValidationError {
    pub fn to_error_message(&self, coupon_code: &str) -> String {
        match self {
            CouponValidationError::NotYetValid => {
                format!("Coupon '{}' is not valid yet", coupon_code)
            }
            CouponValidationError::Expired => {
                format!("Coupon '{}' has expired", coupon_code)
            }
            CouponValidationError::Archived => {
                format!("Coupon '{}' is no longer available", coupon_code)
            }
            CouponValidationError::Disabled => {
                format!("Coupon '{}' is disabled", coupon_code)
            }
            CouponValidationError::RedemptionLimitReached => {
                format!("Coupon '{}' has reached its redemption limit", coupon_code)
            }
            CouponValidationError::CurrencyMismatch {
                coupon_currency,
                expected,
            } => {
                format!(
                    "Coupon '{}' currency ({}) does not match subscription currency ({})",
                    coupon_code, coupon_currency, expected
                )
            }
            CouponValidationError::NoAmountIn(currency) => {
                format!(
                    "Coupon '{}' has no amount in {}, the subscription's currency",
                    coupon_code, currency
                )
            }
        }
    }
}

/// How long a coupon discounts a subscription it is redeemed on, Stripe's way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CouponDuration {
    Forever,
    /// The billing periods starting within this many months of the first paid period.
    Months(u32),
    /// The first invoices: how coupons made before durations in months count, kept as they are.
    Invoices(u32),
}

impl CouponDuration {
    /// `duration_months` before `recurring_value`; a count below one is none.
    pub fn of(recurring_value: Option<i32>, duration_months: Option<i32>) -> Self {
        let positive = |n: i32| u32::try_from(n).unwrap_or(0);
        match (duration_months, recurring_value) {
            (Some(months), _) => CouponDuration::Months(positive(months)),
            (None, Some(invoices)) => CouponDuration::Invoices(positive(invoices)),
            (None, None) => CouponDuration::Forever,
        }
    }
}

/// The code of an offer grant's own coupon row (ADR 0019): derived from its id, so no code typed
/// or created through the coupon APIs is ever one.
pub fn grant_code(id: CouponId) -> String {
    format!("_grant_{}", id.as_uuid().simple())
}

/// Whether `code` is the coupon `id`'s grant code: read as the grant, never as a coupon.
pub fn is_grant_code(id: CouponId, code: &str) -> bool {
    code == grant_code(id)
}

impl Coupon {
    /// An offer grant's own coupon row: shown as its grant, by its offer's name.
    pub fn is_grant_definition(&self) -> bool {
        is_grant_code(self.id, &self.code)
    }

    pub fn shape(&self) -> CouponShape {
        if self.discount.is_none() {
            CouponShape::Offer
        } else if self.is_grant_definition() {
            CouponShape::GrantDefinition
        } else {
            CouponShape::Discount
        }
    }

    pub fn is_credit(&self) -> bool {
        self.discount
            .as_ref()
            .is_some_and(CouponDiscount::is_credit)
    }

    /// How an invoice or a checkout names it: a grant's by its offer, a code by itself.
    pub fn display_label(&self) -> &str {
        if self.is_grant_definition() && !self.description.is_empty() {
            &self.description
        } else {
            &self.code
        }
    }

    pub fn duration(&self) -> CouponDuration {
        CouponDuration::of(self.recurring_value, self.duration_months)
    }

    pub fn is_infinite(&self) -> bool {
        self.duration() == CouponDuration::Forever
    }

    /// Its months counted from `months_from`, the first paid period's start, the day they end: it
    /// discounts the periods starting before it. None unless it lasts months.
    pub fn lasts_until(&self, months_from: NaiveDate) -> Option<NaiveDate> {
        match self.duration() {
            CouponDuration::Months(months) => Some(
                months_from
                    .checked_add_months(Months::new(months))
                    .unwrap_or(NaiveDate::MAX),
            ),
            CouponDuration::Forever | CouponDuration::Invoices(_) => None,
        }
    }

    pub fn is_expired(&self, now: NaiveDateTime) -> bool {
        self.expires_at.is_some_and(|x| x <= now)
    }

    pub fn currency(&self) -> Option<&str> {
        self.discount.as_ref().and_then(CouponDiscount::currency)
    }

    pub fn is_valid_yet(&self, now: NaiveDateTime) -> bool {
        self.valid_from.is_none_or(|from| from <= now)
    }

    /// The amount a fixed discount takes off, or credit funds, in `currency`, if it has one there.
    pub fn amount_in(&self, currency: &str) -> Option<Decimal> {
        match &self.discount {
            Some(
                CouponDiscount::Fixed {
                    currency: own,
                    amount,
                }
                | CouponDiscount::Credit {
                    currency: own,
                    amount,
                    ..
                },
            ) if own == currency => Some(*amount),
            Some(CouponDiscount::Fixed { .. } | CouponDiscount::Credit { .. }) => {
                self.fixed_amounts.get(currency).copied()
            }
            _ => None,
        }
    }

    /// The discount as a subscription in `currency` gets it: a fixed one or credit in its amount
    /// there. One with no amount there is left as it is, in a currency no invoice of it bills in.
    /// `None` for a code giving an offer.
    pub fn discount_in(&self, currency: &str) -> Option<CouponDiscount> {
        let discount = self.discount.as_ref()?;
        Some(match (discount, self.amount_in(currency)) {
            (CouponDiscount::Fixed { .. }, Some(amount)) => CouponDiscount::Fixed {
                currency: currency.to_owned(),
                amount,
            },
            (
                CouponDiscount::Credit {
                    expires_in_days,
                    scope,
                    ..
                },
                Some(amount),
            ) => CouponDiscount::Credit {
                currency: currency.to_owned(),
                amount,
                expires_in_days: *expires_in_days,
                scope: *scope,
            },
            (discount, _) => discount.clone(),
        })
    }

    /// Whether a subscription to `plan_id` with `add_on_ids` may redeem it.
    pub fn applies_to(&self, plan_id: Option<PlanId>, add_on_ids: &[AddOnId]) -> bool {
        if self.plan_ids.is_empty() && self.add_on_ids.is_empty() {
            return true;
        }
        plan_id.is_some_and(|plan_id| self.plan_ids.contains(&plan_id))
            || add_on_ids.iter().any(|id| self.add_on_ids.contains(id))
    }

    /// The add-ons whose lines alone it discounts on a subscription to `plan_id`; `None`: the
    /// whole invoice, as when unscoped, scoped to plans only, or to that plan.
    pub fn discounted_add_ons(&self, plan_id: Option<PlanId>) -> Option<&[AddOnId]> {
        let on_its_plan = plan_id.is_some_and(|plan_id| self.plan_ids.contains(&plan_id));
        (!self.add_on_ids.is_empty() && !on_its_plan).then_some(self.add_on_ids.as_slice())
    }

    /// The coupon as a redemption bills it: the fixed amount, the add-ons and the charges it
    /// discounts as they were when it was redeemed (`None` amount: read the coupon; `None`
    /// add-ons: all).
    pub fn as_redeemed(
        mut self,
        fixed: Option<(String, Decimal)>,
        add_on_ids: Option<Vec<AddOnId>>,
        charges: CouponCharges,
    ) -> Self {
        if let Some((currency, amount)) = fixed
            && self.discount.as_ref().is_some_and(|d| !d.is_credit())
        {
            self.discount = Some(CouponDiscount::Fixed { currency, amount });
            self.fixed_amounts = BTreeMap::new();
        }
        self.plan_ids = Vec::new();
        self.add_on_ids = add_on_ids.unwrap_or_default();
        self.charges = charges;
        self
    }

    /// Validates that a coupon can be used for a new subscription.
    /// This performs all standard validation checks:
    /// - Not expired
    /// - Not archived
    /// - Not disabled
    /// - Redemption limit not reached
    /// - Valid already (`valid_from`)
    /// - Currency compatible: a fixed discount has an amount in it, a credit is in it
    ///
    /// Note: This does NOT check the `reusable` flag (whether the same customer
    /// can use the coupon multiple times). That check requires a database lookup
    /// and should be done separately when needed.
    pub fn validate_for_use(
        &self,
        subscription_currency: &str,
    ) -> Result<(), CouponValidationError> {
        self.validate_for_use_at(common_clock::now().naive_utc(), subscription_currency)
    }

    /// `validate_for_use` as of `now`.
    pub fn validate_for_use_at(
        &self,
        now: NaiveDateTime,
        subscription_currency: &str,
    ) -> Result<(), CouponValidationError> {
        if !self.is_valid_yet(now) {
            return Err(CouponValidationError::NotYetValid);
        }

        if self.is_expired(now) {
            return Err(CouponValidationError::Expired);
        }

        if self.archived_at.is_some() {
            return Err(CouponValidationError::Archived);
        }

        if self.disabled {
            return Err(CouponValidationError::Disabled);
        }

        if let Some(limit) = self.redemption_limit
            && self.redemption_count >= limit
        {
            return Err(CouponValidationError::RedemptionLimitReached);
        }

        if matches!(self.discount, Some(CouponDiscount::Fixed { .. })) {
            if self.amount_in(subscription_currency).is_none() {
                return Err(CouponValidationError::NoAmountIn(
                    subscription_currency.to_string(),
                ));
            }
        } else if let Some(coupon_currency) = self.currency()
            && self.amount_in(subscription_currency).is_none()
        {
            return Err(CouponValidationError::CurrencyMismatch {
                coupon_currency: coupon_currency.to_string(),
                expected: subscription_currency.to_string(),
            });
        }

        Ok(())
    }

    /// Validates the coupon and returns an error message suitable for API responses.
    pub fn validate_for_use_with_message(&self, subscription_currency: &str) -> Result<(), String> {
        self.validate_for_use(subscription_currency)
            .map_err(|e| e.to_error_message(&self.code))
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum CouponDiscount {
    Percentage(Decimal),
    Fixed {
        currency: String,
        amount: Decimal,
    },
    /// Promotional credit funded when the subscription it is redeemed on starts; never an invoice
    /// discount. Redeemed at most once per customer, whatever the coupon's `reusable`.
    Credit {
        currency: String,
        amount: Decimal,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_in_days: Option<u32>,
        #[serde(default)]
        scope: CouponCreditScope,
    },
}

json_value_serde!(CouponDiscount);

/// Which charges a promotional credit coupon's credit pays: any of the customer's, or only those
/// of the subscription it is redeemed on (ending with it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CouponCreditScope {
    #[default]
    Customer,
    Subscription,
}

/// Longest term of promo credit, so its expiry always resolves.
pub const MAX_COUPON_CREDIT_DAYS: u32 = 3_660;

impl CouponDiscount {
    pub fn currency(&self) -> Option<&str> {
        match self {
            CouponDiscount::Fixed { currency, .. } | CouponDiscount::Credit { currency, .. } => {
                Some(currency)
            }
            CouponDiscount::Percentage(_) => None,
        }
    }

    pub fn is_credit(&self) -> bool {
        matches!(self, CouponDiscount::Credit { .. })
    }

    /// The credit a redemption funds, in minor units of its currency.
    pub fn credit_minor(&self) -> Option<i64> {
        let CouponDiscount::Credit {
            currency, amount, ..
        } = self
        else {
            return None;
        };
        let precision = crate::constants::Currencies::resolve_currency_precision(currency)?;
        let minor = amount.checked_mul(Decimal::from(10_i64.checked_pow(u32::from(precision))?))?;
        if minor.fract() != Decimal::ZERO {
            return None;
        }
        i64::try_from(minor).ok()
    }

    /// A percentage and a fixed amount are checked where they are parsed; a fixed discount's
    /// currency here, as invoices read its amount at that currency's exponent (R-001).
    pub fn validate(&self) -> Result<(), StoreError> {
        let invalid = |message: &str| Err(StoreError::InvalidArgument(message.to_owned()));
        match self {
            CouponDiscount::Percentage(_) => {}
            CouponDiscount::Fixed { currency, .. } => {
                if crate::constants::Currencies::resolve_currency_precision(currency).is_none() {
                    return invalid("a fixed discount must be in a supported currency");
                }
                if currency.trim() != currency || currency.to_uppercase() != *currency {
                    return invalid(
                        "a fixed discount's currency must be an uppercase ISO 4217 code",
                    );
                }
            }
            CouponDiscount::Credit {
                currency,
                amount,
                expires_in_days,
                ..
            } => {
                if crate::constants::Currencies::resolve_currency_precision(currency).is_none() {
                    return invalid("promotional credit must be in a supported currency");
                }
                if currency.trim() != currency || currency.to_uppercase() != *currency {
                    return invalid(
                        "promotional credit currency must be an uppercase ISO 4217 code",
                    );
                }
                if *amount <= Decimal::ZERO {
                    return invalid("promotional credit must be a positive amount");
                }
                if self.credit_minor().is_none() {
                    return invalid(
                        "promotional credit has more decimal places than its currency allows",
                    );
                }
                if expires_in_days.is_some_and(|days| !(1..=MAX_COUPON_CREDIT_DAYS).contains(&days))
                {
                    return invalid(
                        "promotional credit must expire 1 to 3660 days after redemption",
                    );
                }
            }
        }
        Ok(())
    }
}

impl TryInto<Coupon> for CouponRow {
    type Error = Report<StoreError>;

    fn try_into(self) -> Result<Coupon, Self::Error> {
        let discount: Option<CouponDiscount> = self
            .discount
            .map(std::convert::TryInto::try_into)
            .transpose()?;

        Ok(Coupon {
            id: self.id,
            code: self.code.unwrap_or_default(),
            description: self.description,
            tenant_id: self.tenant_id,
            discount,
            expires_at: self.expires_at,
            redemption_limit: self.redemption_limit,
            recurring_value: self.recurring_value,
            duration_months: self.duration_months,
            reusable: self.reusable,
            disabled: self.disabled,
            created_at: self.created_at,
            updated_at: self.updated_at,
            last_redemption_at: self.last_redemption_at,
            archived_at: self.archived_at,
            redemption_count: self.redemption_count,
            plan_ids: Vec::new(), // populated separately from coupon_plan table
            add_on_ids: Vec::new(), // populated separately from coupon_add_on table
            eligibility: Eligibility::from_row(self.eligibility),
            valid_from: self.valid_from,
            fixed_amounts: fixed_amounts_from_row(self.fixed_amounts)?,
            offer_id: self.offer_id,
            charges: CouponCharges::from_columns(self.charge_kinds, self.charge_product_ids)?,
        })
    }
}

/// What a coupon gives, fixed when it is created (R-182).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CouponTerms {
    Discount(CouponDiscount),
    /// A catalog offer: no discount of its own.
    Offer(OfferId),
}

impl From<CouponDiscount> for CouponTerms {
    fn from(discount: CouponDiscount) -> Self {
        CouponTerms::Discount(discount)
    }
}

impl CouponTerms {
    pub fn discount(&self) -> Option<&CouponDiscount> {
        match self {
            CouponTerms::Discount(discount) => Some(discount),
            CouponTerms::Offer(_) => None,
        }
    }

    pub fn is_credit(&self) -> bool {
        self.discount().is_some_and(CouponDiscount::is_credit)
    }
}

#[derive(Debug, Clone)]
pub struct CouponNew {
    pub code: String,
    pub description: String,
    pub tenant_id: TenantId,
    pub terms: CouponTerms,
    pub expires_at: Option<NaiveDateTime>,
    pub redemption_limit: Option<i32>,
    pub recurring_value: Option<i32>,
    pub reusable: bool,
    pub plan_ids: Vec<PlanId>,
}

impl TryInto<CouponRowNew> for CouponNew {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<CouponRowNew, Self::Error> {
        let (discount, offer_id) = match &self.terms {
            CouponTerms::Discount(discount) => {
                let value: serde_json::Value = discount.try_into()?;
                (Some(value), None)
            }
            CouponTerms::Offer(offer_id) => (None, Some(*offer_id)),
        };

        Ok(CouponRowNew {
            id: CouponId::new(),
            code: self.code,
            description: self.description,
            tenant_id: self.tenant_id,
            discount,
            expires_at: self.expires_at,
            redemption_limit: self.redemption_limit,
            recurring_value: self.recurring_value,
            reusable: self.reusable,
            eligibility: None,
            valid_from: None,
            fixed_amounts: None,
            duration_months: None,
            offer_id,
            charge_kinds: None,
            charge_product_ids: None,
        })
    }
}

/// What a coupon is, beyond `CouponNew`: who may redeem it, from when, with what add-ons, a
/// fixed discount's amounts in other currencies, the months it lasts (instead of invoices), and
/// the charges it discounts.
#[derive(Debug, Clone, Default)]
pub struct CouponOptions {
    pub add_on_ids: Vec<AddOnId>,
    pub eligibility: Option<Eligibility>,
    pub valid_from: Option<NaiveDateTime>,
    pub fixed_amounts: BTreeMap<String, Decimal>,
    pub duration_months: Option<i32>,
    pub charges: CouponCharges,
}

/// Longest a coupon lasts in months: ten years.
pub const MAX_COUPON_DURATION_MONTHS: i32 = 120;

/// Refuses a duration in months below one or past ten years, or one beside a count of invoices.
pub fn validate_duration_months(
    duration_months: Option<i32>,
    recurring_value: Option<i32>,
) -> Result<(), StoreError> {
    let Some(months) = duration_months else {
        return Ok(());
    };
    let invalid = |message: &str| Err(StoreError::InvalidArgument(message.to_owned()));
    if recurring_value.is_some() {
        return invalid("a coupon lasts either a number of months or of invoices, not both");
    }
    if !(1..=MAX_COUPON_DURATION_MONTHS).contains(&months) {
        return invalid("a coupon lasts 1 to 120 months");
    }
    Ok(())
}

fn fixed_amounts_from_row(
    value: Option<serde_json::Value>,
) -> Result<BTreeMap<String, Decimal>, Report<StoreError>> {
    match value.filter(|v| !v.is_null()) {
        None => Ok(BTreeMap::new()),
        Some(value) => serde_json::from_value(value).map_err(|e| {
            Report::new(StoreError::SerdeError(
                "Failed to deserialize coupon fixed amounts".to_owned(),
                e,
            ))
        }),
    }
}

pub fn fixed_amounts_to_row(
    amounts: &BTreeMap<String, Decimal>,
) -> Result<Option<serde_json::Value>, Report<StoreError>> {
    if amounts.is_empty() {
        return Ok(None);
    }
    serde_json::to_value(amounts).map(Some).map_err(|e| {
        Report::new(StoreError::SerdeError(
            "Failed to serialize coupon fixed amounts".to_owned(),
            e,
        ))
    })
}

/// Refuses amounts in other currencies but on a fixed discount, or not each a positive amount of
/// a supported currency other than the discount's own.
pub fn validate_fixed_amounts(
    discount: &CouponDiscount,
    amounts: &BTreeMap<String, Decimal>,
) -> Result<(), StoreError> {
    let invalid = |message: String| Err(StoreError::InvalidArgument(message));
    if amounts.is_empty() {
        return Ok(());
    }
    let (CouponDiscount::Fixed { currency: own, .. }
    | CouponDiscount::Credit { currency: own, .. }) = discount
    else {
        return invalid(
            "only a fixed discount or credit has amounts in other currencies".to_owned(),
        );
    };
    for (currency, amount) in amounts {
        let Some(precision) = crate::constants::Currencies::resolve_currency_precision(currency)
        else {
            return invalid(format!("{currency} is not a supported currency"));
        };
        if currency.to_uppercase() != *currency || currency.trim() != currency {
            return invalid(format!("{currency} must be an uppercase ISO 4217 code"));
        }
        if currency == own {
            return invalid(format!("it is already in {currency}"));
        }
        if *amount <= Decimal::ZERO {
            return invalid(format!("the amount in {currency} must be positive"));
        }
        if amount.normalize().scale() > u32::from(precision) {
            return invalid(format!(
                "the amount in {currency} has more decimal places than {currency} allows"
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct CouponPatch {
    pub id: CouponId,
    pub tenant_id: TenantId,
    pub description: Option<String>,
    pub discount: Option<CouponDiscount>,
    pub plan_ids: Option<Vec<PlanId>>,
    /// A field left `None` stays.
    pub add_on_ids: Option<Vec<AddOnId>>,
    pub eligibility: Option<Option<Eligibility>>,
    pub valid_from: Option<Option<NaiveDateTime>>,
    pub expires_at: Option<Option<NaiveDateTime>>,
    pub fixed_amounts: Option<BTreeMap<String, Decimal>>,
    /// `Some(None)`: forever; `Some(Some(n))`: n months. Past redemptions keep theirs.
    pub duration_months: Option<Option<i32>>,
    /// For a code giving an offer: the catalog offer it gives from its next redemption (R-182).
    pub offer_id: Option<OfferId>,
    /// Redemptions made before keep theirs.
    pub charges: Option<CouponCharges>,
}

#[derive(Clone, Debug, o2o)]
#[owned_into(CouponStatusRowPatch)]
pub struct CouponStatusPatch {
    pub id: CouponId,
    pub tenant_id: TenantId,
    pub archived_at: Option<Option<NaiveDateTime>>,
    pub disabled: Option<bool>,
}

impl TryInto<CouponRowPatch> for CouponPatch {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<CouponRowPatch, Self::Error> {
        let charges = self.charges.as_ref().map(CouponCharges::to_columns);
        let json_discount = self
            .discount
            .map(std::convert::TryInto::try_into)
            .transpose()?;

        Ok(CouponRowPatch {
            id: self.id,
            tenant_id: self.tenant_id,
            description: self.description,
            discount: json_discount,
            updated_at: common_clock::now().naive_utc(),
            eligibility: self
                .eligibility
                .map(|rule| Eligibility::to_row(rule.as_ref())),
            valid_from: self.valid_from,
            expires_at: self.expires_at,
            fixed_amounts: self
                .fixed_amounts
                .as_ref()
                .map(fixed_amounts_to_row)
                .transpose()?,
            duration_months: self.duration_months,
            offer_id: self.offer_id,
            charge_kinds: charges.as_ref().map(|columns| columns.0.clone()),
            charge_product_ids: charges.map(|columns| columns.1),
        })
    }
}

#[derive(Debug, Clone, o2o)]
#[owned_into(CouponFilterDb)]
pub enum CouponFilter {
    ALL,
    ACTIVE,
    INACTIVE,
    ARCHIVED,
}

/// A started subscription a promo code applying to one subscription may be redeemed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedeemableSubscription {
    pub id: common_domain::ids::SubscriptionId,
    pub plan_name: String,
    pub start_date: chrono::NaiveDate,
}

/// Attached to the refusal of a code that applies to one subscription when several qualify and
/// none was named: the subscriptions it may be redeemed on.
#[derive(Debug, Clone)]
pub struct SubscriptionRequired(pub Vec<RedeemableSubscription>);

/// The credit one redemption of a promotional credit coupon added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CouponCreditRedemption {
    pub applied_coupon_id: common_domain::ids::AppliedCouponId,
    pub amount_minor: i64,
    pub currency: String,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub struct AppliedCouponsDiscount {
    pub discount_subunit: i64,
    pub applied_coupons: Vec<CouponLineItem>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coupon(discount: CouponDiscount) -> Coupon {
        let now = common_clock::now().naive_utc();
        Coupon {
            id: CouponId::new(),
            code: "SUPPORT50".to_owned(),
            description: String::new(),
            tenant_id: TenantId::new(),
            discount: Some(discount),
            expires_at: None,
            redemption_limit: None,
            recurring_value: None,
            duration_months: None,
            reusable: true,
            disabled: false,
            created_at: now,
            updated_at: now,
            last_redemption_at: None,
            archived_at: None,
            redemption_count: 0,
            plan_ids: vec![],
            add_on_ids: vec![],
            eligibility: None,
            valid_from: None,
            fixed_amounts: BTreeMap::new(),
            offer_id: None,
            charges: CouponCharges::All,
        }
    }

    /// A grant's own coupon row carries the code of its id, read by its offer's name; a code
    /// typed like one, of another id, is a coupon.
    #[test]
    fn a_grant_s_coupon_is_known_by_the_code_of_its_id() {
        let mut grant = coupon(CouponDiscount::Percentage(Decimal::from(20)));
        grant.code = grant_code(grant.id);
        grant.description = "Studio start offer".to_owned();
        assert!(grant.is_grant_definition());
        assert_eq!(grant.display_label(), "Studio start offer");

        let mut lookalike = coupon(CouponDiscount::Percentage(Decimal::from(20)));
        lookalike.code = grant_code(CouponId::new());
        assert!(!lookalike.is_grant_definition());
        assert_eq!(lookalike.display_label(), lookalike.code);
        assert!(!coupon(CouponDiscount::Percentage(Decimal::from(20))).is_grant_definition());
    }

    /// Scoped to add-ons, only their lines; to plans, the whole invoice; to both, the whole
    /// invoice on one of its plans, else only the add-ons' lines.
    #[test]
    fn a_coupon_scoped_to_add_ons_discounts_their_lines_alone_off_its_plans() {
        let (pro, starter, support) = (PlanId::new(), PlanId::new(), AddOnId::new());
        let mut on_support = coupon(CouponDiscount::Percentage(Decimal::from(50)));
        on_support.add_on_ids = vec![support];
        assert_eq!(
            on_support.discounted_add_ons(Some(pro)),
            Some([support].as_slice())
        );

        let mut on_pro = coupon(CouponDiscount::Percentage(Decimal::from(50)));
        on_pro.plan_ids = vec![pro];
        assert_eq!(on_pro.discounted_add_ons(Some(starter)), None);

        let mut both = on_support.clone();
        both.plan_ids = vec![pro];
        assert_eq!(both.discounted_add_ons(Some(pro)), None);
        assert_eq!(
            both.discounted_add_ons(Some(starter)),
            Some([support].as_slice())
        );
        assert_eq!(
            coupon(CouponDiscount::Percentage(Decimal::ONE)).discounted_add_ons(None),
            None
        );
    }

    /// Months before invoices: a coupon made with months never counts invoices; one made before
    /// durations in months keeps counting them.
    #[test]
    fn a_coupon_lasts_months_invoices_or_forever() {
        assert_eq!(
            CouponDuration::of(None, Some(12)),
            CouponDuration::Months(12)
        );
        assert_eq!(
            CouponDuration::of(Some(3), None),
            CouponDuration::Invoices(3)
        );
        assert_eq!(CouponDuration::of(None, None), CouponDuration::Forever);
        assert!(validate_duration_months(Some(12), None).is_ok());
        assert!(validate_duration_months(Some(12), Some(1)).is_err());
        assert!(validate_duration_months(Some(0), None).is_err());
        assert!(validate_duration_months(Some(121), None).is_err());

        let mut year = coupon(CouponDiscount::Percentage(Decimal::from(50)));
        year.duration_months = Some(12);
        let redeemed = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        assert_eq!(
            year.lasts_until(redeemed),
            NaiveDate::from_ymd_opt(2027, 1, 31)
        );
        assert!(!year.is_infinite());
    }

    /// Redeemed in EUR at 9.00: its amount there removed or changed later, it still bills 9.00.
    #[test]
    fn a_redemption_bills_the_fixed_amount_it_was_granted() {
        let edited = coupon(CouponDiscount::Fixed {
            currency: "USD".to_owned(),
            amount: Decimal::from(10),
        });
        assert_eq!(edited.amount_in("EUR"), None);
        let redeemed = edited.as_redeemed(
            Some(("EUR".to_owned(), Decimal::from(9))),
            None,
            CouponCharges::All,
        );
        assert_eq!(
            redeemed.discount_in("EUR"),
            Some(CouponDiscount::Fixed {
                currency: "EUR".to_owned(),
                amount: Decimal::from(9),
            })
        );

        let percentage = coupon(CouponDiscount::Percentage(Decimal::from(20)));
        let support = AddOnId::new();
        let redeemed = percentage.as_redeemed(None, Some(vec![support]), CouponCharges::All);
        assert_eq!(
            redeemed.discount,
            Some(CouponDiscount::Percentage(Decimal::from(20)))
        );
        assert_eq!(
            redeemed.discounted_add_ons(Some(PlanId::new())),
            Some([support].as_slice())
        );
    }

    /// A row without a discount is a code giving its offer: no discount in any currency.
    #[test]
    fn credit_is_funded_in_its_amount_in_the_subscription_s_currency() {
        let mut credit = coupon(CouponDiscount::Credit {
            currency: "USD".to_owned(),
            amount: Decimal::from(27),
            expires_in_days: Some(30),
            scope: CouponCreditScope::Subscription,
        });
        credit
            .fixed_amounts
            .insert("EUR".to_owned(), Decimal::from(25));
        assert_eq!(
            credit.discount_in("EUR"),
            Some(CouponDiscount::Credit {
                currency: "EUR".to_owned(),
                amount: Decimal::from(25),
                expires_in_days: Some(30),
                scope: CouponCreditScope::Subscription,
            })
        );
        assert_eq!(credit.amount_in("GBP"), None);
        assert!(
            validate_fixed_amounts(credit.discount.as_ref().unwrap(), &credit.fixed_amounts)
                .is_ok()
        );
    }

    #[test]
    fn a_coupon_row_without_discount_decodes_as_an_offer_coupon() {
        let now = common_clock::now().naive_utc();
        let offer_id = OfferId::new();
        let row = CouponRow {
            id: CouponId::new(),
            code: Some("WINTER".to_owned()),
            description: String::new(),
            tenant_id: TenantId::new(),
            discount: None,
            expires_at: None,
            redemption_limit: Some(100),
            recurring_value: None,
            reusable: false,
            created_at: now,
            updated_at: now,
            store_committed_at: now,
            redemption_count: 0,
            last_redemption_at: None,
            disabled: false,
            archived_at: None,
            eligibility: None,
            valid_from: None,
            fixed_amounts: None,
            duration_months: None,
            offer_id: Some(offer_id),
            charge_kinds: None,
            charge_product_ids: None,
        };
        let coupon: Coupon = row.try_into().expect("an offer coupon decodes");
        assert_eq!(coupon.shape(), CouponShape::Offer);
        assert_eq!(coupon.offer_id, Some(offer_id));
        assert_eq!(coupon.discount_in("EUR"), None);
        assert_eq!(coupon.currency(), None);
        assert!(!coupon.is_credit());

        let mut discount = coupon.clone();
        discount.discount = Some(CouponDiscount::Percentage(Decimal::from(20)));
        assert_eq!(discount.shape(), CouponShape::Discount);
        discount.code = grant_code(discount.id);
        assert_eq!(discount.shape(), CouponShape::GrantDefinition);
    }

    /// Stored as kinds or products, sorted and without repeats; an empty list is every charge.
    /// Rules: R-214
    #[test]
    fn a_coupon_s_charges_read_back_as_stored() {
        let kinds = CouponCharges::Kinds(vec![
            ChargeKind::Usage,
            ChargeKind::Fixed,
            ChargeKind::Usage,
        ])
        .normalized();
        assert_eq!(
            kinds,
            CouponCharges::Kinds(vec![ChargeKind::Fixed, ChargeKind::Usage])
        );
        let (k, p) = kinds.to_columns();
        assert_eq!(
            k,
            Some(vec![Some("FIXED".to_owned()), Some("USAGE".to_owned())])
        );
        assert_eq!(CouponCharges::from_columns(k, p).unwrap(), kinds);

        let analytics = ProductId::new();
        let products = CouponCharges::Products(vec![analytics]);
        let (k, p) = products.to_columns();
        assert_eq!(CouponCharges::from_columns(k, p).unwrap(), products);

        assert!(CouponCharges::Kinds(vec![]).normalized().is_all());
        assert_eq!(CouponCharges::All.to_columns(), (None, None));
        assert!(CouponCharges::from_columns(Some(vec![Some("SETUP".to_owned())]), None).is_err());
    }

    /// Rules: R-001
    #[test]
    fn a_fixed_discount_is_refused_in_a_currency_with_no_known_exponent() {
        let fixed = |currency: &str| CouponDiscount::Fixed {
            currency: currency.to_owned(),
            amount: Decimal::from(10),
        };
        assert!(fixed("JPY").validate().is_ok());
        for currency in ["XYZ", "eur", " EUR", ""] {
            assert!(fixed(currency).validate().is_err(), "{currency:?} accepted");
        }
    }
}
