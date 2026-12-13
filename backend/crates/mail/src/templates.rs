use documents::extras::QUOTE;
use documents::{CREDIT_NOTE, INVOICE};
use kernel::format::{date, inconsistent, money};
use kernel::{AppResult, Locale};

pub const DISCLOSURE_NL: &str =
    "Deze tekst is opgesteld met hulp van AI en gecontroleerd voordat hij werd verstuurd.";
pub const DISCLOSURE_EN: &str =
    "This text was drafted with the help of AI and reviewed before it was sent.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill<'a> {
    pub kind: &'a str,
    pub number: &'a str,
    pub organization: &'a str,
    pub client: &'a str,
    pub total: &'a str,
    pub due_date: Option<&'a str>,
    pub valid_until: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub subject: String,
    pub body: String,
}

pub fn disclosure(locale: Locale) -> &'static str {
    match locale {
        Locale::Nl => DISCLOSURE_NL,
        Locale::En => DISCLOSURE_EN,
    }
}

pub fn with_disclosure(body: &str, locale: Locale, ai_drafted: bool) -> String {
    if ai_drafted {
        format!("{body}\n\n{}", disclosure(locale))
    } else {
        body.to_string()
    }
}

fn on(day: Option<&str>, locale: Locale) -> AppResult<String> {
    date(day.ok_or_else(|| inconsistent("date"))?, locale)
}

fn subject(fill: &Fill<'_>, locale: Locale) -> AppResult<String> {
    let Fill {
        number,
        organization,
        ..
    } = *fill;
    Ok(match (fill.kind, locale) {
        (INVOICE, Locale::Nl) => format!("Factuur {number} van {organization}"),
        (INVOICE, Locale::En) => format!("Invoice {number} from {organization}"),
        (CREDIT_NOTE, Locale::Nl) => format!("Creditnota {number} van {organization}"),
        (CREDIT_NOTE, Locale::En) => format!("Credit note {number} from {organization}"),
        (QUOTE, Locale::Nl) => format!("Offerte {number} van {organization}"),
        (QUOTE, Locale::En) => format!("Quote {number} from {organization}"),
        _ => return Err(inconsistent("kind")),
    })
}

fn message(fill: &Fill<'_>, locale: Locale) -> AppResult<String> {
    let number = fill.number;
    let total = money(fill.total, locale)?;
    Ok(match (fill.kind, locale) {
        (INVOICE, Locale::Nl) => format!(
            "Hierbij ontvang je factuur {number} van {total}. \
             Graag ontvangen we je betaling uiterlijk {}.",
            on(fill.due_date, locale)?
        ),
        (INVOICE, Locale::En) => format!(
            "Please find attached invoice {number} for {total}. \
             We kindly ask you to pay it by {}.",
            on(fill.due_date, locale)?
        ),
        (CREDIT_NOTE, Locale::Nl) => {
            format!("Hierbij ontvang je creditnota {number} van {total}.")
        }
        (CREDIT_NOTE, Locale::En) => {
            format!("Please find attached credit note {number} for {total}.")
        }
        (QUOTE, Locale::Nl) => format!(
            "Hierbij ontvang je offerte {number} van {total}. \
             Deze offerte is geldig tot en met {}.",
            on(fill.valid_until, locale)?
        ),
        (QUOTE, Locale::En) => format!(
            "Please find attached quote {number} for {total}. \
             This quote is valid until {}.",
            on(fill.valid_until, locale)?
        ),
        _ => return Err(inconsistent("kind")),
    })
}

pub fn draft(fill: &Fill<'_>, locale: Locale) -> AppResult<Draft> {
    let line = message(fill, locale)?;
    let (client, organization) = (fill.client, fill.organization);
    let body = match locale {
        Locale::Nl => {
            format!("Beste {client},\n\n{line}\n\nMet vriendelijke groet,\n{organization}")
        }
        Locale::En => format!("Dear {client},\n\n{line}\n\nKind regards,\n{organization}"),
    };
    Ok(Draft {
        subject: subject(fill, locale)?,
        body,
    })
}
