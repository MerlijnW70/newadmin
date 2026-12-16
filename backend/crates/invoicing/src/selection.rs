use db::DbError;
use documents::view::plain;
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::choice::{LineChoice, QuantityChoice, TieredLine, choose, tiered_lines};
use crate::codes::CHOICES_DIFFER_FROM_ACCEPTANCE;
use crate::convert::ensure_optional;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub include: Vec<Uuid>,
    pub quantities: Vec<LineChoice>,
}

pub fn choices_differ() -> AppError {
    AppError::Conflict {
        code: CHOICES_DIFFER_FROM_ACCEPTANCE,
        message: "The choices differ from what the client accepted".into(),
    }
}

pub fn distinct(ids: &[Uuid]) -> Vec<Uuid> {
    let mut found: Vec<Uuid> = Vec::new();
    for id in ids {
        if !found.contains(id) {
            found.push(*id);
        }
    }
    found
}

pub fn quoted(lines: &[TieredLine]) -> Vec<QuantityChoice> {
    lines
        .iter()
        .filter(|line| !line.tiers.is_empty())
        .map(|line| QuantityChoice {
            line_id: line.line_id,
            quantity: plain(line.quantity.value()),
        })
        .collect()
}

pub fn complete(given: &[QuantityChoice], lines: &[TieredLine]) -> AppResult<Vec<LineChoice>> {
    let mut all = quoted(lines);
    all.extend_from_slice(given);
    let mut chosen = choose(&all, lines)?;
    let place = |choice: &LineChoice| lines.iter().position(|line| line.line_id == choice.line_id);
    chosen.sort_by_key(place);
    Ok(chosen)
}

pub fn recorded(chosen: &[LineChoice]) -> Vec<QuantityChoice> {
    chosen
        .iter()
        .map(|choice| QuantityChoice {
            line_id: choice.line_id,
            quantity: plain(choice.quantity.value()),
        })
        .collect()
}

fn sorted_ids(ids: &[Uuid]) -> Vec<Uuid> {
    let mut ids = distinct(ids);
    ids.sort();
    ids
}

fn sorted_choices(choices: &[LineChoice]) -> Vec<LineChoice> {
    let mut choices = choices.to_vec();
    choices.sort_by_key(|choice| choice.line_id);
    choices
}

pub fn agree(given: Option<&[Uuid]>, accepted: &[Uuid]) -> AppResult<()> {
    match given {
        Some(given) if sorted_ids(given) != sorted_ids(accepted) => Err(choices_differ()),
        _ => Ok(()),
    }
}

pub fn agree_quantities(given: Option<&[LineChoice]>, accepted: &[LineChoice]) -> AppResult<()> {
    match given {
        Some(given) if sorted_choices(given) != sorted_choices(accepted) => Err(choices_differ()),
        _ => Ok(()),
    }
}

pub(crate) async fn optional_lines(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Uuid>> {
    let ids =
        sqlx::query_scalar("SELECT id FROM document_lines WHERE document_id = $1 AND optional")
            .bind(id)
            .fetch_all(conn)
            .await
            .map_err(DbError::from)?;
    Ok(ids)
}

pub(crate) async fn accepted_selection(
    conn: &mut PgConnection,
    id: Uuid,
    include: Option<&[Uuid]>,
    quantities: Option<&[QuantityChoice]>,
) -> AppResult<Selection> {
    let include = distinct(include.unwrap_or_default());
    ensure_optional(&include, &optional_lines(&mut *conn, id).await?)?;
    let lines = tiered_lines(conn, id).await?;
    let quantities = complete(quantities.unwrap_or_default(), &lines)?;
    Ok(Selection {
        include,
        quantities,
    })
}

pub(crate) async fn converted_selection(
    conn: &mut PgConnection,
    id: Uuid,
    include: Option<&[Uuid]>,
    quantities: Option<&[QuantityChoice]>,
) -> AppResult<Selection> {
    let chosen = include.unwrap_or_default().to_vec();
    ensure_optional(&chosen, &optional_lines(&mut *conn, id).await?)?;
    let lines = tiered_lines(conn, id).await?;
    let quantities = choose(quantities.unwrap_or_default(), &lines)?;
    Ok(Selection {
        include: chosen,
        quantities,
    })
}

pub(crate) async fn recorded_selection(
    conn: &mut PgConnection,
    id: Uuid,
    accepted: (&[Uuid], &[QuantityChoice]),
    include: Option<&[Uuid]>,
    quantities: Option<&[QuantityChoice]>,
) -> AppResult<Selection> {
    let given = accepted_selection(&mut *conn, id, include, quantities).await?;
    let lines = tiered_lines(conn, id).await?;
    let recorded = choose(accepted.1, &lines)?;
    agree(include.map(|_| given.include.as_slice()), accepted.0)?;
    let given_quantities = quantities.map(|_| given.quantities.as_slice());
    agree_quantities(given_quantities, &recorded)?;
    Ok(Selection {
        include: accepted.0.to_vec(),
        quantities: recorded,
    })
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
