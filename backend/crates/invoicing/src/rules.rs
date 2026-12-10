use db::DbError;
use documents::Document;
use kernel::{AppError, AppResult, FieldError, TenantId};
use numbering::date::invalid_date;
use numbering::{Date, Kind, parse_date};
use sqlx::PgConnection;

pub const ISSUE_DATE: &str = "issue_date";
pub const DEFAULT_VALID_DAYS: u16 = 30;
pub const MAX_VALID_DAYS: u16 = 365;

pub fn date_before_last_issued() -> AppError {
    AppError::Conflict {
        code: "date_before_last_issued",
        message: "The date is before the date of the last issued document".into(),
    }
}

fn field(field: &str, code: &'static str, message: &str) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        message: message.into(),
    }
}

pub fn invalid_valid_days() -> AppError {
    AppError::Validation {
        fields: vec![field(
            "valid_days",
            "invalid_range",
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

pub async fn ensure_chronological(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: Kind,
    date: &str,
) -> AppResult<()> {
    let later: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM documents WHERE organization_id = $1 AND kind = $2 \
         AND status <> 'draft' AND issue_date > $3::date)",
    )
    .bind(tenant.as_uuid())
    .bind(kind.as_str())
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
    refuse_negative: bool,
) -> Vec<FieldError> {
    let mut found = Vec::new();
    if document.lines.is_empty() {
        found.push(field(
            "lines",
            "empty_document",
            "The document has no lines",
        ));
    }
    if client_archived {
        found.push(field(
            "client_id",
            "client_archived",
            "The client is archived",
        ));
    }
    for name in missing {
        let name = format!("profile.{name}");
        found.push(field(
            &name,
            "required",
            "Required in the organization profile",
        ));
    }
    if refuse_negative && document.totals.payable.starts_with('-') {
        found.push(field(
            "totals.payable",
            "negative_total",
            "The total is negative; use a credit note",
        ));
    }
    found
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
            AppError::Validation { fields } => {
                fields.into_iter().map(|f| (f.field, f.code)).collect()
            }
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
    fn chronology_is_a_conflict() {
        let error = date_before_last_issued();
        assert_eq!(error.code(), "date_before_last_issued");
        assert_eq!(error.status_code(), 409);
        assert_eq!(blocking(Vec::new()), Ok(()));
    }
}
