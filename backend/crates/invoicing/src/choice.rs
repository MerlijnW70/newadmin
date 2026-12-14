use db::DbError;
use documents::codes::PACKAGE_QUANTITY_NOT_A_TIER;
use documents::{Tier, TierMode};
use kernel::money::{Currency, MoneyError, Quantity, UnitPrice};
use kernel::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::{Decimal, Uuid};
use utoipa::ToSchema;

use crate::codes::{QUANTITY_NOT_OFFERED, UNKNOWN_LINE};

pub const FIELD: &str = "quantities";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct QuantityChoice {
    pub line_id: Uuid,
    pub quantity: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TieredLine {
    pub line_id: Uuid,
    pub mode: TierMode,
    pub quantity: Quantity,
    pub tiers: Vec<Tier>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineChoice {
    pub line_id: Uuid,
    pub quantity: Quantity,
    pub price: Option<UnitPrice>,
}

pub fn unknown_line() -> AppError {
    AppError::invalid(
        FIELD,
        UNKNOWN_LINE,
        "Only lines with tiers of this quote can be chosen",
    )
}

pub fn not_a_package() -> AppError {
    AppError::invalid(
        FIELD,
        PACKAGE_QUANTITY_NOT_A_TIER,
        "Choose one of the package quantities",
    )
}

pub fn not_offered() -> AppError {
    AppError::invalid(
        FIELD,
        QUANTITY_NOT_OFFERED,
        "Choose one of the offered quantities",
    )
}

fn package(line: &TieredLine, quantity: Option<Quantity>) -> AppResult<LineChoice> {
    let tier = line
        .tiers
        .iter()
        .find(|tier| Some(tier.from_quantity) == quantity)
        .ok_or_else(not_a_package)?;
    Ok(LineChoice {
        line_id: line.line_id,
        quantity: tier.from_quantity,
        price: Some(tier.unit_price),
    })
}

fn unit(line: &TieredLine, quantity: Option<Quantity>) -> AppResult<LineChoice> {
    let starts = line.tiers.iter().map(|tier| tier.from_quantity);
    let mut offered = std::iter::once(line.quantity).chain(starts);
    let quantity = offered
        .find(|offered| Some(*offered) == quantity)
        .ok_or_else(not_offered)?;
    Ok(LineChoice {
        line_id: line.line_id,
        quantity,
        price: None,
    })
}

fn choose_one(choice: &QuantityChoice, lines: &[TieredLine]) -> AppResult<LineChoice> {
    let line = lines
        .iter()
        .find(|line| line.line_id == choice.line_id && !line.tiers.is_empty())
        .ok_or_else(unknown_line)?;
    let quantity = Quantity::parse(&choice.quantity).ok();
    match line.mode {
        TierMode::Package => package(line, quantity),
        TierMode::Unit => unit(line, quantity),
    }
}

pub fn choose(choices: &[QuantityChoice], lines: &[TieredLine]) -> AppResult<Vec<LineChoice>> {
    let mut chosen: Vec<LineChoice> = Vec::new();
    for choice in choices {
        let line = choose_one(choice, lines)?;
        chosen.retain(|earlier| earlier.line_id != line.line_id);
        chosen.push(line);
    }
    Ok(chosen)
}

pub type TierRow = (Uuid, String, Decimal, Decimal, Decimal);

fn stored(_: MoneyError) -> AppError {
    AppError::Internal("stored line tier is invalid".into())
}

pub fn group(rows: Vec<TierRow>, currency: Currency) -> AppResult<Vec<TieredLine>> {
    let mut lines: Vec<TieredLine> = Vec::new();
    for (line_id, mode, quantity, from_quantity, unit_price) in rows {
        let tier = Tier {
            from_quantity: Quantity::from_decimal(from_quantity).map_err(stored)?,
            unit_price: UnitPrice::from_decimal(unit_price, currency).map_err(stored)?,
        };
        match lines.iter_mut().find(|line| line.line_id == line_id) {
            Some(line) => line.tiers.push(tier),
            None => lines.push(TieredLine {
                line_id,
                mode: TierMode::try_from(mode)?,
                quantity: Quantity::from_decimal(quantity).map_err(stored)?,
                tiers: vec![tier],
            }),
        }
    }
    Ok(lines)
}

pub async fn tiered_lines(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<TieredLine>> {
    let rows: Vec<TierRow> = sqlx::query_as(
        "SELECT l.id, l.tier_mode, l.quantity, t.from_quantity, t.unit_price \
         FROM document_lines l JOIN document_line_tiers t ON t.line_id = l.id \
         WHERE l.document_id = $1 ORDER BY l.position, t.from_quantity",
    )
    .bind(id)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    group(rows, Currency::Eur)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(from: &str, price: &str) -> Tier {
        Tier {
            from_quantity: Quantity::parse(from).unwrap(),
            unit_price: UnitPrice::parse(price, Currency::Eur).unwrap(),
        }
    }

    fn quantity(text: &str) -> Quantity {
        Quantity::parse(text).unwrap()
    }

    fn pick(line_id: Uuid, quantity: &str) -> QuantityChoice {
        QuantityChoice {
            line_id,
            quantity: quantity.into(),
        }
    }

    const PACKAGE: Uuid = Uuid::from_u128(1);
    const FLYERS: Uuid = Uuid::from_u128(2);
    const PLAIN: Uuid = Uuid::from_u128(3);

    fn lines() -> Vec<TieredLine> {
        vec![
            TieredLine {
                line_id: PACKAGE,
                mode: TierMode::Package,
                quantity: quantity("1000"),
                tiers: vec![tier("500", "95"), tier("1000", "135")],
            },
            TieredLine {
                line_id: FLYERS,
                mode: TierMode::Unit,
                quantity: quantity("250"),
                tiers: vec![tier("500", "0.80"), tier("1000", "0.60")],
            },
            TieredLine {
                line_id: PLAIN,
                mode: TierMode::Unit,
                quantity: quantity("3"),
                tiers: Vec::new(),
            },
        ]
    }

    fn package(quantity_text: &str, price: &str) -> LineChoice {
        LineChoice {
            line_id: PACKAGE,
            quantity: quantity(quantity_text),
            price: Some(UnitPrice::parse(price, Currency::Eur).unwrap()),
        }
    }

    fn flyers(quantity_text: &str) -> LineChoice {
        LineChoice {
            line_id: FLYERS,
            quantity: quantity(quantity_text),
            price: None,
        }
    }

    fn field(error: AppError) -> Vec<(String, &'static str)> {
        let AppError::Validation { fields } = error else {
            unreachable!()
        };
        fields
            .into_iter()
            .map(|f| (f.field, f.code.as_str()))
            .collect()
    }

    #[test]
    fn package_lines_take_a_tier_quantity_and_its_price() {
        let lines = lines();
        assert_eq!(choose(&[], &lines), Ok(Vec::new()));
        let chosen = choose(&[pick(PACKAGE, "500")], &lines);
        assert_eq!(chosen, Ok(vec![package("500", "95")]));
        let chosen = choose(&[pick(PACKAGE, "1000.00")], &lines);
        assert_eq!(chosen, Ok(vec![package("1000", "135")]));
        for refused in ["750", "250", "x", "-500", ""] {
            let result = choose(&[pick(PACKAGE, refused)], &lines);
            assert_eq!(result, Err(not_a_package()), "{refused}");
        }
    }

    #[test]
    fn unit_tier_lines_take_their_own_quantity_or_a_tier_start() {
        let lines = lines();
        for (text, expected) in [("250", "250"), ("500", "500"), ("1000.000", "1000")] {
            let chosen = choose(&[pick(FLYERS, text)], &lines);
            assert_eq!(chosen, Ok(vec![flyers(expected)]), "{text}");
        }
        for refused in ["750", "1", "x", "-250"] {
            let result = choose(&[pick(FLYERS, refused)], &lines);
            assert_eq!(result, Err(not_offered()), "{refused}");
        }
    }

    #[test]
    fn only_lines_with_tiers_can_be_chosen() {
        let lines = lines();
        for line_id in [PLAIN, Uuid::from_u128(9)] {
            let result = choose(&[pick(line_id, "3")], &lines);
            assert_eq!(result, Err(unknown_line()));
        }
        let later = choose(&[pick(FLYERS, "500"), pick(PLAIN, "3")], &lines);
        assert_eq!(later, Err(unknown_line()));
    }

    #[test]
    fn the_last_choice_for_a_line_wins() {
        let lines = lines();
        let choices = [
            pick(PACKAGE, "500"),
            pick(FLYERS, "1000"),
            pick(PACKAGE, "1000"),
        ];
        let chosen = choose(&choices, &lines);
        assert_eq!(chosen, Ok(vec![flyers("1000"), package("1000", "135")]));
        let again = choose(&[pick(FLYERS, "500"), pick(FLYERS, "250")], &lines);
        assert_eq!(again, Ok(vec![flyers("250")]));
    }

    #[test]
    fn each_refusal_names_the_quantities_field_and_its_code() {
        assert_eq!(FIELD, "quantities");
        let found = |code| vec![("quantities".to_string(), code)];
        assert_eq!(field(unknown_line()), found("unknown_line"));
        assert_eq!(field(not_a_package()), found("package_quantity_not_a_tier"));
        assert_eq!(field(not_offered()), found("quantity_not_offered"));
    }

    #[test]
    fn stored_rows_group_into_lines_with_their_tiers() {
        let decimal = |text: &str| quantity(text).value();
        let row = |id: Uuid, mode: &str, from: &str, price: &str| -> TierRow {
            (
                id,
                mode.into(),
                decimal("250"),
                decimal(from),
                decimal(price),
            )
        };
        let rows = vec![
            row(FLYERS, "unit", "500", "0.80"),
            row(PACKAGE, "package", "500", "95"),
            row(FLYERS, "unit", "1000", "0.60"),
        ];
        let grouped = group(rows, Currency::Eur).unwrap();
        let expected = vec![
            TieredLine {
                line_id: FLYERS,
                mode: TierMode::Unit,
                quantity: quantity("250"),
                tiers: vec![tier("500", "0.80"), tier("1000", "0.60")],
            },
            TieredLine {
                line_id: PACKAGE,
                mode: TierMode::Package,
                quantity: quantity("250"),
                tiers: vec![tier("500", "95")],
            },
        ];
        assert_eq!(grouped, expected);
        assert_eq!(group(Vec::new(), Currency::Eur), Ok(Vec::new()));
        let invalid = AppError::Internal("stored line tier is invalid".into());
        let grouped = |row: TierRow| group(vec![row], Currency::Eur);
        let mut bad = row(FLYERS, "unit", "500", "0.80");
        bad.3 = Decimal::new(1, 5);
        assert_eq!(grouped(bad), Err(invalid.clone()));
        let mut bad = row(FLYERS, "unit", "500", "0.80");
        bad.4 = Decimal::new(1, 5);
        assert_eq!(grouped(bad), Err(invalid.clone()));
        let mut bad = row(FLYERS, "unit", "500", "0.80");
        bad.2 = Decimal::from(2_000_000_000_i64);
        assert_eq!(grouped(bad), Err(invalid));
        let bad = row(FLYERS, "both", "500", "0.80");
        assert!(matches!(grouped(bad), Err(AppError::Internal(_))));
    }
}
