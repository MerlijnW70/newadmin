use documents::Unit;
use kernel::Locale;

pub const TEXTS: [(&str, &str, &str); 42] = [
    ("pdf.title.invoice", "Factuur", "Invoice"),
    ("pdf.title.credit_note", "Creditnota", "Credit note"),
    ("pdf.title.quote", "Offerte", "Quote"),
    ("pdf.draft", "CONCEPT", "DRAFT"),
    ("pdf.meta.invoice_date", "Factuurdatum", "Invoice date"),
    ("pdf.meta.credit_note_date", "Datum", "Date"),
    ("pdf.meta.quote_date", "Offertedatum", "Quote date"),
    ("pdf.meta.due_date", "Vervaldatum", "Due date"),
    ("pdf.meta.valid_until", "Geldig tot", "Valid until"),
    ("pdf.meta.reference", "Uw referentie", "Your reference"),
    (
        "pdf.meta.credit_for",
        "Creditnota voor factuur {number}",
        "Credit note for invoice {number}",
    ),
    (
        "pdf.meta.credit_for_dated",
        "Creditnota voor factuur {number} van {date}",
        "Credit note for invoice {number} of {date}",
    ),
    ("pdf.column.description", "Omschrijving", "Description"),
    ("pdf.column.quantity", "Aantal", "Qty"),
    ("pdf.column.unit", "Eenheid", "Unit"),
    ("pdf.column.price", "Prijs", "Price"),
    ("pdf.column.vat", "Btw", "VAT"),
    ("pdf.column.amount", "Bedrag", "Amount"),
    ("pdf.line.optional", "Optioneel", "Optional"),
    ("pdf.vat.not_applicable", "n.v.t.", "n/a"),
    ("pdf.total.subtotal", "Subtotaal", "Subtotal"),
    (
        "pdf.total.discount",
        "Korting {percent}",
        "Discount {percent}",
    ),
    (
        "pdf.total.vat",
        "Btw {percent} over {basis}",
        "VAT {percent} on {basis}",
    ),
    ("pdf.total.total", "Totaal", "Total"),
    (
        "pdf.total.optional",
        "Optionele regels, niet inbegrepen",
        "Optional lines, not included",
    ),
    (
        "pdf.total.tax_exclusive",
        "Totaal excl. btw",
        "Total excl. VAT",
    ),
    ("pdf.total.vat_total", "Btw totaal", "VAT total"),
    (
        "pdf.note.reverse_charge",
        "Btw verlegd",
        "VAT reverse charged",
    ),
    (
        "pdf.note.intra_community",
        "Intracommunautaire levering, btw verlegd",
        "Intra-Community supply",
    ),
    (
        "pdf.note.export",
        "Export buiten de EU",
        "Export outside the EU",
    ),
    ("pdf.note.exempt", "Vrijgesteld van btw", "Exempt from VAT"),
    (
        "pdf.note.buyer_vat",
        "{note}. Btw-nummer afnemer: {vat}",
        "{note}. Customer VAT number: {vat}",
    ),
    (
        "pdf.payment.invoice",
        "Gelieve {amount}{due} over te maken{account}{reference}.",
        "Payment of {amount}{due}{account}{reference}.",
    ),
    ("pdf.payment.due", " vóór {date}", " before {date}"),
    (
        "pdf.payment.account",
        " op IBAN {iban} t.n.v. {name}",
        " to IBAN {iban} in the name of {name}",
    ),
    (
        "pdf.payment.reference",
        " o.v.v. {number}",
        " quoting {number}",
    ),
    (
        "pdf.payment.credit_note",
        "Het bedrag wordt verrekend of teruggestort.",
        "The amount will be settled or refunded.",
    ),
    (
        "pdf.page",
        "Pagina {page} van {pages}",
        "Page {page} of {pages}",
    ),
    ("pdf.party.vat", "Btw-nr. {vat}", "VAT no. {vat}"),
    ("pdf.footer.coc", "KvK {coc}", "CoC {coc}"),
    ("pdf.footer.iban", "IBAN {iban}", "IBAN {iban}"),
    ("pdf.footer.bic", "BIC {bic}", "BIC {bic}"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    TitleInvoice,
    TitleCreditNote,
    TitleQuote,
    Draft,
    InvoiceDate,
    CreditNoteDate,
    QuoteDate,
    DueDate,
    ValidUntil,
    Reference,
    CreditFor,
    CreditForDated,
    ColumnDescription,
    ColumnQuantity,
    ColumnUnit,
    ColumnPrice,
    ColumnVat,
    ColumnAmount,
    Optional,
    NotApplicable,
    Subtotal,
    Discount,
    VatRow,
    Total,
    OptionalTotal,
    TaxExclusive,
    VatTotal,
    ReverseCharge,
    IntraCommunity,
    Export,
    Exempt,
    BuyerVat,
    PaymentInvoice,
    PaymentDue,
    PaymentAccount,
    PaymentReference,
    PaymentCreditNote,
    Page,
    PartyVat,
    Coc,
    Iban,
    Bic,
}

impl Text {
    pub const ALL: [Text; 42] = [
        Text::TitleInvoice,
        Text::TitleCreditNote,
        Text::TitleQuote,
        Text::Draft,
        Text::InvoiceDate,
        Text::CreditNoteDate,
        Text::QuoteDate,
        Text::DueDate,
        Text::ValidUntil,
        Text::Reference,
        Text::CreditFor,
        Text::CreditForDated,
        Text::ColumnDescription,
        Text::ColumnQuantity,
        Text::ColumnUnit,
        Text::ColumnPrice,
        Text::ColumnVat,
        Text::ColumnAmount,
        Text::Optional,
        Text::NotApplicable,
        Text::Subtotal,
        Text::Discount,
        Text::VatRow,
        Text::Total,
        Text::OptionalTotal,
        Text::TaxExclusive,
        Text::VatTotal,
        Text::ReverseCharge,
        Text::IntraCommunity,
        Text::Export,
        Text::Exempt,
        Text::BuyerVat,
        Text::PaymentInvoice,
        Text::PaymentDue,
        Text::PaymentAccount,
        Text::PaymentReference,
        Text::PaymentCreditNote,
        Text::Page,
        Text::PartyVat,
        Text::Coc,
        Text::Iban,
        Text::Bic,
    ];

    fn entry(self) -> (&'static str, &'static str, &'static str) {
        TEXTS[self as usize]
    }

    pub fn key(self) -> &'static str {
        self.entry().0
    }

    pub fn text(self, locale: Locale) -> &'static str {
        pick(self.entry(), locale)
    }

    pub fn fill(self, locale: Locale, values: &[(&str, &str)]) -> String {
        fill(self.text(locale), values)
    }
}

fn pick(entry: (&'static str, &'static str, &'static str), locale: Locale) -> &'static str {
    let (_, nl, en) = entry;
    match locale {
        Locale::Nl => nl,
        Locale::En => en,
    }
}

pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let found = values.iter().find(|(name, _)| {
            after
                .strip_prefix('{')
                .and_then(|tail| tail.strip_prefix(name))
                .is_some_and(|tail| tail.starts_with('}'))
        });
        match found {
            Some((name, value)) => {
                out.push_str(value);
                rest = &after[name.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub const UNITS: [(Unit, &str, &str); 15] = [
    (Unit::Piece, "stuk", "piece"),
    (Unit::Hour, "uur", "hour"),
    (Unit::Day, "dag", "day"),
    (Unit::Week, "week", "week"),
    (Unit::Month, "maand", "month"),
    (Unit::Year, "jaar", "year"),
    (Unit::Kilometre, "km", "km"),
    (Unit::Metre, "m", "m"),
    (Unit::SquareMetre, "m²", "m²"),
    (Unit::CubicMetre, "m³", "m³"),
    (Unit::Kilogram, "kg", "kg"),
    (Unit::Litre, "liter", "litre"),
    (Unit::LumpSum, "post", "lump sum"),
    (Unit::Sheet, "vel", "sheet"),
    (Unit::Set, "set", "set"),
];

pub fn unit_label(unit: Unit, locale: Locale) -> &'static str {
    let (_, nl, en) = UNITS[unit as usize];
    match locale {
        Locale::Nl => nl,
        Locale::En => en,
    }
}
