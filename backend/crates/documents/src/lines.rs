use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use kernel::{AppError, AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::TOO_MANY_LINES;
use crate::extras::validate_line_for;
use crate::frozen::ensure_within_limits;
use crate::header::claim;
use crate::kind::DocumentKind;
use crate::model::ValidLine;
use crate::model::{Document, LineInput};
use crate::validate::validate_line;
use crate::view::load_document;

pub const MAX_LINES: i64 = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AddLine {
    pub id: Uuid,
    pub expected_version: i32,
    pub line: LineInput,
    pub position: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateLine {
    pub id: Uuid,
    pub expected_version: i32,
    pub line_id: Uuid,
    pub line: LineInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RemoveLine {
    pub id: Uuid,
    pub expected_version: i32,
    pub line_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MoveLine {
    pub id: Uuid,
    pub expected_version: i32,
    pub line_id: Uuid,
    pub position: u32,
}

pub fn too_many_lines() -> AppError {
    AppError::Conflict {
        code: TOO_MANY_LINES,
        message: "A document holds at most 500 lines".into(),
    }
}

fn normalized_line(input: &LineInput) -> Value {
    match validate_line(input) {
        Ok(valid) => valid.audit(),
        Err(_) => json!(input),
    }
}

pub(crate) fn insert_position(position: Option<u32>, count: i64) -> i64 {
    position.map_or(count + 1, |position| {
        i64::from(position).clamp(1, count + 1)
    })
}

pub(crate) fn move_position(position: u32, count: i64) -> i64 {
    i64::from(position).clamp(1, count)
}

async fn document_kind(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<DocumentKind>> {
    let kind: Option<String> = sqlx::query_scalar("SELECT kind FROM documents WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    kind.as_deref().map(DocumentKind::stored).transpose()
}

async fn checked_line(
    conn: &mut PgConnection,
    id: Uuid,
    input: &LineInput,
) -> AppResult<ValidLine> {
    let kind = document_kind(conn, id).await?;
    validate_line_for(kind, input)
}

async fn replace_tiers(ctx: &mut CommandCtx<'_>, line_id: Uuid, line: &ValidLine) -> AppResult<()> {
    sqlx::query("DELETE FROM document_line_tiers WHERE line_id = $1")
        .bind(line_id)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
    let quantities: Vec<_> = line.tiers.iter().map(|t| t.from_quantity.value()).collect();
    let prices: Vec<_> = line.tiers.iter().map(|t| t.unit_price.amount()).collect();
    let tenant = ctx.tenant();
    sqlx::query(
        "INSERT INTO document_line_tiers (line_id, organization_id, from_quantity, unit_price) \
         SELECT $1, $2, tier.from_quantity, tier.unit_price \
         FROM UNNEST($3::numeric[], $4::numeric[]) AS tier(from_quantity, unit_price)",
    )
    .bind(line_id)
    .bind(tenant.as_uuid())
    .bind(quantities)
    .bind(prices)
    .execute(ctx.conn())
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn count_lines(conn: &mut PgConnection, id: Uuid) -> AppResult<i64> {
    let count = sqlx::query_scalar("SELECT count(*) FROM document_lines WHERE document_id = $1")
        .bind(id)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(count)
}

async fn line_position(conn: &mut PgConnection, id: Uuid, line_id: Uuid) -> AppResult<i64> {
    let position: Option<i32> = sqlx::query_scalar(
        "SELECT position FROM document_lines WHERE id = $1 AND document_id = $2",
    )
    .bind(line_id)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    position.map(i64::from).ok_or(AppError::NotFound)
}

async fn insert(
    ctx: &mut CommandCtx<'_>,
    id: Uuid,
    position: i64,
    line: &ValidLine,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE document_lines SET position = position + 1 \
         WHERE document_id = $1 AND position >= $2",
    )
    .bind(id)
    .bind(position)
    .execute(ctx.conn())
    .await
    .map_err(DbError::from)?;
    let tenant = ctx.tenant();
    let (start, end, label) = line.period_columns();
    let line_id: Uuid = sqlx::query_scalar(
        "INSERT INTO document_lines (organization_id, document_id, position, description, \
         quantity, unit, unit_price, vat_category, vat_basis_points, kind, optional, details, \
         period_start, period_end, period_label, tier_mode) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13::date, $14::date, $15, \
         $16) RETURNING id",
    )
    .bind(tenant.as_uuid())
    .bind(id)
    .bind(position)
    .bind(&line.description)
    .bind(line.quantity.value())
    .bind(line.unit.as_str())
    .bind(line.unit_price.amount())
    .bind(line.vat.category().code())
    .bind(i64::from(line.vat.basis_points()))
    .bind(line.kind.as_str())
    .bind(line.optional)
    .bind(&line.details)
    .bind(start)
    .bind(end)
    .bind(label)
    .bind(line.tier_mode.as_str())
    .fetch_one(ctx.conn())
    .await
    .map_err(DbError::from)?;
    replace_tiers(ctx, line_id, line).await
}

impl Command for AddLine {
    const NAME: &'static str = "documents.add_line";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn audit_input(&self) -> Value {
        json!({
            "id": self.id,
            "expected_version": self.expected_version,
            "line": normalized_line(&self.line),
            "position": self.position,
        })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let line = checked_line(ctx.conn(), self.id, &self.line).await?;
        claim(ctx.conn(), self.id, self.expected_version).await?;
        let count = count_lines(ctx.conn(), self.id).await?;
        if count >= MAX_LINES {
            return Err(too_many_lines());
        }
        let position = insert_position(self.position, count);
        insert(ctx, self.id, position, &line).await?;
        ensure_within_limits(ctx.conn(), self.id).await?;
        load_document(ctx.conn(), self.id).await
    }
}

impl Command for UpdateLine {
    const NAME: &'static str = "documents.update_line";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn audit_input(&self) -> Value {
        json!({
            "id": self.id,
            "expected_version": self.expected_version,
            "line_id": self.line_id,
            "line": normalized_line(&self.line),
        })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let line = checked_line(ctx.conn(), self.id, &self.line).await?;
        claim(ctx.conn(), self.id, self.expected_version).await?;
        let (start, end, label) = line.period_columns();
        let updated = sqlx::query(
            "UPDATE document_lines SET description = $3, quantity = $4, unit = $5, \
             unit_price = $6, vat_category = $7, vat_basis_points = $8, kind = $9, \
             optional = $10, details = $11, period_start = $12::date, period_end = $13::date, \
             period_label = $14, tier_mode = $15 WHERE id = $1 AND document_id = $2",
        )
        .bind(self.line_id)
        .bind(self.id)
        .bind(&line.description)
        .bind(line.quantity.value())
        .bind(line.unit.as_str())
        .bind(line.unit_price.amount())
        .bind(line.vat.category().code())
        .bind(i64::from(line.vat.basis_points()))
        .bind(line.kind.as_str())
        .bind(line.optional)
        .bind(&line.details)
        .bind(start)
        .bind(end)
        .bind(label)
        .bind(line.tier_mode.as_str())
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        if updated.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        replace_tiers(ctx, self.line_id, &line).await?;
        ensure_within_limits(ctx.conn(), self.id).await?;
        load_document(ctx.conn(), self.id).await
    }
}

impl Command for RemoveLine {
    const NAME: &'static str = "documents.remove_line";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        claim(ctx.conn(), self.id, self.expected_version).await?;
        let position = line_position(ctx.conn(), self.id, self.line_id).await?;
        sqlx::query("DELETE FROM document_lines WHERE id = $1")
            .bind(self.line_id)
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        sqlx::query(
            "UPDATE document_lines SET position = position - 1 \
             WHERE document_id = $1 AND position > $2",
        )
        .bind(self.id)
        .bind(position)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        load_document(ctx.conn(), self.id).await
    }
}

impl Command for MoveLine {
    const NAME: &'static str = "documents.move_line";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        claim(ctx.conn(), self.id, self.expected_version).await?;
        let from = line_position(ctx.conn(), self.id, self.line_id).await?;
        let count = count_lines(ctx.conn(), self.id).await?;
        let to = move_position(self.position, count);
        sqlx::query(
            "UPDATE document_lines SET position = CASE WHEN id = $2 THEN $4 \
             WHEN $4 < $3 THEN position + 1 ELSE position - 1 END \
             WHERE document_id = $1 AND position BETWEEN LEAST($3, $4) AND GREATEST($3, $4)",
        )
        .bind(self.id)
        .bind(self.line_id)
        .bind(from)
        .bind(to)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        load_document(ctx.conn(), self.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LineVat;

    fn line(quantity: &str) -> LineInput {
        LineInput::item(
            " Work ",
            quantity,
            "day",
            "500.00",
            LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
        )
    }

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(AddLine::NAME, "documents.add_line");
        assert_eq!(UpdateLine::NAME, "documents.update_line");
        assert_eq!(RemoveLine::NAME, "documents.remove_line");
        assert_eq!(MoveLine::NAME, "documents.move_line");
        for permission in [
            AddLine::PERMISSION,
            UpdateLine::PERMISSION,
            RemoveLine::PERMISSION,
            MoveLine::PERMISSION,
        ] {
            assert_eq!(permission, Permission::DocumentsWrite);
        }
        assert_eq!(MAX_LINES, 500);
        assert_eq!(too_many_lines().code(), "too_many_lines");
        assert_eq!(too_many_lines().status_code(), 409);
    }

    #[test]
    fn insert_positions_default_to_the_end_and_clamp() {
        let cases = [
            (None, 0, 1),
            (None, 3, 4),
            (Some(0), 3, 1),
            (Some(1), 3, 1),
            (Some(2), 3, 2),
            (Some(4), 3, 4),
            (Some(5), 3, 4),
            (Some(u32::MAX), 3, 4),
            (Some(1), 0, 1),
        ];
        for (position, count, expected) in cases {
            assert_eq!(insert_position(position, count), expected, "{position:?}");
        }
    }

    #[test]
    fn move_positions_clamp_to_the_line_count() {
        let cases = [
            (0, 4, 1),
            (1, 4, 1),
            (3, 4, 3),
            (4, 4, 4),
            (99, 4, 4),
            (u32::MAX, 1, 1),
        ];
        for (position, count, expected) in cases {
            assert_eq!(move_position(position, count), expected, "{position}");
        }
    }

    #[test]
    fn audit_input_holds_the_normalized_line() {
        let id = Uuid::from_u128(1);
        let line_id = Uuid::from_u128(2);
        let normalized = json!({
            "description": "Work",
            "quantity": "2",
            "unit": "day",
            "unit_price": "500",
            "vat": { "category": "S", "basis_points": 2100 },
            "kind": "item",
            "optional": false,
            "tiers": [],
            "details": null,
            "period": null,
            "tier_mode": "unit",
        });
        let add = AddLine {
            id,
            expected_version: 3,
            line: line("2.00"),
            position: Some(2),
        };
        let expected = json!({
            "id": id.to_string(),
            "expected_version": 3,
            "line": normalized,
            "position": 2,
        });
        assert_eq!(add.audit_input(), expected);
        let update = UpdateLine {
            id,
            expected_version: 4,
            line_id,
            line: line("2.00"),
        };
        let expected = json!({
            "id": id.to_string(),
            "expected_version": 4,
            "line_id": line_id.to_string(),
            "line": normalized,
        });
        assert_eq!(update.audit_input(), expected);
        let raw = line("1,5");
        assert_eq!(normalized_line(&raw), json!(raw));
        let remove = RemoveLine {
            id,
            expected_version: 5,
            line_id,
        };
        let expected =
            json!({ "id": id.to_string(), "expected_version": 5, "line_id": line_id.to_string() });
        assert_eq!(remove.audit_input(), expected);
        let moved = MoveLine {
            id,
            expected_version: 6,
            line_id,
            position: 1,
        };
        let expected = json!({
            "id": id.to_string(),
            "expected_version": 6,
            "line_id": line_id.to_string(),
            "position": 1,
        });
        assert_eq!(moved.audit_input(), expected);
    }
}
