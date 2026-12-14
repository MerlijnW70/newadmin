pub mod file_mailer;
pub mod mailer;
pub mod memory_mailer;
pub mod message;
pub mod smtp_mailer;

pub use file_mailer::FileMailer;
pub use mailer::{
    Attachment, Delivered, DisabledMailer, MailError, MailFuture, Mailbox, Mailer, OutgoingMail,
    SharedMailer, mailer,
};
pub use memory_mailer::MemoryMailer;
pub use smtp_mailer::SmtpMailer;
