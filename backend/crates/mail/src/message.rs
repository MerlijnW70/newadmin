use lettre::Message;
use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::{Body, MultiPart, SinglePart};

use crate::mailer::{Attachment, HEADER_INVALID, MailError, Mailbox, OutgoingMail};

fn invalid() -> MailError {
    MailError::Permanent(HEADER_INVALID.into())
}

pub fn clean(text: &str) -> Result<&str, MailError> {
    if text.contains(['\r', '\n']) {
        Err(invalid())
    } else {
        Ok(text)
    }
}

pub fn domain(address: &str) -> Result<&str, MailError> {
    match address.rsplit_once('@') {
        Some((local, domain)) if !local.is_empty() && !domain.is_empty() => Ok(domain),
        _ => Err(invalid()),
    }
}

pub fn message_id(mail: &OutgoingMail) -> Result<String, MailError> {
    Ok(format!("{}@{}", mail.id, domain(&mail.from.address)?))
}

fn mailbox(mailbox: &Mailbox) -> Result<lettre::message::Mailbox, MailError> {
    let address = clean(&mailbox.address)?.parse().map_err(|_| invalid())?;
    let name = mailbox.name.as_deref().map(clean).transpose()?;
    Ok(lettre::message::Mailbox::new(
        name.map(String::from),
        address,
    ))
}

fn attachment(file: &Attachment) -> Result<SinglePart, MailError> {
    let content_type = ContentType::parse(clean(&file.content_type)?).map_err(|_| invalid())?;
    let encoding = ContentTransferEncoding::Base64;
    let body = Body::new_with_encoding(file.bytes.clone(), encoding).map_err(|_| invalid())?;
    let name = clean(&file.file_name)?.to_string();
    Ok(lettre::message::Attachment::new(name).body(body, content_type))
}

pub fn build(mail: &OutgoingMail) -> Result<Message, MailError> {
    let mut builder = Message::builder()
        .from(mailbox(&mail.from)?)
        .subject(clean(&mail.subject)?)
        .message_id(Some(format!("<{}>", message_id(mail)?)));
    if let Some(reply_to) = &mail.reply_to {
        builder = builder.reply_to(mailbox(reply_to)?);
    }
    for address in &mail.to {
        builder = builder.to(mailbox(&Mailbox::address(address))?);
    }
    for address in &mail.cc {
        builder = builder.cc(mailbox(&Mailbox::address(address))?);
    }
    let mut parts = MultiPart::mixed().singlepart(SinglePart::plain(mail.text_body.clone()));
    for file in &mail.attachments {
        parts = parts.singlepart(attachment(file)?);
    }
    builder.multipart(parts).map_err(|_| invalid())
}

pub fn formatted(mail: &OutgoingMail) -> Result<Vec<u8>, MailError> {
    Ok(build(mail)?.formatted())
}
