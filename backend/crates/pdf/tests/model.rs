#![cfg(test)]

use documents::{
    BuyerSnapshot, CreditNoteEntry, Document, DocumentLine, DocumentSourceTotals, DocumentTotals,
    LineVat, RelatedDocument, SellerSnapshot, SnapshotAddress, TierMode, Unit, VatBreakdown,
};
use kernel::Locale;
use pdf::model::{LineRow, MetaRow, TotalRow};
use pdf::{Parties, build};
use uuid::Uuid;

fn iban() -> String {
    let bban = "ZZZZ0123456789";
    let digit = |c: char| c.to_digit(36).map(|value| value.to_string()).unwrap();
    let digits: String = format!("{bban}NL00").chars().map(digit).collect();
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

fn address(street: &str) -> SnapshotAddress {
    SnapshotAddress {
        street: Some(street.into()),
        postal_code: Some("1234 AB".into()),
        city: Some("Teststad".into()),
        country_code: "NL".into(),
    }
}

fn parties(buyer: &str) -> Parties {
    Parties {
        seller: SellerSnapshot {
            legal_name: "Seller Test BV".into(),
            address: address("Teststraat 1"),
            vat_number: Some("NL000000000B01".into()),
            coc_number: Some("12345678".into()),
            iban: Some(iban()),
            bic: Some("ZZZZNL2A".into()),
            email: Some("info@seller.test".into()),
            phone: None,
            website: None,
        },
        buyer: BuyerSnapshot {
            name: buyer.into(),
            kind: "company".into(),
            address: address("Kopersweg 2"),
            vat_number: None,
            coc_number: None,
            email: None,
        },
    }
}

fn line(position: i32, description: &str, quantity: &str, price: &str, rate: u32) -> DocumentLine {
    let net = format!(
        "{:.2}",
        quantity.parse::<f64>().unwrap() * price.parse::<f64>().unwrap()
    );
    DocumentLine {
        id: Uuid::from_u128(u128::try_from(position).unwrap() + 100),
        position,
        description: description.into(),
        quantity: quantity.into(),
        unit: Unit::Hour,
        unit_price: price.into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: rate,
        },
        net,
        kind: "item".into(),
        optional: false,
        tiers: Vec::new(),
        effective_unit_price: price.into(),
        next_tier: None,
        details: None,
        period: None,
        tier_mode: TierMode::Unit,
    }
}

fn group(rate: u32, taxable: &str, tax: &str) -> VatBreakdown {
    VatBreakdown {
        category: "S".into(),
        basis_points: rate,
        lines_net: taxable.into(),
        allowance: "0.00".into(),
        taxable: taxable.into(),
        tax: tax.into(),
    }
}

fn invoice(locale: Locale) -> Document {
    Document {
        id: Uuid::from_u128(0xabcdef12_0000_0000_0000_000000000001),
        kind: documents::DocumentKind::Invoice,
        status: documents::DocumentStatus::Issued,
        client_id: Uuid::from_u128(2),
        locale,
        currency: "EUR".into(),
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: None,
        intro: None,
        lines: vec![
            line(1, "Ontwerp werkzaamheden", "2", "300.00", 2100),
            line(2, "Advies", "3", "100.00", 2100),
            line(3, "Boeken", "1", "133.54", 900),
        ],
        totals: DocumentTotals {
            lines_net: "1033.54".into(),
            allowance_total: "0.00".into(),
            tax_exclusive: "1033.54".into(),
            vat_total: "201.02".into(),
            payable: "1234.56".into(),
            breakdown: vec![
                group(2100, "900.00", "189.00"),
                group(900, "133.54", "12.02"),
            ],
        },
        source_totals: None,
        optional_lines_net: "0.00".into(),
        number: Some("F-2026-0001".into()),
        issue_date: Some("2026-03-02".into()),
        due_date: Some("2026-04-01".into()),
        valid_until: None,
        issued_at: None,
        seller: None,
        buyer: None,
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: Some("1234.56".into()),
        converted_to: None,
        created_at: "c".into(),
        updated_at: "u".into(),
        version: 2,
    }
}

fn nl(document: &Document) -> pdf::PdfModel {
    build(document, &parties("Koper Test BV"), Locale::Nl).unwrap()
}

fn en(document: &Document) -> pdf::PdfModel {
    build(document, &parties("Buyer Test Ltd"), Locale::En).unwrap()
}

fn meta(label: Option<&str>, value: &str) -> MetaRow {
    MetaRow {
        label: label.map(String::from),
        value: value.into(),
    }
}

fn total(label: &str, amount: &str, strong: bool) -> TotalRow {
    TotalRow {
        label: label.into(),
        amount: amount.into(),
        strong,
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn with_category(mut document: Document, categories: &[&str]) -> Document {
    for (line, category) in document.lines.iter_mut().zip(categories) {
        line.vat.category = category.to_string();
    }
    document
}

#[test]
fn e1_dutch_invoice_model() {
    let mut document = invoice(Locale::Nl);
    document.buyer_reference = Some("PO-778".into());
    document.notes = Some("Bedankt.\nTot ziens.".into());
    let model = nl(&document);
    assert_eq!(model.title, "Factuur");
    assert_eq!(model.draft_mark, None);
    assert_eq!(model.number.as_deref(), Some("F-2026-0001"));
    let expected = vec![
        meta(Some("Factuurdatum"), "2 maart 2026"),
        meta(Some("Vervaldatum"), "1 april 2026"),
        meta(Some("Uw referentie"), "PO-778"),
    ];
    assert_eq!(model.meta, expected);
    let seller = ["Seller Test BV", "Teststraat 1", "1234 AB Teststad"];
    assert_eq!(model.seller_block, strings(&seller));
    let buyer = ["Koper Test BV", "Kopersweg 2", "1234 AB Teststad"];
    assert_eq!(model.buyer_block, strings(&buyer));
    let headers = [
        "Omschrijving",
        "Aantal",
        "Eenheid",
        "Prijs",
        "Btw",
        "Bedrag",
    ];
    assert_eq!(model.headers.to_vec(), strings(&headers));
    assert_eq!(
        model.lines[0],
        LineRow {
            description: "Ontwerp werkzaamheden".into(),
            quantity: "2".into(),
            unit: "uur".into(),
            unit_price: "€ 300,00".into(),
            vat: "21%".into(),
            amount: "€ 600,00".into(),
            marker: None,
        }
    );
    assert_eq!(model.lines[2].vat, "9%");
    let totals = vec![
        total("Subtotaal", "€ 1.033,54", false),
        total("Btw 21% over € 900,00", "€ 189,00", false),
        total("Btw 9% over € 133,54", "€ 12,02", false),
        total("Totaal", "€ 1.234,56", true),
    ];
    assert_eq!(model.totals, totals);
    assert!(model.vat_notes.is_empty());
    let payment = format!(
        "Gelieve € 1.234,56 vóór 1 april 2026 over te maken op IBAN {} t.n.v. Seller Test BV o.v.v. F-2026-0001.",
        iban()
    );
    assert_eq!(model.payment, Some(payment));
    assert_eq!(model.notes.as_deref(), Some("Bedankt.\nTot ziens."));
    document.notes = Some(" \n ".into());
    document.buyer_reference = Some("  ".into());
    let blank = nl(&document);
    assert_eq!((blank.notes, blank.meta.len()), (None, 2));
    let footer = [
        "KvK 12345678".to_string(),
        "Btw-nr. NL000000000B01".into(),
        format!("IBAN {}", iban()),
        "BIC ZZZZNL2A".into(),
        "info@seller.test".into(),
    ];
    assert_eq!(model.footer, footer.to_vec());
    assert_eq!(model.page_label, "Pagina {page} van {pages}");
}

#[test]
fn e2_english_invoice_model() {
    let mut document = invoice(Locale::En);
    document.lines[0].quantity = "2.50".into();
    let model = en(&document);
    assert_eq!(model.title, "Invoice");
    assert_eq!(model.meta[0], meta(Some("Invoice date"), "2 March 2026"));
    assert_eq!(model.meta[1], meta(Some("Due date"), "1 April 2026"));
    assert_eq!(model.lines[0].unit, "hour");
    assert_eq!(model.lines[0].quantity, "2.5");
    assert_eq!(model.lines[0].amount, "€600.00");
    let headers = ["Description", "Qty", "Unit", "Price", "VAT", "Amount"];
    assert_eq!(model.headers.to_vec(), strings(&headers));
    assert_eq!(
        model.totals[1],
        total("VAT 21% on €900.00", "€189.00", false)
    );
    assert_eq!(model.totals[3], total("Total", "€1,234.56", true));
    let payment = format!(
        "Payment of €1,234.56 before 1 April 2026 to IBAN {} in the name of Seller Test BV quoting F-2026-0001.",
        iban()
    );
    assert_eq!(model.payment, Some(payment));
    assert_eq!(model.footer[0], "CoC 12345678");
    assert_eq!(model.footer[1], "VAT no. NL000000000B01");
    assert_eq!(model.page_label, "Page {page} of {pages}");
}

#[test]
fn e3_draft_quote_has_a_mark_no_number_and_optional_lines() {
    let mut document = invoice(Locale::Nl);
    document.kind = documents::DocumentKind::Quote;
    document.status = documents::DocumentStatus::Draft;
    document.issue_date = None;
    document.due_date = None;
    document.lines[1].optional = true;
    document.optional_lines_net = "300.00".into();
    let model = nl(&document);
    assert_eq!(model.title, "Offerte");
    assert_eq!(model.draft_mark.as_deref(), Some("CONCEPT"));
    assert_eq!(model.number, None);
    assert!(model.meta.is_empty());
    assert_eq!(model.payment, None);
    assert_eq!(model.lines[1].marker.as_deref(), Some("Optioneel"));
    assert_eq!(model.lines[1].amount, "(€ 300,00)");
    assert_eq!(model.lines[0].marker, None);
    let last = model.totals.last().unwrap();
    assert_eq!(
        last,
        &total("Optionele regels, niet inbegrepen", "€ 300,00", false)
    );
    document.valid_until = Some("2026-04-01".into());
    let model = nl(&document);
    assert_eq!(model.meta, vec![meta(Some("Geldig tot"), "1 april 2026")]);
    assert_eq!(model.payment.as_deref(), Some("Geldig tot 1 april 2026"));
    let model = en(&document);
    assert_eq!(model.title, "Quote");
    assert_eq!(model.draft_mark.as_deref(), Some("DRAFT"));
    assert_eq!(model.lines[1].marker.as_deref(), Some("Optional"));
    assert_eq!(model.payment.as_deref(), Some("Valid until 1 April 2026"));
    document.status = documents::DocumentStatus::Sent;
    let model = nl(&document);
    assert_eq!(model.draft_mark, None);
    assert_eq!(model.number.as_deref(), Some("F-2026-0001"));
    document.kind = documents::DocumentKind::Invoice;
    document.lines[1].optional = true;
    assert_eq!(nl(&document).totals.len(), 4);
}

#[test]
fn e4_every_vat_category_has_its_note() {
    let mut parties = parties("Koper Test BV");
    let base = invoice(Locale::Nl);
    let cases: [(&[&str], &[&str]); 6] = [
        (&["AE", "S", "S"], &["Btw verlegd"]),
        (
            &["K", "S", "S"],
            &["Intracommunautaire levering, btw verlegd"],
        ),
        (&["G", "S", "S"], &["Export buiten de EU"]),
        (&["E", "O", "S"], &["Vrijgesteld van btw"]),
        (&["O", "S", "S"], &["Vrijgesteld van btw"]),
        (
            &["O", "G", "AE"],
            &["Btw verlegd", "Export buiten de EU", "Vrijgesteld van btw"],
        ),
    ];
    for (categories, notes) in cases {
        let document = with_category(base.clone(), categories);
        let model = build(&document, &parties, Locale::Nl).unwrap();
        assert_eq!(model.vat_notes, strings(notes), "{categories:?}");
    }
    parties.buyer.vat_number = Some("BE0000000001".into());
    let cases: [(&str, Locale, &str); 6] = [
        (
            "AE",
            Locale::Nl,
            "Btw verlegd. Btw-nummer afnemer: BE0000000001",
        ),
        (
            "AE",
            Locale::En,
            "VAT reverse charged. Customer VAT number: BE0000000001",
        ),
        (
            "K",
            Locale::Nl,
            "Intracommunautaire levering, btw verlegd. Btw-nummer afnemer: BE0000000001",
        ),
        (
            "K",
            Locale::En,
            "Intra-Community supply. Customer VAT number: BE0000000001",
        ),
        ("G", Locale::En, "Export outside the EU"),
        ("E", Locale::En, "Exempt from VAT"),
    ];
    for (category, locale, note) in cases {
        let document = with_category(base.clone(), &[category]);
        let model = build(&document, &parties, locale).unwrap();
        assert_eq!(model.vat_notes, strings(&[note]), "{category}");
    }
    let document = with_category(base, &["O"]);
    let model = build(&document, &parties, Locale::Nl).unwrap();
    assert_eq!(model.lines[0].vat, "n.v.t.");
    assert_eq!(model.buyer_block[3], "Btw-nr. BE0000000001");
    let model = build(&document, &parties, Locale::En).unwrap();
    assert_eq!(model.lines[0].vat, "n/a");
    assert_eq!(model.buyer_block[3], "VAT no. BE0000000001");
}

fn credit_note() -> Document {
    let mut document = invoice(Locale::Nl);
    document.kind = documents::DocumentKind::CreditNote;
    document.number = Some("F-2026-0002".into());
    document.due_date = None;
    document.open_total = None;
    document.lines = vec![line(1, "Advies", "-1", "100.00", 2100)];
    document.totals = DocumentTotals {
        lines_net: "-100.00".into(),
        allowance_total: "0.00".into(),
        tax_exclusive: "-100.00".into(),
        vat_total: "-21.00".into(),
        payable: "-121.00".into(),
        breakdown: vec![group(2100, "-100.00", "-21.00")],
    };
    document.related = Some(RelatedDocument {
        id: Uuid::from_u128(9),
        kind: documents::DocumentKind::Invoice,
        number: Some("F-2026-0001".into()),
        issue_date: Some("2026-03-02".into()),
        relation: documents::DocumentRelation::Credits,
    });
    document
}

#[test]
fn e5_credit_note_refers_to_its_invoice_and_keeps_negative_amounts() {
    let mut document = credit_note();
    let model = nl(&document);
    assert_eq!(model.title, "Creditnota");
    let reference = "Creditnota voor factuur F-2026-0001 van 2 maart 2026";
    let expected = vec![meta(Some("Datum"), "2 maart 2026"), meta(None, reference)];
    assert_eq!(model.meta, expected);
    assert_eq!(model.lines[0].quantity, "-1");
    assert_eq!(model.lines[0].amount, "-€ 100,00");
    assert_eq!(model.totals[2], total("Totaal", "-€ 121,00", true));
    let settled = "Het bedrag wordt verrekend of teruggestort.";
    assert_eq!(model.payment.as_deref(), Some(settled));
    let model = en(&document);
    let reference = "Credit note for invoice F-2026-0001 of 2 March 2026";
    assert_eq!(model.meta[1], meta(None, reference));
    assert_eq!(model.meta[0], meta(Some("Date"), "2 March 2026"));
    let settled = "The amount will be settled or refunded.";
    assert_eq!(model.payment.as_deref(), Some(settled));
    assert_eq!(model.title, "Credit note");
    if let Some(related) = document.related.as_mut() {
        related.issue_date = None;
    }
    let model = nl(&document);
    assert_eq!(
        model.meta[1],
        meta(None, "Creditnota voor factuur F-2026-0001")
    );
    document.related = None;
    assert_eq!(nl(&document).meta.len(), 1);
    let mut invoice = invoice(Locale::Nl);
    invoice.related = credit_note().related;
    assert_eq!(nl(&invoice).meta.len(), 2);
}

#[test]
fn imported_source_totals_are_authoritative() {
    let mut document = invoice(Locale::Nl);
    document.status = documents::DocumentStatus::Imported;
    document.source_totals = Some(DocumentSourceTotals {
        tax_exclusive: "1033.50".into(),
        vat_total: "201.00".into(),
        payable: "1234.50".into(),
    });
    let model = nl(&document);
    let expected = vec![
        total("Totaal excl. btw", "€ 1.033,50", false),
        total("Btw totaal", "€ 201,00", false),
        total("Totaal", "€ 1.234,50", true),
    ];
    assert_eq!(model.totals, expected);
    assert!(
        model
            .payment
            .unwrap()
            .starts_with("Gelieve € 1.234,50 vóór")
    );
    let model = en(&document);
    assert_eq!(
        model.totals[0],
        total("Total excl. VAT", "€1,033.50", false)
    );
    assert_eq!(model.totals[1], total("VAT total", "€201.00", false));
}

#[test]
fn the_open_total_is_asked_for_once_credit_notes_exist() {
    let mut document = invoice(Locale::Nl);
    document.open_total = Some("1113.56".into());
    assert!(
        nl(&document)
            .payment
            .unwrap()
            .starts_with("Gelieve € 1.234,56 ")
    );
    document.credit_notes = vec![CreditNoteEntry {
        id: Uuid::from_u128(7),
        number: Some("F-2026-0002".into()),
        status: documents::DocumentStatus::Issued,
        payable: "-121.00".into(),
    }];
    assert!(
        nl(&document)
            .payment
            .unwrap()
            .starts_with("Gelieve € 1.113,56 ")
    );
    document.open_total = None;
    assert!(
        nl(&document)
            .payment
            .unwrap()
            .starts_with("Gelieve € 1.234,56 ")
    );
}
