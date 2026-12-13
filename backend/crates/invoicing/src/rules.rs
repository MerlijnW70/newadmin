use db::DbError;
use documents::Document;
use kernel::Code;
use kernel::codes::{CLIENT_ARCHIVED, INVALID_RANGE, REQUIRED};
use kernel::money::Money;
use kernel::{AppError, AppResult, FieldError, TenantId};
use numbering::date::invalid_date;
use numbering::{Date, Kind, parse_date, series_key};
use sqlx::PgConnection;

use crate::codes::{
    DATE_BEFORE_LAST_ISSUED, EMPTY_DOCUMENT, EXCEEDS_INVOICE, NEGATIVE_TOTAL, POSITIVE_TOTAL,
};

pub const ISSUE_DATE: &str = "issue_date";
pub const DEFAULT_VALID_DAYS: u16 = 30;
pub const MAX_VALID_DAYS: u16 = 365;
pub const PAYABLE: &str = "totals.payable";
pub const ZERO: &str = "0.00";

pub fn date_before_last_issued() -> AppError {
    AppError::Conflict {
        code: DATE_BEFORE_LAST_ISSUED,
        message: "The date is before the date of the last issued document".into(),
    }
}

fn field(field: &str, code: Code, message: &str) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        detail: None,
        message: message.into(),
    }
}

pub fn invalid_valid_days() -> AppError {
    AppError::Validation {
        fields: vec![field(
            "valid_days",
            INVALID_RANGE,
            "Valid days must be 1 to 365",
        )],
    }
}

pub fn valid_days(input: Option<u16>) -> AppResult<i32> {
    let days = input.unwrap_or(DEFAULT_VALID_DAYS);
    if (1..=MAX_VALID_DAYS).contains(&days) {
        Ok(i32::from(days))
    } else {
        Err(invalid_valid_days())
    }
}

pub fn format_date((year, month, day): Date) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn pick_date(input: Option<&str>, today: Date) -> AppResult<Date> {
    let date = match input {
        Some(text) => parse_date(text).ok_or_else(|| invalid_date(ISSUE_DATE))?,
        None => today,
    };
    if date > today {
        return Err(invalid_date(ISSUE_DATE));
    }
    Ok(date)
}

async fn today(conn: &mut PgConnection) -> AppResult<Date> {
    let text: String = sqlx::query_scalar(
        "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date, 'YYYY-MM-DD')",
    )
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    parse_date(&text).ok_or_else(|| AppError::Internal(format!("unsupported date {text}")))
}

pub async fn resolve_date(conn: &mut PgConnection, input: Option<&str>) -> AppResult<String> {
    let today = today(conn).await?;
    pick_date(input, today).map(format_date)
}

pub fn same_series(kind: Kind) -> Vec<&'static str> {
    Kind::ALL
        .into_iter()
        .filter(|other| series_key(*other) == series_key(kind))
        .map(|other| other.as_str())
        .collect()
}

pub async fn ensure_chronological(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: Kind,
    date: &str,
) -> AppResult<()> {
    let later: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM documents WHERE organization_id = $1 AND kind = ANY($2) \
         AND status <> 'draft' AND issue_date > $3::date)",
    )
    .bind(tenant.as_uuid())
    .bind(same_series(kind))
    .bind(date)
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    if later {
        Err(date_before_last_issued())
    } else {
        Ok(())
    }
}

pub fn problems(
    document: &Document,
    client_archived: bool,
    missing: &[String],
    kind: Kind,
) -> Vec<FieldError> {
    let mut found = Vec::new();
    if document.lines.is_empty() {
        found.push(field("lines", EMPTY_DOCUMENT, "The document has no lines"));
    }
    if client_archived {
        found.push(field(
            "client_id",
            CLIENT_ARCHIVED,
            "The client is archived",
        ));
    }
    for name in missing {
        let name = format!("profile.{name}");
        found.push(field(
            &name,
            REQUIRED,
            "Required in the organization profile",
        ));
    }
    found.extend(total_problem(kind, &document.totals.payable));
    found
}

pub fn total_problem(kind: Kind, payable: &str) -> Option<FieldError> {
    let negative = payable.starts_with('-');
    match kind {
        Kind::Invoice if negative => Some(field(
            PAYABLE,
            NEGATIVE_TOTAL,
            "The total is negative; use a credit note",
        )),
        Kind::CreditNote if !negative && payable != ZERO => Some(field(
            PAYABLE,
            POSITIVE_TOTAL,
            "The total of a credit note must not be positive",
        )),
        _ => None,
    }
}

pub fn exceeds_invoice() -> AppError {
    AppError::Conflict {
        code: EXCEEDS_INVOICE,
        message: "The credit note exceeds the open amount of the invoice".into(),
    }
}

pub fn ensure_within(credit: Money, open: Money) -> AppResult<()> {
    if i128::from(credit.cents()).abs() > i128::from(open.cents()) {
        Err(exceeds_invoice())
    } else {
        Ok(())
    }
}

pub fn blocking(fields: Vec<FieldError>) -> AppResult<()> {
    if fields.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation { fields })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(error: AppError) -> Vec<(String, &'static str)> {
        match error {
            AppError::Validation { fields } => fields
                .into_iter()
                .map(|f| (f.field, f.code.as_str()))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn valid_days_default_to_thirty_and_stay_within_a_year() {
        assert_eq!(valid_days(None), Ok(30));
        for days in [1, 2, 364, 365] {
            assert_eq!(valid_days(Some(days)), Ok(i32::from(days)), "{days}");
        }
        for days in [0, 366, u16::MAX] {
            let error = valid_days(Some(days)).unwrap_err();
            assert_eq!(codes(error), [("valid_days".into(), "invalid_range")]);
        }
    }

    #[test]
    fn dates_are_formatted_with_padding() {
        assert_eq!(format_date((2026, 3, 2)), "2026-03-02");
        assert_eq!(format_date((2999, 12, 31)), "2999-12-31");
    }

    #[test]
    fn picked_dates_are_valid_and_not_in_the_future() {
        let today = (2026, 3, 10);
        assert_eq!(pick_date(None, today), Ok(today));
        assert_eq!(pick_date(Some("2026-03-10"), today), Ok(today));
        assert_eq!(pick_date(Some("2026-03-09"), today), Ok((2026, 3, 9)));
        assert_eq!(pick_date(Some("2025-12-31"), today), Ok((2025, 12, 31)));
        for bad in ["2026-03-11", "2026-04-01", "2027-01-01", "2026-3-9", "x"] {
            let error = pick_date(Some(bad), today).unwrap_err();
            assert_eq!(
                codes(error),
                [("issue_date".into(), "invalid_date")],
                "{bad}"
            );
        }
    }

    #[test]
    fn the_sign_of_the_total_depends_on_the_kind() {
        let code = |kind, payable| total_problem(kind, payable).map(|f| (f.field, f.code.as_str()));
        let negative = Some((PAYABLE.to_string(), "negative_total"));
        let positive = Some((PAYABLE.to_string(), "positive_total"));
        assert_eq!(code(Kind::Invoice, "-0.01"), negative);
        assert_eq!(code(Kind::Invoice, "0.00"), None);
        assert_eq!(code(Kind::Invoice, "0.01"), None);
        assert_eq!(code(Kind::CreditNote, "0.01"), positive);
        assert_eq!(code(Kind::CreditNote, "10.00"), positive);
        assert_eq!(code(Kind::CreditNote, "0.00"), None);
        assert_eq!(code(Kind::CreditNote, "-0.01"), None);
        assert_eq!(code(Kind::Quote, "-5.00"), None);
        assert_eq!(code(Kind::Quote, "5.00"), None);
        assert_eq!((PAYABLE, ZERO), ("totals.payable", "0.00"));
    }

    #[test]
    fn a_credit_may_not_exceed_the_open_amount() {
        let eur = |cents| Money::from_cents(cents, kernel::money::Currency::Eur);
        assert_eq!(ensure_within(eur(-17_550), eur(17_550)), Ok(()));
        assert_eq!(ensure_within(eur(0), eur(0)), Ok(()));
        assert_eq!(
            ensure_within(eur(-17_551), eur(17_550)),
            Err(exceeds_invoice())
        );
        assert_eq!(ensure_within(eur(-1), eur(0)), Err(exceeds_invoice()));
        assert_eq!(
            ensure_within(eur(i64::MIN), eur(i64::MAX)),
            Err(exceeds_invoice())
        );
        assert_eq!(exceeds_invoice().code(), "exceeds_invoice");
        assert_eq!(exceeds_invoice().status_code(), 409);
    }

    #[test]
    fn invoices_and_credit_notes_are_one_series() {
        assert_eq!(same_series(Kind::Invoice), ["invoice", "credit_note"]);
        assert_eq!(same_series(Kind::CreditNote), ["invoice", "credit_note"]);
        assert_eq!(same_series(Kind::Quote), ["quote"]);
    }

    #[test]
    fn chronology_is_a_conflict() {
        let error = date_before_last_issued();
        assert_eq!(error.code(), "date_before_last_issued");
        assert_eq!(error.status_code(), 409);
        assert_eq!(blocking(Vec::new()), Ok(()));
    }
}
