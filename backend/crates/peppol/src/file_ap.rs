use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use kernel::Code;

use crate::access_point::{
    AccessPoint, ApError, ApFuture, Envelope, InboundMessage, Reachability, Receipt,
    both_document_types,
};
use crate::participant::ParticipantId;

pub const DIR_MISSING: Code = Code::new("peppol_file_dir_missing");
pub const FILE_IO_FAILED: Code = Code::new("peppol_file_io_failed");
pub const PARTICIPANTS_FILE: &str = "participants.txt";
pub const SENT_DIR: &str = "sent";
pub const INBOX_DIR: &str = "inbox";
pub const PROCESSED_DIR: &str = "processed";

pub struct FileAccessPoint {
    dir: PathBuf,
}

fn io_failed(_error: io::Error) -> ApError {
    ApError::Retryable(FILE_IO_FAILED)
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
            _ => Err(ApError::Permanent(DIR_MISSING)),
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

    async fn names(&self, inbox: &Path) -> Result<Vec<String>, ApError> {
        let mut entries = match tokio::fs::read_dir(inbox).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_failed(error)),
        };
        let mut names = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(io_failed)? {
            let is_file = entry.file_type().await.map_err(io_failed)?.is_file();
            if let Ok(name) = entry.file_name().into_string()
                && is_file
                && name.ends_with(".xml")
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    async fn inbound(&self, limit: usize) -> Result<Vec<InboundMessage>, ApError> {
        self.present().await?;
        let inbox = self.dir.join(INBOX_DIR);
        let mut messages = Vec::new();
        for name in self.names(&inbox).await?.into_iter().take(limit) {
            let bytes = tokio::fs::read(inbox.join(&name))
                .await
                .map_err(io_failed)?;
            messages.push(InboundMessage {
                ubl: String::from_utf8_lossy(&bytes).into_owned(),
                message_id: name,
            });
        }
        Ok(messages)
    }

    async fn processed(&self, message_id: &str) -> Result<(), ApError> {
        if Path::new(message_id).file_name() != Some(OsStr::new(message_id)) {
            return Err(ApError::Permanent(FILE_IO_FAILED));
        }
        self.present().await?;
        let inbox = self.dir.join(INBOX_DIR);
        let processed = inbox.join(PROCESSED_DIR);
        tokio::fs::create_dir_all(&processed)
            .await
            .map_err(io_failed)?;
        tokio::fs::rename(inbox.join(message_id), processed.join(message_id))
            .await
            .map_err(io_failed)
    }
}

impl AccessPoint for FileAccessPoint {
    fn lookup<'a>(&'a self, participant: &'a ParticipantId) -> ApFuture<'a, Reachability> {
        Box::pin(self.reachability(participant))
    }

    fn send<'a>(&'a self, envelope: &'a Envelope) -> ApFuture<'a, Receipt> {
        Box::pin(self.write(envelope))
    }

    fn fetch_inbound(&self, limit: usize) -> ApFuture<'_, Vec<InboundMessage>> {
        Box::pin(self.inbound(limit))
    }

    fn ack<'a>(&'a self, message_id: &'a str) -> ApFuture<'a, ()> {
        Box::pin(self.processed(message_id))
    }
}
