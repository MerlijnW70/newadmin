use documents::{Document, DocumentLine, LinePeriod, LineVat, TierMode};
use kernel::AppResult;
use kernel::money::Cents;

use crate::codes::{Category, discount_reason, unit_code};
use crate::inconsistent;
use crate::totals::{Sign, UBL_FRACTION, UBL_SIGN};

pub const MAX_NAME_CHARS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UblLine {
    pub position: i32,
    pub quantity: String,
    pub unit_code: &'static str,
    pub net: i64,
    pub name: String,
    pub description: Option<String>,
    pub category: Category,
    pub price: String,
    pub note: Option<String>,
    pub period: Option<(String, String)>,
    pub base_quantity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowance {
    pub reason: String,
    pub amount: i64,
    pub category: Category,
}

pub fn category(vat: &LineVat) -> Category {
    Category {
        code: vat.category.clone(),
        basis_points: vat.basis_points,
    }
}

pub fn item_name(description: &str) -> String {
    let first = description.lines().next().unwrap_or_default();
    first.trim().chars().take(MAX_NAME_CHARS).collect()
}

pub fn period(period: &LinePeriod) -> (String, String) {
    let end = period.end.as_ref().unwrap_or(&period.start);
    (period.start.clone(), end.clone())
}

pub fn item(line: &DocumentLine, sign: Sign) -> AppResult<UblLine> {
    let name = item_name(&line.description);
    let description = (line.description != name).then(|| line.description.clone());
    let quantity = sign.quantity(&line.quantity);
    let package = line.tier_mode == TierMode::Package;
    let price = if package {
        &line.unit_price
    } else {
        &line.effective_unit_price
    };
    Ok(UblLine {
        position: line.position,
        base_quantity: package.then(|| quantity.clone()),
        quantity,
        unit_code: unit_code(line.unit),
        net: sign.apply(
            Cents::parse(&line.net, UBL_FRACTION, UBL_SIGN)
                .ok_or_else(|| inconsistent("amount"))?,
        )?,
        name,
        description,
        category: category(&line.vat),
        price: price.clone(),
        note: line.details.clone(),
        period: line.period.as_ref().map(period),
    })
}

pub fn discount(line: &DocumentLine) -> AppResult<Allowance> {
    let amount = Cents::parse(&line.net, UBL_FRACTION, UBL_SIGN)
        .ok_or_else(|| inconsistent("amount"))?
        .checked_abs()
        .ok_or_else(|| inconsistent("amount"))?;
    Ok(Allowance {
        reason: line.description.clone(),
        amount,
        category: category(&line.vat),
    })
}

pub fn document_allowances(document: &Document, sign: Sign) -> AppResult<Vec<Allowance>> {
    let mut allowances = Vec::new();
    for row in &document.totals.breakdown {
        let amount = sign.apply(
            Cents::parse(&row.allowance, UBL_FRACTION, UBL_SIGN)
                .ok_or_else(|| inconsistent("amount"))?,
        )?;
        if amount != 0 {
            let basis_points = document
                .discount_basis_points
                .ok_or_else(|| inconsistent("discount"))?;
            allowances.push(Allowance {
                reason: discount_reason(document.locale, basis_points),
                amount,
                category: Category {
                    code: row.category.clone(),
                    basis_points: row.basis_points,
                },
            });
        }
    }
    Ok(allowances)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_first_line_of_at_most_one_hundred_characters() {
        assert_eq!(MAX_NAME_CHARS, 100);
        assert_eq!(item_name("Design\nSecond line"), "Design");
        assert_eq!(item_name("  Design  \r\nSecond"), "Design");
        assert_eq!(item_name(""), "");
        let long = "é".repeat(101);
        assert_eq!(item_name(&long), "é".repeat(100));
        assert_eq!(item_name(&"x".repeat(100)), "x".repeat(100));
    }
}
