use documents::extras::QUOTE;
use documents::header::DRAFT;
use documents::{
    BuyerSnapshot, CREDIT_NOTE, Document, DocumentLine, INVOICE, LinePeriod, SellerSnapshot,
    SnapshotAddress, TierMode,
};
use kernel::format::{date, decimal, money, money_value, percent, quantity};
use kernel::{AppResult, Locale};

use crate::format::inconsistent;
use crate::labels::{Text, unit_label};
use crate::model::{LineRow, MetaRow, Parties, PdfModel, TotalRow};

pub const HOME_COUNTRY: &str = "NL";
pub const OUTSIDE_SCOPE: &str = "O";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Invoice,
    CreditNote,
    Quote,
}

impl Kind {
    pub fn of(kind: &str) -> AppResult<Kind> {
        match kind {
            INVOICE => Ok(Kind::Invoice),
            CREDIT_NOTE => Ok(Kind::CreditNote),
            QUOTE => Ok(Kind::Quote),
            _ => Err(inconsistent(kind)),
        }
    }

    fn title(self) -> Text {
        match self {
            Kind::Invoice => Text::TitleInvoice,
            Kind::CreditNote => Text::TitleCreditNote,
            Kind::Quote => Text::TitleQuote,
        }
    }

    fn date_label(self) -> Text {
        match self {
            Kind::Invoice => Text::InvoiceDate,
            Kind::CreditNote => Text::CreditNoteDate,
            Kind::Quote => Text::QuoteDate,
        }
    }
}

fn row(label: Text, value: String, locale: Locale) -> MetaRow {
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

fn meta(document: &Document, kind: Kind, locale: Locale) -> AppResult<Vec<MetaRow>> {
    let mut rows = Vec::new();
    let dates = [
        (kind.date_label(), &document.issue_date),
        (Text::DueDate, &document.due_date),
        (Text::ValidUntil, &document.valid_until),
    ];
    for (label, value) in dates {
        if let Some(value) = value {
            rows.push(row(label, date(value, locale)?, locale));
        }
    }
    let reference = document.buyer_reference.as_deref();
    if let Some(reference) = reference.filter(|reference| !reference.trim().is_empty()) {
        rows.push(row(Text::Reference, reference.to_string(), locale));
    }
    if kind == Kind::CreditNote {
        rows.extend(credit_reference(document, locale)?);
    }
    Ok(rows)
}

fn address(address: &SnapshotAddress) -> Vec<String> {
    let mut lines: Vec<String> = address.street.iter().cloned().collect();
    let place: Vec<&str> = [&address.postal_code, &address.city]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    if !place.is_empty() {
        lines.push(place.join(" "));
    }
    if address.country_code != HOME_COUNTRY {
        lines.push(address.country_code.clone());
    }
    lines
}

fn seller_block(seller: &SellerSnapshot) -> Vec<String> {
    let mut lines = vec![seller.legal_name.clone()];
    lines.extend(address(&seller.address));
    lines
}

fn buyer_block(buyer: &BuyerSnapshot, locale: Locale) -> Vec<String> {
    let mut lines = vec![buyer.name.clone()];
    lines.extend(address(&buyer.address));
    if let Some(vat) = &buyer.vat_number {
        lines.push(Text::PartyVat.fill(locale, &[("vat", vat)]));
    }
    lines
}

fn vat_label(category: &str, basis_points: u32, locale: Locale) -> String {
    if category == OUTSIDE_SCOPE {
        Text::NotApplicable.text(locale).to_string()
    } else {
        percent(basis_points, locale)
    }
}

pub fn period_text(period: &LinePeriod, locale: Locale) -> AppResult<String> {
    let start = date(&period.start, locale)?;
    let dates = match &period.end {
        Some(end) => format!("{start} – {}", date(end, locale)?),
        None => start,
    };
    Ok(match &period.label {
        Some(label) => format!("{label} {dates}"),
        None => dates,
    })
}

pub fn description(line: &DocumentLine, locale: Locale) -> AppResult<String> {
    let mut parts = vec![line.description.clone()];
    parts.extend(line.details.clone());
    if let Some(period) = &line.period {
        parts.push(period_text(period, locale)?);
    }
    Ok(parts.join("\n"))
}

fn line(line: &DocumentLine, locale: Locale) -> AppResult<LineRow> {
    let amount = money(&line.net, locale)?;
    let price = match line.tier_mode {
        TierMode::Package => &line.unit_price,
        TierMode::Unit => &line.effective_unit_price,
    };
    Ok(LineRow {
        description: description(line, locale)?,
        quantity: quantity(&line.quantity, locale)?,
        unit: unit_label(line.unit, locale).to_string(),
        unit_price: money(price, locale)?,
        vat: vat_label(&line.vat.category, line.vat.basis_points, locale),
        amount: if line.optional {
            format!("({amount})")
        } else {
            amount
        },
        marker: line
            .optional
            .then(|| Text::Optional.text(locale).to_string()),
    })
}

fn total(label: String, amount: String, strong: bool) -> TotalRow {
    TotalRow {
        label,
        amount,
        strong,
    }
}

fn computed_totals(document: &Document, locale: Locale) -> AppResult<Vec<TotalRow>> {
    let totals = &document.totals;
    let mut rows = vec![total(
        Text::Subtotal.text(locale).to_string(),
        money(&totals.lines_net, locale)?,
        false,
    )];
    if let Some(basis_points) = document.discount_basis_points.filter(|points| *points > 0) {
        let shown = percent(basis_points, locale);
        let label = Text::Discount.fill(locale, &[("percent", &shown)]);
        let allowance = -decimal(&totals.allowance_total)?;
        rows.push(total(label, money_value(allowance, locale), false));
    }
    for group in &totals.breakdown {
        let rate = vat_label(&group.category, group.basis_points, locale);
        let basis = money(&group.taxable, locale)?;
        let values = [("percent", rate.as_str()), ("basis", basis.as_str())];
        let label = Text::VatRow.fill(locale, &values);
        rows.push(total(label, money(&group.tax, locale)?, false));
    }
    rows.push(total(
        Text::Total.text(locale).to_string(),
        money(&totals.payable, locale)?,
        true,
    ));
    Ok(rows)
}

fn totals(document: &Document, kind: Kind, locale: Locale) -> AppResult<Vec<TotalRow>> {
    let mut rows = match &document.source_totals {
        Some(source) => vec![
            total(
                Text::TaxExclusive.text(locale).to_string(),
                money(&source.tax_exclusive, locale)?,
                false,
            ),
            total(
                Text::VatTotal.text(locale).to_string(),
                money(&source.vat_total, locale)?,
                false,
            ),
            total(
                Text::Total.text(locale).to_string(),
                money(&source.payable, locale)?,
                true,
            ),
        ],
        None => computed_totals(document, locale)?,
    };
    let optional = document.lines.iter().any(|line| line.optional);
    if kind == Kind::Quote && optional {
        rows.push(total(
            Text::OptionalTotal.text(locale).to_string(),
            money(&document.optional_lines_net, locale)?,
            false,
        ));
    }
    Ok(rows)
}

const NOTES: [(&[&str], Text, bool); 4] = [
    (&["AE"], Text::ReverseCharge, true),
    (&["K"], Text::IntraCommunity, true),
    (&["G"], Text::Export, false),
    (&["E", OUTSIDE_SCOPE], Text::Exempt, false),
];

fn vat_notes(document: &Document, buyer: &BuyerSnapshot, locale: Locale) -> Vec<String> {
    let used = |codes: &[&str]| {
        let categories = document.lines.iter().map(|line| line.vat.category.as_str());
        categories
            .into_iter()
            .any(|category| codes.contains(&category))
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

fn payable(document: &Document) -> &str {
    let open = document.open_total.as_deref();
    let open = open.filter(|_| !document.credit_notes.is_empty());
    let source = document.source_totals.as_ref();
    let stated = source.map_or(document.totals.payable.as_str(), |source| {
        source.payable.as_str()
    });
    open.unwrap_or(stated)
}

fn invoice_payment(
    document: &Document,
    seller: &SellerSnapshot,
    locale: Locale,
) -> AppResult<String> {
    let amount = money(payable(document), locale)?;
    let due = match &document.due_date {
        Some(due) => Text::PaymentDue.fill(locale, &[("date", &date(due, locale)?)]),
        None => String::new(),
    };
    let account = seller.iban.as_deref().map_or(String::new(), |iban| {
        let values = [("iban", iban), ("name", seller.legal_name.as_str())];
        Text::PaymentAccount.fill(locale, &values)
    });
    let number = document
        .number
        .as_deref()
        .filter(|_| document.status != DRAFT);
    let reference = number.map_or(String::new(), |number| {
        Text::PaymentReference.fill(locale, &[("number", number)])
    });
    let values = [
        ("amount", amount.as_str()),
        ("due", due.as_str()),
        ("account", account.as_str()),
        ("reference", reference.as_str()),
    ];
    Ok(Text::PaymentInvoice.fill(locale, &values))
}

fn payment(
    document: &Document,
    kind: Kind,
    seller: &SellerSnapshot,
    locale: Locale,
) -> AppResult<Option<String>> {
    Ok(match kind {
        Kind::Invoice => Some(invoice_payment(document, seller, locale)?),
        Kind::CreditNote => Some(Text::PaymentCreditNote.text(locale).to_string()),
        Kind::Quote => match &document.valid_until {
            Some(until) => Some(format!(
                "{} {}",
                Text::ValidUntil.text(locale),
                date(until, locale)?
            )),
            None => None,
        },
    })
}

fn footer(seller: &SellerSnapshot, locale: Locale) -> Vec<String> {
    let labelled = [
        (Text::Coc, "coc", &seller.coc_number),
        (Text::PartyVat, "vat", &seller.vat_number),
        (Text::Iban, "iban", &seller.iban),
        (Text::Bic, "bic", &seller.bic),
    ];
    let mut lines: Vec<String> = labelled
        .into_iter()
        .filter_map(|(text, name, value)| {
            value
                .as_deref()
                .map(|value| text.fill(locale, &[(name, value)]))
        })
        .collect();
    let plain = [&seller.email, &seller.phone, &seller.website];
    lines.extend(plain.into_iter().flatten().cloned());
    lines
}

pub fn build(document: &Document, parties: &Parties, locale: Locale) -> AppResult<PdfModel> {
    let kind = Kind::of(&document.kind)?;
    let draft = document.status == DRAFT;
    let headers = [
        Text::ColumnDescription,
        Text::ColumnQuantity,
        Text::ColumnUnit,
        Text::ColumnPrice,
        Text::ColumnVat,
        Text::ColumnAmount,
    ]
    .map(|text| text.text(locale).to_string());
    let lines = document.lines.iter().map(|item| line(item, locale));
    Ok(PdfModel {
        title: kind.title().text(locale).to_string(),
        draft_mark: draft.then(|| Text::Draft.text(locale).to_string()),
        number: document.number.clone().filter(|_| !draft),
        meta: meta(document, kind, locale)?,
        seller_block: seller_block(&parties.seller),
        buyer_block: buyer_block(&parties.buyer, locale),
        headers,
        lines: lines.collect::<AppResult<Vec<_>>>()?,
        totals: totals(document, kind, locale)?,
        vat_notes: vat_notes(document, &parties.buyer, locale),
        payment: payment(document, kind, &parties.seller, locale)?,
        notes: document
            .notes
            .clone()
            .filter(|notes| !notes.trim().is_empty()),
        footer: footer(&parties.seller, locale),
        page_label: Text::Page.text(locale).to_string(),
    })
}
