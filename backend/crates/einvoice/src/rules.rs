use kernel::AppResult;

use crate::inconsistent;
use crate::totals::{Amounts, total};

fn rule(holds: bool, id: &str) -> AppResult<()> {
    if holds { Ok(()) } else { Err(inconsistent(id)) }
}

fn difference(left: i64, right: i64) -> AppResult<i64> {
    left.checked_sub(right)
        .ok_or_else(|| inconsistent("amount"))
}

pub fn check(amounts: &Amounts) -> AppResult<()> {
    let monetary = &amounts.monetary;
    let lines = total(amounts.lines.iter().map(|line| line.net))?;
    rule(lines == monetary.line_extension, "BR-CO-10")?;
    let exclusive = difference(monetary.line_extension, monetary.allowance_total)?;
    rule(monetary.tax_exclusive == exclusive, "BR-CO-13")?;
    let taxes = total(amounts.subtotals.iter().map(|subtotal| subtotal.tax))?;
    rule(monetary.tax_total == taxes, "BR-CO-14")?;
    let inclusive = monetary.tax_exclusive.checked_add(monetary.tax_total);
    rule(inclusive == Some(monetary.tax_inclusive), "BR-CO-15")?;
    for subtotal in &amounts.subtotals {
        let category = &subtotal.category;
        let lines = amounts
            .lines
            .iter()
            .filter(|line| &line.category == category);
        let allowances = amounts.allowances.iter();
        let allowances = allowances.filter(|allowance| &allowance.category == category);
        let lines = total(lines.map(|line| line.net))?;
        let allowances = total(allowances.map(|allowance| allowance.amount))?;
        rule(
            subtotal.taxable == difference(lines, allowances)?,
            "BR-S-08",
        )?;
    }
    let negative = amounts.lines.iter().any(|line| line.price.starts_with('-'));
    rule(!negative, "BR-27")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::Category;
    use crate::lines::{Allowance, UblLine};
    use crate::totals::{Monetary, Subtotal};

    fn category(code: &str, basis_points: u32) -> Category {
        Category {
            code: code.into(),
            basis_points,
        }
    }

    fn line(net: i64, category: Category) -> UblLine {
        UblLine {
            position: 1,
            quantity: "1".into(),
            unit_code: "H87",
            net,
            name: "Item".into(),
            description: None,
            category,
            price: "1".into(),
            note: None,
            period: None,
            base_quantity: None,
        }
    }

    fn valid() -> Amounts {
        let high = category("S", 2100);
        let reverse = category("AE", 0);
        Amounts {
            lines: vec![
                line(10_000, high.clone()),
                line(5_000, high.clone()),
                line(2_000, reverse.clone()),
            ],
            allowances: vec![
                Allowance {
                    reason: "Discount".into(),
                    amount: 1_000,
                    category: high.clone(),
                },
                Allowance {
                    reason: "Discount 5%".into(),
                    amount: 100,
                    category: reverse.clone(),
                },
            ],
            subtotals: vec![
                Subtotal {
                    category: high,
                    taxable: 14_000,
                    tax: 2_940,
                },
                Subtotal {
                    category: reverse,
                    taxable: 1_900,
                    tax: 0,
                },
            ],
            monetary: Monetary {
                line_extension: 17_000,
                allowance_total: 1_100,
                tax_exclusive: 15_900,
                tax_total: 2_940,
                tax_inclusive: 18_840,
                payable: 18_840,
            },
        }
    }

    type Edit = fn(&mut Amounts);

    fn broken(edit: impl Fn(&mut Amounts)) -> AppResult<()> {
        let mut amounts = valid();
        edit(&mut amounts);
        check(&amounts)
    }

    #[test]
    fn consistent_amounts_pass() {
        assert_eq!(check(&valid()), Ok(()));
        assert_eq!(broken(|a| a.lines[0].price = "0".into()), Ok(()));
    }

    #[test]
    fn every_rule_refuses_a_tampered_input() {
        let cases: [(&str, Edit); 7] = [
            ("BR-CO-10", |a| a.lines[0].net += 1),
            ("BR-CO-13", |a| a.monetary.allowance_total += 1),
            ("BR-CO-14", |a| a.subtotals[0].tax += 1),
            ("BR-CO-15", |a| a.monetary.tax_inclusive += 1),
            ("BR-S-08", |a| {
                a.allowances[1].category = category("S", 2100)
            }),
            ("BR-S-08", |a| a.lines[2].category = category("AE", 1)),
            ("BR-27", |a| a.lines[1].price = "-0.01".into()),
        ];
        for (id, edit) in cases {
            let error = broken(edit).unwrap_err();
            assert_eq!(error, inconsistent(id), "{id}");
            assert_eq!(error.code(), "internal");
        }
    }

    #[test]
    fn overflowing_sums_are_inconsistent() {
        let error = broken(|a| a.monetary.allowance_total = i64::MIN).unwrap_err();
        assert_eq!(error, inconsistent("amount"));
        let error = broken(|a| a.monetary.tax_total = i64::MAX).unwrap_err();
        assert_eq!(error, inconsistent("BR-CO-14"));
        let error = broken(|a| {
            a.monetary.tax_exclusive = i64::MAX;
            a.monetary.allowance_total = 17_000 - i64::MAX;
            a.monetary.tax_total = 1;
            a.subtotals[0].tax = 1;
            a.subtotals[1].tax = 0;
        });
        assert_eq!(error.unwrap_err(), inconsistent("BR-CO-15"));
    }
}
