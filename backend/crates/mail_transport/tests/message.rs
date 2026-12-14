#![cfg(test)]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use config::{SmtpCredentials, SmtpSettings, SmtpTls};
use lettre::transport::smtp::response::{Category, Code, Detail, Severity};
use mail_transport::mailer::{HEADER_INVALID, SMTP_DEFERRED, SMTP_REJECTED, SMTP_UNAVAILABLE};
use mail_transport::message::{build, clean, domain, formatted, message_id};
use mail_transport::smtp_mailer::{TIMEOUT, classify};
use mail_transport::{
    Attachment, Delivered, MailError, Mailbox, Mailer, MemoryMailer, OutgoingMail, SmtpMailer,
};
use uuid::Uuid;

const ID: &str = "00000000-0000-0000-0000-00000000002a";

fn pdf_bytes() -> Vec<u8> {
    (0..=255u8).cycle().take(1000).collect()
}

fn mail() -> OutgoingMail {
    OutgoingMail {
        id: Uuid::from_u128(42),
        from: Mailbox::named("Fictional Seller BV", "billing@example.com"),
        reply_to: Some(Mailbox::address("office@example.com")),
        to: vec!["buyer@example.com".into(), "second@example.com".into()],
        cc: vec!["copy@example.com".into()],
        subject: "Factuur F-2026-0001 – €".into(),
        text_body: "Beste klant,\n\nZie de bijlagen. Groet ✓".into(),
        attachments: vec![
            Attachment {
                file_name: "F-2026-0001.pdf".into(),
                content_type: "application/pdf".into(),
                bytes: pdf_bytes(),
            },
            Attachment {
                file_name: "F-2026-0001.xml".into(),
                content_type: "application/xml".into(),
                bytes: b"<Invoice>plain ascii</Invoice>".to_vec(),
            },
        ],
    }
}

fn text(mail: &OutgoingMail) -> String {
    String::from_utf8(formatted(mail).unwrap()).unwrap()
}

fn unfold(headers: &str) -> String {
    headers.replace("\r\n ", " ").replace("\r\n\t", " ")
}

fn split(part: &str) -> (String, String) {
    let (headers, body) = part.split_once("\r\n\r\n").unwrap();
    (unfold(headers), body.to_string())
}

fn header(headers: &str, name: &str) -> Option<String> {
    let prefix = format!("{name}: ");
    headers
        .split("\r\n")
        .find_map(|line| line.strip_prefix(&prefix).map(String::from))
}

fn parts(message: &str) -> (String, Vec<(String, String)>) {
    let (headers, body) = split(message);
    let kind = header(&headers, "Content-Type").unwrap();
    let boundary = kind
        .split("boundary=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let delimiter = format!("--{boundary}");
    let mut sections: Vec<&str> = body.split(&delimiter).collect();
    assert!(sections.pop().unwrap().starts_with("--"));
    let found = sections[1..]
        .iter()
        .map(|section| split(section.trim_start_matches("\r\n")))
        .collect();
    (headers, found)
}

fn decoded(body: &str) -> Vec<u8> {
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    STANDARD.decode(compact).unwrap()
}

fn words(value: &str) -> String {
    let mut out = Vec::new();
    for (index, word) in value.split(' ').enumerate() {
        if index > 0 {
            out.push(b' ');
        }
        match word.strip_prefix("=?utf-8?b?") {
            Some(encoded) => {
                let inner = encoded.strip_suffix("?=").unwrap();
                out.extend(STANDARD.decode(inner).unwrap());
            }
            None => out.extend(word.as_bytes()),
        }
    }
    String::from_utf8(out).unwrap()
}

fn invalid() -> MailError {
    MailError::Permanent(HEADER_INVALID)
}

#[test]
fn r2_headers_name_sender_recipients_reply_to_and_message_id() {
    let message = text(&mail());
    let (headers, _) = parts(&message);
    let from = header(&headers, "From").unwrap();
    assert!(from.contains("Fictional Seller BV"), "{from}");
    assert!(from.ends_with("<billing@example.com>"), "{from}");
    let to = header(&headers, "To").unwrap();
    assert_eq!(to, "buyer@example.com, second@example.com");
    assert_eq!(header(&headers, "Cc").unwrap(), "copy@example.com");
    assert_eq!(header(&headers, "Reply-To").unwrap(), "office@example.com");
    assert_eq!(
        header(&headers, "Message-ID").unwrap(),
        format!("<{ID}@example.com>")
    );
    assert_eq!(header(&headers, "MIME-Version").unwrap(), "1.0");
    assert!(header(&headers, "Date").is_some());
    assert_eq!(message_id(&mail()).unwrap(), format!("{ID}@example.com"));
    let mut bare = mail();
    bare.reply_to = None;
    bare.cc = Vec::new();
    let (headers, _) = parts(&text(&bare));
    assert_eq!(header(&headers, "Reply-To"), None);
    assert_eq!(header(&headers, "Cc"), None);
    let built = build(&mail()).unwrap();
    assert_eq!(built.envelope().to().len(), 3);
    assert_eq!(
        built.envelope().from().unwrap().to_string(),
        "billing@example.com"
    );
}

#[test]
fn r2_a_utf8_subject_is_an_encoded_word() {
    let (headers, _) = parts(&text(&mail()));
    let subject = header(&headers, "Subject").unwrap();
    assert!(subject.contains("=?utf-8?b?"), "{subject}");
    assert!(!subject.contains('€'), "{subject}");
    assert_eq!(words(&subject), "Factuur F-2026-0001 – €");
    let mut ascii = mail();
    ascii.subject = "Invoice F-2026-0001".into();
    let (headers, _) = parts(&text(&ascii));
    assert_eq!(header(&headers, "Subject").unwrap(), "Invoice F-2026-0001");
}

#[test]
fn r2_the_message_is_multipart_mixed_with_a_utf8_text_part_and_base64_attachments() {
    let (headers, found) = parts(&text(&mail()));
    let kind = header(&headers, "Content-Type").unwrap();
    assert!(kind.starts_with("multipart/mixed;"), "{kind}");
    assert_eq!(found.len(), 3);
    let (text_headers, _) = &found[0];
    let kind = header(text_headers, "Content-Type").unwrap();
    assert_eq!(kind.to_lowercase(), "text/plain; charset=utf-8");
    let built = String::from_utf8(build(&mail()).unwrap().formatted()).unwrap();
    assert!(built.contains("multipart/mixed"));
    let expected = [
        ("F-2026-0001.pdf", "application/pdf", pdf_bytes()),
        (
            "F-2026-0001.xml",
            "application/xml",
            b"<Invoice>plain ascii</Invoice>".to_vec(),
        ),
    ];
    for ((headers, body), (name, kind, bytes)) in found[1..].iter().zip(expected) {
        assert_eq!(header(headers, "Content-Type").unwrap(), kind);
        assert_eq!(
            header(headers, "Content-Transfer-Encoding").unwrap(),
            "base64"
        );
        let disposition = header(headers, "Content-Disposition").unwrap();
        assert_eq!(disposition, format!("attachment; filename=\"{name}\""));
        assert_eq!(decoded(body), bytes);
    }
    let mut none = mail();
    none.attachments = Vec::new();
    assert_eq!(parts(&text(&none)).1.len(), 1);
}

#[test]
fn e2_line_breaks_in_any_header_are_refused() {
    assert_eq!(clean("Factuur"), Ok("Factuur"));
    for value in ["a\rb", "a\nb", "a\r\nBcc: spy@example.com"] {
        assert_eq!(clean(value), Err(invalid()));
    }
    let mut subject = mail();
    subject.subject = "Factuur\r\nBcc: spy@example.com".into();
    let mut to = mail();
    to.to = vec!["buyer@example.com\r\nBcc: spy@example.com".into()];
    let mut cc = mail();
    cc.cc = vec!["copy@example.com\nBcc: spy@example.com".into()];
    let mut name = mail();
    name.from = Mailbox::named("Seller\r\nBcc: spy@example.com", "billing@example.com");
    let mut reply = mail();
    reply.reply_to = Some(Mailbox::address("office@example.com\rX: y"));
    let mut file = mail();
    file.attachments[0].file_name = "a.pdf\r\nX-Evil: 1".into();
    let mut kind = mail();
    kind.attachments[1].content_type = "application/xml\r\nX-Evil: 1".into();
    for broken in [subject, to, cc, name, reply, file, kind] {
        assert_eq!(formatted(&broken).unwrap_err(), invalid());
    }
}

#[test]
fn r2_invalid_addresses_and_types_are_refused() {
    let mut to = mail();
    to.to = vec!["not an address".into()];
    let mut from = mail();
    from.from = Mailbox::address("billing");
    let mut kind = mail();
    kind.attachments[0].content_type = "not a type".into();
    let mut empty = mail();
    empty.to = Vec::new();
    empty.cc = Vec::new();
    for broken in [to, from, kind, empty] {
        assert_eq!(build(&broken).unwrap_err(), invalid());
    }
    assert_eq!(domain("billing@example.com"), Ok("example.com"));
    assert_eq!(domain("a@b@example.com"), Ok("example.com"));
    for bad in ["billing", "@example.com", "billing@", ""] {
        assert_eq!(domain(bad), Err(invalid()));
    }
}

#[test]
fn r2_smtp_errors_map_to_retryable_or_permanent_codes() {
    let code = |severity| Code::new(severity, Category::MailSystem, Detail::Zero);
    let rejected = classify(Some(code(Severity::PermanentNegativeCompletion)));
    assert_eq!(rejected, MailError::Permanent(SMTP_REJECTED));
    let deferred = classify(Some(code(Severity::TransientNegativeCompletion)));
    assert_eq!(deferred, MailError::Retryable(SMTP_DEFERRED));
    let unavailable = MailError::Retryable(SMTP_UNAVAILABLE);
    assert_eq!(classify(None), unavailable);
    assert_eq!(
        classify(Some(code(Severity::PositiveCompletion))),
        unavailable
    );
    assert_eq!(
        [SMTP_REJECTED, SMTP_DEFERRED, SMTP_UNAVAILABLE],
        [
            "mail_smtp_rejected",
            "mail_smtp_deferred",
            "mail_smtp_unavailable"
        ]
    );
    assert_eq!(unavailable.code(), "mail_smtp_unavailable");
    assert_eq!(rejected.code(), "mail_smtp_rejected");
    assert_eq!(TIMEOUT.as_secs(), 30);
}

#[test]
fn r2_the_smtp_mailer_is_built_without_connecting() {
    let settings = |tls, credentials| SmtpSettings {
        from: "billing@example.com".into(),
        host: "smtp.example.com".into(),
        port: 2525,
        tls,
        credentials,
    };
    let login = SmtpCredentials::new("login-name".into(), "s3cret-value".into());
    let starttls = SmtpMailer::new(&settings(SmtpTls::StartTls, Some(login))).unwrap();
    let shown = format!("{starttls:?}");
    for part in [
        "server: \"smtp.example.com\"",
        "port: 2525",
        "tls: Required,",
        "credentials: Some(Credentials)",
        "timeout: Some(30s)",
    ] {
        assert!(shown.contains(part), "{part} {shown}");
    }
    assert!(!shown.contains("s3cret-value"), "{shown}");
    assert!(!shown.contains("login-name"), "{shown}");
    let implicit = SmtpMailer::new(&settings(SmtpTls::Tls, None)).unwrap();
    let shown = format!("{implicit:?}");
    for part in ["tls: Wrapper,", "credentials: None", "port: 2525"] {
        assert!(shown.contains(part), "{part} {shown}");
    }
}

#[tokio::test]
async fn r2_the_memory_mailer_records_only_what_it_delivered() {
    let memory = MemoryMailer::new();
    let mut nameless = mail();
    nameless.from = Mailbox::address("billing");
    let wait = std::time::Duration::from_secs(30);
    let refused = tokio::time::timeout(wait, memory.send(&nameless)).await;
    assert_eq!(refused.unwrap(), Err(invalid()));
    assert!(memory.sent().is_empty());
    memory.fail(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
    let deferred = tokio::time::timeout(wait, memory.send(&mail())).await;
    let expected = MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED);
    assert_eq!(deferred.unwrap(), Err(expected));
    assert!(memory.sent().is_empty());
    let delivered = tokio::time::timeout(wait, memory.send(&mail())).await;
    let message_id = format!("{ID}@example.com");
    assert_eq!(delivered.unwrap(), Ok(Delivered { message_id }));
    assert_eq!(memory.sent(), [mail()]);
}
