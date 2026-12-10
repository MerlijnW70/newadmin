use std::collections::HashMap;

use db::DbError;
use kernel::money::{Currency, Money};
use kernel::{AppError, AppResult};
use serde::Serialize;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::extras::QUOTE;
use crate::model::{DOCUMENT_COLUMNS, Document, DocumentRow, LineRow};
use crate::view::{build, load_lines, payable_amount};

pub const INVOICE: &str = "invoice";
pub const CREDIT_NOTE: &str = "credit_note";
pub const CREDITS: &str = "credits";
pub const CONVERTED_FROM: &str = "converted_from";
pub const ISSUED: &str = "issued";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct RelatedDocument {
    pub id: Uuid,
    pub kind: String,
    pub number: Option<String>,
    #[schema(format = Date)]
    pub issue_date: Option<String>,
    pub relation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct CreditNoteEntry {
    pub id: Uuid,
    pub number: Option<String>,
    pub status: String,
    pub payable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct ConvertedTo {
    pub id: Uuid,
    pub number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct CreditRow {
    pub(crate) id: Uuid,
    pub(crate) number: Option<String>,
    pub(crate) status: String,
    pub(crate) discount_basis_points: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Credits {
    pub(crate) entries: Vec<CreditNoteEntry>,
    pub(crate) credited: Money,
}

pub(crate) fn credits(rows: Vec<CreditRow>, lines: Vec<LineRow>) -> AppResult<Credits> {
    let mut grouped: HashMap<Uuid, Vec<LineRow>> = HashMap::new();
    for line in lines {
        grouped.entry(line.document_id).or_default().push(line);
    }
    let mut entries = Vec::new();
    let mut credited = Money::zero(Currency::Eur);
    for row in rows {
        let lines = grouped.remove(&row.id).unwrap_or_default();
        let payable = payable_amount(row.discount_basis_points, &lines)?;
        if row.status == ISSUED {
            credited = credited.checked_add(payable)?;
        }
        entries.push(CreditNoteEntry {
            id: row.id,
            number: row.number,
            status: row.status,
            payable: payable.to_plain_string(),
        });
    }
    Ok(Credits { entries, credited })
}

pub(crate) fn with_credits(
    mut document: Document,
    payable: Money,
    credits: Credits,
) -> AppResult<Document> {
    let open = payable.checked_add(credits.credited)?;
    document.credit_notes = credits.entries;
    document.credited_total = Some(credits.credited.to_plain_string());
    document.open_total = Some(open.to_plain_string());
    Ok(document)
}

async fn load_credits(conn: &mut PgConnection, invoice: Uuid) -> AppResult<Credits> {
    let rows: Vec<CreditRow> = sqlx::query_as(
        "SELECT id, number, status, discount_basis_points FROM documents \
         WHERE related_document_id = $1 AND relation = $2 ORDER BY created_at, id",
    )
    .bind(invoice)
    .bind(CREDITS)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let lines = load_lines(conn, &ids).await?;
    credits(rows, lines)
}

async fn related(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<RelatedDocument>> {
    let related = sqlx::query_as(
        "SELECT source.id, source.kind, source.number, \
         to_char(source.issue_date, 'YYYY-MM-DD') AS issue_date, document.relation \
         FROM documents document JOIN documents source \
         ON source.id = document.related_document_id WHERE document.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(related)
}

async fn converted_to(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<ConvertedTo>> {
    let converted = sqlx::query_as(
        "SELECT id, number FROM documents WHERE related_document_id = $1 AND relation = $2",
    )
    .bind(id)
    .bind(CONVERTED_FROM)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(converted)
}

pub async fn load_document(conn: &mut PgConnection, id: Uuid) -> AppResult<Document> {
    let sql = format!("SELECT {DOCUMENT_COLUMNS} FROM documents WHERE id = $1");
    let row: Option<DocumentRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let row = row.ok_or(AppError::NotFound)?;
    let lines = load_lines(&mut *conn, &[id]).await?;
    let payable = payable_amount(row.discount_basis_points, &lines)?;
    let mut document = build(row, lines)?;
    document.related = related(&mut *conn, id).await?;
    match document.kind.as_str() {
        INVOICE => {
            let credits = load_credits(conn, id).await?;
            with_credits(document, payable, credits)
        }
        QUOTE => {
            document.converted_to = converted_to(conn, id).await?;
            Ok(document)
        }
        _ => Ok(document),
    }
}

pub async fn payable_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Money> {
    let discount: Option<Option<i32>> =
        sqlx::query_scalar("SELECT discount_basis_points FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(DbError::from)?;
    let discount = discount.ok_or(AppError::NotFound)?;
    let lines = load_lines(conn, &[id]).await?;
    payable_amount(discount, &lines)
}

pub async fn open_amount(conn: &mut PgConnection, invoice: Uuid) -> AppResult<Money> {
    let payable = payable_of(&mut *conn, invoice).await?;
    let credits = load_credits(conn, invoice).await?;
    Ok(payable.checked_add(credits.credited)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unit::Unit;
    use rust_decimal::Decimal;

    fn line(document: u128, cents: i64) -> LineRow {
        LineRow {
            id: Uuid::new_v4(),
            document_id: Uuid::from_u128(document),
            position: 1,
            description: "x".into(),
            quantity: Decimal::NEGATIVE_ONE,
            unit: Unit::Piece,
            unit_price: Decimal::new(cents, 2),
            vat_category: "S".into(),
            vat_basis_points: 2100,
            kind: "item".into(),
            optional: false,
            tiers: Vec::new(),
        }
    }

    fn row(id: u128, status: &str, discount: Option<i32>) -> CreditRow {
        CreditRow {
            id: Uuid::from_u128(id),
            number: Some(format!("C-{id}")),
            status: status.into(),
            discount_basis_points: discount,
        }
    }

    fn eur(cents: i64) -> Money {
        Money::from_cents(cents, Currency::Eur)
    }

    #[test]
    fn constants_name_the_kinds_relations_and_issued_status() {
        assert_eq!(
            [INVOICE, CREDIT_NOTE, CREDITS, CONVERTED_FROM, ISSUED],
            [
                "invoice",
                "credit_note",
                "credits",
                "converted_from",
                "issued"
            ]
        );
    }

    #[test]
    fn only_issued_credit_notes_count_towards_the_credited_total() {
        let rows = vec![
            row(1, "issued", None),
            row(2, "draft", None),
            row(3, "issued", Some(1000)),
        ];
        let lines = vec![
            line(1, 10_000),
            line(2, 5_000),
            line(3, 2_000),
            line(1, 100),
        ];
        let found = credits(rows, lines).unwrap();
        assert_eq!(found.credited, eur(-12_221 - 2_178));
        let entries: Vec<_> = found
            .entries
            .iter()
            .map(|e| (e.number.as_deref(), e.status.as_str(), e.payable.as_str()))
            .collect();
        let expected = [
            (Some("C-1"), "issued", "-122.21"),
            (Some("C-2"), "draft", "-60.50"),
            (Some("C-3"), "issued", "-21.78"),
        ];
        assert_eq!(entries, expected);
        assert_eq!(found.entries[0].id, Uuid::from_u128(1));
        let empty = credits(vec![row(4, "issued", None)], Vec::new()).unwrap();
        assert_eq!(empty.credited, eur(0));
        assert_eq!(empty.entries[0].payable, "0.00");
        let bad = credits(vec![row(5, "draft", Some(-1))], Vec::new());
        assert_eq!(bad.unwrap_err().code(), "invalid_discount");
    }

    #[test]
    fn invoice_views_carry_the_credited_and_open_totals() {
        let empty = build_empty();
        let credits = Credits {
            entries: vec![CreditNoteEntry {
                id: Uuid::from_u128(7),
                number: None,
                status: "draft".into(),
                payable: "-1.00".into(),
            }],
            credited: eur(-5_450),
        };
        let document = with_credits(empty, eur(17_550), credits.clone()).unwrap();
        assert_eq!(document.credited_total.as_deref(), Some("-54.50"));
        assert_eq!(document.open_total.as_deref(), Some("121.00"));
        assert_eq!(document.credit_notes, credits.entries);
        let overflow = with_credits(build_empty(), eur(i64::MIN), credits);
        assert_eq!(overflow.unwrap_err().code(), "internal");
    }

    fn build_empty() -> Document {
        let row = DocumentRow {
            id: Uuid::from_u128(1),
            kind: "invoice".into(),
            status: "issued".into(),
            client_id: Uuid::from_u128(2),
            locale: kernel::Locale::Nl,
            currency: "EUR".into(),
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            number: None,
            issue_date: None,
            due_date: None,
            valid_until: None,
            issued_at: None,
            seller: None,
            buyer: None,
            source_tax_exclusive: None,
            source_vat_total: None,
            source_payable: None,
            created_at: "c".into(),
            updated_at: "u".into(),
            version: 1,
        };
        let document = build(row, Vec::new()).unwrap();
        assert_eq!((&document.related, &document.converted_to), (&None, &None));
        assert!(document.credit_notes.is_empty());
        assert_eq!(
            (&document.credited_total, &document.open_total),
            (&None, &None)
        );
        document
    }
}
