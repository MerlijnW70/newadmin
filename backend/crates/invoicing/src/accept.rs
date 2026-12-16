use db::DbError;
use db::clock::business_date;
use documents::{
    AcceptanceChannel, Document, DocumentStatus, NewAcceptance, claim_status, load_document,
    record_acceptance, selection_totals,
};
use kernel::email::normalize_email;
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::codes::{
    QUOTE_EXPIRED, SIGNER_EMAIL_INVALID, SIGNER_NAME_REQUIRED, SIGNER_NAME_TOO_LONG,
};
use crate::quote::AcceptQuote;
use crate::selection::{accepted_selection, recorded};

pub const MAX_SIGNER_NAME_CHARS: usize = 200;

pub fn quote_expired() -> AppError {
    AppError::Conflict {
        code: QUOTE_EXPIRED,
        message: "This quote has expired".into(),
    }
}

pub fn signer_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::invalid(
            "signer_name",
            SIGNER_NAME_REQUIRED,
            "Enter the name of the person who accepts",
        ));
    }
    if name.chars().count() > MAX_SIGNER_NAME_CHARS {
        return Err(AppError::invalid(
            "signer_name",
            SIGNER_NAME_TOO_LONG,
            "The name can be at most 200 characters",
        ));
    }
    Ok(name.to_string())
}

pub fn signer_email(email: Option<&str>) -> AppResult<Option<String>> {
    email
        .map(|email| {
            normalize_email(email).ok_or_else(|| {
                AppError::invalid(
                    "signer_email",
                    SIGNER_EMAIL_INVALID,
                    "Enter a valid email address",
                )
            })
        })
        .transpose()
}

pub fn ensure_current(expired: bool, allow_expired: Option<bool>) -> AppResult<()> {
    if expired && allow_expired != Some(true) {
        Err(quote_expired())
    } else {
        Ok(())
    }
}

async fn expired(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    let sql = format!(
        "SELECT COALESCE(valid_until < {}, false) FROM documents WHERE id = $1",
        business_date("now()")
    );
    let expired = sqlx::query_scalar(&sql)
        .bind(id)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(expired)
}

pub(crate) async fn accept(
    conn: &mut PgConnection,
    command: AcceptQuote,
    tenant_id: Uuid,
    recorded_by: Uuid,
) -> AppResult<Document> {
    let id = command.id;
    claim_status(
        &mut *conn,
        id,
        command.expected_version,
        DocumentStatus::Sent,
    )
    .await?;
    let name = signer_name(&command.signer_name)?;
    let email = signer_email(command.signer_email.as_deref())?;
    ensure_current(expired(&mut *conn, id).await?, command.allow_expired)?;
    let include = command.include_optional.as_deref();
    let selection =
        accepted_selection(&mut *conn, id, include, command.quantities.as_deref()).await?;
    let totals =
        selection_totals(&mut *conn, id, &selection.include, &selection.quantities).await?;
    sqlx::query("UPDATE documents SET status = $2 WHERE id = $1")
        .bind(id)
        .bind(DocumentStatus::Accepted.as_str())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let quantities = recorded(&selection.quantities);
    let acceptance = NewAcceptance {
        document_id: id,
        tenant_id,
        signer_name: &name,
        signer_email: email.as_deref(),
        channel: AcceptanceChannel::Manual,
        recorded_by: Some(recorded_by),
        included_optional: &selection.include,
        quantities: &quantities,
        totals: &totals,
    };
    record_acceptance(&mut *conn, acceptance).await?;
    load_document(conn, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(error: AppError) -> Vec<(String, &'static str)> {
        let AppError::Validation { fields } = error else {
            panic!("{error:?}")
        };
        fields
            .into_iter()
            .map(|f| (f.field, f.code.as_str()))
            .collect()
    }

    #[test]
    fn signer_names_are_trimmed_and_limited() {
        assert_eq!(signer_name("  Ann Example "), Ok("Ann Example".into()));
        let required = vec![("signer_name".to_string(), "signer_name_required")];
        for empty in ["", "   ", "\t\n"] {
            assert_eq!(found(signer_name(empty).unwrap_err()), required);
        }
        let longest = "é".repeat(200);
        assert_eq!(signer_name(&format!(" {longest} ")), Ok(longest.clone()));
        let long = vec![("signer_name".to_string(), "signer_name_too_long")];
        assert_eq!(
            found(signer_name(&format!("{longest}a")).unwrap_err()),
            long
        );
        assert_eq!(MAX_SIGNER_NAME_CHARS, 200);
    }

    #[test]
    fn signer_emails_are_optional_but_valid() {
        assert_eq!(signer_email(None), Ok(None));
        let email = signer_email(Some(" Ann@Example.com "));
        assert_eq!(email, Ok(Some("ann@example.com".into())));
        let invalid = vec![("signer_email".to_string(), "signer_email_invalid")];
        for bad in ["", "ann", "ann@", "@example.com"] {
            assert_eq!(
                found(signer_email(Some(bad)).unwrap_err()),
                invalid,
                "{bad}"
            );
        }
    }

    #[test]
    fn expired_quotes_need_permission() {
        assert_eq!(ensure_current(false, None), Ok(()));
        assert_eq!(ensure_current(false, Some(false)), Ok(()));
        assert_eq!(ensure_current(true, Some(true)), Ok(()));
        assert_eq!(ensure_current(true, None), Err(quote_expired()));
        assert_eq!(ensure_current(true, Some(false)), Err(quote_expired()));
        assert_eq!(quote_expired().code(), "quote_expired");
        assert_eq!(quote_expired().status_code(), 409);
    }
}
