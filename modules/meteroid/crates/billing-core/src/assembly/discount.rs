//! Coupons: what they take off a subtotal, and how that discount is spread over the lines.

use chrono::NaiveDate;
use common_domain::ids::{AddOnId, CouponId, ProductId};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::proration::DaySpan;
use crate::rounding::round_to_minor;
use common_utils::decimals::ToSubunit;
use common_utils::integers::ToNonNegativeU64;

/// The taxable amount of each line after `discount` is spread over the lines with a positive
/// subtotal (R-070); `None` where the line keeps the taxable amount it has.
pub fn distribute_discount(subtotals: &[i64], discount: u64) -> Vec<Option<i64>> {
    let mut taxable: Vec<Option<i64>> = vec![None; subtotals.len()];
    if discount == 0 {
        return taxable;
    }

    // In u128: `discount * subtotal` overflows u64 past ~1.8e19.
    let total: u128 = subtotals
        .iter()
        .filter(|subtotal| **subtotal > 0)
        .map(|subtotal| *subtotal as u128)
        .sum();
    if total == 0 {
        return taxable;
    }
    let discount = u128::from(discount);

    let mut remaining_discount = discount;
    let mut remainders = Vec::new();
    for (index, (subtotal, taxable)) in subtotals.iter().zip(taxable.iter_mut()).enumerate() {
        if *subtotal <= 0 {
            continue;
        }
        let exact = discount * *subtotal as u128;
        let item_discount = exact / total;
        let item_discount_minor = i64::try_from(item_discount).unwrap_or(i64::MAX);
        *taxable = Some(subtotal.saturating_sub(item_discount_minor).max(0));
        remaining_discount = remaining_discount.saturating_sub(item_discount);
        remainders.push((index, exact % total));
    }

    remainders.sort_by_key(|(_, remainder)| std::cmp::Reverse(*remainder));
    for (index, _) in remainders
        .into_iter()
        .take(usize::try_from(remaining_discount).unwrap_or(usize::MAX))
    {
        if let Some(amount) = taxable[index].as_mut() {
            *amount = (*amount - 1).max(0);
        }
    }

    taxable
}

#[derive(Clone, Debug, PartialEq)]
pub enum CouponValue {
    Percentage(Decimal),
    /// A fixed amount, in `currency` at its `exponent`.
    Fixed {
        amount: Decimal,
        currency: String,
        exponent: u8,
    },
    /// Credit granted on redemption: no discount.
    Credit,
}

/// What a line charges for, in the plan editor's words: a fixed fee (recurring or once), seats,
/// usage (levels and included amounts too), or a credit pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChargeKind {
    Fixed,
    Seats,
    Usage,
    Credit,
}

/// A line's charge as a coupon limited to some charges reads it; `None`s match no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Charge {
    pub kind: Option<ChargeKind>,
    pub product: Option<ProductId>,
}

/// The charges a coupon discounts, within its add-ons and periods (R-214).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Charges {
    #[default]
    All,
    Kinds(Vec<ChargeKind>),
    Products(Vec<ProductId>),
}

impl Charges {
    pub fn includes(&self, charge: &Charge) -> bool {
        match self {
            Charges::All => true,
            Charges::Kinds(kinds) => charge.kind.is_some_and(|kind| kinds.contains(&kind)),
            Charges::Products(products) => charge
                .product
                .is_some_and(|product| products.contains(&product)),
        }
    }
}

/// A coupon applicable to the invoice.
#[derive(Clone, Debug, PartialEq)]
pub struct Coupon {
    /// The coupon's own id, which orders coupons of one kind.
    pub coupon_id: CouponId,
    pub value: CouponValue,
    /// The add-ons whose lines alone it discounts; `None`: every line.
    pub add_ons: Option<Vec<AddOnId>>,
    /// A coupon lasting months discounts only the lines whose service period starts before this
    /// day, whatever the invoice's date, a percentage only the days of it before (R-089);
    /// `None`: every period.
    pub until: Option<NaiveDate>,
    /// Discounts only the lines whose service period starts on or after this day: a coupon added
    /// mid-life leaves the periods before it alone; `None`: from any period.
    pub from: Option<NaiveDate>,
    /// The windows its subscription spent off the plans it is restricted to, narrowed over each.
    pub off_plan: Vec<OffPlan>,
    pub charges: Charges,
}

/// A plan switch moved the subscription off a coupon's plans on `from`, back on them on `until`
/// (`None`: not yet): the lines whose service period starts in between are discounted only if
/// they bill one of `add_ons`; those before keep the discount (B13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffPlan {
    pub from: NaiveDate,
    pub until: Option<NaiveDate>,
    pub add_ons: Vec<AddOnId>,
}

impl OffPlan {
    /// Whether it narrows a line starting on `start`; an undated one is the next invoice's.
    fn covers(&self, start: Option<NaiveDate>) -> bool {
        match start {
            Some(start) => start >= self.from && self.until.is_none_or(|until| start < until),
            None => self.until.is_none(),
        }
    }
}

impl Coupon {
    /// The add-ons whose lines alone it discounts among those starting on `start`; `None`: all.
    fn scope(&self, start: Option<NaiveDate>) -> Option<&[AddOnId]> {
        match self.off_plan.iter().find(|window| window.covers(start)) {
            Some(window) => Some(window.add_ons.as_slice()),
            None => self.add_ons.as_deref(),
        }
    }

    fn discounts(&self, part: &Part) -> bool {
        self.scope(part.start)
            .is_none_or(|ids| part.add_on.is_some_and(|id| ids.contains(&id)))
            && self.charges.includes(&part.charge)
            && self.covers(part)
    }

    /// Whether it discounts `part` whatever add-on it bills, all of its period.
    fn whole(&self, part: &Part) -> bool {
        self.scope(part.start).is_none()
            && self.charges.includes(&part.charge)
            && self.covers(part)
            && self.cut(part).is_none()
    }

    /// Whether it discounts any line, whatever it bills.
    fn unscoped(&self, start: Option<NaiveDate>) -> bool {
        self.scope(start).is_none() && self.charges == Charges::All
    }

    /// The days of `part`'s service period a percentage lasting months discounts, when its months
    /// end within it: an annual line takes 50 % for 3 months on their days alone (R-089).
    fn cut(&self, part: &Part) -> Option<DaySpan> {
        let CouponValue::Percentage(_) = self.value else {
            return None;
        };
        let (start, end, until) = (part.start?, part.end?, self.until?);
        (until < end).then_some(DaySpan {
            period: (start, end),
            from: start,
            until,
        })
    }

    /// What it discounts of `amount`, left of `part`.
    fn weight(&self, part: &Part, amount: i64) -> i64 {
        self.cut(part).map_or(amount, |span| span.prorate(amount))
    }

    /// [`Self::weight`] unrounded, so its percentage is rounded once (R-001).
    fn exact_weight(&self, part: &Part, amount: i64) -> Decimal {
        self.cut(part).map_or(Decimal::from(amount), |span| {
            span.fraction().prorate_decimal(Decimal::from(amount))
        })
    }

    /// Whether `part`'s service period starts within its window.
    fn covers(&self, part: &Part) -> bool {
        part.start.is_none_or(|start| self.covers_start(start))
    }

    fn covers_start(&self, start: NaiveDate) -> bool {
        self.from.is_none_or(|from| start >= from) && self.until.is_none_or(|until| start < until)
    }

    /// A fixed amount is given once per period of its window (R-089): an invoice whose latest
    /// period is past it bills only arrears of a period whose own invoice took it already.
    fn past_its_window(&self, parts: &[Part]) -> bool {
        matches!(self.value, CouponValue::Fixed { .. })
            && parts
                .iter()
                .filter_map(|part| part.start)
                .max()
                .is_some_and(|latest| !self.covers_start(latest))
    }
}

/// A line as coupons read it: its subtotal, the add-on it bills, the service period it charges
/// (`None`: within any coupon's months), and what it charges for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub subtotal: i64,
    pub add_on: Option<AddOnId>,
    pub start: Option<NaiveDate>,
    /// The day after its service period; `None`: all of it within a coupon's months.
    pub end: Option<NaiveDate>,
    /// A contract charge (a termination fee): billed at its signed amount, no coupon discounts
    /// it (R-020).
    pub contract: bool,
    pub charge: Charge,
}

/// What one coupon took off: `coupon` indexes the coupons given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CouponDiscount {
    pub coupon: usize,
    pub value: i64,
}

/// The order coupons apply in (R-020): percentages first, then fixed amounts, each kind by its
/// coupon's id so preview and invoice agree (an applied coupon's id is new on each preview).
fn precedence(coupons: &[Coupon]) -> Vec<usize> {
    let mut applicable: Vec<usize> = (0..coupons.len()).collect();
    applicable.sort_by_key(|&i| {
        let type_precedence = match coupons[i].value {
            CouponValue::Percentage(_) => 0u8,
            CouponValue::Fixed { .. } | CouponValue::Credit => 1u8,
        };
        (type_precedence, coupons[i].coupon_id)
    });
    applicable
}

/// What `value` takes off `available`; `None` when it takes nothing off an invoice in
/// `invoice_currency`.
fn off(value: &CouponValue, available: Decimal, invoice_currency: &str) -> Option<Decimal> {
    match value {
        CouponValue::Percentage(percentage) => Some(
            Decimal::from(round_to_minor(
                available * percentage / Decimal::ONE_HUNDRED,
            ))
            .min(available),
        ),
        CouponValue::Fixed {
            amount,
            currency,
            exponent,
        } => {
            // todo currency conversion
            if currency != invoice_currency {
                return None;
            }
            // R-089: its whole amount on every invoice it lasts; it is no budget.
            let discount_subunits = amount.to_subunit_opt(*exponent).unwrap_or(0);
            Some(Decimal::from(discount_subunits).min(available))
        }
        CouponValue::Credit => None,
    }
}

/// The coupons `coupons` take off `subtotal`, in the order they apply (R-020). A subtotal bills
/// no add-on nor known charge: a coupon discounting only add-ons or some charges takes nothing.
pub fn calculate_coupons_discount(
    subtotal: i64,
    invoice_currency: &str,
    coupons: &[Coupon],
) -> Vec<CouponDiscount> {
    take_off(subtotal, invoice_currency, coupons, |coupon| {
        !coupon.unscoped(None)
    })
}

/// What `coupons` take off `subtotal`, but those `skip` leaves out.
fn take_off(
    subtotal: i64,
    invoice_currency: &str,
    coupons: &[Coupon],
    skip: impl Fn(&Coupon) -> bool,
) -> Vec<CouponDiscount> {
    let mut applied = vec![];

    let mut subtotal_subunits = Decimal::from(subtotal);

    for index in precedence(coupons) {
        let applicable_coupon = &coupons[index];
        if subtotal_subunits <= Decimal::ZERO {
            break;
        }
        if skip(applicable_coupon) {
            continue;
        }
        let Some(discount) = off(
            &applicable_coupon.value,
            subtotal_subunits,
            invoice_currency,
        ) else {
            continue;
        };

        subtotal_subunits -= discount;

        applied.push(CouponDiscount {
            coupon: index,
            value: discount.to_i64().unwrap_or(0),
        });
    }

    applied
}

/// What `coupons` take off `parts`, in the order they apply (R-020), and each part's taxable
/// amount after (R-070), `None` where it keeps its subtotal. A coupon discounting only some
/// add-ons, periods or charges (R-214), is taken off those lines alone, and takes nothing (nor a use) where
/// none is billed. A contract charge is none of the coupons' parts.
pub fn discount_parts(
    parts: &[Part],
    invoice_currency: &str,
    coupons: &[Coupon],
) -> (Vec<CouponDiscount>, Vec<Option<i64>>) {
    if parts.iter().any(|part| part.contract) {
        let kept: Vec<usize> = (0..parts.len()).filter(|i| !parts[*i].contract).collect();
        let discountable: Vec<Part> = kept.iter().map(|i| parts[*i]).collect();
        let (applied, discounted) = discount_parts(&discountable, invoice_currency, coupons);
        let mut taxable = vec![None; parts.len()];
        for (i, amount) in kept.into_iter().zip(discounted) {
            taxable[i] = amount;
        }
        return (applied, taxable);
    }
    let subtotals: Vec<i64> = parts.iter().map(|part| part.subtotal).collect();
    if coupons
        .iter()
        .all(|coupon| parts.iter().all(|part| coupon.whole(part)))
    {
        let subtotal = subtotals.iter().sum();
        let applied = take_off(subtotal, invoice_currency, coupons, |_| false);
        let discount = applied.iter().map(|coupon| coupon.value).sum::<i64>();
        let taxable = distribute_discount(&subtotals, u64::try_from(discount).unwrap_or(0));
        return (applied, taxable);
    }

    let mut applied = vec![];
    let mut left = subtotals.clone();
    let mut touched = vec![false; parts.len()];
    let mut subtotal_subunits = Decimal::from(subtotals.iter().sum::<i64>());
    for index in precedence(coupons) {
        let coupon = &coupons[index];
        if subtotal_subunits <= Decimal::ZERO {
            break;
        }
        if coupon.past_its_window(parts) {
            continue;
        }
        let lines: Vec<usize> = (0..parts.len())
            .filter(|i| coupon.discounts(&parts[*i]))
            .collect();
        let shares: Vec<i64> = lines
            .iter()
            .map(|i| coupon.weight(&parts[*i], left[*i]))
            .collect();
        let everything = lines.len() == parts.len()
            && parts
                .iter()
                .all(|part| coupon.unscoped(part.start) && coupon.cut(part).is_none());
        let shared = Decimal::from(shares.iter().sum::<i64>()).min(subtotal_subunits);
        let available = if everything {
            subtotal_subunits
        } else {
            // Its lines net: a credit in its scope lowers what it takes off.
            lines
                .iter()
                .map(|i| coupon.exact_weight(&parts[*i], left[*i]))
                .sum::<Decimal>()
                .min(subtotal_subunits)
        };
        if available <= Decimal::ZERO {
            continue;
        }
        let Some(discount) = off(&coupon.value, available, invoice_currency) else {
            continue;
        };
        let discount = if everything {
            discount
        } else {
            discount.min(shared)
        };
        subtotal_subunits -= discount;
        let value = discount.to_i64().unwrap_or(0);
        for ((i, share), taxable) in lines
            .iter()
            .zip(&shares)
            .zip(distribute_discount(&shares, value.to_non_negative_u64()))
        {
            if let Some(taxable) = taxable {
                left[*i] -= share - taxable;
                touched[*i] = true;
            }
        }
        applied.push(CouponDiscount {
            coupon: index,
            value,
        });
    }
    let taxable = left
        .into_iter()
        .zip(touched)
        .map(|(left, touched)| touched.then_some(left))
        .collect();
    (applied, taxable)
}

/// The uses left of a subscription's coupons, handed out to its period invoices oldest period
/// first, whatever order they are issued in (R-089): `left[i]` for `coupons[i]`, none when it
/// lasts every invoice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uses {
    left: Vec<Option<u32>>,
}

impl Uses {
    pub fn new(left: Vec<Option<u32>>) -> Self {
        Self { left }
    }

    /// What `coupons[i]` has left.
    pub fn left(&self, i: usize) -> Option<u32> {
        self.left.get(i).copied().flatten()
    }

    /// The coupons the next invoice in period order takes off `parts`, their uses taken: each
    /// with a use left, applied as R-020 applies them.
    pub fn take(&mut self, coupons: &[Coupon], parts: &[Part], currency: &str) -> Vec<usize> {
        self.take_where(coupons, parts, currency, |_| true)
    }

    /// `take` among the coupons `covers` the invoice's period: one lasting months covers none
    /// past them.
    pub fn take_where(
        &mut self,
        coupons: &[Coupon],
        parts: &[Part],
        currency: &str,
        covers: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let open: Vec<usize> = (0..coupons.len())
            .filter(|i| {
                covers(*i)
                    && self
                        .left
                        .get(*i)
                        .is_some_and(|left| left.is_none_or(|n| n > 0))
            })
            .collect();
        let inputs: Vec<Coupon> = open.iter().map(|i| coupons[*i].clone()).collect();
        let taken: Vec<usize> = discount_parts(parts, currency, &inputs)
            .0
            .iter()
            .map(|applied| open[applied.coupon])
            .collect();
        self.took(&taken);
        taken
    }

    /// Takes a use of each of `taken`: an invoice whose coupons are known.
    pub fn took(&mut self, taken: &[usize]) {
        for i in taken {
            if let Some(Some(n)) = self.left.get_mut(*i) {
                *n = n.saturating_sub(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn coupon(id: u128, value: CouponValue) -> Coupon {
        Coupon {
            coupon_id: Uuid::from_u128(id).into(),
            value,
            add_ons: None,
            until: None,
            from: None,
            off_plan: Vec::new(),
            charges: Charges::All,
        }
    }

    fn whole(subtotal: i64) -> [Part; 1] {
        [Part {
            subtotal,
            add_on: None,
            start: None,
            end: None,
            contract: false,
            charge: Charge::default(),
        }]
    }

    fn usd(amount: Decimal) -> CouponValue {
        CouponValue::Fixed {
            amount,
            currency: "USD".to_string(),
            exponent: 2,
        }
    }

    fn discount(subtotal: i64, coupons: &[Coupon]) -> i64 {
        calculate_coupons_discount(subtotal, "USD", coupons)
            .iter()
            .map(|d| d.value)
            .sum()
    }

    /// A 10 % coupon for two invoices, three drafts open: the two oldest periods take it, the
    /// third none, whichever is issued first; a draft of nothing to discount takes no use.
    /// Rules: R-089
    #[test]
    fn a_coupons_uses_go_to_the_oldest_periods_first() {
        let ten = [coupon(1, CouponValue::Percentage(Decimal::from(10)))];
        let mut uses = Uses::new(vec![Some(2)]);
        assert_eq!(uses.take(&ten, &whole(2_500), "USD"), vec![0]);
        assert_eq!(uses.take(&ten, &whole(0), "USD"), Vec::<usize>::new());
        assert_eq!(uses.take(&ten, &whole(49_597), "USD"), vec![0]);
        assert_eq!(uses.take(&ten, &whole(50_000), "USD"), Vec::<usize>::new());
        assert_eq!(uses.left(0), Some(0));

        let mut forever = Uses::new(vec![None]);
        assert_eq!(forever.take(&ten, &whole(1), "USD"), vec![0]);
        assert_eq!(forever.left(0), None);
    }

    /// A coupon past its months takes nothing off an invoice of a later period, nor a use.
    #[test]
    fn a_coupon_covers_only_the_periods_it_lasts() {
        let ten = [coupon(1, CouponValue::Percentage(Decimal::from(10)))];
        let mut forever = Uses::new(vec![None]);
        assert_eq!(
            forever.take_where(&ten, &whole(1_000), "USD", |_| true),
            vec![0]
        );
        assert_eq!(
            forever.take_where(&ten, &whole(1_000), "USD", |_| false),
            Vec::<usize>::new()
        );
        let mut once = Uses::new(vec![Some(1)]);
        assert!(
            once.take_where(&ten, &whole(1_000), "USD", |_| false)
                .is_empty()
        );
        assert_eq!(once.left(0), Some(1));
    }

    /// A fixed coupon after a 100 % one finds nothing left: the next period takes its use.
    /// Rules: R-089, R-020
    #[test]
    fn a_coupon_that_finds_nothing_left_keeps_its_use() {
        let coupons = [
            coupon(1, CouponValue::Percentage(Decimal::from(100))),
            coupon(2, usd(Decimal::from(5))),
        ];
        let mut uses = Uses::new(vec![Some(1), Some(1)]);
        assert_eq!(uses.take(&coupons, &whole(1_000), "USD"), vec![0]);
        assert_eq!(uses.take(&coupons, &whole(1_000), "USD"), vec![1]);
        assert_eq!(
            uses.take(&coupons, &whole(1_000), "USD"),
            Vec::<usize>::new()
        );
    }

    /// 50% off the Support add-on: 20.00 off its 40.00, nothing off the 100.00 plan or the
    /// 10.00 of usage; an invoice without Support takes nothing, nor a use.
    #[test]
    fn a_coupon_on_an_add_on_discounts_its_lines_alone() {
        let support: AddOnId = Uuid::from_u128(7).into();
        let half = Coupon {
            add_ons: Some(vec![support]),
            ..coupon(1, CouponValue::Percentage(Decimal::from(50)))
        };
        let plan = Part {
            subtotal: 10_000,
            add_on: None,
            start: None,
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let usage = Part {
            subtotal: 1_000,
            add_on: None,
            start: None,
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let line = Part {
            subtotal: 4_000,
            add_on: Some(support),
            start: None,
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let (applied, taxable) =
            discount_parts(&[plan, usage, line], "USD", std::slice::from_ref(&half));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 2_000
            }]
        );
        assert_eq!(taxable, vec![None, None, Some(2_000)]);

        let (applied, taxable) = discount_parts(&[plan, usage], "USD", std::slice::from_ref(&half));
        assert!(applied.is_empty());
        assert_eq!(taxable, vec![None, None]);
        let mut uses = Uses::new(vec![Some(1)]);
        assert_eq!(
            uses.take(std::slice::from_ref(&half), &[plan], "USD"),
            Vec::<usize>::new()
        );
        assert_eq!(uses.left(0), Some(1));
        assert!(calculate_coupons_discount(10_000, "USD", &[half]).is_empty());
    }

    /// 10% off everything, then 5.00 off the add-on, out of the 36.00 its line has left.
    #[test]
    fn a_coupon_on_an_add_on_takes_what_is_left_of_its_lines() {
        let support: AddOnId = Uuid::from_u128(7).into();
        let ten = coupon(1, CouponValue::Percentage(Decimal::from(10)));
        let five = Coupon {
            add_ons: Some(vec![support]),
            ..coupon(2, usd(Decimal::from(5)))
        };
        let parts = [
            Part {
                subtotal: 6_000,
                add_on: None,
                start: None,
                end: None,
                contract: false,
                charge: Charge::default(),
            },
            Part {
                subtotal: 4_000,
                add_on: Some(support),
                start: None,
                end: None,
                contract: false,
                charge: Charge::default(),
            },
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", &[five, ten]);
        assert_eq!(
            applied,
            vec![
                CouponDiscount {
                    coupon: 1,
                    value: 1_000
                },
                CouponDiscount {
                    coupon: 0,
                    value: 500
                }
            ]
        );
        assert_eq!(taxable, vec![Some(5_400), Some(3_100)]);
    }

    /// A 50.00 fee and a 100.00 termination fee: 20% takes 10.00 off the fee alone, a fixed
    /// 60.00 the 50.00 the fee has, the termination fee billed whole either way; an invoice of
    /// the termination fee alone takes nothing, nor a use.
    /// Rules: R-020, R-196
    #[test]
    fn no_coupon_discounts_a_contract_charge() {
        let twenty = coupon(1, CouponValue::Percentage(Decimal::from(20)));
        let sixty = coupon(2, usd(Decimal::from(60)));
        let fee = Part {
            subtotal: 5_000,
            add_on: None,
            start: None,
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let termination = Part {
            subtotal: 10_000,
            add_on: None,
            start: None,
            end: None,
            contract: true,
            charge: Charge::default(),
        };

        let (applied, taxable) =
            discount_parts(&[fee, termination], "USD", std::slice::from_ref(&twenty));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 1_000
            }]
        );
        assert_eq!(taxable, vec![Some(4_000), None]);

        let (applied, taxable) =
            discount_parts(&[fee, termination], "USD", std::slice::from_ref(&sixty));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 5_000
            }]
        );
        assert_eq!(taxable, vec![Some(0), None]);

        let both = [twenty, sixty];
        let (applied, taxable) = discount_parts(&[termination], "USD", &both);
        assert!(applied.is_empty());
        assert_eq!(taxable, vec![None]);
        let mut uses = Uses::new(vec![Some(1), Some(1)]);
        assert!(uses.take(&both, &[termination], "USD").is_empty());
        assert_eq!((uses.left(0), uses.left(1)), (Some(1), Some(1)));
    }

    /// "10% off for 12 months" from January 2026, on the invoice of January 2027: 1.00 off
    /// December's 10.00 of usage, nothing off January's fee, whose period starts past its months.
    /// Rules: R-089
    #[test]
    fn a_coupon_lasting_months_discounts_the_lines_of_periods_within_them() {
        let first = |year, month| NaiveDate::from_ymd_opt(year, month, 1);
        let ten = Coupon {
            until: first(2027, 1),
            ..coupon(1, CouponValue::Percentage(Decimal::from(10)))
        };
        let usage = Part {
            subtotal: 1_000,
            add_on: None,
            start: first(2026, 12),
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let fee = Part {
            subtotal: 5_000,
            add_on: None,
            start: first(2027, 1),
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let (applied, taxable) = discount_parts(&[usage, fee], "USD", std::slice::from_ref(&ten));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 100
            }]
        );
        assert_eq!(taxable, vec![Some(900), None]);
        let mut uses = Uses::new(vec![None]);
        assert!(
            uses.take(std::slice::from_ref(&ten), &[fee], "USD")
                .is_empty()
        );
    }

    /// 50 % for 3 months, Jan 1 to Apr 1 2024: a monthly line within them takes 50 %; an annual
    /// line their 91 of its 366 days, 29.84 of its 120.00 at 50 %, the rest whole; a fixed amount
    /// is still taken once off the annual invoice. Rules: R-089
    #[test]
    fn a_percentage_lasting_months_takes_their_days_of_a_longer_period() {
        let day = |y, m| NaiveDate::from_ymd_opt(y, m, 1);
        let three_months = |value| Coupon {
            until: day(2024, 4),
            ..coupon(1, value)
        };
        let half = three_months(CouponValue::Percentage(Decimal::from(50)));
        let line = |subtotal, end| Part {
            subtotal,
            add_on: None,
            start: day(2024, 1),
            end,
            contract: false,
            charge: Charge::default(),
        };

        let (applied, taxable) = discount_parts(
            &[line(1_200, day(2024, 2))],
            "USD",
            std::slice::from_ref(&half),
        );
        assert_eq!(applied[0].value, 600);
        assert_eq!(taxable, vec![Some(600)]);

        let annual = [line(12_000, day(2025, 1)), line(1_000, day(2024, 2))];
        let (applied, taxable) = discount_parts(&annual, "USD", &[half]);
        assert_eq!(applied[0].value, 1_492 + 500);
        assert_eq!(taxable, vec![Some(12_000 - 1_492), Some(500)]);

        let (applied, _) =
            discount_parts(&annual[..1], "USD", &[three_months(usd(Decimal::from(10)))]);
        assert_eq!(applied[0].value, 1_000);
    }

    /// 50 % of 90 of 365 days of 120.00 is 14.7945: 14.79, not 50 % of their 29.59 (14.80).
    /// Rules: R-001, R-089
    #[test]
    fn a_percentage_of_some_days_is_rounded_once() {
        let day = |y, m| NaiveDate::from_ymd_opt(y, m, 1);
        let half = Coupon {
            until: day(2023, 4),
            ..coupon(1, CouponValue::Percentage(Decimal::from(50)))
        };
        let annual = Part {
            subtotal: 12_000,
            add_on: None,
            start: day(2023, 1),
            end: day(2024, 1),
            contract: false,
            charge: Charge::default(),
        };
        let (applied, taxable) = discount_parts(&[annual], "USD", &[half]);
        assert_eq!(applied[0].value, 1_479);
        assert_eq!(taxable, vec![Some(12_000 - 1_479)]);
    }

    /// A phase's 10.00 off each of its periods, March to May, billing fees in advance and usage in
    /// arrears: the May invoice takes it once off May's fee and April's usage; June's, billing
    /// May's usage after the phase, takes nothing, while a percentage still discounts that usage.
    /// Rules: R-089, R-192
    #[test]
    fn a_fixed_amount_is_given_once_per_period_of_its_window() {
        let first = |month| NaiveDate::from_ymd_opt(2026, month, 1);
        let window = |value| Coupon {
            from: first(3),
            until: first(6),
            ..coupon(1, value)
        };
        let part = |subtotal, month| Part {
            subtotal,
            add_on: None,
            start: first(month),
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let may = [part(5_000, 5), part(1_800, 4)];
        let (applied, _) = discount_parts(&may, "USD", &[window(usd(Decimal::from(10)))]);
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 1_000
            }]
        );

        let june = [part(5_000, 6), part(1_800, 5)];
        let (applied, taxable) = discount_parts(&june, "USD", &[window(usd(Decimal::from(10)))]);
        assert!(applied.is_empty(), "{applied:?}");
        assert_eq!(taxable, vec![None, None]);

        let (applied, _) = discount_parts(
            &june,
            "USD",
            &[window(CouponValue::Percentage(Decimal::from(10)))],
        );
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 180
            }]
        );

        let usage_only = [part(1_800, 5)];
        let (applied, _) = discount_parts(&usage_only, "USD", &[window(usd(Decimal::from(10)))]);
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 1_000
            }],
            "billing usage alone, June's invoice is May's only one"
        );
    }

    /// Added mid-life from March: nothing off February's usage billed in arrears, 10% off
    /// March's fee; an invoice of February's usage alone spends none of its uses.
    #[test]
    fn a_coupon_added_mid_life_leaves_the_periods_before_it_alone() {
        let first = |month| NaiveDate::from_ymd_opt(2026, month, 1);
        let ten = Coupon {
            from: first(3),
            ..coupon(1, CouponValue::Percentage(Decimal::from(10)))
        };
        let usage = Part {
            subtotal: 1_000,
            add_on: None,
            start: first(2),
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let fee = Part {
            subtotal: 5_000,
            add_on: None,
            start: first(3),
            end: None,
            contract: false,
            charge: Charge::default(),
        };
        let (applied, taxable) = discount_parts(&[usage, fee], "USD", std::slice::from_ref(&ten));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 500
            }]
        );
        assert_eq!(taxable, vec![None, Some(4_500)]);
        let mut uses = Uses::new(vec![Some(1)]);
        assert!(
            uses.take(std::slice::from_ref(&ten), &[usage], "USD")
                .is_empty()
        );
    }

    #[test]
    fn a_coupon_takes_the_last_minor_unit() {
        let full = coupon(1, CouponValue::Percentage(Decimal::from(100)));
        let fixed = coupon(2, usd(Decimal::new(5, 2)));

        assert_eq!(discount(1, &[full]), 1);
        assert_eq!(discount(1, &[fixed]), 1);
    }

    #[test]
    fn two_percentages_commute() {
        let a = coupon(1, CouponValue::Percentage(Decimal::from(10)));
        let b = coupon(2, CouponValue::Percentage(Decimal::from(25)));

        let r1 = discount(10_000, &[a.clone(), b.clone()]);
        let r2 = discount(10_000, &[b, a]);

        assert_eq!(r1, r2);
        // sanity: 25% then 10% off 10000 = 7500 - 750 = 6750 -> discount 3250
        assert_eq!(r1, 3250);
    }

    /// Rules: R-001
    #[test]
    fn a_percentage_discount_rounds_half_away_from_zero() {
        let fifteen = coupon(1, CouponValue::Percentage(Decimal::from(15)));
        assert_eq!(discount(999, std::slice::from_ref(&fifteen)), 150);
        assert_eq!(discount(990, &[fifteen]), 149);
        let half = coupon(2, CouponValue::Percentage(Decimal::from(50)));
        assert_eq!(discount(999, &[half]), 500);
    }

    #[test]
    fn a_percentage_discount_is_whole_minor_units_on_the_lines() {
        let fifteen = coupon(1, CouponValue::Percentage(Decimal::from(15)));
        let (applied, taxable) = discount_parts(&whole(999), "USD", &[fifteen]);
        assert_eq!(applied[0].value, 150);
        assert_eq!(taxable, vec![Some(849)]);
    }

    #[test]
    fn two_fixed_commute() {
        let a = coupon(1, usd(Decimal::from(15)));
        let b = coupon(2, usd(Decimal::from(25)));

        let r1 = discount(10_000, &[a.clone(), b.clone()]);
        let r2 = discount(10_000, &[b, a]);

        assert_eq!(r1, r2);
        // 15 + 25 = 40 USD = 4000 subunits
        assert_eq!(r1, 4000);
    }

    #[test]
    fn two_fixed_commute_even_when_subtotal_floors() {
        // subtotal smaller than total fixed discount -> capped at subtotal regardless of order
        let a = coupon(1, usd(Decimal::from(80)));
        let b = coupon(2, usd(Decimal::from(50)));

        let r1 = discount(10_000, &[a.clone(), b.clone()]);
        let r2 = discount(10_000, &[b, a]);

        assert_eq!(r1, r2);
        assert_eq!(r1, 10_000);
    }

    #[test]
    fn percentage_applied_before_fixed() {
        // Customer-friendly precedence: percentage first.
        // 10% off 10000 = 1000 discount, then 50 USD (5000 subunits) off remaining 9000 = 5000.
        // Total discount = 6000.
        let pct = coupon(2, CouponValue::Percentage(Decimal::from(10)));
        let fix = coupon(1, usd(Decimal::from(50)));

        let r1 = discount(10_000, &[fix.clone(), pct.clone()]);
        let r2 = discount(10_000, &[pct, fix]);

        // Both orderings produce the same result thanks to type precedence.
        assert_eq!(r1, r2);
        assert_eq!(r1, 6000);
    }

    #[test]
    fn a_credit_coupon_discounts_nothing() {
        let credit = coupon(1, CouponValue::Credit);
        assert!(calculate_coupons_discount(10_000, "USD", &[credit]).is_empty());
    }

    #[test]
    fn a_fixed_coupon_in_another_currency_is_skipped() {
        let eur = coupon(
            1,
            CouponValue::Fixed {
                amount: Decimal::from(5),
                currency: "EUR".to_string(),
                exponent: 2,
            },
        );
        assert!(calculate_coupons_discount(10_000, "USD", &[eur]).is_empty());
    }

    fn spread(subtotals: &[i64], discount: u64) -> Vec<i64> {
        distribute_discount(subtotals, discount)
            .into_iter()
            .zip(subtotals)
            .map(|(taxable, subtotal)| taxable.unwrap_or(*subtotal))
            .collect()
    }

    #[test]
    fn test_simple_distribution() {
        // 60€ and 40€, 10€ off so 10%
        assert_eq!(spread(&[6000, 4000], 1000), vec![5400, 3600]);
    }

    #[test]
    fn test_remainder_distribution() {
        let subtotals = [333, 333, 334];
        let taxable = spread(&subtotals, 100);
        assert_eq!(
            subtotals.iter().sum::<i64>(),
            taxable.iter().sum::<i64>() + 100
        );
        assert_eq!(taxable, vec![300, 300, 300]);
    }

    #[test]
    fn test_discount_eq_sub_total() {
        assert_eq!(spread(&[1000, 2000], 3000), vec![0, 0]);
    }

    #[test]
    fn test_discount_gt_sub_total() {
        assert_eq!(spread(&[1000, 2000], 4000), vec![0, 0]);
    }

    #[test]
    fn lines_without_a_positive_subtotal_keep_their_taxable_amount() {
        assert_eq!(
            distribute_discount(&[1000, -500, 0], 100),
            vec![Some(900), None, None]
        );
        assert_eq!(distribute_discount(&[1000], 0), vec![None]);
    }

    /// Rules: R-070
    #[test]
    fn a_spread_past_u64_products_stays_exact() {
        let subtotals = [4_000_000_000_000, 6_000_000_000_001];
        let taxable = spread(&subtotals, 5_000_000_000_000);
        assert_eq!(taxable, vec![2_000_000_000_000, 3_000_000_000_001]);

        let half = i64::MAX / 2;
        assert_eq!(
            spread(&[i64::MAX, i64::MAX], i64::MAX as u64),
            vec![half, half + 1]
        );
    }

    fn day(month: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(2024, month, 1)
    }

    fn part(subtotal: i64, add_on: Option<AddOnId>, start: Option<NaiveDate>) -> Part {
        Part {
            subtotal,
            add_on,
            start,
            end: None,
            contract: false,
            charge: Charge::default(),
        }
    }

    /// "20% off Starter", moved to Pro on Feb 1: January's 40.00 of Starter usage billed on the
    /// Feb 1 invoice keeps 8.00 off, Pro's February 124.00 takes none, alone or not; the next
    /// invoice, undated, none either.
    /// Rules: B13
    #[test]
    fn a_coupon_off_its_plan_keeps_discounting_the_lines_before_the_switch() {
        let twenty = Coupon {
            off_plan: vec![OffPlan {
                from: day(2).unwrap(),
                until: None,
                add_ons: vec![],
            }],
            ..coupon(1, CouponValue::Percentage(Decimal::from(20)))
        };
        let arrears = part(4_000, None, day(1));
        let pro = part(12_400, None, day(2));
        let (applied, taxable) =
            discount_parts(&[arrears, pro], "USD", std::slice::from_ref(&twenty));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 800
            }]
        );
        assert_eq!(taxable, vec![Some(3_200), None]);

        let (applied, taxable) = discount_parts(&[arrears], "USD", std::slice::from_ref(&twenty));
        assert_eq!(applied[0].value, 800);
        assert_eq!(taxable, vec![Some(3_200)]);

        assert!(
            discount_parts(&[pro], "USD", std::slice::from_ref(&twenty))
                .0
                .is_empty()
        );
        assert!(calculate_coupons_discount(10_000, "USD", &[twenty]).is_empty());
    }

    /// Off its plan in February only: 10% of January's 10.00 and March's 30.00, nothing off
    /// February's 20.00; the next invoice is discounted whole again.
    /// Rules: B13
    #[test]
    fn a_coupon_back_on_its_plan_discounts_again() {
        let ten = Coupon {
            off_plan: vec![OffPlan {
                from: day(2).unwrap(),
                until: day(3),
                add_ons: vec![],
            }],
            ..coupon(1, CouponValue::Percentage(Decimal::from(10)))
        };
        let parts = [
            part(1_000, None, day(1)),
            part(2_000, None, day(2)),
            part(3_000, None, day(3)),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", std::slice::from_ref(&ten));
        assert_eq!(applied[0].value, 400);
        assert_eq!(taxable, vec![Some(900), None, Some(2_700)]);
        assert_eq!(discount(10_000, &[ten]), 1_000);
    }

    /// Off its plan in February and again from April: 10% of January's and March's lines only,
    /// each window kept.
    /// Rules: B13
    #[test]
    fn every_window_off_its_plan_is_kept() {
        let off = |from: u32, until: Option<u32>| OffPlan {
            from: day(from).unwrap(),
            until: until.and_then(day),
            add_ons: vec![],
        };
        let ten = Coupon {
            off_plan: vec![off(2, Some(3)), off(4, None)],
            ..coupon(1, CouponValue::Percentage(Decimal::from(10)))
        };
        let parts = [
            part(1_000, None, day(1)),
            part(2_000, None, day(2)),
            part(3_000, None, day(3)),
            part(4_000, None, day(4)),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", std::slice::from_ref(&ten));
        assert_eq!(applied[0].value, 400);
        assert_eq!(taxable, vec![Some(900), None, Some(2_700), None]);
        assert!(calculate_coupons_discount(10_000, "USD", &[ten]).is_empty());
    }

    /// "20% off Starter, or Support": off Starter from Feb 1, it takes 20% of January's 50.00
    /// and of February's 20.00 of Support, nothing of Pro's 99.00.
    /// Rules: B13
    #[test]
    fn a_coupon_off_its_plan_narrows_to_its_add_ons_from_the_switch() {
        let support: AddOnId = Uuid::from_u128(7).into();
        let twenty = Coupon {
            off_plan: vec![OffPlan {
                from: day(2).unwrap(),
                until: None,
                add_ons: vec![support],
            }],
            ..coupon(1, CouponValue::Percentage(Decimal::from(20)))
        };
        let parts = [
            part(5_000, None, day(1)),
            part(9_900, None, day(2)),
            part(2_000, Some(support), day(2)),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", &[twenty]);
        assert_eq!(applied[0].value, 1_400);
        assert_eq!(taxable, vec![Some(4_000), None, Some(1_600)]);
    }

    /// 50% off Support, whose lines are +40.00 and a 30.00 credit: 5.00 off their net 10.00,
    /// taken off the positive line; nothing off the plan's 100.00.
    #[test]
    fn a_scoped_coupon_nets_the_negative_lines_in_its_scope() {
        let support: AddOnId = Uuid::from_u128(7).into();
        let half = Coupon {
            add_ons: Some(vec![support]),
            ..coupon(1, CouponValue::Percentage(Decimal::from(50)))
        };
        let parts = [
            part(10_000, None, None),
            part(4_000, Some(support), None),
            part(-3_000, Some(support), None),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", std::slice::from_ref(&half));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 500
            }]
        );
        assert_eq!(taxable, vec![None, Some(3_500), None]);

        let credit_only = [part(10_000, None, None), part(-3_000, Some(support), None)];
        assert!(discount_parts(&credit_only, "USD", &[half]).0.is_empty());
    }

    fn charged(subtotal: i64, kind: ChargeKind, product: u128) -> Part {
        Part {
            charge: Charge {
                kind: Some(kind),
                product: Some(Uuid::from_u128(product).into()),
            },
            ..part(subtotal, None, None)
        }
    }

    /// "20% off fixed fees": 20.00 off the 100.00 platform fee, nothing off 30.00 of seats nor
    /// 50.00 of usage; an invoice of usage alone takes nothing, nor a use.
    /// Rules: R-214
    #[test]
    fn a_coupon_on_fixed_fees_discounts_their_lines_alone() {
        let twenty = Coupon {
            charges: Charges::Kinds(vec![ChargeKind::Fixed]),
            ..coupon(1, CouponValue::Percentage(Decimal::from(20)))
        };
        let parts = [
            charged(10_000, ChargeKind::Fixed, 1),
            charged(3_000, ChargeKind::Seats, 2),
            charged(5_000, ChargeKind::Usage, 3),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", std::slice::from_ref(&twenty));
        assert_eq!(
            applied,
            vec![CouponDiscount {
                coupon: 0,
                value: 2_000
            }]
        );
        assert_eq!(taxable, vec![Some(8_000), None, None]);

        let mut uses = Uses::new(vec![Some(1)]);
        assert!(
            uses.take(std::slice::from_ref(&twenty), &parts[2..], "USD")
                .is_empty()
        );
        assert_eq!(uses.left(0), Some(1));
        assert!(calculate_coupons_discount(10_000, "USD", &[twenty]).is_empty());
    }

    /// 60.00 off the Analytics product: its 40.00 of usage and 10.00 fee, 50.00 in all, are
    /// taken whole; the 100.00 platform fee keeps its price. A line of no product matches none.
    /// Rules: R-214
    #[test]
    fn a_coupon_on_some_products_stops_at_what_they_bill() {
        let analytics: ProductId = Uuid::from_u128(9).into();
        let sixty = Coupon {
            charges: Charges::Products(vec![analytics]),
            ..coupon(1, usd(Decimal::from(60)))
        };
        let parts = [
            charged(10_000, ChargeKind::Fixed, 1),
            charged(4_000, ChargeKind::Usage, 9),
            charged(1_000, ChargeKind::Fixed, 9),
            part(2_000, None, None),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", &[sixty]);
        assert_eq!(applied[0].value, 5_000);
        assert_eq!(taxable, vec![None, Some(0), Some(0), None]);
    }

    /// 10% off everything, then 50% off seats out of what the seats have left: 30.00 of seats
    /// after 10% is 27.00, of which 13.50 comes off.
    /// Rules: R-214, R-020
    #[test]
    fn a_coupon_on_some_charges_takes_what_is_left_of_their_lines() {
        let ten = coupon(1, CouponValue::Percentage(Decimal::from(10)));
        let half = Coupon {
            charges: Charges::Kinds(vec![ChargeKind::Seats]),
            ..coupon(2, CouponValue::Percentage(Decimal::from(50)))
        };
        let parts = [
            charged(7_000, ChargeKind::Fixed, 1),
            charged(3_000, ChargeKind::Seats, 2),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", &[ten, half]);
        assert_eq!(
            applied.iter().map(|a| a.value).collect::<Vec<_>>(),
            vec![1_000, 1_350]
        );
        assert_eq!(taxable, vec![Some(6_300), Some(1_350)]);
    }

    /// A coupon on fixed fees and on the Support add-on discounts the add-on's fixed fee alone.
    /// Rules: R-214
    #[test]
    fn a_charge_scope_narrows_an_add_on_scope() {
        let support: AddOnId = Uuid::from_u128(7).into();
        let half = Coupon {
            add_ons: Some(vec![support]),
            charges: Charges::Kinds(vec![ChargeKind::Fixed]),
            ..coupon(1, CouponValue::Percentage(Decimal::from(50)))
        };
        let on_support = |kind| Part {
            add_on: Some(support),
            ..charged(2_000, kind, 3)
        };
        let parts = [
            charged(5_000, ChargeKind::Fixed, 1),
            on_support(ChargeKind::Fixed),
            on_support(ChargeKind::Usage),
        ];
        let (applied, taxable) = discount_parts(&parts, "USD", &[half]);
        assert_eq!(applied[0].value, 1_000);
        assert_eq!(taxable, vec![None, Some(1_000), None]);
    }
}
