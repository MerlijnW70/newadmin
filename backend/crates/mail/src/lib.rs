pub mod query;
pub mod send;
pub mod sender;
pub mod templates;

pub use query::{MailAttachmentView, MailDraft, MailView, list_mail, mail_draft};
pub use send::SendDocumentMail;
pub use sender::MailSender;
