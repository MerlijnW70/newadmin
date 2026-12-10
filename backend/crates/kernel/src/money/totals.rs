use std::collections::BTreeMap;

use rust_decimal::Decimal;

use super::amount::ensure_same;
use super::{Currency, Money, MoneyError, Quantity, UnitPrice, VatRate, round_to_cents};

const FULL_BASIS_POINTS: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineAmount {
    pub net: Money,
    pub vat: VatRate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Discount {
    Percent { basis_points: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentInput {
    pub currency: Currency,
    pub lines: Vec<LineAmount>,
    pub discount: Option<Discount>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VatGroup {
    pub rate: VatRate,
    pub lines_net: Money,
    pub allowance: Money,
    pub taxable: Money,
    pub tax: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Totals {
    pub lines_net: Money,
    pub allowance_total: Money,
    pub tax_exclusive: Money,
    pub vat_total: Money,
    pub payable: Money,
    pub breakdown: Vec<VatGroup>,
}

pub fn line_net(qty: Quantity, price: UnitPrice) -> Result<Money, MoneyError> {
    let exact = qty
        .value()
        .checked_mul(price.amount())
        .ok_or(MoneyError::Overflow)?;
    Ok(Money::from_cents(round_to_cents(exact)?, price.currency()))
}

fn apply_basis_points(amount: Money, basis_points: u32) -> Result<Money, MoneyError> {
    let exact = Decimal::new(amount.cents(), 2)
        .checked_mul(Decimal::new(i64::from(basis_points), 4))
        .ok_or(MoneyError::Overflow)?;
    Ok(Money::from_cents(round_to_cents(exact)?, amount.currency()))
}

fn discount_basis_points(discount: Option<Discount>) -> Result<u32, MoneyError> {
    match discount {
        None => Ok(0),
        Some(Discount::Percent { basis_points }) if basis_points <= FULL_BASIS_POINTS => {
            Ok(basis_points)
        }
        Some(Discount::Percent { .. }) => Err(MoneyError::InvalidDiscount),
    }
}

fn group_lines(input: &DocumentInput) -> Result<BTreeMap<VatRate, Money>, MoneyError> {
    let mut groups: BTreeMap<VatRate, Money> = BTreeMap::new();
    for line in &input.lines {
        ensure_same(line.net.currency(), input.currency)?;
        let current = groups
            .get(&line.vat)
            .copied()
            .unwrap_or(Money::zero(input.currency));
        groups.insert(line.vat, current.checked_add(line.net)?);
    }
    Ok(groups)
}

fn build_group(rate: VatRate, lines_net: Money, discount: u32) -> Result<VatGroup, MoneyError> {
    let allowance = apply_basis_points(lines_net, discount)?;
    let taxable = lines_net.checked_sub(allowance)?;
    let tax = apply_basis_points(taxable, rate.basis_points())?;
    Ok(VatGroup {
        rate,
        lines_net,
        allowance,
        taxable,
        tax,
    })
}

pub fn compute_totals(input: &DocumentInput) -> Result<Totals, MoneyError> {
    let discount = discount_basis_points(input.discount)?;
    let breakdown = group_lines(input)?
        .into_iter()
        .map(|(rate, lines_net)| build_group(rate, lines_net, discount))
        .collect::<Result<Vec<_>, _>>()?;
    let currency = input.currency;
    let lines_net = Money::sum(breakdown.iter().map(|group| group.lines_net), currency)?;
    let allowance_total = Money::sum(breakdown.iter().map(|group| group.allowance), currency)?;
    let vat_total = Money::sum(breakdown.iter().map(|group| group.tax), currency)?;
    let tax_exclusive = lines_net.checked_sub(allowance_total)?;
    let payable = tax_exclusive.checked_add(vat_total)?;
    Ok(Totals {
        lines_net,
        allowance_total,
        tax_exclusive,
        vat_total,
        payable,
        breakdown,
    })
}
