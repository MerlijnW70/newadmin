use kernel::AppResult;
use kernel::money::{Quantity, UnitPrice};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::frozen::{FrozenTotals, discount_of};
use crate::model::LineRow;
use crate::view::{computed, load_lines};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineChoice {
    pub line_id: Uuid,
    pub quantity: Quantity,
    pub price: Option<UnitPrice>,
}

fn chosen_line(mut line: LineRow, chosen: &[LineChoice]) -> LineRow {
    if let Some(choice) = chosen.iter().find(|choice| choice.line_id == line.id) {
        line.quantity = choice.quantity.value();
        if let Some(price) = choice.price {
            line.unit_price = price.amount();
        }
    }
    line.optional = false;
    line
}

pub(crate) fn selected(
    lines: Vec<LineRow>,
    include: &[Uuid],
    chosen: &[LineChoice],
) -> Vec<LineRow> {
    lines
        .into_iter()
        .filter(|line| !line.optional || include.contains(&line.id))
        .map(|line| chosen_line(line, chosen))
        .collect()
}

pub async fn selection_totals(
    conn: &mut PgConnection,
    id: Uuid,
    include: &[Uuid],
    chosen: &[LineChoice],
) -> AppResult<FrozenTotals> {
    let discount = discount_of(&mut *conn, id).await?;
    let lines = load_lines(conn, &[id]).await?;
    computed(discount, &selected(lines, include, chosen))
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
