#![cfg(test)]

use std::path::PathBuf;
use std::sync::Arc;

use config::PeppolSettings;
use peppol::access_point::{DISABLED, both_document_types, document_type};
use peppol::file_ap::{DIR_MISSING, FILE_IO_FAILED, PARTICIPANTS_FILE, SENT_DIR, listed};
use peppol::{
    AccessPoint, ApError, BILLING_PROCESS, CREDIT_NOTE_DOCUMENT_TYPE, DisabledAccessPoint,
    Envelope, FileAccessPoint, INVOICE_DOCUMENT_TYPE, ParticipantId, Reachability, Receipt,
    access_point,
};
use uuid::Uuid;

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("peppol-file-ap-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(text: &str) -> ParticipantId {
    ParticipantId::parse(text).unwrap()
}

fn envelope(ubl: &str) -> Envelope {
    Envelope {
        transmission_id: Uuid::new_v4(),
        sender: id("0106:12345678"),
        receiver: id("0106:87654321"),
        document_type: INVOICE_DOCUMENT_TYPE.into(),
        process: BILLING_PROCESS.into(),
        ubl: ubl.into(),
    }
}

fn permanent(code: &str) -> ApError {
    ApError::Permanent(code.into())
}

#[test]
fn r2_identifiers_and_codes_are_fixed() {
    assert_eq!(
        INVOICE_DOCUMENT_TYPE,
        "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2::Invoice##urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0::2.1"
    );
    assert_eq!(
        CREDIT_NOTE_DOCUMENT_TYPE,
        "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2::CreditNote##urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0::2.1"
    );
    assert_eq!(
        BILLING_PROCESS,
        "urn:fdc:peppol.eu:2017:poacc:billing:01:1.0"
    );
    assert_eq!(document_type(false), INVOICE_DOCUMENT_TYPE);
    assert_eq!(document_type(true), CREDIT_NOTE_DOCUMENT_TYPE);
    assert_eq!(
        both_document_types(),
        [INVOICE_DOCUMENT_TYPE, CREDIT_NOTE_DOCUMENT_TYPE]
    );
    assert_eq!(
        [
            DISABLED,
            DIR_MISSING,
            FILE_IO_FAILED,
            PARTICIPANTS_FILE,
            SENT_DIR
        ],
        [
            "peppol_disabled",
            "peppol_file_dir_missing",
            "peppol_file_io_failed",
            "participants.txt",
            "sent"
        ]
    );
}

#[tokio::test]
async fn r2_the_disabled_access_point_refuses_everything() {
    let disabled = DisabledAccessPoint;
    let participant = id("0106:12345678");
    assert_eq!(
        disabled.lookup(&participant).await,
        Err(permanent(DISABLED))
    );
    let sent = disabled.send(&envelope("<x/>")).await;
    assert_eq!(sent, Err(permanent(DISABLED)));
    let built = access_point(&PeppolSettings::Disabled);
    assert_eq!(built.lookup(&participant).await, Err(permanent(DISABLED)));
}

#[test]
fn r2_only_valid_listed_lines_count() {
    let text = "# 0106:12345678\n\n  0106:87654321  \r\n9944:nl123456789b01\n0106:1234\nnonsense\n";
    assert!(listed(text, &id("0106:87654321")));
    assert!(listed(text, &id("9944:NL123456789B01")));
    assert!(!listed(text, &id("0106:12345678")));
    assert!(!listed("", &id("0106:87654321")));
}

#[tokio::test]
async fn r2_lookup_reads_participants_txt() {
    let dir = scratch();
    let file = FileAccessPoint::new(dir.clone());
    assert_eq!(file.dir(), dir.as_path());
    let listed_id = id("0106:87654321");
    let none = file.lookup(&listed_id).await;
    assert_eq!(none, Ok(Reachability::NotRegistered));
    let text = "# fictional participants\n\niso6523-actorid-upis::0106:87654321\n";
    std::fs::write(dir.join(PARTICIPANTS_FILE), text).unwrap();
    let both = Reachability::Reachable {
        document_types: both_document_types(),
    };
    assert_eq!(file.lookup(&listed_id).await, Ok(both.clone()));
    let other = id("0106:12345678");
    assert_eq!(file.lookup(&other).await, Ok(Reachability::NotRegistered));
    let built = access_point(&PeppolSettings::File(dir.clone()));
    assert_eq!(built.lookup(&listed_id).await, Ok(both));
    std::fs::remove_file(dir.join(PARTICIPANTS_FILE)).unwrap();
    std::fs::create_dir(dir.join(PARTICIPANTS_FILE)).unwrap();
    let unreadable = file.lookup(&listed_id).await;
    assert_eq!(unreadable, Err(ApError::Retryable(FILE_IO_FAILED.into())));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn r2_send_writes_sent_atomically() {
    let dir = scratch();
    let file = FileAccessPoint::new(dir.clone());
    let first = envelope("<Invoice>fictional</Invoice>");
    let receipt = file.send(&first).await.unwrap();
    let message_id = format!("file-{}", first.transmission_id);
    assert_eq!(receipt, Receipt { message_id });
    let sent = dir.join(SENT_DIR);
    let path = sent.join(format!("{}.xml", first.transmission_id));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), first.ubl);
    let second = envelope("<CreditNote/>");
    file.send(&second).await.unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&sent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let mut expected = vec![
        format!("{}.xml", first.transmission_id),
        format!("{}.xml", second.transmission_id),
    ];
    expected.sort();
    assert_eq!(names, expected);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn r2_write_failures_are_retryable() {
    let io = Err(ApError::Retryable(FILE_IO_FAILED.into()));
    let dir = scratch();
    let file = FileAccessPoint::new(dir.clone());
    std::fs::write(dir.join(SENT_DIR), "not a directory").unwrap();
    assert_eq!(file.send(&envelope("<x/>")).await, io);
    std::fs::remove_file(dir.join(SENT_DIR)).unwrap();
    let blocked = envelope("<x/>");
    let name = format!("{}.xml", blocked.transmission_id);
    std::fs::create_dir_all(dir.join(SENT_DIR).join(format!(".{name}.tmp"))).unwrap();
    assert_eq!(file.send(&blocked).await, io);
    let taken = envelope("<x/>");
    let target = dir
        .join(SENT_DIR)
        .join(format!("{}.xml", taken.transmission_id));
    std::fs::create_dir_all(target.join("inside")).unwrap();
    assert_eq!(file.send(&taken).await, io);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn r2_a_missing_directory_is_permanent() {
    let dir = scratch();
    let missing = dir.join("absent");
    let file: Arc<dyn AccessPoint> = Arc::new(FileAccessPoint::new(missing));
    let gone = permanent(DIR_MISSING);
    assert_eq!(file.lookup(&id("0106:87654321")).await, Err(gone.clone()));
    assert_eq!(file.send(&envelope("<x/>")).await, Err(gone.clone()));
    let plain = dir.join("plain.txt");
    std::fs::write(&plain, "x").unwrap();
    let not_dir = FileAccessPoint::new(plain);
    assert_eq!(not_dir.send(&envelope("<x/>")).await, Err(gone));
    assert!(!dir.join("absent").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
