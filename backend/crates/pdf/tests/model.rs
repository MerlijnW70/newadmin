#![cfg(test)]

use documents::{Document, DocumentSourceTotals, DocumentTotals, RelatedDocument};
use invoice::*;
use kernel::Locale;
use pdf::build;
use pdf::model::{Acceptance, LineRow, Terms, TotalKind};
use uuid::Uuid;

#[path = "support/invoice.rs"]
pub mod invoice;

#[test]
fn r3_r5_r8_r10_dutch_invoice_model() {
    let mut document = invoice(Locale::Nl);
    document.buyer_reference = Some("PO-778".into());
    document.notes = Some("Bedankt.\nTot ziens.".into());
    let model = nl(&document);
    assert_eq!(model.title, "Factuur");
    assert_eq!(model.draft_mark, None);
    assert_eq!(model.number.as_deref(), Some("F-2026-0001"));
    let expected = vec![
        meta(Some("Factuurnummer"), "F-2026-0001"),
        meta(Some("Factuurdatum"), "2 maart 2026"),
        meta(Some("Vervaldatum"), "1 april 2026"),
        meta(Some("Uw referentie"), "PO-778"),
    ];
    assert_eq!(model.meta, expected);
    assert_eq!(model.wordmark, "Seller Test BV");
    let sender = [
        "Seller Test BV",
        "Teststraat 1",
        "1234 AB Teststad",
        "info@seller.test",
    ];
    assert_eq!(model.sender, strings(&sender));
    let back = ["Seller Test BV", "Teststraat 1", "1234 AB Teststad"];
    assert_eq!(model.return_line, strings(&back));
    let buyer = ["Koper Test BV", "Kopersweg 2", "1234 AB Teststad"];
    assert_eq!(model.buyer_block, strings(&buyer));
    assert_eq!(model.buyer_vat, None);
    let headers = ["#", "Omschrijving", "Aantal", "Prijs", "Btw", "Bedrag"];
    assert_eq!(model.headers.to_vec(), strings(&headers));
    assert_eq!(
        model.lines[0],
        LineRow {
            position: Some("1".into()),
            title: "Ontwerp werkzaamheden".into(),
            details: Vec::new(),
            quantity: "2 uur".into(),
            unit_price: "€ 300,00".into(),
            vat: "21%".into(),
            amount: "€ 600,00".into(),
        }
    );
    let positions: Vec<_> = model
        .lines
        .iter()
        .map(|line| line.position.clone())
        .collect();
    assert_eq!(
        positions,
        [Some("1".into()), Some("2".into()), Some("3".into())]
    );
    assert_eq!(model.lines[2].vat, "9%");
    assert!(model.optional_lines.is_empty());
    assert_eq!(model.optional_heading, "Optioneel · niet in het totaal");
    let totals = vec![
        plain("Subtotaal", "€ 1.033,54"),
        plain("Btw 21% over € 900,00", "€ 189,00"),
        plain("Btw 9% over € 133,54", "€ 12,02"),
        total("Totaal", "€ 1.234,56", TotalKind::Total),
    ];
    assert_eq!(model.totals, totals);
    assert!(model.vat_notes.is_empty());
    let terms = Terms {
        heading: "Betalen".into(),
        rows: vec![
            meta(Some("Bedrag"), "€ 1.234,56"),
            meta(Some("Vóór"), "1 april 2026"),
            meta(Some("IBAN"), GROUPED),
            meta(Some("T.n.v."), "Seller Test BV"),
            meta(Some("Kenmerk"), "F-2026-0001"),
        ],
        text: None,
    };
    assert_eq!(model.terms, terms);
    assert_eq!(model.acceptance, None);
    assert_eq!(model.notes.as_deref(), Some("Bedankt.\nTot ziens."));
    document.notes = Some(" \n ".into());
    document.buyer_reference = Some("  ".into());
    let blank = nl(&document);
    assert_eq!((blank.notes, blank.meta.len()), (None, 3));
    let footer = [
        "KvK 12345678".to_string(),
        "Btw NL000000000B01".into(),
        format!("IBAN {GROUPED}"),
        "BIC ZZZZDEFF".into(),
    ];
    assert_eq!(model.footer, footer.to_vec());
    assert_eq!(model.page_label, "Pagina {page} van {pages}");
}

#[test]
fn e5_english_invoice_model() {
    let mut document = invoice(Locale::En);
    document.lines[0].quantity = "2.50".into();
    let model = en(&document);
    assert_eq!(model.title, "Invoice");
    assert_eq!(model.meta[0], meta(Some("Invoice number"), "F-2026-0001"));
    assert_eq!(model.meta[1], meta(Some("Invoice date"), "2 March 2026"));
    assert_eq!(model.meta[2], meta(Some("Due date"), "1 April 2026"));
    assert_eq!(model.lines[0].quantity, "2.5 hour");
    assert_eq!(model.lines[0].amount, "€600.00");
    let headers = ["#", "Description", "Qty", "Price", "VAT", "Amount"];
    assert_eq!(model.headers.to_vec(), strings(&headers));
    assert_eq!(model.totals[1], plain("VAT 21% on €900.00", "€189.00"));
    assert_eq!(
        model.totals[3],
        total("Total", "€1,234.56", TotalKind::Total)
    );
    let labels: Vec<_> = model
        .terms
        .rows
        .iter()
        .map(|row| row.label.clone().unwrap())
        .collect();
    assert_eq!(
        labels,
        ["Amount", "Due by", "IBAN", "Account name", "Reference"]
    );
    assert_eq!(model.terms.heading, "Payment");
    assert_eq!(model.terms.rows[0].value, "€1,234.56");
    assert_eq!(model.footer[0], "CoC 12345678");
    assert_eq!(model.footer[1], "VAT NL000000000B01");
    assert_eq!(
        model.optional_heading,
        "Optional · not included in the total"
    );
    assert_eq!(model.page_label, "Page {page} of {pages}");
}

#[test]
fn r6_r9_draft_quote_has_a_mark_no_number_and_separate_optional_lines() {
    let mut document = invoice(Locale::Nl);
    document.kind = documents::DocumentKind::Quote;
    document.status = documents::DocumentStatus::Draft;
    document.issue_date = None;
    document.due_date = None;
    document.open_total = None;
    document.lines[1].optional = true;
    document.optional_lines_net = "300.00".into();
    let model = nl(&document);
    assert_eq!(model.title, "Offerte");
    assert_eq!(model.draft_mark.as_deref(), Some("CONCEPT"));
    assert_eq!(model.number, None);
    assert!(model.meta.is_empty());
    let titles: Vec<_> = model
        .lines
        .iter()
        .map(|line| (line.position.clone(), line.title.clone()))
        .collect();
    let expected = [
        (Some("1".to_string()), "Ontwerp werkzaamheden".to_string()),
        (Some("2".to_string()), "Boeken".to_string()),
    ];
    assert_eq!(titles, expected);
    assert_eq!(model.optional_lines.len(), 1);
    let optional = &model.optional_lines[0];
    assert_eq!(
        (optional.position.clone(), optional.title.as_str()),
        (None, "Advies")
    );
    assert_eq!(optional.amount, "€ 300,00");
    let last = model.totals.last().unwrap();
    assert_eq!(
        last,
        &total(
            "Optionele regels, niet inbegrepen",
            "€ 300,00",
            TotalKind::Note
        )
    );
    let terms = Terms {
        heading: "Voorwaarden".into(),
        rows: Vec::new(),
        text: None,
    };
    assert_eq!(model.terms, terms);
    let accept = Acceptance {
        heading: "Akkoord".into(),
        text: "Voor akkoord: naam, datum en handtekening".into(),
        name: "Naam en datum".into(),
        signature: "Handtekening".into(),
    };
    assert_eq!(model.acceptance, Some(accept));
    document.valid_until = Some("2026-04-01".into());
    let model = nl(&document);
    assert_eq!(model.meta, vec![meta(Some("Geldig tot"), "1 april 2026")]);
    assert_eq!(
        model.terms.text.as_deref(),
        Some("Geldig tot en met 1 april 2026")
    );
    let model = en(&document);
    assert_eq!(model.title, "Quote");
    assert_eq!(model.draft_mark.as_deref(), Some("DRAFT"));
    assert_eq!(model.terms.heading, "Terms");
    assert_eq!(
        model.terms.text.as_deref(),
        Some("Valid until 1 April 2026")
    );
    let accept = model.acceptance.unwrap();
    let texts = [accept.heading, accept.text, accept.name, accept.signature];
    let english = [
        "Acceptance",
        "For acceptance: name, date and signature",
        "Name and date",
        "Signature",
    ];
    assert_eq!(texts, english);
    document.status = documents::DocumentStatus::Sent;
    document.open_total = Some("1.00".into());
    let model = nl(&document);
    assert_eq!(model.draft_mark, None);
    assert_eq!(model.meta[0], meta(Some("Offertenummer"), "F-2026-0001"));
    assert_eq!(model.totals.len(), 5);
    document.kind = documents::DocumentKind::Invoice;
    document.open_total = None;
    let invoice = nl(&document);
    assert_eq!((invoice.totals.len(), invoice.optional_lines.len()), (4, 1));
    assert_eq!(invoice.acceptance, None);
}

#[test]
fn vat_categories_have_their_notes() {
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
    assert_eq!(model.buyer_vat.as_deref(), Some("Btw-nr. BE0000000001"));
    assert_eq!(model.buyer_block.len(), 3);
    let model = build(&document, &parties, Locale::En).unwrap();
    assert_eq!(model.lines[0].vat, "n/a");
    assert_eq!(model.buyer_vat.as_deref(), Some("VAT no. BE0000000001"));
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
fn e7_credit_note_refers_to_its_invoice_and_keeps_negative_amounts() {
    let mut document = credit_note();
    document.open_total = Some("5.00".into());
    let model = nl(&document);
    assert_eq!(model.title, "Creditnota");
    let reference = "Creditnota voor factuur F-2026-0001 van 2 maart 2026";
    let expected = vec![
        meta(Some("Creditnotanummer"), "F-2026-0002"),
        meta(Some("Datum"), "2 maart 2026"),
        meta(None, reference),
    ];
    assert_eq!(model.meta, expected);
    assert_eq!(model.lines[0].quantity, "-1 uur");
    assert_eq!(model.lines[0].amount, "-€ 100,00");
    assert_eq!(model.totals.len(), 3);
    assert_eq!(
        model.totals[2],
        total("Totaal", "-€ 121,00", TotalKind::Total)
    );
    let settled = "Het bedrag wordt verrekend of teruggestort.";
    let terms = Terms {
        heading: "Betalen".into(),
        rows: Vec::new(),
        text: Some(settled.into()),
    };
    assert_eq!(model.terms, terms);
    let model = en(&document);
    let reference = "Credit note for invoice F-2026-0001 of 2 March 2026";
    assert_eq!(model.meta[2], meta(None, reference));
    assert_eq!(
        model.meta[0],
        meta(Some("Credit note number"), "F-2026-0002")
    );
    assert_eq!(model.meta[1], meta(Some("Date"), "2 March 2026"));
    let settled = "The amount will be settled or refunded.";
    assert_eq!(model.terms.text.as_deref(), Some(settled));
    assert_eq!(model.title, "Credit note");
    if let Some(related) = document.related.as_mut() {
        related.issue_date = None;
    }
    let model = nl(&document);
    assert_eq!(
        model.meta[2],
        meta(None, "Creditnota voor factuur F-2026-0001")
    );
    document.related = None;
    assert_eq!(nl(&document).meta.len(), 2);
    let mut invoice = invoice(Locale::Nl);
    invoice.related = credit_note().related;
    assert_eq!(nl(&invoice).meta.len(), 3);
}

#[test]
fn imported_source_totals_are_authoritative() {
    let mut document = invoice(Locale::Nl);
    document.status = documents::DocumentStatus::Imported;
    document.open_total = None;
    document.source_totals = Some(DocumentSourceTotals {
        tax_exclusive: "1033.50".into(),
        vat_total: "201.00".into(),
        payable: "1234.50".into(),
    });
    let model = nl(&document);
    let expected = vec![
        plain("Totaal excl. btw", "€ 1.033,50"),
        plain("Btw totaal", "€ 201,00"),
        total("Totaal", "€ 1.234,50", TotalKind::Total),
    ];
    assert_eq!(model.totals, expected);
    assert_eq!(model.terms.rows[0], meta(Some("Bedrag"), "€ 1.234,50"));
    let model = en(&document);
    assert_eq!(model.totals[0], plain("Total excl. VAT", "€1,033.50"));
    assert_eq!(model.totals[1], plain("VAT total", "€201.00"));
    document.source_totals = None;
    assert_eq!(
        nl(&document).terms.rows[0],
        meta(Some("Bedrag"), "€ 1.234,56")
    );
}
