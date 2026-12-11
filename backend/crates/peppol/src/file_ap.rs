use std::io;
use std::path::{Path, PathBuf};

use crate::access_point::{
    AccessPoint, ApError, ApFuture, Envelope, Reachability, Receipt, both_document_types,
};
use crate::participant::ParticipantId;

pub const DIR_MISSING: &str = "peppol_file_dir_missing";
pub const FILE_IO_FAILED: &str = "peppol_file_io_failed";
pub const PARTICIPANTS_FILE: &str = "participants.txt";
pub const SENT_DIR: &str = "sent";

pub struct FileAccessPoint {
    dir: PathBuf,
}

fn io_failed(_error: io::Error) -> ApError {
    ApError::Retryable(FILE_IO_FAILED.into())
}

pub fn listed(text: &str, participant: &ParticipantId) -> bool {
    text.lines()
        .filter_map(|line| ParticipantId::parse(line.trim()).ok())
        .any(|found| &found == participant)
}

impl FileAccessPoint {
    pub fn new(dir: PathBuf) -> FileAccessPoint {
        FileAccessPoint { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    async fn present(&self) -> Result<(), ApError> {
        match tokio::fs::metadata(&self.dir).await {
            Ok(metadata) if metadata.is_dir() => Ok(()),
            _ => Err(ApError::Permanent(DIR_MISSING.into())),
        }
    }

    async fn reachability(&self, participant: &ParticipantId) -> Result<Reachability, ApError> {
        self.present().await?;
        let text = match tokio::fs::read_to_string(self.dir.join(PARTICIPANTS_FILE)).await {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(io_failed(error)),
        };
        Ok(if listed(&text, participant) {
            Reachability::Reachable {
                document_types: both_document_types(),
            }
        } else {
            Reachability::NotRegistered
        })
    }

    async fn write(&self, envelope: &Envelope) -> Result<Receipt, ApError> {
        self.present().await?;
        let sent = self.dir.join(SENT_DIR);
        tokio::fs::create_dir_all(&sent).await.map_err(io_failed)?;
        let name = format!("{}.xml", envelope.transmission_id);
        let temporary = sent.join(format!(".{name}.tmp"));
        tokio::fs::write(&temporary, &envelope.ubl)
            .await
            .map_err(io_failed)?;
        tokio::fs::rename(&temporary, sent.join(&name))
            .await
            .map_err(io_failed)?;
        let message_id = format!("file-{}", envelope.transmission_id);
        Ok(Receipt { message_id })
    }
}

impl AccessPoint for FileAccessPoint {
    fn lookup<'a>(&'a self, participant: &'a ParticipantId) -> ApFuture<'a, Reachability> {
        Box::pin(self.reachability(participant))
    }

    fn send<'a>(&'a self, envelope: &'a Envelope) -> ApFuture<'a, Receipt> {
        Box::pin(self.write(envelope))
    }
}
