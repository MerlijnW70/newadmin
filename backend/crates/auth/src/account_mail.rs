use config::DataKey;
use db::{Db, DbError};
use kernel::Code;
use kernel::date::BUSINESS_TZ;
use kernel::{AppError, Locale, UserId};
use mail_transport::{MailError, Mailbox, Mailer, OutgoingMail};
use outbox::backoff::backoff;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::account_mail_text::{
    MailText, device_summary, login_alert, login_link, password_changed, reset_request_link,
    signup_existing,
};
use crate::events::EventContext;
use crate::sealed::{open, seal};

pub const BATCH: i64 = 20;
pub const MAX_ATTEMPTS: i32 = 8;
pub const BACKOFF_KEY: &str = "account_mail";
pub const UNREADABLE: Code = Code::new("account_mail_unreadable");
pub const TIME_ZONE: &str = BUSINESS_TZ;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailKind {
    VerifyEmail,
    PasswordReset,
    LoginAlert,
    SignupExisting,
}

impl MailKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MailKind::VerifyEmail => "verify_email",
            MailKind::PasswordReset => "password_reset",
            MailKind::LoginAlert => "login_alert",
            MailKind::SignupExisting => "signup_existing",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MailSetup<'a> {
    pub key: &'a DataKey,
    pub origin: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Retry,
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Sent => "sent",
            Outcome::Retry => "retry",
            Outcome::Failed => "failed",
        }
    }

    pub fn status(self) -> &'static str {
        match self {
            Outcome::Sent => "sent",
            Outcome::Retry => "queued",
            Outcome::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handled {
    pub id: Uuid,
    pub kind: String,
    pub outcome: Outcome,
}

pub async fn user_locale(conn: &mut PgConnection, user: UserId) -> Result<Locale, AppError> {
    let locale: String = sqlx::query_scalar("SELECT locale FROM users WHERE id = $1")
        .bind(user.as_uuid())
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Locale::parse_field(&locale, "locale")
}

pub fn time_format(locale: Locale) -> &'static str {
    match locale {
        Locale::Nl => "DD-MM-YYYY HH24:MI",
        Locale::En => "DD Mon YYYY, HH24:MI",
    }
}

pub async fn local_time(conn: &mut PgConnection, locale: Locale) -> Result<String, AppError> {
    let time = sqlx::query_scalar("SELECT to_char(now() AT TIME ZONE $1, $2)")
        .bind(TIME_ZONE)
        .bind(time_format(locale))
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(time)
}

pub async fn enqueue(
    conn: &mut PgConnection,
    key: &DataKey,
    user: UserId,
    kind: MailKind,
    text: &MailText,
) -> Result<Uuid, AppError> {
    let sealed = seal(key, user, text.body.as_bytes())?;
    let id = sqlx::query_scalar(
        "INSERT INTO account_mails (user_id, kind, to_address, subject, sealed_body) \
         SELECT id, $2, email, $3, $4 FROM users WHERE id = $1 RETURNING id",
    )
    .bind(user.as_uuid())
    .bind(kind.as_str())
    .bind(&text.subject)
    .bind(sealed)
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(id)
}

pub async fn queue_login_alert(
    conn: &mut PgConnection,
    key: &DataKey,
    user: UserId,
    context: &EventContext,
) -> Result<Uuid, AppError> {
    let locale = user_locale(&mut *conn, user).await?;
    let time = local_time(&mut *conn, locale).await?;
    let device = device_summary(locale, context.user_agent.as_deref());
    let text = login_alert(locale, &time, &device);
    enqueue(conn, key, user, MailKind::LoginAlert, &text).await
}

pub async fn queue_password_changed(
    conn: &mut PgConnection,
    key: &DataKey,
    user: UserId,
) -> Result<Uuid, AppError> {
    let locale = user_locale(&mut *conn, user).await?;
    let time = local_time(&mut *conn, locale).await?;
    let text = password_changed(locale, &time);
    enqueue(conn, key, user, MailKind::LoginAlert, &text).await
}

pub async fn queue_signup_existing(
    conn: &mut PgConnection,
    setup: MailSetup<'_>,
    user: UserId,
) -> Result<Uuid, AppError> {
    let locale = user_locale(&mut *conn, user).await?;
    let login = login_link(setup.origin);
    let reset = reset_request_link(setup.origin);
    let text = signup_existing(locale, &login, &reset);
    enqueue(conn, setup.key, user, MailKind::SignupExisting, &text).await
}

type DueRow = (Uuid, Uuid, String, String, String, Option<Vec<u8>>, i32);

fn unreadable() -> MailError {
    MailError::Permanent(UNREADABLE)
}

fn outgoing(key: &DataKey, from: &Mailbox, row: &DueRow) -> Result<OutgoingMail, MailError> {
    let (id, user, _, to, subject, sealed, _) = row;
    let sealed = sealed.as_deref().ok_or_else(unreadable)?;
    let body = open(key, UserId::from_uuid(*user), sealed).map_err(|_| unreadable())?;
    Ok(OutgoingMail {
        id: *id,
        from: from.clone(),
        reply_to: None,
        to: vec![to.clone()],
        cc: Vec::new(),
        subject: subject.clone(),
        text_body: String::from_utf8(body).map_err(|_| unreadable())?,
        attachments: Vec::new(),
    })
}

pub fn outcome(result: &Result<(), MailError>, attempts: i32) -> Outcome {
    match result {
        Ok(()) => Outcome::Sent,
        Err(MailError::Retryable(_)) if attempts < MAX_ATTEMPTS => Outcome::Retry,
        Err(_) => Outcome::Failed,
    }
}

async fn finish(
    conn: &mut PgConnection,
    id: Uuid,
    attempts: i32,
    result: &Result<(), MailError>,
) -> Result<Outcome, AppError> {
    let outcome = outcome(result, attempts);
    let error = result.as_ref().err().map(|error| error.code().as_str());
    let retry_after = backoff(attempts.unsigned_abs(), id, BACKOFF_KEY).as_secs_f64();
    sqlx::query(
        "UPDATE account_mails SET status = $2, attempts = $3, error_code = $4, \
         sent_at = CASE WHEN $2 = 'sent' THEN now() END, \
         sealed_body = CASE WHEN $2 = 'queued' THEN sealed_body END, \
         next_attempt_at = CASE WHEN $2 = 'queued' \
             THEN now() + make_interval(secs => $5) ELSE next_attempt_at END \
         WHERE id = $1",
    )
    .bind(id)
    .bind(outcome.status())
    .bind(attempts)
    .bind(error)
    .bind(retry_after)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(outcome)
}

pub async fn deliver_due(
    db: &Db,
    key: &DataKey,
    mailer: &dyn Mailer,
    from: &Mailbox,
) -> Result<Vec<Handled>, AppError> {
    let mut tx = db.system_tx().await?;
    let rows: Vec<DueRow> = sqlx::query_as(
        "SELECT id, user_id, kind, to_address, subject, sealed_body, attempts \
         FROM account_mails WHERE status = 'queued' \
         AND (attempts = 0 OR next_attempt_at <= now()) \
         ORDER BY next_attempt_at, id LIMIT $1 FOR UPDATE SKIP LOCKED",
    )
    .bind(BATCH)
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    let mut handled = Vec::with_capacity(rows.len());
    for row in rows {
        let result = match outgoing(key, from, &row) {
            Ok(mail) => mailer.send(&mail).await.map(|_| ()),
            Err(error) => Err(error),
        };
        let attempts = row.6.saturating_add(1);
        let outcome = finish(tx.conn(), row.0, attempts, &result).await?;
        handled.push(Handled {
            id: row.0,
            kind: row.2.clone(),
            outcome,
        });
    }
    tx.commit().await?;
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_the_policy() {
        assert_eq!(BATCH, 20);
        assert_eq!(MAX_ATTEMPTS, 8);
        assert_eq!(BACKOFF_KEY, "account_mail");
        assert_eq!(UNREADABLE, "account_mail_unreadable");
        assert_eq!(TIME_ZONE, "Europe/Amsterdam");
    }

    #[test]
    fn kinds_and_outcomes_have_their_names() {
        let kinds = [
            (MailKind::VerifyEmail, "verify_email"),
            (MailKind::PasswordReset, "password_reset"),
            (MailKind::LoginAlert, "login_alert"),
            (MailKind::SignupExisting, "signup_existing"),
        ];
        for (kind, name) in kinds {
            assert_eq!(kind.as_str(), name);
        }
        assert_eq!(Outcome::Sent.as_str(), "sent");
        assert_eq!(Outcome::Retry.as_str(), "retry");
        assert_eq!(Outcome::Failed.as_str(), "failed");
        assert_eq!(Outcome::Sent.status(), "sent");
        assert_eq!(Outcome::Retry.status(), "queued");
        assert_eq!(Outcome::Failed.status(), "failed");
    }

    #[test]
    fn retries_stop_at_the_eighth_attempt() {
        let retry = Err(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
        let permanent = Err(MailError::Permanent(mail_transport::mailer::SMTP_REJECTED));
        assert_eq!(outcome(&Ok(()), 1), Outcome::Sent);
        assert_eq!(outcome(&Ok(()), 8), Outcome::Sent);
        assert_eq!(outcome(&retry, 1), Outcome::Retry);
        assert_eq!(outcome(&retry, 7), Outcome::Retry);
        assert_eq!(outcome(&retry, 8), Outcome::Failed);
        assert_eq!(outcome(&permanent, 1), Outcome::Failed);
    }

    #[test]
    fn times_are_formatted_per_locale() {
        assert_eq!(time_format(Locale::Nl), "DD-MM-YYYY HH24:MI");
        assert_eq!(time_format(Locale::En), "DD Mon YYYY, HH24:MI");
    }
}
