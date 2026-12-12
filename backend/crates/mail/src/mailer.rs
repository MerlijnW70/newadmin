use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use config::MailSettings;
use kernel::Code;
use sqlx::types::Uuid;

use crate::file_mailer::FileMailer;
use crate::smtp_mailer::SmtpMailer;

pub const DISABLED: Code = Code::new("mail_disabled");
pub const DIR_MISSING: Code = Code::new("mail_dir_missing");
pub const IO_FAILED: Code = Code::new("mail_io_failed");
pub const SMTP_UNAVAILABLE: Code = Code::new("mail_smtp_unavailable");
pub const SMTP_REJECTED: Code = Code::new("mail_smtp_rejected");
pub const SMTP_DEFERRED: Code = Code::new("mail_smtp_deferred");
pub const HEADER_INVALID: Code = Code::new("mail_header_invalid");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailbox {
    pub name: Option<String>,
    pub address: String,
}

impl Mailbox {
    pub fn address(address: &str) -> Mailbox {
        Mailbox {
            name: None,
            address: address.to_string(),
        }
    }

    pub fn named(name: &str, address: &str) -> Mailbox {
        Mailbox {
            name: Some(name.to_string()),
            address: address.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub file_name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingMail {
    pub id: Uuid,
    pub from: Mailbox,
    pub reply_to: Option<Mailbox>,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub text_body: String,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivered {
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailError {
    Retryable(Code),
    Permanent(Code),
}

impl MailError {
    pub fn code(&self) -> Code {
        match self {
            MailError::Retryable(code) | MailError::Permanent(code) => *code,
        }
    }
}

pub type MailFuture<'a> = Pin<Box<dyn Future<Output = Result<Delivered, MailError>> + Send + 'a>>;

pub trait Mailer: Send + Sync {
    fn send<'a>(&'a self, mail: &'a OutgoingMail) -> MailFuture<'a>;
}

pub type SharedMailer = Arc<dyn Mailer>;

pub struct DisabledMailer;

impl Mailer for DisabledMailer {
    fn send<'a>(&'a self, _mail: &'a OutgoingMail) -> MailFuture<'a> {
        Box::pin(async { Err(MailError::Permanent(DISABLED)) })
    }
}

pub fn mailer(settings: &MailSettings) -> Result<SharedMailer, MailError> {
    Ok(match settings {
        MailSettings::Disabled => Arc::new(DisabledMailer),
        MailSettings::File { dir, .. } => Arc::new(FileMailer::new(dir.clone())),
        MailSettings::Smtp(smtp) => Arc::new(SmtpMailer::new(smtp)?),
    })
}
