pub mod file_mailer;
pub mod mailer;
pub mod memory_mailer;
pub mod message;
pub mod query;
pub mod send;
pub mod sender;
pub mod smtp_mailer;
pub mod templates;

pub use file_mailer::FileMailer;
pub use mailer::{
    Attachment, Delivered, DisabledMailer, MailError, MailFuture, Mailbox, Mailer, OutgoingMail,
    SharedMailer, mailer,
};
pub use memory_mailer::MemoryMailer;
pub use query::{MailAttachmentView, MailDraft, MailView, list_mail, mail_draft};
pub use send::SendDocumentMail;
pub use sender::MailSender;
pub use smtp_mailer::SmtpMailer;
