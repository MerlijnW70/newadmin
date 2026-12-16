use kernel::Locale;

pub use crate::units::{UNITS, unit_label};

pub const TEXTS: [(&str, &str, &str); 57] = [
    ("pdf.title.invoice", "Factuur", "Invoice"),
    ("pdf.title.credit_note", "Creditnota", "Credit note"),
    ("pdf.title.quote", "Offerte", "Quote"),
    ("pdf.draft", "CONCEPT", "DRAFT"),
    ("pdf.number.invoice", "Factuurnummer", "Invoice number"),
    (
        "pdf.number.credit_note",
        "Creditnotanummer",
        "Credit note number",
    ),
    ("pdf.number.quote", "Offertenummer", "Quote number"),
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
    ("pdf.column.position", "#", "#"),
    ("pdf.column.description", "Omschrijving", "Description"),
    ("pdf.column.quantity", "Aantal", "Qty"),
    ("pdf.column.price", "Prijs", "Price"),
    ("pdf.column.vat", "Btw", "VAT"),
    ("pdf.column.amount", "Bedrag", "Amount"),
    (
        "pdf.line.optional_section",
        "Optioneel · niet in het totaal",
        "Optional · not included in the total",
    ),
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
    ("pdf.total.credited", "Gecrediteerd", "Credited"),
    ("pdf.total.paid", "Al betaald", "Already paid"),
    ("pdf.total.due", "Te betalen", "Amount due"),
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
    ("pdf.payment.heading", "Betalen", "Payment"),
    ("pdf.payment.amount", "Bedrag", "Amount"),
    ("pdf.payment.due_by", "Vóór", "Due by"),
    ("pdf.payment.iban", "IBAN", "IBAN"),
    ("pdf.payment.account", "T.n.v.", "Account name"),
    ("pdf.payment.reference", "Kenmerk", "Reference"),
    (
        "pdf.payment.credit_note",
        "Het bedrag wordt verrekend of teruggestort.",
        "The amount will be settled or refunded.",
    ),
    ("pdf.terms.heading", "Voorwaarden", "Terms"),
    (
        "pdf.terms.valid",
        "Geldig tot en met {date}",
        "Valid until {date}",
    ),
    ("pdf.accept.heading", "Akkoord", "Acceptance"),
    (
        "pdf.accept.text",
        "Voor akkoord: naam, datum en handtekening",
        "For acceptance: name, date and signature",
    ),
    ("pdf.accept.name", "Naam en datum", "Name and date"),
    ("pdf.accept.signature", "Handtekening", "Signature"),
    (
        "pdf.page",
        "Pagina {page} van {pages}",
        "Page {page} of {pages}",
    ),
    ("pdf.party.vat", "Btw-nr. {vat}", "VAT no. {vat}"),
    ("pdf.footer.coc", "KvK {coc}", "CoC {coc}"),
    ("pdf.footer.vat", "Btw {vat}", "VAT {vat}"),
    ("pdf.footer.iban", "IBAN {iban}", "IBAN {iban}"),
    ("pdf.footer.bic", "BIC {bic}", "BIC {bic}"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    TitleInvoice,
    TitleCreditNote,
    TitleQuote,
    Draft,
    NumberInvoice,
    NumberCreditNote,
    NumberQuote,
    InvoiceDate,
    CreditNoteDate,
    QuoteDate,
    DueDate,
    ValidUntil,
    Reference,
    CreditFor,
    CreditForDated,
    ColumnPosition,
    ColumnDescription,
    ColumnQuantity,
    ColumnPrice,
    ColumnVat,
    ColumnAmount,
    OptionalSection,
    NotApplicable,
    Subtotal,
    Discount,
    VatRow,
    Total,
    OptionalTotal,
    TaxExclusive,
    VatTotal,
    Credited,
    Paid,
    Due,
    ReverseCharge,
    IntraCommunity,
    Export,
    Exempt,
    BuyerVat,
    PaymentHeading,
    PaymentAmount,
    PaymentDueBy,
    PaymentIban,
    PaymentAccount,
    PaymentReference,
    PaymentCreditNote,
    TermsHeading,
    TermsValid,
    AcceptHeading,
    AcceptText,
    AcceptName,
    AcceptSignature,
    Page,
    PartyVat,
    Coc,
    FooterVat,
    Iban,
    Bic,
}

impl Text {
    pub const ALL: [Text; 57] = [
        Text::TitleInvoice,
        Text::TitleCreditNote,
        Text::TitleQuote,
        Text::Draft,
        Text::NumberInvoice,
        Text::NumberCreditNote,
        Text::NumberQuote,
        Text::InvoiceDate,
        Text::CreditNoteDate,
        Text::QuoteDate,
        Text::DueDate,
        Text::ValidUntil,
        Text::Reference,
        Text::CreditFor,
        Text::CreditForDated,
        Text::ColumnPosition,
        Text::ColumnDescription,
        Text::ColumnQuantity,
        Text::ColumnPrice,
        Text::ColumnVat,
        Text::ColumnAmount,
        Text::OptionalSection,
        Text::NotApplicable,
        Text::Subtotal,
        Text::Discount,
        Text::VatRow,
        Text::Total,
        Text::OptionalTotal,
        Text::TaxExclusive,
        Text::VatTotal,
        Text::Credited,
        Text::Paid,
        Text::Due,
        Text::ReverseCharge,
        Text::IntraCommunity,
        Text::Export,
        Text::Exempt,
        Text::BuyerVat,
        Text::PaymentHeading,
        Text::PaymentAmount,
        Text::PaymentDueBy,
        Text::PaymentIban,
        Text::PaymentAccount,
        Text::PaymentReference,
        Text::PaymentCreditNote,
        Text::TermsHeading,
        Text::TermsValid,
        Text::AcceptHeading,
        Text::AcceptText,
        Text::AcceptName,
        Text::AcceptSignature,
        Text::Page,
        Text::PartyVat,
        Text::Coc,
        Text::FooterVat,
        Text::Iban,
        Text::Bic,
    ];

    fn entry(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Text::TitleInvoice => TEXTS[0],
            Text::TitleCreditNote => TEXTS[1],
            Text::TitleQuote => TEXTS[2],
            Text::Draft => TEXTS[3],
            Text::NumberInvoice => TEXTS[4],
            Text::NumberCreditNote => TEXTS[5],
            Text::NumberQuote => TEXTS[6],
            Text::InvoiceDate => TEXTS[7],
            Text::CreditNoteDate => TEXTS[8],
            Text::QuoteDate => TEXTS[9],
            Text::DueDate => TEXTS[10],
            Text::ValidUntil => TEXTS[11],
            Text::Reference => TEXTS[12],
            Text::CreditFor => TEXTS[13],
            Text::CreditForDated => TEXTS[14],
            Text::ColumnPosition => TEXTS[15],
            Text::ColumnDescription => TEXTS[16],
            Text::ColumnQuantity => TEXTS[17],
            Text::ColumnPrice => TEXTS[18],
            Text::ColumnVat => TEXTS[19],
            Text::ColumnAmount => TEXTS[20],
            Text::OptionalSection => TEXTS[21],
            Text::NotApplicable => TEXTS[22],
            Text::Subtotal => TEXTS[23],
            Text::Discount => TEXTS[24],
            Text::VatRow => TEXTS[25],
            Text::Total => TEXTS[26],
            Text::OptionalTotal => TEXTS[27],
            Text::TaxExclusive => TEXTS[28],
            Text::VatTotal => TEXTS[29],
            Text::Credited => TEXTS[30],
            Text::Paid => TEXTS[31],
            Text::Due => TEXTS[32],
            Text::ReverseCharge => TEXTS[33],
            Text::IntraCommunity => TEXTS[34],
            Text::Export => TEXTS[35],
            Text::Exempt => TEXTS[36],
            Text::BuyerVat => TEXTS[37],
            Text::PaymentHeading => TEXTS[38],
            Text::PaymentAmount => TEXTS[39],
            Text::PaymentDueBy => TEXTS[40],
            Text::PaymentIban => TEXTS[41],
            Text::PaymentAccount => TEXTS[42],
            Text::PaymentReference => TEXTS[43],
            Text::PaymentCreditNote => TEXTS[44],
            Text::TermsHeading => TEXTS[45],
            Text::TermsValid => TEXTS[46],
            Text::AcceptHeading => TEXTS[47],
            Text::AcceptText => TEXTS[48],
            Text::AcceptName => TEXTS[49],
            Text::AcceptSignature => TEXTS[50],
            Text::Page => TEXTS[51],
            Text::PartyVat => TEXTS[52],
            Text::Coc => TEXTS[53],
            Text::FooterVat => TEXTS[54],
            Text::Iban => TEXTS[55],
            Text::Bic => TEXTS[56],
        }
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
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let found = values.iter().find_map(|(name, value)| {
            after
                .strip_prefix(name)
                .and_then(|tail| tail.strip_prefix('}'))
                .map(|tail| (value, tail))
        });
        match found {
            Some((value, tail)) => {
                out.push_str(value);
                rest = tail;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
