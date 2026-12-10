use documents::Document;
use kernel::AppResult;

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

pub fn cents(text: &str) -> AppResult<i64> {
    let invalid = || inconsistent("amount");
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').ok_or_else(invalid)?;
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !plain(whole) || !plain(fraction) || fraction.len() != 2 {
        return Err(invalid());
    }
    let value: i64 = format!("{whole}{fraction}")
        .parse()
        .map_err(|_| invalid())?;
    Ok(if negative { -value } else { value })
}

pub fn amount(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let value = cents.unsigned_abs();
    format!("{sign}{}.{:02}", value / 100, value % 100)
}

pub fn total(values: impl IntoIterator<Item = i64>) -> AppResult<i64> {
    values.into_iter().try_fold(0_i64, |sum, value| {
        sum.checked_add(value).ok_or_else(|| inconsistent("amount"))
    })
}

fn signed(sign: Sign, text: &str) -> AppResult<i64> {
    sign.apply(cents(text)?)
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
    fn amounts_parse_from_and_print_as_two_decimals() {
        let cases = [
            ("0.00", 0),
            ("225.00", 22_500),
            ("-0.50", -50),
            ("-1234.05", -123_405),
        ];
        for (text, value) in cases {
            assert_eq!(cents(text), Ok(value), "{text}");
            assert_eq!(amount(value), text, "{text}");
        }
        assert_eq!(amount(i64::MIN), "-92233720368547758.08");
        for bad in [
            "1", "1.5", "1.005", ".50", "1.", "a.00", "1.0a", "--1.00", "+1.00", "",
        ] {
            let error = cents(bad).unwrap_err();
            assert_eq!(error, inconsistent("amount"), "{bad}");
        }
        assert!(cents("99999999999999999999.00").is_err());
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
