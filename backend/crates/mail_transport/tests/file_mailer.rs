#![cfg(test)]

use std::path::PathBuf;
use std::time::Duration;

use config::MailSettings;
use mail_transport::file_mailer::file_name;
use mail_transport::mailer::{DIR_MISSING, HEADER_INVALID, IO_FAILED};
use mail_transport::{
    Attachment, Delivered, FileMailer, MailError, Mailbox, Mailer, OutgoingMail, mailer,
};
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mail-file-{name}-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn mail(id: u128) -> OutgoingMail {
    OutgoingMail {
        id: Uuid::from_u128(id),
        from: Mailbox::named("Fictional Seller BV", "billing@example.com"),
        reply_to: Some(Mailbox::address("office@example.com")),
        to: vec!["buyer@example.com".into()],
        cc: Vec::new(),
        subject: "Factuur F-2026-0001".into(),
        text_body: "Beste klant,\n\nZie de bijlage.".into(),
        attachments: vec![Attachment {
            file_name: "F-2026-0001.pdf".into(),
            content_type: "application/pdf".into(),
            bytes: (0..=255).collect(),
        }],
    }
}

async fn send(mailer: &FileMailer, mail: &OutgoingMail) -> Result<Delivered, MailError> {
    timeout(WAIT, mailer.send(mail)).await.unwrap()
}

fn names(dir: &PathBuf) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn r2_the_message_is_written_atomically_as_eml() {
    let dir = scratch("atomic");
    let mailer = FileMailer::new(dir.clone());
    assert_eq!(mailer.dir(), dir.as_path());
    let first = mail(7);
    let delivered = send(&mailer, &first).await.unwrap();
    let id = "00000000-0000-0000-0000-000000000007";
    assert_eq!(delivered.message_id, format!("{id}@example.com"));
    assert_eq!(file_name(&first), format!("{id}.eml"));
    assert_eq!(names(&dir), [format!("{id}.eml")]);
    let text = std::fs::read_to_string(dir.join(format!("{id}.eml"))).unwrap();
    assert!(
        text.contains(&format!("\r\nMessage-ID: <{id}@example.com>\r\n")),
        "{text}"
    );
    assert!(text.contains("\r\nTo: buyer@example.com\r\n"), "{text}");
    assert!(
        text.contains("\r\nReply-To: office@example.com\r\n"),
        "{text}"
    );
    assert!(text.contains("multipart/mixed"), "{text}");
    assert!(text.contains("Content-Transfer-Encoding: base64"), "{text}");
    let mut second = mail(7);
    second.subject = "Factuur F-2026-0002".into();
    send(&mailer, &second).await.unwrap();
    assert_eq!(names(&dir), [format!("{id}.eml")]);
    let text = std::fs::read_to_string(dir.join(format!("{id}.eml"))).unwrap();
    assert!(text.contains("Subject: Factuur F-2026-0002\r\n"), "{text}");
    send(&mailer, &mail(8)).await.unwrap();
    assert_eq!(names(&dir).len(), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn r2_a_missing_directory_is_permanent() {
    let dir = scratch("missing");
    let gone = FileMailer::new(dir.join("nowhere"));
    let missing = MailError::Permanent(DIR_MISSING);
    assert_eq!(send(&gone, &mail(1)).await, Err(missing.clone()));
    let plain = dir.join("plain.txt");
    std::fs::write(&plain, "x").unwrap();
    assert_eq!(send(&FileMailer::new(plain), &mail(1)).await, Err(missing));
    assert_eq!(DIR_MISSING, "mail_dir_missing");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn r2_other_io_failures_are_retryable() {
    let dir = scratch("blocked");
    let blocked = mail(9);
    std::fs::create_dir(dir.join(file_name(&blocked))).unwrap();
    let mailer = FileMailer::new(dir.clone());
    let failed = send(&mailer, &blocked).await;
    assert_eq!(failed, Err(MailError::Retryable(IO_FAILED)));
    assert_eq!(IO_FAILED, "mail_io_failed");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn e2_a_header_with_a_line_break_writes_nothing() {
    let dir = scratch("header");
    let mailer = FileMailer::new(dir.clone());
    let mut broken = mail(3);
    broken.subject = "Factuur\r\nBcc: spy@example.com".into();
    let refused = send(&mailer, &broken).await;
    assert_eq!(refused, Err(MailError::Permanent(HEADER_INVALID)));
    assert!(names(&dir).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn r2_the_factory_builds_the_configured_mailer() {
    let dir = scratch("factory");
    let settings = MailSettings::File {
        dir: dir.clone(),
        from: "billing@example.com".into(),
    };
    let file = mailer(&settings).unwrap();
    let delivered = timeout(WAIT, file.send(&mail(5))).await.unwrap().unwrap();
    assert_eq!(
        delivered.message_id,
        format!("{}@example.com", Uuid::from_u128(5))
    );
    assert_eq!(names(&dir).len(), 1);
    let disabled = mailer(&MailSettings::Disabled).unwrap();
    let refused = timeout(WAIT, disabled.send(&mail(5))).await.unwrap();
    assert_eq!(
        refused,
        Err(MailError::Permanent(mail_transport::mailer::DISABLED))
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
