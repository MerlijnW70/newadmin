use std::io;
use std::path::{Path, PathBuf};

use crate::mailer::{
    DIR_MISSING, Delivered, IO_FAILED, MailError, MailFuture, Mailer, OutgoingMail,
};
use crate::message::{formatted, message_id};

pub struct FileMailer {
    dir: PathBuf,
}

fn io_failed(_error: io::Error) -> MailError {
    MailError::Retryable(IO_FAILED.into())
}

pub fn file_name(mail: &OutgoingMail) -> String {
    format!("{}.eml", mail.id)
}

impl FileMailer {
    pub fn new(dir: PathBuf) -> FileMailer {
        FileMailer { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    async fn present(&self) -> Result<(), MailError> {
        match tokio::fs::metadata(&self.dir).await {
            Ok(metadata) if metadata.is_dir() => Ok(()),
            _ => Err(MailError::Permanent(DIR_MISSING.into())),
        }
    }

    async fn write(&self, mail: &OutgoingMail) -> Result<Delivered, MailError> {
        let bytes = formatted(mail)?;
        let message_id = message_id(mail)?;
        self.present().await?;
        let name = file_name(mail);
        let temporary = self.dir.join(format!(".{name}.tmp"));
        tokio::fs::write(&temporary, &bytes)
            .await
            .map_err(io_failed)?;
        tokio::fs::rename(&temporary, self.dir.join(&name))
            .await
            .map_err(io_failed)?;
        Ok(Delivered { message_id })
    }
}

impl Mailer for FileMailer {
    fn send<'a>(&'a self, mail: &'a OutgoingMail) -> MailFuture<'a> {
        Box::pin(self.write(mail))
    }
}
