use documents::Document;
use kernel::AppResult;
use kernel::money::{Cents, Fraction, Sign as Signs};

use crate::codes::Category;
use crate::inconsistent;
use crate::lines::{Allowance, UblLine, discount, document_allowances, item};

pub const ITEM: &str = "item";
pub const DISCOUNT: &str = "discount";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sign {
    pub negate: bool,
}

impl Sign {
    pub fn apply(self, cents: i64) -> AppResult<i64> {
        if self.negate {
            cents.checked_neg().ok_or_else(|| inconsistent("amount"))
        } else {
            Ok(cents)
        }
    }

    pub fn quantity(self, quantity: &str) -> String {
        match (self.negate, quantity.strip_prefix('-')) {
            (false, _) => quantity.to_string(),
            (true, Some(positive)) => positive.to_string(),
            (true, None) if quantity == "0" => quantity.to_string(),
            (true, None) => format!("-{quantity}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtotal {
    pub category: Category,
    pub taxable: i64,
    pub tax: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Monetary {
    pub line_extension: i64,
    pub allowance_total: i64,
    pub tax_exclusive: i64,
    pub tax_total: i64,
    pub tax_inclusive: i64,
    pub payable: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Amounts {
    pub lines: Vec<UblLine>,
    pub allowances: Vec<Allowance>,
    pub subtotals: Vec<Subtotal>,
    pub monetary: Monetary,
}

pub const UBL_FRACTION: Fraction = Fraction::UpTo2;
pub const UBL_SIGN: Signs = Signs::Signed;

pub fn total(values: impl IntoIterator<Item = i64>) -> AppResult<i64> {
    values.into_iter().try_fold(0_i64, |sum, value| {
        sum.checked_add(value).ok_or_else(|| inconsistent("amount"))
    })
}

fn signed(sign: Sign, text: &str) -> AppResult<i64> {
    let cents = Cents::parse(text, UBL_FRACTION, UBL_SIGN);
    sign.apply(cents.ok_or_else(|| inconsistent("amount"))?)
}

pub fn amounts(document: &Document, sign: Sign) -> AppResult<Amounts> {
    let mut lines = Vec::new();
    let mut allowances = Vec::new();
    for line in &document.lines {
        if line.optional {
            return Err(inconsistent("optional line"));
        }
        match line.kind.as_str() {
            ITEM => lines.push(item(line, sign)?),
            DISCOUNT => allowances.push(discount(line)?),
            _ => return Err(inconsistent("line kind")),
        }
    }
    allowances.extend(document_allowances(document, sign)?);
    let totals = &document.totals;
    let mut subtotals = Vec::new();
    for row in &totals.breakdown {
        subtotals.push(Subtotal {
            category: Category {
                code: row.category.clone(),
                basis_points: row.basis_points,
            },
            taxable: signed(sign, &row.taxable)?,
            tax: signed(sign, &row.tax)?,
        });
    }
    let payable = signed(sign, &totals.payable)?;
    let monetary = Monetary {
        line_extension: total(lines.iter().map(|line| line.net))?,
        allowance_total: total(allowances.iter().map(|allowance| allowance.amount))?,
        tax_exclusive: signed(sign, &totals.tax_exclusive)?,
        tax_total: signed(sign, &totals.vat_total)?,
        tax_inclusive: payable,
        payable,
    };
    Ok(Amounts {
        lines,
        allowances,
        subtotals,
        monetary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVOICE: Sign = Sign { negate: false };
    const CREDIT: Sign = Sign { negate: true };

    #[test]
    fn amounts_parse_with_the_ubl_rules() {
        let cases = [
            ("0.00", 0),
            ("225.00", 22_500),
            ("-0.50", -50),
            ("-1234.05", -123_405),
            ("1", 100),
            ("1.5", 150),
        ];
        for (text, value) in cases {
            assert_eq!(signed(INVOICE, text), Ok(value), "{text}");
            assert_eq!(signed(CREDIT, text), Ok(-value), "{text}");
        }
        assert_eq!((UBL_FRACTION, UBL_SIGN), (Fraction::UpTo2, Signs::Signed));
        let bad = ["1.005", ".50", "1.", "a.00", "1.0a", "--1.00", "+1.00", ""];
        for text in bad.into_iter().chain(["99999999999999999999.00"]) {
            assert_eq!(signed(INVOICE, text), Err(inconsistent("amount")), "{text}");
        }
    }

    #[test]
    fn credit_notes_negate_amounts_and_quantities() {
        assert_eq!(INVOICE.apply(-500), Ok(-500));
        assert_eq!(CREDIT.apply(-500), Ok(500));
        assert_eq!(CREDIT.apply(500), Ok(-500));
        assert_eq!(CREDIT.apply(i64::MIN), Err(inconsistent("amount")));
        assert_eq!(INVOICE.quantity("-2.5"), "-2.5");
        assert_eq!(INVOICE.quantity("3"), "3");
        assert_eq!(CREDIT.quantity("-2.5"), "2.5");
        assert_eq!(CREDIT.quantity("3"), "-3");
        assert_eq!(CREDIT.quantity("0"), "0");
    }

    #[test]
    fn totals_add_up_or_overflow() {
        assert_eq!(total([]), Ok(0));
        assert_eq!(total([1, 2, -5]), Ok(-2));
        assert_eq!(total([i64::MAX, 1]), Err(inconsistent("amount")));
        assert_eq!((ITEM, DISCOUNT), ("item", "discount"));
    }
}
