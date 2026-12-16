use documents::{
    BuyerSnapshot, Document, DocumentKind, DocumentStatus, SellerSnapshot, SnapshotAddress,
};
use kernel::format::{date, percent};
use kernel::{AppResult, Locale};

use crate::format::iban;
use crate::labels::Text;
use crate::model::{MetaRow, Parties, PdfModel};
use crate::rows::rows;
use crate::sums::{acceptance, terms, totals};

pub use crate::rows::{details, period_text};

pub const HOME_COUNTRY: &str = "NL";
pub const OUTSIDE_SCOPE: &str = "O";

fn title(kind: DocumentKind) -> Text {
    match kind {
        DocumentKind::Invoice => Text::TitleInvoice,
        DocumentKind::CreditNote => Text::TitleCreditNote,
        DocumentKind::Quote => Text::TitleQuote,
    }
}

fn number_label(kind: DocumentKind) -> Text {
    match kind {
        DocumentKind::Invoice => Text::NumberInvoice,
        DocumentKind::CreditNote => Text::NumberCreditNote,
        DocumentKind::Quote => Text::NumberQuote,
    }
}

fn date_label(kind: DocumentKind) -> Text {
    match kind {
        DocumentKind::Invoice => Text::InvoiceDate,
        DocumentKind::CreditNote => Text::CreditNoteDate,
        DocumentKind::Quote => Text::QuoteDate,
    }
}

pub fn row(label: Text, value: String, locale: Locale) -> MetaRow {
    MetaRow {
        label: Some(label.text(locale).to_string()),
        value,
    }
}

fn credit_reference(document: &Document, locale: Locale) -> AppResult<Option<MetaRow>> {
    let related = document.related.as_ref();
    let Some(number) = related.and_then(|related| related.number.as_deref()) else {
        return Ok(None);
    };
    let issued = related.and_then(|related| related.issue_date.as_deref());
    let value = match issued {
        Some(issued) => {
            let shown = date(issued, locale)?;
            let values = [("number", number), ("date", shown.as_str())];
            Text::CreditForDated.fill(locale, &values)
        }
        None => Text::CreditFor.fill(locale, &[("number", number)]),
    };
    Ok(Some(MetaRow { label: None, value }))
}

fn meta(document: &Document, number: Option<&str>, locale: Locale) -> AppResult<Vec<MetaRow>> {
    let kind = document.kind;
    let mut rows = Vec::new();
    if let Some(number) = number {
        rows.push(row(number_label(kind), number.to_string(), locale));
    }
    let dates = [
        (date_label(kind), &document.issue_date),
        (Text::DueDate, &document.due_date),
        (Text::ValidUntil, &document.valid_until),
    ];
    for (label, value) in dates {
        if let Some(value) = value {
            rows.push(row(label, date(value, locale)?, locale));
        }
    }
    if let Some(reference) = filled(document.buyer_reference.as_deref()) {
        rows.push(row(Text::Reference, reference, locale));
    }
    if kind == DocumentKind::CreditNote {
        rows.extend(credit_reference(document, locale)?);
    }
    Ok(rows)
}

fn place(address: &SnapshotAddress) -> Option<String> {
    let parts: Vec<&str> = [&address.postal_code, &address.city]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn address(address: &SnapshotAddress) -> Vec<String> {
    let mut lines: Vec<String> = address.street.iter().cloned().collect();
    lines.extend(place(address));
    if address.country_code != HOME_COUNTRY {
        lines.push(address.country_code.clone());
    }
    lines
}

fn sender(seller: &SellerSnapshot) -> Vec<String> {
    let mut lines = vec![seller.legal_name.clone()];
    lines.extend(seller.address.street.clone());
    lines.extend(place(&seller.address));
    let contact = [&seller.phone, &seller.email, &seller.website];
    lines.extend(contact.into_iter().flatten().cloned());
    lines
}

fn return_line(seller: &SellerSnapshot) -> Vec<String> {
    let mut parts = vec![seller.legal_name.clone()];
    parts.extend(seller.address.street.clone());
    parts.extend(place(&seller.address));
    parts
}

fn buyer_block(buyer: &BuyerSnapshot) -> Vec<String> {
    let mut lines = vec![buyer.name.clone()];
    lines.extend(address(&buyer.address));
    lines
}

pub fn vat_label(category: &str, basis_points: u32, locale: Locale) -> String {
    if category == OUTSIDE_SCOPE {
        Text::NotApplicable.text(locale).to_string()
    } else {
        percent(basis_points, locale)
    }
}

const NOTES: [(&[&str], Text, bool); 4] = [
    (&["AE"], Text::ReverseCharge, true),
    (&["K"], Text::IntraCommunity, true),
    (&["G"], Text::Export, false),
    (&["E", OUTSIDE_SCOPE], Text::Exempt, false),
];

fn vat_notes(document: &Document, buyer: &BuyerSnapshot, locale: Locale) -> Vec<String> {
    let used = |codes: &[&str]| {
        let mut categories = document.lines.iter().map(|line| line.vat.category.as_str());
        categories.any(|category| codes.contains(&category))
    };
    let mut notes = Vec::new();
    for (codes, text, reverse) in NOTES {
        if !used(codes) {
            continue;
        }
        let note = text.text(locale);
        notes.push(match buyer.vat_number.as_deref().filter(|_| reverse) {
            Some(vat) => Text::BuyerVat.fill(locale, &[("note", note), ("vat", vat)]),
            None => note.to_string(),
        });
    }
    notes
}

fn footer(seller: &SellerSnapshot, locale: Locale) -> Vec<String> {
    let grouped = seller.iban.as_deref().map(iban);
    let labelled = [
        (Text::Coc, "coc", seller.coc_number.clone()),
        (Text::FooterVat, "vat", seller.vat_number.clone()),
        (Text::Iban, "iban", grouped),
        (Text::Bic, "bic", seller.bic.clone()),
    ];
    labelled
        .into_iter()
        .filter_map(|(text, name, value)| value.map(|value| text.fill(locale, &[(name, &value)])))
        .collect()
}

pub fn filled(text: Option<&str>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty())
        .map(str::to_string)
}

pub fn build(document: &Document, parties: &Parties, locale: Locale) -> AppResult<PdfModel> {
    let kind = document.kind;
    let draft = document.status == DocumentStatus::Draft;
    let number = document.number.clone().filter(|_| !draft);
    let headers = [
        Text::ColumnPosition,
        Text::ColumnDescription,
        Text::ColumnQuantity,
        Text::ColumnPrice,
        Text::ColumnVat,
        Text::ColumnAmount,
    ]
    .map(|text| text.text(locale).to_string());
    let (lines, optional_lines) = rows(document, locale)?;
    let seller = &parties.seller;
    let buyer = &parties.buyer;
    let buyer_vat = buyer.vat_number.as_deref();
    Ok(PdfModel {
        title: title(kind).text(locale).to_string(),
        draft_mark: draft.then(|| Text::Draft.text(locale).to_string()),
        meta: meta(document, number.as_deref(), locale)?,
        terms: terms(document, number.as_deref(), seller, locale)?,
        number,
        wordmark: seller.legal_name.clone(),
        sender: sender(seller),
        return_line: return_line(seller),
        buyer_block: buyer_block(buyer),
        buyer_vat: buyer_vat.map(|vat| Text::PartyVat.fill(locale, &[("vat", vat)])),
        subject: filled(document.subject.as_deref()),
        intro: filled(document.intro.as_deref()),
        headers,
        lines,
        optional_heading: Text::OptionalSection.text(locale).to_string(),
        optional_lines,
        totals: totals(document, locale)?,
        vat_notes: vat_notes(document, buyer, locale),
        notes: filled(document.notes.as_deref()),
        acceptance: acceptance(kind, locale),
        footer: footer(seller, locale),
        page_label: Text::Page.text(locale).to_string(),
    })
}
