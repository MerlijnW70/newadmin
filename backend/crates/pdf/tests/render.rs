#![cfg(test)]

use documents::{
    BuyerSnapshot, Document, DocumentLine, DocumentTotals, LineTier, LineVat, RelatedDocument,
    SellerSnapshot, SnapshotAddress, TierMode, Unit, VatBreakdown,
};
use kernel::Locale;
use pdf::build::Kind;
use pdf::model::TotalRow;
use pdf::theme::{GREY, Rgb};
use pdf::{Parties, PdfTheme, build, document_pdf, file_name, safe_name};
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
        id: Uuid::from_u128(position as u128 + 100),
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
        kind: "invoice".into(),
        status: "issued".into(),
        client_id: Uuid::from_u128(2),
        locale,
        currency: "EUR".into(),
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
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
        rest = &rest[found.unwrap() + part.len()..];
    }
}

#[test]
fn e1_dutch_invoice_text_comes_back_in_order() {
    let file = document_pdf(
        &invoice(Locale::Nl),
        &parties("Koper Test BV"),
        Locale::Nl,
        &PdfTheme::default(),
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
            "Factuur",
            "F-2026-0001",
            "Koper Test BV",
            "Ontwerp werkzaamheden",
            "€ 1.234,56",
            "Gelieve € 1.234,56",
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
    )
    .unwrap();
    let (_, text) = extract(&file.bytes);
    for part in [
        "Invoice",
        "2 March 2026",
        "Payment of €1,234.56",
        "hour",
        "Page 1 of 1",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!(!text.contains("Factuur"));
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
    )
    .unwrap();
    assert!(file.text_substituted);
    let (_, text) = extract(&file.bytes);
    assert!(text.contains("Lukasz Walesa"), "{text}");
}

#[test]
fn e5_credit_note_text_shows_the_reference_and_negative_amounts() {
    let mut document = invoice(Locale::Nl);
    document.kind = "credit_note".into();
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
        kind: "invoice".into(),
        number: Some("F-2026-0001".into()),
        issue_date: Some("2026-03-02".into()),
        relation: "credits".into(),
    });
    let file = document_pdf(
        &document,
        &parties("Koper Test BV"),
        Locale::Nl,
        &PdfTheme::default(),
    )
    .unwrap();
    let (_, text) = extract(&file.bytes);
    let parts = [
        "Creditnota",
        "Creditnota voor factuur F-2026-0001 van 2 maart 2026",
        "-1",
        "-€ 100,00",
        "-€ 121,00",
        "Het bedrag wordt verrekend of teruggestort.",
    ];
    in_order(&text, &parts);
}

#[test]
fn identical_input_gives_identical_bytes_with_fixed_info() {
    let render = |theme: &PdfTheme| {
        let document = invoice(Locale::Nl);
        document_pdf(&document, &parties("Koper Test BV"), Locale::Nl, theme)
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
        "/F2 20 Tf",
        "/F1 9.5 Tf",
        "0.45 0.45 0.45 rg",
        "0.45 0.45 0.45 RG\n0.6 w",
        "0 0 0 rg",
    ];
    for needle in needles {
        assert!(raw.contains(needle), "{needle} in {raw}");
    }
    assert!(!raw.contains("CreationDate") && !raw.contains("ModDate"));
    let mut long = invoice(Locale::Nl);
    long.lines = (0..120)
        .map(|n| line(n, &format!("Regel {n}"), "1", "1.00", 2100))
        .collect();
    let long = document_pdf(&long, &parties("Koper Test BV"), Locale::Nl, &theme).unwrap();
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
    document.status = "draft".into();
    assert_eq!(file_name(&document, Locale::Nl), "concept-abcdef12.pdf");
    assert_eq!(file_name(&document, Locale::En), "draft-abcdef12.pdf");
    document.status = "issued".into();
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

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

fn total(label: &str, amount: &str, strong: bool) -> TotalRow {
    TotalRow {
        label: label.into(),
        amount: amount.into(),
        strong,
    }
}

fn en(document: &Document) -> pdf::PdfModel {
    build(document, &parties("Buyer Test Ltd"), Locale::En).unwrap()
}

fn nl(document: &Document) -> pdf::PdfModel {
    build(document, &parties("Koper Test BV"), Locale::Nl).unwrap()
}

#[test]
fn discounts_tiers_and_descriptions_show_as_stored() {
    let mut document = invoice(Locale::Nl);
    document.discount_basis_points = Some(550);
    document.totals.allowance_total = "56.84".into();
    document.lines[0].description = "Eerste regel\nTweede regel".into();
    document.lines[1].tiers = vec![LineTier {
        from_quantity: "3".into(),
        unit_price: "90.00".into(),
    }];
    document.lines[1].effective_unit_price = "90.00".into();
    document.lines[2].kind = "discount".into();
    document.lines[2].unit_price = "-10.00".into();
    document.lines[2].effective_unit_price = "-10.00".into();
    document.lines[2].net = "-10.00".into();
    let model = nl(&document);
    assert_eq!(model.totals[1], total("Korting 5,5%", "-€ 56,84", false));
    assert_eq!(model.lines[0].description, "Eerste regel\nTweede regel");
    assert_eq!(model.lines[1].unit_price, "€ 90,00");
    assert_eq!(model.lines[2].unit_price, "-€ 10,00");
    assert_eq!(model.lines[2].amount, "-€ 10,00");
    assert_eq!(en(&document).totals[1].label, "Discount 5.5%");
    document.discount_basis_points = Some(0);
    assert_eq!(nl(&document).totals[1].label, "Btw 21% over € 900,00");
}

#[test]
fn addresses_show_what_is_present() {
    let mut parties = parties("Koper Test BV");
    parties.buyer.address = SnapshotAddress {
        street: None,
        postal_code: None,
        city: Some("Brussel".into()),
        country_code: "BE".into(),
    };
    parties.seller.address.postal_code = None;
    parties.seller.address.street = None;
    parties.seller.coc_number = None;
    parties.seller.vat_number = None;
    parties.seller.iban = None;
    parties.seller.bic = None;
    parties.seller.phone = Some("+31 000 000000".into());
    parties.seller.website = Some("seller.test".into());
    let model = build(&invoice(Locale::Nl), &parties, Locale::Nl).unwrap();
    assert_eq!(
        model.buyer_block,
        strings(&["Koper Test BV", "Brussel", "BE"])
    );
    assert_eq!(model.seller_block, strings(&["Seller Test BV", "Teststad"]));
    let footer = ["info@seller.test", "+31 000 000000", "seller.test"];
    assert_eq!(model.footer, strings(&footer));
    parties.seller.address.city = None;
    let model = build(&invoice(Locale::Nl), &parties, Locale::Nl).unwrap();
    assert_eq!(model.seller_block, strings(&["Seller Test BV"]));
}

#[test]
fn broken_documents_are_refused() {
    let mut document = invoice(Locale::Nl);
    document.kind = "receipt".into();
    assert_eq!(nl_error(&document), "internal");
    assert_eq!(Kind::of("receipt").unwrap_err().code(), "internal");
    assert_eq!(Kind::of("invoice").unwrap(), Kind::Invoice);
    assert_eq!(Kind::of("credit_note").unwrap(), Kind::CreditNote);
    assert_eq!(Kind::of("quote").unwrap(), Kind::Quote);
    let mut document = invoice(Locale::Nl);
    document.issue_date = Some("2026-02-30x".into());
    assert_eq!(nl_error(&document), "internal");
    let mut document = invoice(Locale::Nl);
    document.totals.payable = "lots".into();
    assert_eq!(nl_error(&document), "internal");
}

fn nl_error(document: &Document) -> &'static str {
    build(document, &parties("Koper Test BV"), Locale::Nl)
        .unwrap_err()
        .code()
        .as_str()
}

#[test]
fn draft_invoices_leave_out_the_number_and_missing_parts_of_the_payment() {
    let mut document = invoice(Locale::Nl);
    document.status = "draft".into();
    document.due_date = None;
    let mut parties = parties("Koper Test BV");
    parties.seller.iban = None;
    let model = build(&document, &parties, Locale::Nl).unwrap();
    assert_eq!(
        model.payment.as_deref(),
        Some("Gelieve € 1.234,56 over te maken.")
    );
    assert_eq!(model.number, None);
}
