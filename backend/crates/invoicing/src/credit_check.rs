use std::collections::BTreeMap;

use db::DbError;
use documents::{CREDITS, Document, ISSUED, load_document, open_amount, payable_of};
use kernel::{AppError, AppResult, FieldError};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::codes::{CREDIT_BEFORE_INVOICE, CREDIT_EXCEEDS_VAT_GROUP, CREDIT_VAT_GROUP_UNKNOWN};
use crate::rules::{ISSUE_DATE, ensure_within};

pub type Groups = BTreeMap<(String, u32), i128>;

pub fn credited_invoice(document: &Document) -> AppResult<Uuid> {
    match &document.related {
        Some(related) if related.relation == CREDITS => Ok(related.id),
        _ => Err(AppError::Internal("credit note without its invoice".into())),
    }
}

pub fn credit_vat_group_unknown() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "lines".into(),
            code: CREDIT_VAT_GROUP_UNKNOWN,
            detail: None,
            message: "This VAT rate does not appear on the invoice".into(),
        }],
    }
}

pub fn credit_exceeds_vat_group() -> AppError {
    AppError::Conflict {
        code: CREDIT_EXCEEDS_VAT_GROUP,
        message: "The credit note reverses more than was invoiced at this VAT rate".into(),
    }
}

pub fn credit_before_invoice() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: ISSUE_DATE.into(),
            code: CREDIT_BEFORE_INVOICE,
            detail: None,
            message: "A credit note cannot be dated before its invoice".into(),
        }],
    }
}

pub fn cents(text: &str) -> AppResult<i128> {
    text.replace('.', "")
        .parse()
        .map_err(|_| AppError::Internal(format!("unsupported amount {text}")))
}

pub fn groups(document: &Document) -> AppResult<Groups> {
    let mut found = Groups::new();
    for group in &document.totals.breakdown {
        let key = (group.category.clone(), group.basis_points);
        found.insert(key, cents(&group.taxable)?);
    }
    Ok(found)
}

pub fn ensure_after(date: &str, invoice_date: Option<&str>) -> AppResult<()> {
    match invoice_date {
        Some(invoice_date) if date < invoice_date => Err(credit_before_invoice()),
        _ => Ok(()),
    }
}

pub fn ensure_credit_date(document: &Document, date: &str) -> AppResult<()> {
    let related = document.related.as_ref();
    ensure_after(date, related.and_then(|r| r.issue_date.as_deref()))
}

pub fn ensure_groups(invoice: &Groups, credited: &Groups, note: &Groups) -> AppResult<()> {
    for (key, taxable) in note {
        let invoiced = invoice.get(key).ok_or_else(credit_vat_group_unknown)?;
        let before = credited.get(key).copied().unwrap_or(0);
        if (before + taxable).abs() > invoiced.abs() {
            return Err(credit_exceeds_vat_group());
        }
    }
    Ok(())
}

async fn credited(conn: &mut PgConnection, invoice: &Document) -> AppResult<Groups> {
    let mut total = Groups::new();
    for entry in invoice.credit_notes.iter().filter(|e| e.status == ISSUED) {
        let note = load_document(&mut *conn, entry.id).await?;
        for (key, taxable) in groups(&note)? {
            *total.entry(key).or_insert(0) += taxable;
        }
    }
    Ok(total)
}

pub async fn check_credit(conn: &mut PgConnection, document: &Document) -> AppResult<Document> {
    let invoice = credited_invoice(document)?;
    sqlx::query("SELECT id FROM documents WHERE id = $1 FOR UPDATE")
        .bind(invoice)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let invoice = load_document(&mut *conn, invoice).await?;
    let credit = payable_of(&mut *conn, document.id).await?;
    ensure_within(credit, open_amount(&mut *conn, invoice.id).await?)?;
    let before = credited(&mut *conn, &invoice).await?;
    ensure_groups(&groups(&invoice)?, &before, &groups(document)?)?;
    Ok(invoice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(entries: &[(&str, u32, i128)]) -> Groups {
        entries
            .iter()
            .map(|(category, points, cents)| ((category.to_string(), *points), *cents))
            .collect()
    }

    #[test]
    fn amounts_are_read_as_cents() {
        assert_eq!(cents("100.00"), Ok(10_000));
        assert_eq!(cents("-182.64"), Ok(-18_264));
        assert_eq!(cents("0.00"), Ok(0));
        assert_eq!(
            cents("x"),
            Err(AppError::Internal("unsupported amount x".into()))
        );
    }

    #[test]
    fn a_credit_note_is_not_dated_before_its_invoice() {
        assert_eq!(ensure_after("2026-12-10", Some("2026-12-10")), Ok(()));
        assert_eq!(ensure_after("2026-12-11", Some("2026-12-10")), Ok(()));
        assert_eq!(
            ensure_after("2026-12-09", Some("2026-12-10")),
            Err(credit_before_invoice())
        );
        assert_eq!(ensure_after("2026-12-09", None), Ok(()));
        assert_eq!(credit_before_invoice().status_code(), 422);
    }

    #[test]
    fn every_vat_group_stays_within_the_invoice() {
        let invoice = of(&[("S", 2100, 10_000), ("Z", 0, 10_000)]);
        let none = Groups::new();
        let full = of(&[("S", 2100, -10_000), ("Z", 0, -10_000)]);
        assert_eq!(ensure_groups(&invoice, &none, &full), Ok(()));
        let over = of(&[("S", 2100, -10_001)]);
        let refused = Err(credit_exceeds_vat_group());
        assert_eq!(ensure_groups(&invoice, &none, &over), refused);
        let half = of(&[("S", 2100, -5_000)]);
        assert_eq!(ensure_groups(&invoice, &half, &half), Ok(()));
        let rest = of(&[("S", 2100, -5_001)]);
        assert_eq!(ensure_groups(&invoice, &half, &rest), refused);
        let back = of(&[("S", 2100, 5_000)]);
        assert_eq!(ensure_groups(&invoice, &full, &back), Ok(()));
        let unknown = of(&[("S", 900, -1)]);
        let error = ensure_groups(&invoice, &none, &unknown);
        assert_eq!(error, Err(credit_vat_group_unknown()));
        let other = of(&[("E", 0, -1)]);
        assert_eq!(ensure_groups(&invoice, &none, &other), error);
        let negative = of(&[("S", 2100, -10_000)]);
        let returned = of(&[("S", 2100, 10_000)]);
        assert_eq!(ensure_groups(&negative, &none, &returned), Ok(()));
        assert_eq!(credit_exceeds_vat_group().status_code(), 409);
        assert_eq!(credit_vat_group_unknown().code(), "validation_failed");
    }
}
