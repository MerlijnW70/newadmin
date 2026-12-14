use commands::topics::INBOX_DOCUMENT_RECEIVED;
use commands::{Command, CommandCtx, DomainEvent};
use db::DbError;
use einvoice::parties::participant_for;
use kernel::Code;
use kernel::{AppError, AppResult, Permission, TenantId};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::checks::check;
use crate::query::{InboxDocument, fetch_document};
use crate::sniff::{Kind, sniff};
use crate::store::{Arrival, Body, InboxRow, UPLOAD, Uploaded, insert, sha256_bytes};
use crate::ubl_read::{Endpoint, ReadDocument, ReadFailure, XML_INVALID, read_document};

pub const UPLOAD_COMMAND: &str = "inbox.upload";
pub const FILE_EMPTY: Code = Code::new("inbox_file_empty");
pub const FILE_NAME_MISSING: Code = Code::new("inbox_file_name_missing");
pub const FILE_TYPE_UNSUPPORTED: Code = Code::new("inbox_file_type_unsupported");
pub const DUPLICATE: Code = Code::new("inbox_duplicate");
pub const CUSTOMER_MISMATCH: Code = Code::new("inbox_check_customer_mismatch");
pub const MAX_FILE_NAME: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UploadInboxDocument {
    #[serde(skip)]
    file_name: Option<String>,
    #[serde(skip)]
    bytes: Vec<u8>,
    #[serde(skip)]
    read: Parsed,
}

type Parsed = Option<Result<ReadDocument, ReadFailure>>;

fn parse(bytes: &[u8]) -> Parsed {
    let text = (sniff(bytes) == Some(Kind::Xml)).then(|| std::str::from_utf8(bytes).ok());
    text.flatten().map(read_document)
}

pub async fn off_runtime<T, F>(work: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::Internal(format!("blocking task: {error}")))
}

pub async fn read_blocking(xml: String) -> AppResult<Result<ReadDocument, ReadFailure>> {
    off_runtime(move || read_document(&xml)).await
}

impl UploadInboxDocument {
    pub fn new(file_name: Option<String>, bytes: Vec<u8>) -> UploadInboxDocument {
        let read = parse(&bytes);
        UploadInboxDocument {
            file_name,
            bytes,
            read,
        }
    }

    pub async fn read(file_name: Option<String>, bytes: Vec<u8>) -> AppResult<UploadInboxDocument> {
        let (bytes, read) = off_runtime(move || {
            let read = parse(&bytes);
            (bytes, read)
        })
        .await?;
        Ok(UploadInboxDocument {
            file_name,
            bytes,
            read,
        })
    }

    fn name(&self) -> Option<String> {
        self.file_name.as_deref().and_then(file_name)
    }
}

fn hex_pair(pair: &[u8]) -> Option<u8> {
    let [high, low] = pair else {
        return None;
    };
    let digit = |byte: u8| char::from(byte).to_digit(16);
    u8::try_from(digit(*high)? * 16 + digit(*low)?).ok()
}

pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&current) = bytes.get(at) {
        let escaped = bytes.get(at + 1..at + 3).and_then(hex_pair);
        match escaped.filter(|_| current == b'%') {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(current);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

pub fn file_name(header: &str) -> Option<String> {
    let decoded = percent_decode(header);
    let last = decoded.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = last.trim().chars().take(MAX_FILE_NAME).collect();
    (!name.is_empty()).then_some(name)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn is_customer(endpoint: &Endpoint, coc: Option<&str>, vat: Option<&str>) -> bool {
    let (scheme, value) = endpoint;
    [participant_for(coc, None), participant_for(None, vat)]
        .into_iter()
        .flatten()
        .any(|(own_scheme, own)| scheme == own_scheme && value.eq_ignore_ascii_case(own))
}

fn bad(code: Code, message: &str) -> AppError {
    AppError::BadRequest {
        code,
        message: message.into(),
    }
}

async fn failures(
    conn: &mut PgConnection,
    tenant: TenantId,
    document: &ReadDocument,
) -> AppResult<Vec<Code>> {
    let sql = "SELECT coc_number, vat_number FROM organizations WHERE id = $1";
    let (coc, vat): (Option<String>, Option<String>) = sqlx::query_as(sql)
        .bind(tenant.as_uuid())
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    let mut failures = check(document);
    if !is_customer(&document.customer_endpoint, coc.as_deref(), vat.as_deref()) {
        failures.push(CUSTOMER_MISMATCH);
    }
    Ok(failures)
}

async fn duplicate(conn: &mut PgConnection, external_id: &str) -> AppResult<AppError> {
    let sql = "SELECT id FROM inbox_documents WHERE source = $1 AND external_id = $2";
    let existing: Uuid = sqlx::query_scalar(sql)
        .bind(UPLOAD)
        .bind(external_id)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(AppError::Conflict {
        code: DUPLICATE,
        message: format!("This file is already in the inbox as {existing}"),
    })
}

impl Command for UploadInboxDocument {
    const NAME: &'static str = UPLOAD_COMMAND;
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = InboxDocument;

    fn audit_input(&self) -> Value {
        json!({
            "file_name": self.name(),
            "content_type": sniff(&self.bytes).map(Kind::content_type),
            "size": self.bytes.len(),
            "sha256": hex(&sha256_bytes(&self.bytes)),
        })
    }

    fn events(output: &InboxDocument) -> Vec<DomainEvent> {
        vec![DomainEvent {
            topic: INBOX_DOCUMENT_RECEIVED,
            subject: None,
            payload: json!({ "inbox_id": output.id }),
        }]
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<InboxDocument> {
        if self.bytes.is_empty() {
            return Err(bad(FILE_EMPTY, "The uploaded file is empty"));
        }
        let name = self.name().ok_or_else(|| {
            bad(
                FILE_NAME_MISSING,
                "The X-File-Name header is missing or empty",
            )
        })?;
        let kind = sniff(&self.bytes).ok_or(AppError::Unsupported {
            code: FILE_TYPE_UNSUPPORTED,
        })?;
        let text = (kind == Kind::Xml)
            .then(|| std::str::from_utf8(&self.bytes).ok())
            .flatten();
        let tenant = ctx.tenant();
        let arrival = match &self.read {
            Some(Ok(document)) => Arrival::Read {
                document,
                failures: failures(ctx.conn(), tenant, document).await?,
            },
            Some(Err(failure)) => Arrival::Invalid {
                code: failure.error.code,
            },
            None if kind == Kind::Xml => Arrival::Invalid { code: XML_INVALID },
            None => Arrival::Pending,
        };
        let external_id = hex(&sha256_bytes(&self.bytes));
        let row = InboxRow {
            source: UPLOAD,
            external_id: &external_id,
            body: text.map_or(Body::Bytes(&self.bytes), Body::Text),
            uploaded: Some(Uploaded {
                content_type: kind.content_type(),
                file_name: &name,
                uploaded_by: ctx.actor().user_id,
            }),
            arrival: &arrival,
        };
        let stored = insert(ctx.conn(), tenant, &row)
            .await
            .map_err(AppError::from)?;
        let Some(id) = stored else {
            return Err(duplicate(ctx.conn(), &external_id).await?);
        };
        fetch_document(ctx.conn(), id).await
    }
}
