#![cfg(test)]

use documents::{
    BuyerSnapshot, Document, DocumentLine, DocumentTotals, LineVat, RelatedDocument,
    SellerSnapshot, SnapshotAddress, TierMode, Unit, VatBreakdown,
};
use kernel::Locale;
use pdf::theme::{GREY, Rgb};
use pdf::{Branding, Parties, PdfTheme, document_pdf, file_name, safe_name};
use uuid::Uuid;

const IBAN: &str = "DE89370400440532013000";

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
            iban: Some(IBAN.into()),
            bic: Some("ZZZZDEFF".into()),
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
        acceptance: None,
        created_at: "c".into(),
        updated_at: "u".into(),
        version: 2,
    }
}

fn extract(bytes: &[u8]) -> (usize, String) {
    let document = lopdf::Document::load_mem(bytes).unwrap();
    let pages: Vec<u32> = document.get_pages().keys().copied().collect();
    (pages.len(), document.extract_text(&pages).unwrap())
}

fn in_order(text: &str, expected: &[&str]) {
    let mut rest = text;
    for part in expected {
        let found = rest.find(part);
        assert!(found.is_some(), "{part:?} missing in order in {text}");
        rest = rest.get(found.unwrap() + part.len()..).unwrap();
    }
}

#[test]
fn e1_dutch_invoice_text_comes_back_in_order() {
    let file = document_pdf(
        &invoice(Locale::Nl),
        &parties("Koper Test BV"),
        Locale::Nl,
        &PdfTheme::default(),
        &Branding::default(),
    )
    .unwrap();
    assert!(file.bytes.starts_with(b"%PDF-"));
    assert_eq!(file.file_name, "F-2026-0001.pdf");
    assert!(!file.text_substituted);
    let (pages, text) = extract(&file.bytes);
    assert_eq!(pages, 1);
    in_order(
        &text,
        &[
            "Seller Test BV",
            "Koper Test BV",
            "Factuur",
            "F-2026-0001",
            "Ontwerp werkzaamheden",
            "BETALEN",
            "Bedrag",
            "€ 1.234,56",
            "DE89 3704 0044 0532 0130 00",
            "Totaal",
            "€ 1.234,56",
            "Pagina 1 van 1",
        ],
    );
    for part in [
        "2 maart 2026",
        "Btw 21%",
        "Btw 9%",
        "Pagina 1 van 1",
        "KvK 12345678",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

#[test]
fn e2_english_invoice_uses_english_texts() {
    let file = document_pdf(
        &invoice(Locale::En),
        &parties("Buyer Test Ltd"),
        Locale::En,
        &PdfTheme::default(),
        &Branding::default(),
    )
    .unwrap();
    let (_, text) = extract(&file.bytes);
    for part in [
        "Invoice",
        "2 March 2026",
        "Invoice number",
        "PAYMENT",
        "Amount",
        "Due by",
        "Account name",
        "€1,234.56",
        "2 hour",
        "Page 1 of 1",
        "CoC 12345678",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    for dutch in ["Factuur", "Pagina", "Betalen", "Bedrag"] {
        assert!(!text.contains(dutch), "{dutch}");
    }
}

#[test]
fn accented_text_survives_extraction() {
    let mut document = invoice(Locale::Nl);
    document.lines[0].description = "Café crème, één über".into();
    let file = document_pdf(
        &document,
        &parties("Brasserie Rüdesheim Ëmma"),
        Locale::Nl,
        &PdfTheme::default(),
        &Branding::default(),
    )
    .unwrap();
    assert!(!file.text_substituted);
    let (_, text) = extract(&file.bytes);
    assert!(text.contains("Café crème, één über"), "{text}");
    assert!(text.contains("Brasserie Rüdesheim Ëmma"), "{text}");
}

#[test]
fn e7_characters_outside_winansi_are_replaced() {
    let file = document_pdf(
        &invoice(Locale::Nl),
        &parties("Łukasz Wałęsa"),
        Locale::Nl,
        &PdfTheme::default(),
        &Branding::default(),
    )
    .unwrap();
    assert!(file.text_substituted);
    let (_, text) = extract(&file.bytes);
    assert!(text.contains("Lukasz Walesa"), "{text}");
}

#[test]
fn e5_credit_note_text_shows_the_reference_and_negative_amounts() {
    let mut document = invoice(Locale::Nl);
    document.kind = documents::DocumentKind::CreditNote;
    document.number = Some("F-2026-0002".into());
    document.due_date = None;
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
    let file = document_pdf(
        &document,
        &parties("Koper Test BV"),
        Locale::Nl,
        &PdfTheme::default(),
        &Branding::default(),
    )
    .unwrap();
    let (_, text) = extract(&file.bytes);
    let parts = [
        "Creditnota",
        "Creditnotanummer",
        "F-2026-0002",
        "Creditnota voor factuur F-2026-0001 van 2 maart 2026",
        "-1 uur",
        "-€ 100,00",
        "BETALEN",
        "Het bedrag wordt verrekend of teruggestort.",
        "Totaal",
        "-€ 121,00",
    ];
    in_order(&text, &parts);
}

#[test]
fn identical_input_gives_identical_bytes_with_fixed_info() {
    let render = |theme: &PdfTheme| {
        let document = invoice(Locale::Nl);
        document_pdf(
            &document,
            &parties("Koper Test BV"),
            Locale::Nl,
            theme,
            &Branding::default(),
        )
        .unwrap()
        .bytes
    };
    let theme = PdfTheme::default();
    let first = render(&theme);
    assert_eq!(first, render(&theme.clone()));
    let raw = String::from_utf8_lossy(&first);
    let needles = [
        "/Title (Factuur F-2026-0001)",
        "/Producer ()",
        "/BaseFont /Helvetica\n",
        "/BaseFont /Helvetica-Bold",
        "/Encoding /WinAnsiEncoding",
        "/MediaBox [0 0 595.28 841.89]",
        "/F2 22 Tf",
        "/F1 9.5 Tf",
        "0.45 0.45 0.45 rg",
        "0.88 0.88 0.88 RG\n0.5 w",
        "0 0 0 RG\n1.2 w",
        "0 0 0 rg\n0 838.89 595.28 3 re\nf",
        "/F2 12 Tf",
    ];
    for needle in needles {
        assert!(raw.contains(needle), "{needle} in {raw}");
    }
    assert!(!raw.contains("CreationDate") && !raw.contains("ModDate"));
    let mut long = invoice(Locale::Nl);
    long.lines = (0..120)
        .map(|n| line(n, &format!("Regel {n}"), "1", "1.00", 2100))
        .collect();
    let long = document_pdf(
        &long,
        &parties("Koper Test BV"),
        Locale::Nl,
        &theme,
        &Branding::default(),
    )
    .unwrap();
    let (pages, text) = extract(&long.bytes);
    assert!(pages > 2 && text.contains(&format!("Pagina {pages} van {pages}")));
    let mut accent = theme.clone();
    accent.colors.accent = Rgb {
        r: GREY.r,
        g: GREY.g,
        b: GREY.b / 2.0,
    };
    assert_ne!(render(&accent), first);
}

#[test]
fn file_names_are_numbers_or_short_draft_ids() {
    let mut document = invoice(Locale::Nl);
    document.number = Some("F/2026 0001".into());
    assert_eq!(file_name(&document, Locale::Nl), "F_2026_0001.pdf");
    document.status = documents::DocumentStatus::Draft;
    assert_eq!(file_name(&document, Locale::Nl), "concept-abcdef12.pdf");
    assert_eq!(file_name(&document, Locale::En), "draft-abcdef12.pdf");
    document.status = documents::DocumentStatus::Issued;
    document.number = None;
    assert_eq!(file_name(&document, Locale::En), "draft-abcdef12.pdf");
    assert_eq!(safe_name("A-b_c.1/\"é:"), "A-b_c.1____");
}

fn float_literal(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.windows(3).enumerate().any(|(index, window)| {
        let before = index.checked_sub(1).map(|at| bytes[at]);
        let starts = before.is_none_or(|byte| !byte.is_ascii_alphanumeric() && byte != b'_');
        starts && window[0].is_ascii_digit() && window[1] == b'.' && window[2].is_ascii_digit()
    })
}

#[test]
fn style_literals_live_only_in_the_theme() {
    let sources = [
        ("lib.rs", include_str!("../src/lib.rs")),
        ("model.rs", include_str!("../src/model.rs")),
        ("build.rs", include_str!("../src/build.rs")),
        ("labels.rs", include_str!("../src/labels.rs")),
        ("format.rs", include_str!("../src/format.rs")),
        ("layout.rs", include_str!("../src/layout.rs")),
        ("table.rs", include_str!("../src/table.rs")),
        ("text.rs", include_str!("../src/text.rs")),
        ("render.rs", include_str!("../src/render.rs")),
        ("head.rs", include_str!("../src/head.rs")),
        ("bottom.rs", include_str!("../src/bottom.rs")),
        ("rows.rs", include_str!("../src/rows.rs")),
        ("sums.rs", include_str!("../src/sums.rs")),
        ("units.rs", include_str!("../src/units.rs")),
    ];
    for (name, source) in sources {
        for line in source.lines() {
            assert!(!float_literal(line), "{name}: {line}");
            assert!(!line.contains("Rgb {"), "{name}: {line}");
            assert!(!line.contains("PageSize {"), "{name}: {line}");
            assert!(!line.contains("Sizes {"), "{name}: {line}");
            assert!(!line.contains("Margins {"), "{name}: {line}");
        }
    }
    let theme = include_str!("../src/theme.rs");
    assert!(theme.lines().any(float_literal));
    assert!(float_literal("x 0.45"));
    assert!(!float_literal("v1.2 a_1.5 F-2026.0001"));
}
