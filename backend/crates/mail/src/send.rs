use std::str::FromStr;

use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{Document, DocumentKind, DocumentStatus, load_document};
use einvoice::to_ubl;
use invoicing::snapshot::parties_for;
use kernel::Code;
use kernel::email::normalize_email;
use kernel::{ActorKind, AppError, AppResult, FieldError, Permission};
use pdf::{Branding, Parties, PdfTheme, document_pdf};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::query::{MailView, QUEUED, mail_view};
use crate::templates::with_disclosure;
use mail_transport::mailer::{Attachment, HEADER_INVALID};

pub const NOT_SENDABLE: Code = Code::new("mail_document_not_sendable");
pub const UBL_NOT_AVAILABLE: Code = Code::new("mail_ubl_not_available");
pub const ATTACHMENT_REQUIRED: Code = Code::new("mail_attachment_required");
pub const TOO_LARGE: Code = Code::new("mail_too_large");
pub use kernel::codes::INVALID_EMAIL;
pub use kernel::codes::INVALID_LENGTH;
pub use kernel::codes::REQUIRED;
pub const MAX_TO: usize = 5;
pub const MAX_CC: usize = 5;
pub const MAX_SUBJECT_CHARS: usize = 200;
pub const MAX_BODY_CHARS: usize = 20_000;
pub const MAX_ATTACHMENT_BYTES: usize = 15 * 1024 * 1024;
pub const PDF_CONTENT_TYPE: &str = "application/pdf";
pub const XML_CONTENT_TYPE: &str = "application/xml";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SendDocumentMail {
    pub document_id: Uuid,
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attach_pdf: bool,
    pub attach_ubl: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipients {
    pub to: Vec<String>,
    pub cc: Vec<String>,
}

fn refused(code: Code, message: &str) -> AppError {
    AppError::Conflict {
        code,
        message: message.into(),
    }
}

pub fn sendable(document: &Document) -> AppResult<()> {
    let status = document.status;
    let ok = match document.kind {
        DocumentKind::Invoice | DocumentKind::CreditNote => status == DocumentStatus::Issued,
        DocumentKind::Quote => status == DocumentStatus::Sent || status == DocumentStatus::Accepted,
    };
    if ok {
        Ok(())
    } else {
        let message =
            "Only issued invoices and credit notes or sent and accepted quotes can be mailed";
        Err(refused(NOT_SENDABLE, message))
    }
}

pub fn address(value: &str) -> Option<String> {
    if value.contains(['\r', '\n']) {
        return None;
    }
    let normalized = normalize_email(value)?;
    lettre::Address::from_str(&normalized).ok()?;
    Some(normalized)
}

fn addresses(
    name: &str,
    values: &[String],
    range: (usize, usize),
    errors: &mut Vec<FieldError>,
) -> Vec<String> {
    let (min, max) = range;
    if values.len() < min {
        errors.push(FieldError::new(
            name,
            REQUIRED,
            "At least one address is required",
        ));
    }
    if values.len() > max {
        let message = format!("At most {max} addresses are allowed");
        errors.push(FieldError::new(name, INVALID_LENGTH, &message));
    }
    let mut valid = Vec::new();
    for (index, value) in values.iter().enumerate() {
        match address(value) {
            Some(found) => valid.push(found),
            None => {
                let at = format!("{name}[{index}]");
                errors.push(FieldError::new(
                    at,
                    INVALID_EMAIL,
                    "Enter a valid email address",
                ));
            }
        }
    }
    valid
}

fn text(name: &str, (given, stored): (&str, &str), max: usize, errors: &mut Vec<FieldError>) {
    if given.trim().is_empty() {
        errors.push(FieldError::new(name, REQUIRED, "This field is required"));
    } else if stored.chars().count() > max {
        let message = format!("At most {max} characters are allowed");
        errors.push(FieldError::new(name, INVALID_LENGTH, &message));
    }
}

pub fn check_size(files: &[Attachment]) -> AppResult<()> {
    let total: usize = files.iter().map(|file| file.bytes.len()).sum();
    if total > MAX_ATTACHMENT_BYTES {
        let message = "The attachments together are larger than 15 MiB";
        return Err(refused(TOO_LARGE, message));
    }
    Ok(())
}

impl SendDocumentMail {
    pub fn validate(&self, body: &str) -> AppResult<Recipients> {
        let mut errors = Vec::new();
        let to = addresses("to", &self.to, (1, MAX_TO), &mut errors);
        let cc = addresses("cc", &self.cc, (0, MAX_CC), &mut errors);
        let subject = self.subject.as_str();
        text(
            "subject",
            (subject, subject),
            MAX_SUBJECT_CHARS,
            &mut errors,
        );
        if subject.contains(['\r', '\n']) {
            let message = "The subject cannot contain line breaks";
            errors.push(FieldError::new("subject", HEADER_INVALID, message));
        }
        text("body", (&self.body, body), MAX_BODY_CHARS, &mut errors);
        if !self.attach_pdf && !self.attach_ubl {
            let message = "Attach the PDF, the UBL file or both";
            errors.push(FieldError::new("attach_pdf", ATTACHMENT_REQUIRED, message));
        }
        if errors.is_empty() {
            Ok(Recipients { to, cc })
        } else {
            Err(AppError::Validation { fields: errors })
        }
    }

    pub async fn attachments(
        &self,
        conn: &mut PgConnection,
        document: &Document,
    ) -> AppResult<Vec<Attachment>> {
        let mut files = Vec::new();
        if self.attach_pdf {
            let (seller, buyer) = parties_for(conn, document).await?;
            let parties = Parties { seller, buyer };
            let theme = PdfTheme::default();
            let pdf = document_pdf(
                document,
                &parties,
                document.locale,
                &theme,
                &Branding::default(),
            )?;
            files.push(Attachment {
                file_name: pdf.file_name,
                content_type: PDF_CONTENT_TYPE.into(),
                bytes: pdf.bytes,
            });
        }
        if self.attach_ubl {
            let ubl = to_ubl(document)?;
            files.push(Attachment {
                file_name: ubl.file_name,
                content_type: XML_CONTENT_TYPE.into(),
                bytes: ubl.xml.into_bytes(),
            });
        }
        check_size(&files)?;
        Ok(files)
    }
}

async fn store(
    ctx: &mut CommandCtx<'_>,
    input: &SendDocumentMail,
    (recipients, body, ai_drafted): (Recipients, String, bool),
    files: Vec<Attachment>,
) -> AppResult<Uuid> {
    let tenant = ctx.tenant();
    let user = ctx.actor().user_id;
    let conn = ctx.conn();
    let reply_to = org::load_profile(&mut *conn).await?.email;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO mail_messages (tenant_id, document_id, to_addresses, cc_addresses, \
         reply_to, subject, body, ai_drafted, status, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
    )
    .bind(tenant.as_uuid())
    .bind(input.document_id)
    .bind(&recipients.to)
    .bind(&recipients.cc)
    .bind(reply_to)
    .bind(&input.subject)
    .bind(body)
    .bind(ai_drafted)
    .bind(QUEUED)
    .bind(user.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::from)?;
    for file in files {
        sqlx::query(
            "INSERT INTO mail_attachments (mail_id, tenant_id, file_name, content_type, bytes, \
             sha256) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(tenant.as_uuid())
        .bind(&file.file_name)
        .bind(&file.content_type)
        .bind(&file.bytes)
        .bind(Sha256::digest(&file.bytes).to_vec())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    }
    Ok(id)
}

impl Command for SendDocumentMail {
    const NAME: &'static str = "mail.send_document";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = MailView;

    fn audit_input(&self) -> Value {
        json!({
            "document_id": self.document_id,
            "to": self.to,
            "cc": self.cc,
            "subject": self.subject,
            "attach_pdf": self.attach_pdf,
            "attach_ubl": self.attach_ubl,
        })
    }

    fn audit_output(output: &MailView) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &MailView) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.document_id))
    }

    fn events(output: &MailView) -> Vec<DomainEvent> {
        vec![DomainEvent {
            topic: topics::MAIL_QUEUED,
            subject: Some((SubjectType::Document, output.document_id)),
            payload: json!({ "mail_id": output.id }),
        }]
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<MailView> {
        let ai_drafted = ctx.actor().kind != ActorKind::Human;
        let document = load_document(ctx.conn(), self.document_id).await?;
        sendable(&document)?;
        if self.attach_ubl && document.kind == DocumentKind::Quote {
            let message = "A quote has no UBL file";
            return Err(refused(UBL_NOT_AVAILABLE, message));
        }
        let body = with_disclosure(&self.body, document.locale, ai_drafted);
        let recipients = self.validate(&body)?;
        let files = self.attachments(ctx.conn(), &document).await?;
        let id = store(ctx, &self, (recipients, body, ai_drafted), files).await?;
        mail_view(ctx.conn(), id).await
    }
}
