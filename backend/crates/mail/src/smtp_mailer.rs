use std::fmt;
use std::time::Duration;

use config::{SmtpSettings, SmtpTls};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::response::{Code, Severity};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::mailer::{
    Delivered, MailError, MailFuture, Mailer, OutgoingMail, SMTP_DEFERRED, SMTP_REJECTED,
    SMTP_UNAVAILABLE,
};
use crate::message::{build, message_id};

pub const TIMEOUT: Duration = Duration::from_secs(30);

type Transport = AsyncSmtpTransport<Tokio1Executor>;

pub struct SmtpMailer {
    transport: Transport,
}

pub fn classify(status: Option<Code>) -> MailError {
    match status.map(|code| code.severity) {
        Some(Severity::PermanentNegativeCompletion) => MailError::Permanent(SMTP_REJECTED.into()),
        Some(Severity::TransientNegativeCompletion) => MailError::Retryable(SMTP_DEFERRED.into()),
        _ => MailError::Retryable(SMTP_UNAVAILABLE.into()),
    }
}

impl SmtpMailer {
    pub fn new(settings: &SmtpSettings) -> Result<SmtpMailer, MailError> {
        let relay = match settings.tls {
            SmtpTls::StartTls => Transport::starttls_relay(&settings.host),
            SmtpTls::Tls => Transport::relay(&settings.host),
        };
        let relay = relay.map_err(|error| classify(error.status()))?;
        let mut builder = relay.port(settings.port).timeout(Some(TIMEOUT));
        if let Some(credentials) = &settings.credentials {
            let username = credentials.username().to_string();
            let password = credentials.password().to_string();
            builder = builder.credentials(Credentials::new(username, password));
        }
        Ok(SmtpMailer {
            transport: builder.build(),
        })
    }

    async fn deliver(&self, mail: &OutgoingMail) -> Result<Delivered, MailError> {
        let message = build(mail)?;
        let message_id = message_id(mail)?;
        let sent = self.transport.send(message).await;
        sent.map_err(|error| classify(error.status()))?;
        Ok(Delivered { message_id })
    }
}

impl Mailer for SmtpMailer {
    fn send<'a>(&'a self, mail: &'a OutgoingMail) -> MailFuture<'a> {
        Box::pin(self.deliver(mail))
    }
}

impl fmt::Debug for SmtpMailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpMailer")
            .field("transport", &self.transport)
            .finish()
    }
}
