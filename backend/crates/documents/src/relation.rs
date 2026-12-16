use std::collections::HashMap;

use db::DbError;
use kernel::money::{Currency, Money};
use kernel::{AppError, AppResult};
use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::acceptance::load_acceptance;
use crate::frozen::{amount_of, frozen_amount};
use crate::kind::{DocumentKind, DocumentRelation, DocumentStatus};
use crate::model::{DOCUMENT_COLUMNS, Document, LineRow, StoredRow};
use crate::view::{build, load_lines, payable_amount};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct RelatedDocument {
    pub id: Uuid,
    #[sqlx(try_from = "String")]
    pub kind: DocumentKind,
    pub number: Option<String>,
    #[schema(format = Date)]
    pub issue_date: Option<String>,
    #[sqlx(try_from = "String")]
    pub relation: DocumentRelation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct CreditNoteEntry {
    pub id: Uuid,
    pub number: Option<String>,
    pub status: DocumentStatus,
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
    #[sqlx(try_from = "String")]
    pub(crate) status: DocumentStatus,
    pub(crate) discount_basis_points: Option<i32>,
    pub(crate) frozen_payable: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Credits {
    pub(crate) entries: Vec<CreditNoteEntry>,
    pub(crate) credited: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct PayableRow {
    #[sqlx(try_from = "String")]
    status: DocumentStatus,
    discount_basis_points: Option<i32>,
    frozen_payable: Option<Decimal>,
}

fn payable_by_status(
    status: DocumentStatus,
    discount: Option<i32>,
    frozen_payable: Option<Decimal>,
    lines: &[LineRow],
) -> AppResult<Money> {
    if status == DocumentStatus::Draft {
        payable_amount(discount, lines)
    } else {
        frozen_amount(frozen_payable)
    }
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
        let payable = payable_by_status(
            row.status,
            row.discount_basis_points,
            row.frozen_payable,
            &lines,
        )?;
        if row.status == DocumentStatus::Issued {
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
        "SELECT id, number, status, discount_basis_points, \
         (frozen_totals->>'payable')::numeric AS frozen_payable FROM documents \
         WHERE related_document_id = $1 AND relation = $2 ORDER BY seq, id",
    )
    .bind(invoice)
    .bind(DocumentRelation::Credits.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let drafts: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.status == DocumentStatus::Draft)
        .map(|row| row.id)
        .collect();
    let lines = load_lines(conn, &drafts).await?;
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
    .bind(DocumentRelation::ConvertedFrom.as_str())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(converted)
}

pub async fn load_document(conn: &mut PgConnection, id: Uuid) -> AppResult<Document> {
    let sql = format!("SELECT {DOCUMENT_COLUMNS} FROM documents WHERE id = $1");
    let stored: Option<StoredRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let stored = stored.ok_or(AppError::NotFound)?;
    let lines = load_lines(&mut *conn, &[id]).await?;
    let mut document = build(stored.row, stored.frozen_totals, lines)?;
    document.related = related(&mut *conn, id).await?;
    match document.kind {
        DocumentKind::Invoice => {
            let payable = amount_of(&document.totals.payable)?;
            let credits = load_credits(conn, id).await?;
            with_credits(document, payable, credits)
        }
        DocumentKind::Quote => {
            document.acceptance = load_acceptance(&mut *conn, id).await?;
            document.converted_to = converted_to(conn, id).await?;
            Ok(document)
        }
        DocumentKind::CreditNote => Ok(document),
    }
}

pub async fn payable_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Money> {
    let found: Option<PayableRow> = sqlx::query_as(
        "SELECT status, discount_basis_points, \
         (frozen_totals->>'payable')::numeric AS frozen_payable FROM documents WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let found = found.ok_or(AppError::NotFound)?;
    let lines = if found.status == DocumentStatus::Draft {
        load_lines(conn, &[id]).await?
    } else {
        Vec::new()
    };
    payable_by_status(
        found.status,
        found.discount_basis_points,
        found.frozen_payable,
        &lines,
    )
}

pub async fn open_amount(conn: &mut PgConnection, invoice: Uuid) -> AppResult<Money> {
    let payable = payable_of(&mut *conn, invoice).await?;
    let credits = load_credits(conn, invoice).await?;
    Ok(payable.checked_add(credits.credited)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kind::DocumentStatus::{Draft, Imported, Issued, Sent};
    use crate::tiers::TierMode;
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
            details: None,
            period_start: None,
            period_end: None,
            period_label: None,
            tier_mode: TierMode::Unit,
            tiers: Vec::new(),
        }
    }

    fn row(
        id: u128,
        status: DocumentStatus,
        discount: Option<i32>,
        frozen: Option<i64>,
    ) -> CreditRow {
        CreditRow {
            id: Uuid::from_u128(id),
            number: Some(format!("C-{id}")),
            status,
            discount_basis_points: discount,
            frozen_payable: frozen.map(|cents| Decimal::new(cents, 2)),
        }
    }

    fn eur(cents: i64) -> Money {
        Money::from_cents(cents, Currency::Eur)
    }

    #[test]
    fn issued_credit_notes_count_with_their_stored_payable_and_drafts_are_computed() {
        let rows = vec![
            row(1, Issued, None, Some(-12_221)),
            row(2, Draft, None, None),
            row(3, Issued, Some(1000), Some(-2_178)),
            row(6, Imported, None, Some(-700)),
        ];
        let lines = vec![line(1, 99_900), line(2, 5_000), line(2, 100), line(6, 100)];
        let found = credits(rows, lines).unwrap();
        assert_eq!(found.credited, eur(-12_221 - 2_178));
        let entries: Vec<_> = found
            .entries
            .iter()
            .map(|e| (e.number.as_deref(), e.status, e.payable.as_str()))
            .collect();
        let expected = [
            (Some("C-1"), Issued, "-122.21"),
            (Some("C-2"), Draft, "-61.71"),
            (Some("C-3"), Issued, "-21.78"),
            (Some("C-6"), Imported, "-7.00"),
        ];
        assert_eq!(entries, expected);
        assert_eq!(found.entries[0].id, Uuid::from_u128(1));
        let empty = credits(vec![row(4, Draft, None, Some(-100))], Vec::new()).unwrap();
        assert_eq!(empty.credited, eur(0));
        assert_eq!(empty.entries[0].payable, "0.00");
        let bad = credits(vec![row(5, Draft, Some(-1), None)], Vec::new());
        assert_eq!(bad.unwrap_err().code(), "invalid_discount");
        let missing = credits(vec![row(7, Issued, None, None)], vec![line(7, 100)]);
        assert_eq!(missing.unwrap_err(), crate::frozen::missing_totals());
    }

    #[test]
    fn payables_are_stored_unless_the_document_is_a_draft() {
        let lines = vec![line(1, 1_000)];
        let stored = Some(Decimal::new(55_555, 2));
        let draft = payable_by_status(Draft, None, stored, &lines).unwrap();
        assert_eq!(draft, eur(-1_210));
        let issued = payable_by_status(Issued, None, stored, &lines).unwrap();
        assert_eq!(issued, eur(55_555));
        let sent = payable_by_status(Sent, Some(-1), stored, &lines).unwrap();
        assert_eq!(sent, eur(55_555));
        let missing = payable_by_status(Issued, None, None, &lines);
        assert_eq!(missing.unwrap_err(), crate::frozen::missing_totals());
    }

    #[test]
    fn invoice_views_carry_the_credited_and_open_totals() {
        let empty = build_empty();
        let credits = Credits {
            entries: vec![CreditNoteEntry {
                id: Uuid::from_u128(7),
                number: None,
                status: Draft,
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
        let row = crate::model::DocumentRow {
            id: Uuid::from_u128(1),
            kind: DocumentKind::Invoice,
            status: Issued,
            client_id: Uuid::from_u128(2),
            locale: kernel::Locale::Nl,
            currency: "EUR".into(),
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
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
        let frozen = "{\"lines_net\":\"0.00\",\"allowance_total\":\"0.00\",\
            \"tax_exclusive\":\"0.00\",\"vat_total\":\"0.00\",\"payable\":\"0.00\",\
            \"breakdown\":[],\"optional_net\":\"0.00\"}";
        let document = build(row, Some(frozen.into()), Vec::new()).unwrap();
        assert_eq!((&document.related, &document.converted_to), (&None, &None));
        assert!(document.credit_notes.is_empty());
        assert_eq!(
            (&document.credited_total, &document.open_total),
            (&None, &None)
        );
        document
    }
}
