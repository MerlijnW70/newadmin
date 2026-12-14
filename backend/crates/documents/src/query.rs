use std::collections::HashMap;

use db::{Db, DbError};
use kernel::codes::INVALID_KIND;
use kernel::page::{Limit, Page, PageSize, decode_id_cursor, encode_cursor, invalid_cursor};
use kernel::{AppError, AppResult, TenantId};
use serde::Deserialize;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::frozen::frozen_amount;
use crate::kind::{DocumentKind, DocumentStatus};
use crate::model::{Document, DocumentPage, DocumentSummary, LineRow, SummaryRow};
use crate::view::{load_document, load_lines, payable};

pub const PAGE_SIZE: PageSize = PageSize::new(50, 100);

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, ToSchema)]
pub struct DocumentQuery {
    pub kind: Option<String>,
    pub client_id: Option<Uuid>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

pub fn invalid_kind() -> AppError {
    AppError::BadRequest {
        code: INVALID_KIND,
        message: "Kind must be quote, invoice or credit_note".into(),
    }
}

fn kind_filter(kind: Option<String>) -> AppResult<Option<DocumentKind>> {
    kind.map(|kind| DocumentKind::parse(&kind).ok_or_else(invalid_kind))
        .transpose()
}

fn summary(row: SummaryRow, lines: &[LineRow]) -> AppResult<DocumentSummary> {
    let payable = if row.status == DocumentStatus::Draft {
        payable(row.discount_basis_points, lines)?
    } else {
        frozen_amount(row.frozen_payable)?.to_plain_string()
    };
    Ok(DocumentSummary {
        payable,
        id: row.id,
        kind: row.kind,
        status: row.status,
        client_id: row.client_id,
        client_name: row.client_name,
        locale: row.locale,
        currency: row.currency,
        number: row.number,
        issue_date: row.issue_date,
        related_document_id: row.related_document_id,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

fn page(rows: Vec<SummaryRow>, lines: Vec<LineRow>, limit: Limit) -> AppResult<DocumentPage> {
    let Page { items, next_cursor } =
        Page::from_overfetch(rows, limit, |row| encode_cursor(row.id, ""));
    let mut grouped: HashMap<Uuid, Vec<LineRow>> = HashMap::new();
    for line in lines {
        grouped.entry(line.document_id).or_default().push(line);
    }
    let documents = items
        .into_iter()
        .map(|row| {
            let lines = grouped.remove(&row.id).unwrap_or_default();
            summary(row, &lines)
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(DocumentPage {
        documents,
        next_cursor,
    })
}

pub async fn get_document(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<Document> {
    let mut tx = db.tenant_tx(tenant).await?;
    let document = load_document(tx.conn(), id).await?;
    tx.commit().await?;
    Ok(document)
}

const SUMMARY_SQL: &str = "SELECT d.id, d.kind, d.status, d.client_id, c.name AS client_name, \
     d.locale, d.currency, d.discount_basis_points, d.number, \
     (d.frozen_totals->>'payable')::numeric AS frozen_payable, \
     to_char(d.issue_date, 'YYYY-MM-DD') AS issue_date, d.related_document_id, \
     to_char(d.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     to_char(d.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS updated_at \
     FROM documents d JOIN clients c ON c.id = d.client_id \
     WHERE ($1::text IS NULL OR d.kind = $1) AND ($2::uuid IS NULL OR d.client_id = $2) \
     AND ($3::uuid IS NULL OR d.seq < \
     (SELECT prev.seq FROM documents prev WHERE prev.id = $3)) \
     ORDER BY d.seq DESC LIMIT $4";

pub async fn list_documents(
    db: &Db,
    tenant: TenantId,
    query: DocumentQuery,
) -> AppResult<DocumentPage> {
    let after = query.cursor.as_deref().map(decode_id_cursor).transpose()?;
    let kind = kind_filter(query.kind)?;
    let limit = PAGE_SIZE.limit(query.limit);
    let mut tx = db.tenant_tx(tenant).await?;
    if let Some(after) = after {
        let known: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM documents WHERE id = $1)")
                .bind(after)
                .fetch_one(tx.conn())
                .await
                .map_err(DbError::from)?;
        if !known {
            return Err(invalid_cursor());
        }
    }
    let rows: Vec<SummaryRow> = sqlx::query_as(SUMMARY_SQL)
        .bind(kind.map(DocumentKind::as_str))
        .bind(query.client_id)
        .bind(after)
        .bind(limit.overfetch())
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    let drafts: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.status == DocumentStatus::Draft)
        .map(|row| row.id)
        .collect();
    let lines = load_lines(tx.conn(), &drafts).await?;
    tx.commit().await?;
    page(rows, lines, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiers::TierMode;
    use crate::unit::Unit;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use kernel::Locale;
    use rust_decimal::Decimal;

    fn row(id: u128, discount: Option<i32>) -> SummaryRow {
        SummaryRow {
            id: Uuid::from_u128(id),
            kind: DocumentKind::Invoice,
            status: DocumentStatus::Draft,
            client_id: Uuid::from_u128(50),
            client_name: "Acme".into(),
            locale: Locale::Nl,
            currency: "EUR".into(),
            discount_basis_points: discount,
            frozen_payable: None,
            number: Some(format!("F-{id}")),
            issue_date: Some(format!("d{id}")),
            related_document_id: Some(Uuid::from_u128(id + 100)),
            created_at: format!("c{id}"),
            updated_at: format!("u{id}"),
        }
    }

    fn line(document: u128, cents: i64) -> LineRow {
        LineRow {
            id: Uuid::new_v4(),
            document_id: Uuid::from_u128(document),
            position: 1,
            description: "x".into(),
            quantity: Decimal::ONE,
            unit: Unit::Piece,
            unit_price: Decimal::new(cents, 2),
            vat_category: "S".into(),
            vat_basis_points: 2100,
            kind: "item".into(),
            optional: false,
            details: None,
            period_start: None,
            period_end: None,
            period_label: None,
            tier_mode: TierMode::Unit,
            tiers: Vec::new(),
        }
    }

    #[test]
    fn limits_default_to_fifty_and_clamp_to_one_through_a_hundred() {
        let cases = [
            (None, 50),
            (Some(i64::MIN), 1),
            (Some(0), 1),
            (Some(1), 1),
            (Some(2), 2),
            (Some(99), 99),
            (Some(100), 100),
            (Some(101), 100),
            (Some(i64::MAX), 100),
        ];
        for (limit, clamped) in cases {
            assert_eq!(PAGE_SIZE.limit(limit).get(), clamped, "{limit:?}");
        }
    }

    #[test]
    fn cursors_round_trip_and_reject_garbage() {
        let id = Uuid::from_u128(42);
        let cursor = encode_cursor(id, "");
        assert!(!cursor.contains(['+', '/', '=']), "{cursor}");
        assert_eq!(decode_id_cursor(&cursor), Ok(id));
        let short = URL_SAFE_NO_PAD.encode([1u8; 15]);
        let long = URL_SAFE_NO_PAD.encode([1u8; 17]);
        for garbage in ["not a cursor", "!!", "", &short, &long] {
            assert_eq!(
                decode_id_cursor(garbage),
                Err(invalid_cursor()),
                "{garbage}"
            );
        }
        assert_eq!(invalid_cursor().code(), "invalid_cursor");
        assert_eq!(invalid_cursor().status_code(), 400);
    }

    #[test]
    fn kind_filters_must_be_known_kinds() {
        assert_eq!(kind_filter(None), Ok(None));
        let kinds = [
            ("quote", DocumentKind::Quote),
            ("invoice", DocumentKind::Invoice),
            ("credit_note", DocumentKind::CreditNote),
        ];
        for (text, kind) in kinds {
            assert_eq!(kind_filter(Some(text.into())), Ok(Some(kind)));
        }
        for bad in ["", "Quote", "credit", "credit_notes"] {
            assert_eq!(kind_filter(Some(bad.into())), Err(invalid_kind()));
        }
        assert_eq!(invalid_kind().code(), "invalid_kind");
        assert_eq!(invalid_kind().status_code(), 400);
    }

    #[test]
    fn pages_compute_payable_per_document_and_carry_a_cursor_when_more_follow() {
        let rows = vec![row(1, None), row(2, Some(1000)), row(3, None)];
        let lines = vec![
            line(1, 10_000),
            line(2, 10_000),
            line(1, 5_000),
            line(3, 100),
        ];
        let full = page(rows.clone(), lines.clone(), PAGE_SIZE.limit(Some(2))).unwrap();
        let payable: Vec<_> = full.documents.iter().map(|d| d.payable.as_str()).collect();
        assert_eq!(payable, ["181.50", "108.90"]);
        assert_eq!(
            full.next_cursor,
            Some(encode_cursor(Uuid::from_u128(2), ""))
        );
        let first = &full.documents[0];
        let expected = DocumentSummary {
            id: Uuid::from_u128(1),
            kind: DocumentKind::Invoice,
            status: DocumentStatus::Draft,
            client_id: Uuid::from_u128(50),
            client_name: "Acme".into(),
            locale: Locale::Nl,
            currency: "EUR".into(),
            payable: "181.50".into(),
            number: Some("F-1".into()),
            issue_date: Some("d1".into()),
            related_document_id: Some(Uuid::from_u128(101)),
            created_at: "c1".into(),
            updated_at: "u1".into(),
        };
        assert_eq!(first, &expected);
        let last = page(rows.clone(), Vec::new(), PAGE_SIZE.limit(Some(3))).unwrap();
        assert_eq!(last.documents.len(), 3);
        assert_eq!(last.documents[2].payable, "0.00");
        assert_eq!(last.next_cursor, None);
        let zero = LineRow {
            vat_basis_points: 0,
            ..line(3, 1)
        };
        let bad = page(rows, vec![zero], PAGE_SIZE.limit(Some(3)));
        assert_eq!(bad.unwrap_err().code(), "invalid_rate");
    }

    #[test]
    fn payable_in_a_page_leaves_optional_lines_out() {
        let optional = LineRow {
            optional: true,
            ..line(1, 5_000)
        };
        let found = page(
            vec![row(1, None)],
            vec![line(1, 10_000), optional],
            PAGE_SIZE.limit(Some(1)),
        );
        assert_eq!(found.unwrap().documents[0].payable, "121.00");
    }

    #[test]
    fn finalized_summaries_show_their_stored_payable() {
        let issued = SummaryRow {
            status: DocumentStatus::Issued,
            frozen_payable: Some(Decimal::new(77_777, 2)),
            ..row(1, None)
        };
        let draft = SummaryRow {
            frozen_payable: Some(Decimal::new(1, 2)),
            ..row(2, None)
        };
        let lines = vec![line(1, 10_000), line(2, 10_000)];
        let found = page(vec![issued.clone(), draft], lines, PAGE_SIZE.limit(Some(2))).unwrap();
        let payable: Vec<_> = found.documents.iter().map(|d| d.payable.as_str()).collect();
        assert_eq!(payable, ["777.77", "121.00"]);
        let missing = SummaryRow {
            frozen_payable: None,
            ..issued
        };
        let refused = page(vec![missing], Vec::new(), PAGE_SIZE.limit(Some(1))).unwrap_err();
        assert_eq!(refused, crate::frozen::missing_totals());
    }
}
