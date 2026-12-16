use db::DbError;
use documents::header::STALE_NOUN;
use documents::{DocumentKind, DocumentRelation, DocumentStatus, invalid_transition};
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::choice::LineChoice;

const COPY_LINES: &str = "WITH source AS MATERIALIZED ( \
     SELECT gen_random_uuid() AS copy_id, l.id, l.organization_id, l.description, \
     COALESCE(choice.quantity, l.quantity) AS quantity, l.unit, \
     COALESCE(choice.unit_price, l.unit_price) AS unit_price, l.vat_category, \
     l.vat_basis_points, l.kind, l.details, l.period_start, l.period_end, l.period_label, \
     l.tier_mode, CASE WHEN $4::uuid[] IS NULL THEN l.position \
     ELSE (row_number() OVER (ORDER BY l.position))::integer END AS position \
     FROM document_lines l LEFT JOIN UNNEST($5::uuid[], $6::numeric[], $7::numeric[]) \
     AS choice(line_id, quantity, unit_price) ON choice.line_id = l.id \
     WHERE l.document_id = $1 \
     AND ($4::uuid[] IS NULL OR NOT l.optional OR l.id = ANY($4::uuid[]))), \
     copied AS (INSERT INTO document_lines (id, organization_id, document_id, position, \
     description, quantity, unit, unit_price, vat_category, vat_basis_points, kind, optional, \
     details, period_start, period_end, period_label, tier_mode) \
     SELECT copy_id, organization_id, $2, position, description, quantity * $3::integer, unit, \
     unit_price, vat_category, vat_basis_points, kind, false, details, period_start, \
     period_end, period_label, tier_mode FROM source) \
     INSERT INTO document_line_tiers (line_id, organization_id, from_quantity, unit_price) \
     SELECT source.copy_id, tier.organization_id, tier.from_quantity, tier.unit_price \
     FROM document_line_tiers tier JOIN source ON source.id = tier.line_id";

pub type Stored = Option<(i32, DocumentKind, DocumentStatus)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines<'a> {
    Negated,
    Chosen(&'a [Uuid], &'a [LineChoice]),
}

pub fn source_refusal(
    stored: Stored,
    expected: i32,
    kind: DocumentKind,
    status: DocumentStatus,
) -> AppResult<()> {
    match stored {
        None => Err(AppError::NotFound),
        Some((version, _, _)) if version != expected => Err(AppError::stale_version(STALE_NOUN)),
        Some((_, found, state)) if found != kind || state != status => Err(invalid_transition()),
        Some(_) => Ok(()),
    }
}

pub(crate) async fn check_source(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
    kind: DocumentKind,
    status: DocumentStatus,
) -> AppResult<()> {
    let stored: Option<(i32, String, String)> =
        sqlx::query_as("SELECT version, kind, status FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    let stored = stored
        .map(|(version, kind, status)| {
            Ok::<_, AppError>((
                version,
                DocumentKind::stored(&kind)?,
                DocumentStatus::stored(&status)?,
            ))
        })
        .transpose()?;
    source_refusal(stored, expected, kind, status)
}

pub fn keeps_intro(relation: DocumentRelation) -> bool {
    relation == DocumentRelation::ConvertedFrom
}

pub(crate) async fn copy_header(
    conn: &mut PgConnection,
    source: Uuid,
    kind: DocumentKind,
    relation: DocumentRelation,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO documents (organization_id, kind, client_id, locale, \
         discount_basis_points, notes, subject, intro, related_document_id, relation) \
         SELECT organization_id, $2, client_id, locale, discount_basis_points, notes, subject, \
         CASE WHEN $4 THEN intro END, id, $3 \
         FROM documents WHERE id = $1 RETURNING id",
    )
    .bind(source)
    .bind(kind.as_str())
    .bind(relation.as_str())
    .bind(keeps_intro(relation))
    .fetch_one(conn)
    .await
}

pub fn copy_plan(lines: Lines<'_>) -> (i32, Option<Vec<Uuid>>, &[LineChoice]) {
    match lines {
        Lines::Negated => (-1, None, &[]),
        Lines::Chosen(ids, choices) => (1, Some(ids.to_vec()), choices),
    }
}

pub(crate) async fn copy_lines(
    conn: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    lines: Lines<'_>,
) -> AppResult<()> {
    let (factor, chosen, choices) = copy_plan(lines);
    let ids: Vec<Uuid> = choices.iter().map(|choice| choice.line_id).collect();
    let quantities: Vec<_> = choices
        .iter()
        .map(|choice| choice.quantity.value())
        .collect();
    let prices: Vec<_> = choices
        .iter()
        .map(|choice| choice.price.map(|price| price.amount()))
        .collect();
    sqlx::query(COPY_LINES)
        .bind(from)
        .bind(to)
        .bind(factor)
        .bind(chosen)
        .bind(ids)
        .bind(quantities)
        .bind(prices)
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use DocumentKind::{Invoice, Quote};
    use DocumentStatus::{Draft, Issued};
    use kernel::money::{Currency, Quantity, UnitPrice};

    fn stored(version: i32, kind: DocumentKind, status: DocumentStatus) -> Stored {
        Some((version, kind, status))
    }

    #[test]
    fn sources_are_checked_for_version_kind_and_status() {
        let check = |stored| source_refusal(stored, 3, Invoice, Issued);
        assert_eq!(check(None), Err(AppError::NotFound));
        assert_eq!(check(stored(3, Invoice, Issued)), Ok(()));
        assert_eq!(
            check(stored(2, Invoice, Issued)),
            Err(AppError::stale_version(STALE_NOUN))
        );
        assert_eq!(
            check(stored(4, Quote, Draft)),
            Err(AppError::stale_version(STALE_NOUN))
        );
        assert_eq!(check(stored(3, Invoice, Draft)), Err(invalid_transition()));
        assert_eq!(check(stored(3, Quote, Issued)), Err(invalid_transition()));
    }

    #[test]
    fn only_conversions_keep_the_intro() {
        assert!(keeps_intro(DocumentRelation::ConvertedFrom));
        assert!(!keeps_intro(DocumentRelation::Credits));
    }

    #[test]
    fn credits_negate_every_line_and_conversions_keep_the_chosen_ones() {
        assert_eq!(copy_plan(Lines::Negated), (-1, None, &[][..]));
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let choices = [
            LineChoice {
                line_id: ids[0],
                quantity: Quantity::parse("2500").unwrap(),
                price: Some(UnitPrice::parse("195.00", Currency::Eur).unwrap()),
            },
            LineChoice {
                line_id: ids[1],
                quantity: Quantity::parse("1000").unwrap(),
                price: None,
            },
        ];
        let plan = copy_plan(Lines::Chosen(&ids, &choices));
        assert_eq!(plan, (1, Some(ids.to_vec()), &choices[..]));
        let none = copy_plan(Lines::Chosen(&[], &[]));
        assert_eq!(none, (1, Some(Vec::new()), &[][..]));
    }
}
