//! A document put together from its priced lines: what an earlier estimate took off them put
//! back, the coupons (R-020, R-089) spread over them (R-070), and once the store resolved their
//! taxes, the discount restated net (R-031).

use chrono::NaiveDate;
use common_domain::ids::AddOnId;

use crate::assembly::discount::{
    Charge, Coupon, CouponDiscount, Part, discount_parts, distribute_discount,
};
use crate::assembly::tax_inclusive::net_coupons;
use crate::credit::allocation::Overflow;
use crate::document::Line;

/// What assembling a document reads beyond its lines.
#[derive(Clone, Debug, PartialEq)]
pub struct AssemblyInputs {
    pub currency: String,
    /// The coupons applicable to this document.
    pub coupons: Vec<Coupon>,
    /// A discount given as an amount (a one-off invoice), instead of coupons.
    pub discount: Option<u64>,
    /// The add-on each line bills, by place; a line past them bills none.
    pub add_ons: Vec<Option<AddOnId>>,
    /// The service period each line charges, `[start, end)` by place, which a coupon lasting
    /// months reads; a line past them is within any coupon's months.
    pub periods: Vec<Option<(NaiveDate, NaiveDate)>>,
    /// Whether each line is a contract charge, by place, which takes no share of a discount
    /// (R-020); a line past them is none.
    pub contract: Vec<bool>,
    /// What each line charges for, by place, which a coupon limited to some charges reads
    /// (R-214); a line past them is none of them.
    pub charges: Vec<Charge>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assembled {
    /// Each line's taxable amount after the discount, before tax.
    pub lines: Vec<Line>,
    /// What each coupon took off, in the order they apply.
    pub coupons: Vec<CouponDiscount>,
    pub discount: u64,
}

/// The lines with the discount off their taxable amounts, ready to be taxed. A line kept from an
/// earlier estimate gets back what that estimate took off it, so assembling is idempotent.
pub fn assemble(lines: Vec<Line>, inputs: &AssemblyInputs) -> Assembled {
    let mut lines = lines;
    // The discount is spread afresh: a line kept from an earlier estimate keeps none of its share.
    for line in &mut lines {
        line.promotional = None;
        line.taxable = line.figures.subtotal;
    }
    let subtotals: Vec<i64> = lines.iter().map(|line| line.figures.subtotal).collect();
    let contract = |i: usize| inputs.contract.get(i).copied().unwrap_or(false);
    let (coupons, discount, taxable) = match inputs.discount {
        Some(discount) => {
            let discountable: Vec<i64> = subtotals
                .iter()
                .enumerate()
                .map(|(i, subtotal)| if contract(i) { 0 } else { *subtotal })
                .collect();
            (
                Vec::new(),
                discount,
                distribute_discount(&discountable, discount),
            )
        }
        None => {
            let parts: Vec<Part> = subtotals
                .iter()
                .enumerate()
                .map(|(i, subtotal)| Part {
                    subtotal: *subtotal,
                    add_on: inputs.add_ons.get(i).copied().flatten(),
                    start: inputs.periods.get(i).copied().flatten().map(|p| p.0),
                    end: inputs.periods.get(i).copied().flatten().map(|p| p.1),
                    contract: contract(i),
                    charge: inputs.charges.get(i).copied().unwrap_or_default(),
                })
                .collect();
            let (coupons, taxable) = discount_parts(&parts, &inputs.currency, &inputs.coupons);
            let discount = coupons.iter().map(|coupon| coupon.value).sum::<i64>();
            (coupons, u64::try_from(discount).unwrap_or(0), taxable)
        }
    };
    for (line, taxable) in lines.iter_mut().zip(taxable) {
        if let Some(taxable) = taxable {
            line.taxable = taxable;
        }
    }
    Assembled {
        lines,
        coupons,
        discount,
    }
}

/// The document discount restated to match lines the tax pass netted (R-031): less the part of
/// it that was tax, the promotional credit's own tax staying with it; and the coupons' values
/// shared over it, None when they already add up to it.
pub fn net_discount(
    discount: i64,
    discount_tax: i64,
    lines: &[Line],
    coupons: &[i64],
) -> Result<(i64, Option<Vec<i64>>), Overflow> {
    let sum = |amount: fn(&Line) -> i64| {
        lines
            .iter()
            .try_fold(0_i64, |sum, line| sum.checked_add(amount(line)))
            .ok_or(Overflow)
    };
    let quoted = sum(|line| line.promotional.unwrap_or(0))?;
    let net = sum(Line::net_promotional)?;
    let net_discount = discount - (discount_tax - (quoted - net));
    Ok((net_discount, net_coupons(coupons, net_discount)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::discount::CouponValue;
    use crate::document::{Figures, LineKind};
    use rust_decimal::Decimal;
    use uuid::Uuid;

    fn line(amount: i64) -> Line {
        Line {
            id: amount.to_string(),
            kind: LineKind::Fee,
            subscription: None,
            product: None,
            figures: Figures {
                subtotal: amount,
                unit_price: None,
                list_unit_price: None,
                sub_lines: Vec::new(),
            },
            quote: None,
            taxable: amount,
            tax: 0,
            total: amount,
            tax_rate: Decimal::ZERO,
            taxes: Vec::new(),
            promotional: None,
            taxed_at_redemption: false,
        }
    }

    fn inputs(coupons: Vec<Coupon>) -> AssemblyInputs {
        AssemblyInputs {
            currency: "USD".to_owned(),
            coupons,
            discount: None,
            add_ons: Vec::new(),
            periods: Vec::new(),
            contract: Vec::new(),
            charges: Vec::new(),
        }
    }

    /// 50% off the add-on billed on the second line: its 40.00 taxable 20.00, the plan's 60.00
    /// whole.
    #[test]
    fn a_coupon_on_an_add_on_is_spread_over_its_lines_alone() {
        let support = Uuid::from_u128(7).into();
        let assembled = assemble(
            vec![line(6_000), line(4_000)],
            &AssemblyInputs {
                add_ons: vec![None, Some(support)],
                ..inputs(vec![Coupon {
                    coupon_id: Uuid::from_u128(1).into(),
                    value: CouponValue::Percentage(Decimal::from(50)),
                    add_ons: Some(vec![support]),
                    until: None,
                    from: None,
                    off_plan: Vec::new(),
                    charges: Default::default(),
                }])
            },
        );
        assert_eq!(assembled.discount, 2_000);
        assert_eq!(
            assembled
                .lines
                .iter()
                .map(|l| l.taxable)
                .collect::<Vec<_>>(),
            vec![6_000, 2_000]
        );
    }

    /// 10% then 5.00 off 60.00 and 40.00: 15.00 off, spread 9.00 and 6.00.
    #[test]
    fn coupons_apply_in_order_and_spread_over_the_lines() {
        let coupons = vec![
            Coupon {
                coupon_id: Uuid::from_u128(1).into(),
                value: CouponValue::Fixed {
                    amount: Decimal::from(5),
                    currency: "USD".to_owned(),
                    exponent: 2,
                },
                add_ons: None,
                until: None,
                from: None,
                off_plan: Vec::new(),
                charges: Default::default(),
            },
            Coupon {
                coupon_id: Uuid::from_u128(2).into(),
                value: CouponValue::Percentage(Decimal::from(10)),
                add_ons: None,
                until: None,
                from: None,
                off_plan: Vec::new(),
                charges: Default::default(),
            },
        ];
        let assembled = assemble(vec![line(6_000), line(4_000)], &inputs(coupons));
        assert_eq!(assembled.discount, 1_500);
        assert_eq!(
            assembled
                .coupons
                .iter()
                .map(|c| (c.coupon, c.value))
                .collect::<Vec<_>>(),
            vec![(1, 1_000), (0, 500)]
        );
        assert_eq!(
            assembled
                .lines
                .iter()
                .map(|l| l.taxable)
                .collect::<Vec<_>>(),
            vec![5_100, 3_400]
        );
    }

    /// 60.00 of fees and a 100.00 termination fee: 10% takes 6.00 off the fees alone, and an
    /// edit spreading that 6.00 again leaves the termination fee whole too.
    /// Rules: R-020, R-070
    #[test]
    fn a_contract_charge_takes_no_share_of_the_discount() {
        let ten = Coupon {
            coupon_id: Uuid::from_u128(1).into(),
            value: CouponValue::Percentage(Decimal::from(10)),
            add_ons: None,
            until: None,
            from: None,
            off_plan: Vec::new(),
            charges: Default::default(),
        };
        let taxable = |assembled: &Assembled| {
            assembled
                .lines
                .iter()
                .map(|l| l.taxable)
                .collect::<Vec<_>>()
        };
        let lines = vec![line(6_000), line(10_000)];
        let contract = vec![false, true];
        let discounted = assemble(
            lines.clone(),
            &AssemblyInputs {
                contract: contract.clone(),
                ..inputs(vec![ten])
            },
        );
        assert_eq!(discounted.discount, 600);
        assert_eq!(taxable(&discounted), vec![5_400, 10_000]);

        let edited = assemble(
            lines,
            &AssemblyInputs {
                discount: Some(600),
                contract,
                ..inputs(Vec::new())
            },
        );
        assert_eq!(taxable(&edited), vec![5_400, 10_000]);
    }

    /// A line kept from an earlier estimate is assembled as if it were priced afresh.
    #[test]
    fn assembling_is_idempotent() {
        let first = assemble(vec![line(1_000)], &inputs(Vec::new()));
        let mut kept = first.lines.clone();
        kept[0].taxable -= 300;
        kept[0].promotional = Some(300);
        assert_eq!(assemble(kept, &inputs(Vec::new())), first);
    }

    /// A line kept from a draft a 25 % coupon discounted, 5000 taxable 3750, assembled once the
    /// coupon is no longer the invoice's: taxable 5000 again, none of the earlier share left.
    #[test]
    fn a_kept_line_sheds_a_discount_the_invoice_no_longer_takes() {
        let discounted = assemble(
            vec![line(5_000)],
            &inputs(vec![Coupon {
                coupon_id: Uuid::from_u128(1).into(),
                value: CouponValue::Percentage(Decimal::from(25)),
                add_ons: None,
                until: None,
                from: None,
                off_plan: Vec::new(),
                charges: Default::default(),
            }]),
        );
        assert_eq!(discounted.lines[0].taxable, 3_750);
        let assembled = assemble(discounted.lines, &inputs(Vec::new()));
        assert_eq!(assembled.discount, 0);
        assert_eq!(assembled.lines[0].taxable, 5_000);
    }

    #[test]
    fn a_tax_inclusive_discount_is_restated_net() {
        // 10.00 off quoted prices, of which 1.67 was tax: 8.33 off the net lines.
        let (discount, coupons) = net_discount(1_000, 167, &[line(8_333)], &[500, 500]).unwrap();
        assert_eq!(discount, 833);
        assert_eq!(coupons.map(|c| c.iter().sum::<i64>()), Some(833));
    }
}
