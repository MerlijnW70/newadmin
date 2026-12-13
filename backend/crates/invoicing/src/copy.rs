use db::DbError;
use documents::header::STALE_NOUN;
use documents::invalid_transition;
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

const COPY_LINES: &str = "WITH source AS MATERIALIZED ( \
     SELECT gen_random_uuid() AS copy_id, id, organization_id, description, quantity, unit, \
     unit_price, vat_category, vat_basis_points, kind, \
     CASE WHEN $4::uuid[] IS NULL THEN position \
     ELSE (row_number() OVER (ORDER BY position))::integer END AS position \
     FROM document_lines WHERE document_id = $1 \
     AND ($4::uuid[] IS NULL OR NOT optional OR id = ANY($4::uuid[]))), \
     copied AS (INSERT INTO document_lines (id, organization_id, document_id, position, \
     description, quantity, unit, unit_price, vat_category, vat_basis_points, kind, optional) \
     SELECT copy_id, organization_id, $2, position, description, quantity * $3::integer, unit, \
     unit_price, vat_category, vat_basis_points, kind, false FROM source) \
     INSERT INTO document_line_tiers (line_id, organization_id, from_quantity, unit_price) \
     SELECT source.copy_id, tier.organization_id, tier.from_quantity, tier.unit_price \
     FROM document_line_tiers tier JOIN source ON source.id = tier.line_id";

pub type Stored = Option<(i32, String, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines<'a> {
    Negated,
    Chosen(&'a [Uuid]),
}

pub fn source_refusal(stored: Stored, expected: i32, kind: &str, status: &str) -> AppResult<()> {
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
    kind: &str,
    status: &str,
) -> AppResult<()> {
    let stored = sqlx::query_as("SELECT version, kind, status FROM documents WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    source_refusal(stored, expected, kind, status)
}

pub(crate) async fn copy_header(
    conn: &mut PgConnection,
    source: Uuid,
    kind: &str,
    relation: &str,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO documents (organization_id, kind, client_id, locale, \
         discount_basis_points, notes, related_document_id, relation) \
         SELECT organization_id, $2, client_id, locale, discount_basis_points, notes, id, $3 \
         FROM documents WHERE id = $1 RETURNING id",
    )
    .bind(source)
    .bind(kind)
    .bind(relation)
    .fetch_one(conn)
    .await
}

pub fn copy_plan(lines: Lines<'_>) -> (i32, Option<Vec<Uuid>>) {
    match lines {
        Lines::Negated => (-1, None),
        Lines::Chosen(ids) => (1, Some(ids.to_vec())),
    }
}

pub(crate) async fn copy_lines(
    conn: &mut PgConnection,
    from: Uuid,
    to: Uuid,
    lines: Lines<'_>,
) -> AppResult<()> {
    let (factor, chosen) = copy_plan(lines);
    sqlx::query(COPY_LINES)
        .bind(from)
        .bind(to)
        .bind(factor)
        .bind(chosen)
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(version: i32, kind: &str, status: &str) -> Stored {
        Some((version, kind.into(), status.into()))
    }

    #[test]
    fn sources_are_checked_for_version_kind_and_status() {
        let check = |stored| source_refusal(stored, 3, "invoice", "issued");
        assert_eq!(check(None), Err(AppError::NotFound));
        assert_eq!(check(stored(3, "invoice", "issued")), Ok(()));
        assert_eq!(
            check(stored(2, "invoice", "issued")),
            Err(AppError::stale_version(STALE_NOUN))
        );
        assert_eq!(
            check(stored(4, "quote", "draft")),
            Err(AppError::stale_version(STALE_NOUN))
        );
        assert_eq!(
            check(stored(3, "invoice", "draft")),
            Err(invalid_transition())
        );
        assert_eq!(
            check(stored(3, "quote", "issued")),
            Err(invalid_transition())
        );
    }

    #[test]
    fn credits_negate_every_line_and_conversions_keep_the_chosen_ones() {
        assert_eq!(copy_plan(Lines::Negated), (-1, None));
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
        assert_eq!(copy_plan(Lines::Chosen(&ids)), (1, Some(ids.to_vec())));
        assert_eq!(copy_plan(Lines::Chosen(&[])), (1, Some(Vec::new())));
    }
}
