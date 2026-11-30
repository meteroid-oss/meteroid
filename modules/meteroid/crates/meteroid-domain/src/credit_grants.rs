//! What a plan version's or an add-on's credit charges grant of a credit unit, as the grant of a
//! feature counted from that unit reads it (ADR 0011 §3.15). The charges stay the only source of
//! billing and minting: this reads them, and plans the price writes a grant edit makes.
use crate::Price;
use crate::credit_exhausted::{CreditExhaustedRule, RuleSetter};
use crate::entitlements::Entitlement;
use crate::enums::BillingPeriodEnum;
use crate::errors::StoreError;
use crate::price_components::CreditExpiry;
use crate::prices::Pricing;
use common_domain::ids::{AddOnId, CreditUnitId, EntitlementEntityId, FeatureId, PriceComponentId};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

/// Which credit charges a grant amount reads: those granted every period, or once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CreditPeriod {
    Cycle,
    Once,
}

impl CreditPeriod {
    fn of(once: bool) -> Self {
        if once { Self::Once } else { Self::Cycle }
    }
}

/// The charge of an owner: a plan version's component, or the add-on itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditChargeRef {
    Component(PriceComponentId),
    AddOn(AddOnId),
}

/// A charge billing credit (fee structure `Credit`), with every price it holds.
#[derive(Debug, Clone)]
pub struct CreditCharge {
    pub charge: CreditChargeRef,
    pub prices: Vec<Price>,
}

/// Where a grant's amounts are read, which decides whether the dashboard edits them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditGrantOwner {
    DraftVersion,
    PublishedVersion,
    AddOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotEditable {
    Published,
    SeveralCharges,
    Varies,
    /// An add-on is one charge: it gains no charge of another period or unit.
    AddOn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantedAmount {
    One(Decimal),
    /// Differs between the charge's prices (currencies, terms, options).
    Varies,
}

/// A term every price granting an amount sets, when they all set the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agreed<T> {
    One(T),
    Varies,
}

impl<T: PartialEq + Copy> Agreed<T> {
    fn of(terms: impl IntoIterator<Item = T>) -> Option<Self> {
        let mut terms = terms.into_iter();
        let first = terms.next()?;
        Some(if terms.all(|term| term == first) {
            Self::One(first)
        } else {
            Self::Varies
        })
    }

    pub fn one(self) -> Option<T> {
        match self {
            Self::One(term) => Some(term),
            Self::Varies => None,
        }
    }
}

/// What the charges of one period grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditAmount {
    /// `None` without a charge of the period.
    pub granted: Option<GrantedAmount>,
    /// A price of the charges is not zero: a credit pack.
    pub paid: bool,
    pub charges: Vec<CreditChargeRef>,
    pub not_editable: Option<NotEditable>,
    /// How often the credits are granted; `None` for once, or without a charge.
    pub cadence: Option<Agreed<BillingPeriodEnum>>,
    /// When the credits expire (`One(None)`: never); `None` without a charge.
    pub expiry: Option<Agreed<Option<CreditExpiry>>>,
}

impl CreditAmount {
    pub fn amount(&self) -> Option<Decimal> {
        match self.granted {
            Some(GrantedAmount::One(amount)) => Some(amount),
            _ => None,
        }
    }

    pub fn varies(&self) -> bool {
        self.granted == Some(GrantedAmount::Varies)
    }

    pub fn editable(&self) -> bool {
        self.not_editable.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditGrantAmounts {
    pub unit_id: CreditUnitId,
    pub per_cycle: CreditAmount,
    pub once: CreditAmount,
}

impl CreditGrantAmounts {
    pub fn of(&self, period: CreditPeriod) -> &CreditAmount {
        match period {
            CreditPeriod::Cycle => &self.per_cycle,
            CreditPeriod::Once => &self.once,
        }
    }
}

/// A credit limit's grant on a plan version or an add-on, as the owner's credit charges read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditGrant {
    pub feature_id: FeatureId,
    pub owner: EntitlementEntityId,
    pub unit_code: String,
    pub amounts: CreditGrantAmounts,
    /// A plan version's, when the feature allows overage: per currency its usage in the unit is
    /// priced in.
    pub overage_prices: Vec<OveragePrice>,
}

/// A grant amount written, and the owner's row of the feature after it.
#[derive(Debug, Clone)]
pub struct CreditGrantWrite {
    pub grant: CreditGrant,
    /// The `on` row written: the owner had no row of the feature.
    pub written: Option<Entitlement>,
    /// The owner's rows of the feature are `off`: the charges grant the credits, and the feature
    /// refuses until a row turns it on.
    pub feature_off: bool,
}

/// The rule in effect for usage charged in one credit unit on a plan version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditUnitRule {
    pub unit_id: CreditUnitId,
    pub unit_code: String,
    /// The unit's decimal places: the rule's caps are in its minor units.
    pub precision: u8,
    pub rule: CreditExhaustedRule,
    pub set_by: Option<RuleSetter>,
}

/// The credits of `unit_id` one price grants, and whether it is granted once; `None` for a price
/// granting none of it.
pub fn granted_by(price: &Price, unit_id: CreditUnitId) -> Option<(Decimal, CreditPeriod)> {
    match &price.pricing {
        Pricing::Credit {
            quantity,
            credit_amount,
            credit_unit_id: Some(granted),
            once,
            ..
        } if *granted == unit_id => Some((
            (*credit_amount * Decimal::from(*quantity)).normalize(),
            CreditPeriod::of(*once),
        )),
        _ => None,
    }
}

fn period_amount(
    unit_id: CreditUnitId,
    owner: CreditGrantOwner,
    charges: &[CreditCharge],
    period: CreditPeriod,
) -> CreditAmount {
    let in_period = |price: &Price| granted_by(price, unit_id).filter(|(_, p)| *p == period);
    let of_period: Vec<&CreditCharge> = charges
        .iter()
        .filter(|charge| charge.prices.iter().any(|price| in_period(price).is_some()))
        .collect();
    let per_charge: Vec<GrantedAmount> = of_period
        .iter()
        .map(|charge| {
            let mut amounts = charge
                .prices
                .iter()
                .map(|price| in_period(price).map(|(a, _)| a));
            match amounts.next().flatten() {
                Some(first) => {
                    if amounts.all(|amount| amount == Some(first)) {
                        GrantedAmount::One(first)
                    } else {
                        GrantedAmount::Varies
                    }
                }
                None => GrantedAmount::Varies,
            }
        })
        .collect();
    let granted = if per_charge.is_empty() {
        None
    } else if per_charge.contains(&GrantedAmount::Varies) {
        Some(GrantedAmount::Varies)
    } else {
        Some(GrantedAmount::One(
            per_charge
                .iter()
                .map(|amount| match amount {
                    GrantedAmount::One(amount) => *amount,
                    GrantedAmount::Varies => Decimal::ZERO,
                })
                .sum::<Decimal>()
                .normalize(),
        ))
    };
    let granting: Vec<&Price> = of_period
        .iter()
        .flat_map(|charge| charge.prices.iter())
        .filter(|price| in_period(price).is_some())
        .collect();
    let paid = granting.iter().any(
        |price| matches!(&price.pricing, Pricing::Credit { unit_price, .. } if !unit_price.is_zero()),
    );
    let cadence = match period {
        CreditPeriod::Cycle => Agreed::of(granting.iter().map(|price| price.cadence)),
        CreditPeriod::Once => None,
    };
    let expiry = Agreed::of(granting.iter().map(|price| match &price.pricing {
        Pricing::Credit { expiry, .. } => *expiry,
        _ => None,
    }));
    let not_editable = if owner == CreditGrantOwner::PublishedVersion {
        Some(NotEditable::Published)
    } else if of_period.len() > 1 {
        Some(NotEditable::SeveralCharges)
    } else if granted == Some(GrantedAmount::Varies) {
        Some(NotEditable::Varies)
    } else if owner == CreditGrantOwner::AddOn && of_period.is_empty() {
        Some(NotEditable::AddOn)
    } else {
        None
    };
    CreditAmount {
        granted,
        paid,
        charges: of_period.iter().map(|charge| charge.charge).collect(),
        not_editable,
        cadence,
        expiry,
    }
}

/// What `charges` (the owner's credit charges) grant of `unit_id`, every period and once.
pub fn credit_amounts(
    unit_id: CreditUnitId,
    owner: CreditGrantOwner,
    charges: &[CreditCharge],
) -> CreditGrantAmounts {
    CreditGrantAmounts {
        unit_id,
        per_cycle: period_amount(unit_id, owner, charges, CreditPeriod::Cycle),
        once: period_amount(unit_id, owner, charges, CreditPeriod::Once),
    }
}

/// The pricing of a credit pack granting `total` credits in all of a unit named `unit_name` (its
/// plural) of `precision`, its price and every other term kept: `credit_amount` is `total` over
/// its quantity.
pub fn with_granted_total(
    pricing: &Pricing,
    total: Decimal,
    unit_name: &str,
    precision: u8,
) -> Result<Pricing, StoreError> {
    let Pricing::Credit {
        unit_price,
        quantity,
        expiry,
        credit_unit_id,
        rollover,
        once,
        pays_for,
        ..
    } = pricing
    else {
        return Err(StoreError::InvalidArgument(
            "only a credit pack grants credits".to_owned(),
        ));
    };
    if total <= Decimal::ZERO {
        return Err(StoreError::InvalidArgument(
            "Credits granted are positive: remove them instead".to_owned(),
        ));
    }
    if *quantity == 0 {
        return Err(StoreError::InvalidArgument(
            "A credit pack holds at least one pack".to_owned(),
        ));
    }
    let total = total.normalize();
    if total.scale() > u32::from(precision) {
        return Err(StoreError::InvalidArgument(match precision {
            0 => format!("{unit_name} take no decimals"),
            1 => format!("{unit_name} take at most 1 decimal"),
            n => format!("{unit_name} take at most {n} decimals"),
        }));
    }
    let per_pack = (total / Decimal::from(*quantity)).normalize();
    if per_pack.scale() > u32::from(precision) {
        return Err(StoreError::InvalidArgument(format!(
            "{total} {unit_name} don't split evenly into {quantity} packs"
        )));
    }
    Ok(Pricing::Credit {
        unit_price: *unit_price,
        quantity: *quantity,
        credit_amount: per_pack,
        expiry: *expiry,
        credit_unit_id: *credit_unit_id,
        rollover: *rollover,
        once: *once,
        pays_for: pays_for.clone(),
    })
}

/// The overage price per credit of a unit in one currency, as a version's usage priced in it bills
/// credits past zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OveragePrice {
    pub currency: String,
    /// `None` when none applies (no overage price and no value of the unit), or when it varies.
    pub price: Option<Decimal>,
    pub varies: bool,
}

/// Per currency, the overage price `prices` (a version's prices) bill credits of `unit_id` past
/// zero at: each price's own, else the unit's value there (`unit_values`, by upper-case currency).
pub fn overage_prices<'a>(
    unit_id: CreditUnitId,
    prices: impl IntoIterator<Item = &'a Price>,
    unit_values: &BTreeMap<String, Decimal>,
) -> Vec<OveragePrice> {
    let mut by_currency: BTreeMap<String, Vec<Option<Decimal>>> = BTreeMap::new();
    for price in prices {
        let Some(priced_in) = price.credit_unit.as_ref().filter(|u| u.unit_id == unit_id) else {
            continue;
        };
        let currency = price.currency.trim().to_ascii_uppercase();
        let effective = if priced_in.rate > Decimal::ZERO {
            Some(priced_in.rate.normalize())
        } else {
            unit_values.get(&currency).map(|value| value.normalize())
        };
        let seen = by_currency.entry(currency).or_default();
        if !seen.contains(&effective) {
            seen.push(effective);
        }
    }
    by_currency
        .into_iter()
        .map(|(currency, seen)| match seen.as_slice() {
            [one] => OveragePrice {
                currency,
                price: *one,
                varies: false,
            },
            _ => OveragePrice {
                currency,
                price: None,
                varies: true,
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credit_units::PriceCreditUnit;
    use crate::enums::BillingPeriodEnum;
    use crate::price_components::{CreditExpiry, UsagePricingModel};
    use common_domain::ids::{BaseId, PriceId, ProductId, TenantId};
    use rust_decimal_macros::dec;

    fn price(currency: &str, cadence: BillingPeriodEnum, pricing: Pricing) -> Price {
        Price {
            id: PriceId::new(),
            product_id: ProductId::default(),
            cadence,
            currency: currency.to_owned(),
            pricing,
            tenant_id: TenantId::default(),
            created_at: chrono::NaiveDateTime::default(),
            archived_at: None,
            catalog: true,
            credit_unit: None,
        }
    }

    fn pack(unit: CreditUnitId, unit_price: Decimal, credits: Decimal, once: bool) -> Pricing {
        Pricing::Credit {
            unit_price,
            quantity: 1,
            credit_amount: credits,
            expiry: (!once).then_some(CreditExpiry::BillingPeriod),
            credit_unit_id: Some(unit),
            rollover: None,
            once,
            pays_for: Vec::new(),
        }
    }

    fn charge(prices: Vec<Price>) -> CreditCharge {
        CreditCharge {
            charge: CreditChargeRef::Component(PriceComponentId::new()),
            prices,
        }
    }

    fn monthly(unit: CreditUnitId, unit_price: Decimal, credits: Decimal, once: bool) -> Price {
        price(
            "USD",
            BillingPeriodEnum::Monthly,
            pack(unit, unit_price, credits, once),
        )
    }

    #[test]
    fn a_recurring_and_a_once_charge_read_apart() {
        let unit = CreditUnitId::new();
        let amounts = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[
                charge(vec![monthly(unit, Decimal::ZERO, dec!(1000), false)]),
                charge(vec![monthly(unit, dec!(10), dec!(1000), true)]),
            ],
        );
        assert_eq!(amounts.per_cycle.amount(), Some(dec!(1000)));
        assert!(!amounts.per_cycle.paid && amounts.per_cycle.editable());
        assert_eq!(amounts.once.amount(), Some(dec!(1000)));
        assert!(amounts.once.paid && amounts.once.editable());
    }

    #[test]
    fn no_charge_in_the_unit_reads_nothing_and_another_unit_is_ignored() {
        let unit = CreditUnitId::new();
        let other = CreditUnitId::new();
        let amounts = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![monthly(other, Decimal::ZERO, dec!(5), false)])],
        );
        assert_eq!(amounts.per_cycle.granted, None);
        assert!(
            amounts.per_cycle.editable(),
            "a draft gains an included charge"
        );
        let add_on = credit_amounts(unit, CreditGrantOwner::AddOn, &[]);
        assert_eq!(add_on.once.not_editable, Some(NotEditable::AddOn));
    }

    #[test]
    fn several_charges_sum_and_are_not_editable() {
        let unit = CreditUnitId::new();
        let amounts = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[
                charge(vec![monthly(unit, Decimal::ZERO, dec!(1000), false)]),
                charge(vec![monthly(unit, dec!(5), dec!(500), false)]),
            ],
        );
        assert_eq!(amounts.per_cycle.amount(), Some(dec!(1500)));
        assert_eq!(
            amounts.per_cycle.not_editable,
            Some(NotEditable::SeveralCharges)
        );
        assert!(amounts.per_cycle.paid);
    }

    #[test]
    fn an_amount_differing_between_prices_varies_while_a_money_price_alone_does_not() {
        let unit = CreditUnitId::new();
        let usd = monthly(unit, dec!(10), dec!(1000), false);
        let eur = price(
            "EUR",
            BillingPeriodEnum::Monthly,
            pack(unit, dec!(9), dec!(1000), false),
        );
        let one = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![usd.clone(), eur])],
        );
        assert_eq!(one.per_cycle.amount(), Some(dec!(1000)));
        assert!(one.per_cycle.editable());

        let annual = price(
            "USD",
            BillingPeriodEnum::Annual,
            pack(unit, dec!(100), dec!(12000), false),
        );
        let varies = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![usd.clone(), annual])],
        );
        assert!(varies.per_cycle.varies());
        assert_eq!(varies.per_cycle.amount(), None);
        assert_eq!(varies.per_cycle.not_editable, Some(NotEditable::Varies));

        let money = price(
            "GBP",
            BillingPeriodEnum::Monthly,
            Pricing::Credit {
                unit_price: dec!(10),
                quantity: 1,
                credit_amount: dec!(10),
                expiry: None,
                credit_unit_id: None,
                rollover: None,
                once: false,
                pays_for: Vec::new(),
            },
        );
        let mixed = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![usd, money])],
        );
        assert!(
            mixed.per_cycle.varies(),
            "a currency granting money grants none of the unit"
        );
    }

    #[test]
    fn a_published_version_reads_but_is_not_edited() {
        let unit = CreditUnitId::new();
        let amounts = credit_amounts(
            unit,
            CreditGrantOwner::PublishedVersion,
            &[charge(vec![monthly(
                unit,
                Decimal::ZERO,
                dec!(1000),
                false,
            )])],
        );
        assert_eq!(amounts.per_cycle.amount(), Some(dec!(1000)));
        assert_eq!(amounts.per_cycle.not_editable, Some(NotEditable::Published));
        assert_eq!(amounts.once.not_editable, Some(NotEditable::Published));
    }

    #[test]
    fn a_new_total_splits_over_the_packs_and_keeps_the_price() {
        let unit = CreditUnitId::new();
        let three = Pricing::Credit {
            unit_price: dec!(7),
            quantity: 3,
            credit_amount: dec!(100),
            expiry: None,
            credit_unit_id: Some(unit),
            rollover: None,
            once: true,
            pays_for: Vec::new(),
        };
        let Pricing::Credit {
            unit_price,
            credit_amount,
            once,
            ..
        } = with_granted_total(&three, dec!(900), "Email credits", 0).unwrap()
        else {
            panic!("a pack");
        };
        assert_eq!(
            (unit_price, credit_amount, once),
            (dec!(7), dec!(300), true)
        );
        let refusal = |total: Decimal, precision: u8| {
            with_granted_total(&three, total, "Email credits", precision)
                .unwrap_err()
                .to_string()
        };
        assert!(refusal(dec!(1000), 0).contains("1000 Email credits don't split evenly into 3"));
        assert!(refusal(dec!(1000), 2).contains("don't split evenly"));
        assert!(refusal(dec!(1000.5), 0).contains("Email credits take no decimals"));
        assert!(refusal(dec!(10.25), 1).contains("Email credits take at most 1 decimal"));
        assert!(with_granted_total(&three, dec!(1000.5), "Email credits", 6).is_ok());
        assert!(with_granted_total(&three, Decimal::ZERO, "Email credits", 0).is_err());
    }

    #[test]
    fn a_pack_of_no_packs_is_refused_before_dividing() {
        let none = Pricing::Credit {
            unit_price: Decimal::ZERO,
            quantity: 0,
            credit_amount: dec!(100),
            expiry: None,
            credit_unit_id: Some(CreditUnitId::new()),
            rollover: None,
            once: true,
            pays_for: Vec::new(),
        };
        assert!(
            with_granted_total(&none, dec!(100), "Email credits", 0)
                .unwrap_err()
                .to_string()
                .contains("at least one pack")
        );
    }

    #[test]
    fn the_cadence_and_expiry_read_as_every_granting_price_agrees() {
        let unit = CreditUnitId::new();
        let monthly_eur = price(
            "EUR",
            BillingPeriodEnum::Monthly,
            pack(unit, Decimal::ZERO, dec!(1000), false),
        );
        let agreeing = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![
                monthly(unit, Decimal::ZERO, dec!(1000), false),
                monthly_eur,
            ])],
        );
        assert_eq!(
            agreeing.per_cycle.cadence,
            Some(Agreed::One(BillingPeriodEnum::Monthly))
        );
        assert_eq!(
            agreeing.per_cycle.expiry,
            Some(Agreed::One(Some(CreditExpiry::BillingPeriod)))
        );
        assert_eq!(agreeing.once.cadence, None);
        assert_eq!(agreeing.once.expiry, None);

        let annual = price(
            "USD",
            BillingPeriodEnum::Annual,
            pack(unit, Decimal::ZERO, dec!(1000), false),
        );
        let options = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![
                monthly(unit, Decimal::ZERO, dec!(1000), false),
                annual,
            ])],
        );
        assert_eq!(options.per_cycle.amount(), Some(dec!(1000)));
        assert_eq!(options.per_cycle.cadence, Some(Agreed::Varies));

        let welcome = credit_amounts(
            unit,
            CreditGrantOwner::DraftVersion,
            &[charge(vec![monthly(unit, Decimal::ZERO, dec!(50), true)])],
        );
        assert_eq!(welcome.once.cadence, None);
        assert_eq!(welcome.once.expiry, Some(Agreed::One(None)));
    }

    #[test]
    fn the_overage_price_is_the_components_else_the_units_value() {
        let unit = CreditUnitId::new();
        let usage = |currency: &str, rate: Decimal| Price {
            credit_unit: Some(PriceCreditUnit {
                unit_id: unit,
                rate,
            }),
            ..price(
                currency,
                BillingPeriodEnum::Monthly,
                Pricing::Usage(UsagePricingModel::PerUnit { rate: dec!(1) }),
            )
        };
        let values = BTreeMap::from([("USD".to_owned(), dec!(0.01))]);
        let agreeing = [usage("USD", dec!(0.02)), usage("USD", dec!(0.020))];
        assert_eq!(
            overage_prices(unit, &agreeing, &values),
            vec![OveragePrice {
                currency: "USD".to_owned(),
                price: Some(dec!(0.02)),
                varies: false,
            }]
        );
        let defaulted = [usage("USD", Decimal::ZERO), usage("EUR", Decimal::ZERO)];
        assert_eq!(
            overage_prices(unit, &defaulted, &values),
            vec![
                OveragePrice {
                    currency: "EUR".to_owned(),
                    price: None,
                    varies: false,
                },
                OveragePrice {
                    currency: "USD".to_owned(),
                    price: Some(dec!(0.01)),
                    varies: false,
                },
            ]
        );
        let differing = [usage("USD", dec!(0.02)), usage("USD", Decimal::ZERO)];
        assert_eq!(
            overage_prices(unit, &differing, &values),
            vec![OveragePrice {
                currency: "USD".to_owned(),
                price: None,
                varies: true,
            }]
        );
    }
}
