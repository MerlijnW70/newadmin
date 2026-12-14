use clients::{Purpose, recipients};
use commands::{AuditTrail, Batch, Command, CommandCtx, SubjectType, after_state};
use db::{Db, DbError};
use documents::{Document, load_document};
use invoicing::snapshot::parties_for;
use kernel::Code;
use kernel::format::inconsistent;
use kernel::{Actor, AppError, AppResult, MembershipRole, Permission, TenantId, UserId};
use mail::{MailView, SendDocumentMail};
use payments::lock_invoices;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::query::{
    CANCELLED, DISMISSED, PENDING, ReminderView, SENT, Standing, reminder_view, standing,
};
use crate::templates::{ReminderFill, reminder_text};

pub const SEND: &str = "reminders.send";
pub const DISMISS: &str = "reminders.dismiss";
pub const NOT_PENDING: Code = Code::new("reminder_not_pending");
pub const OBSOLETE: Code = Code::new("reminder_obsolete");
pub const NO_RECIPIENT: Code = Code::new("reminder_no_recipient");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SendReminder {
    pub reminder_id: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DismissReminder {
    pub reminder_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SentReminder {
    pub reminder: ReminderView,
    pub mail: MailView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sending {
    Sent(Box<SentReminder>),
    Obsolete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Claim {
    reminder_id: Uuid,
    auto_send: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Claimed {
    reminder: ReminderView,
    mail: Option<SendDocumentMail>,
    decided_by: UserId,
}

fn refused(code: Code, message: &str) -> AppError {
    AppError::Conflict {
        code,
        message: message.into(),
    }
}

pub fn obsolete() -> AppError {
    refused(OBSOLETE, "The invoice is no longer outstanding")
}

async fn lock_pending(conn: &mut PgConnection, id: Uuid) -> AppResult<(Uuid, i32)> {
    let found: Option<(Uuid, i32, String)> =
        sqlx::query_as("SELECT document_id, level, status FROM reminders WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    let (document_id, level, status) = found.ok_or(AppError::NotFound)?;
    if status != PENDING {
        return Err(refused(NOT_PENDING, "The reminder is no longer pending"));
    }
    Ok((document_id, level))
}

async fn decide(
    conn: &mut PgConnection,
    id: Uuid,
    (status, user): (&str, Option<UserId>),
    mail_id: Option<Uuid>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE reminders SET status = $2, decided_at = now(), decided_by = $3, mail_id = $4 \
         WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(user.map(|user| user.as_uuid()))
    .bind(mail_id)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn compose(
    conn: &mut PgConnection,
    document: &Document,
    level: i32,
    now: &Standing,
) -> AppResult<SendDocumentMail> {
    let to = recipients(&mut *conn, document.client_id, Purpose::Reminder).await?;
    if to.is_empty() {
        return Err(refused(NO_RECIPIENT, "The client has no email address"));
    }
    let (seller, buyer) = parties_for(conn, document).await?;
    let outstanding = now.outstanding.to_plain_string();
    let fill = ReminderFill {
        level,
        number: document
            .number
            .as_deref()
            .ok_or_else(|| inconsistent("number"))?,
        issue_date: document
            .issue_date
            .as_deref()
            .ok_or_else(|| inconsistent("issue"))?,
        due_date: document
            .due_date
            .as_deref()
            .ok_or_else(|| inconsistent("due"))?,
        outstanding: &outstanding,
        days_overdue: now.days_overdue,
        organization: &seller.legal_name,
        iban: seller.iban.as_deref(),
        buyer_kind: &buyer.kind,
    };
    let text = reminder_text(&fill, document.locale)?;
    Ok(SendDocumentMail {
        document_id: document.id,
        to,
        cc: Vec::new(),
        subject: text.subject,
        body: text.body,
        attach_pdf: true,
        attach_ubl: false,
    })
}

impl Command for Claim {
    const NAME: &'static str = SEND;
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = Claimed;

    fn audit_output(output: &Claimed) -> Option<Value> {
        after_state(&output.reminder)
    }

    fn audit_subject(output: &Claimed) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.reminder.document_id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Claimed> {
        let decided_by = ctx.actor().user_id;
        let conn = ctx.conn();
        let (document_id, level) = lock_pending(&mut *conn, self.reminder_id).await?;
        lock_invoices(&mut *conn, &[document_id]).await?;
        let document = load_document(&mut *conn, document_id).await?;
        let now = standing(&mut *conn, &document).await?;
        if now.outstanding.cents() <= 0 {
            decide(&mut *conn, self.reminder_id, (CANCELLED, None), None).await?;
            let reminder = reminder_view(conn, self.reminder_id).await?;
            return Ok(Claimed {
                reminder,
                mail: None,
                decided_by,
            });
        }
        let mail = compose(&mut *conn, &document, level, &now).await?;
        let reminder = reminder_view(conn, self.reminder_id).await?;
        Ok(Claimed {
            reminder,
            mail: Some(mail),
            decided_by,
        })
    }
}

pub async fn send_in(
    batch: &mut Batch<'_>,
    input: SendReminder,
    auto_send: bool,
) -> AppResult<Sending> {
    let id = input.reminder_id;
    let claimed = batch
        .run(Claim {
            reminder_id: id,
            auto_send,
        })
        .await?;
    let Some(request) = claimed.mail else {
        return Ok(Sending::Obsolete);
    };
    let mail = batch.run(request).await?;
    let sent = (SENT, Some(claimed.decided_by));
    decide(batch.conn(), id, sent, Some(mail.id)).await?;
    let reminder = reminder_view(batch.conn(), id).await?;
    Ok(Sending::Sent(Box::new(SentReminder { reminder, mail })))
}

pub async fn send_reminder(
    db: &Db,
    (actor, tenant, role): (Actor, TenantId, MembershipRole),
    trail: AuditTrail,
    input: SendReminder,
    auto_send: bool,
) -> AppResult<SentReminder> {
    let batch = Batch::begin(db, actor, tenant, role).await?;
    let mut batch = batch.with_audit_trail(trail);
    match send_in(&mut batch, input, auto_send).await {
        Ok(Sending::Sent(sent)) => {
            batch.commit().await?;
            Ok(*sent)
        }
        Ok(Sending::Obsolete) => {
            batch.commit().await?;
            Err(obsolete())
        }
        Err(error) => {
            let recorded = json!({ "reminder_id": input.reminder_id, "auto_send": auto_send });
            batch.fail(SEND, &recorded, &error).await;
            Err(error)
        }
    }
}

impl Command for DismissReminder {
    const NAME: &'static str = DISMISS;
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = ReminderView;

    fn audit_output(output: &ReminderView) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &ReminderView) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.document_id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<ReminderView> {
        let user = ctx.actor().user_id;
        let conn = ctx.conn();
        lock_pending(&mut *conn, self.reminder_id).await?;
        decide(&mut *conn, self.reminder_id, (DISMISSED, Some(user)), None).await?;
        reminder_view(conn, self.reminder_id).await
    }
}
