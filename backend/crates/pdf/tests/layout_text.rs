#![cfg(test)]

use documents::{
    BuyerSnapshot, Document, DocumentLine, DocumentTotals, LinePeriod, LineTier, LineVat,
    SellerSnapshot, SnapshotAddress, TierMode, Unit,
};
use kernel::Locale;
use layout_model::{CLOSE, find, meta, model, one, row};
use pdf::Branding;
use pdf::build::{build, details, period_text};
use pdf::labels::{TEXTS, Text, UNITS, fill, unit_label};
use pdf::layout::{Layout, layout};
use pdf::model::{Acceptance, LineRow, Parties, PdfModel};
use pdf::text::{encode, substitute, units, width, winansi, wrap};
use pdf::theme::{BaseFont, PdfTheme};
use uuid::Uuid;

#[path = "support/layout_model.rs"]
pub mod layout_model;

fn laid(model: &PdfModel) -> Layout {
    layout(model, &PdfTheme::default(), &Branding::default())
}

fn acceptance(heading: &str, text: &str, name: &str, signature: &str) -> Acceptance {
    Acceptance {
        heading: heading.into(),
        text: text.into(),
        name: name.into(),
        signature: signature.into(),
    }
}

#[test]
fn widths_use_the_afm_metrics() {
    assert!((width("Hello", BaseFont::Helvetica, 10.0) - 22.78).abs() < CLOSE);
    assert!((width("Hello", BaseFont::HelveticaBold, 10.0) - 24.45).abs() < CLOSE);
    assert_eq!(units("A B", BaseFont::Helvetica), 1612);
    assert_eq!(units("€é", BaseFont::Helvetica), 1112);
    assert_eq!(units("ÿ~", BaseFont::HelveticaBold), 1140);
    assert_eq!(units("ł", BaseFont::Helvetica), 556);
    assert_eq!(units("ł", BaseFont::HelveticaBold), 611);
    assert_eq!(units("", BaseFont::Helvetica), 0);
}

#[test]
fn text_wraps_by_word_and_breaks_long_words() {
    let font = BaseFont::Helvetica;
    let max = width("aaa bbb", font, 10.0);
    assert_eq!(wrap("aaa bbb ccc", font, 10.0, max), ["aaa bbb", "ccc"]);
    assert_eq!(wrap("aaa  bbb", font, 10.0, max), ["aaa bbb"]);
    assert_eq!(
        wrap("one\n\ntwo\r\nthree", font, 10.0, max),
        ["one", "", "two", "three"]
    );
    let narrow = width("WWWWW", font, 10.0);
    let word = format!("x{}", "W".repeat(30));
    let pieces = wrap(&word, font, 10.0, narrow);
    let mut expected = vec!["xWWWW".to_string()];
    expected.extend(std::iter::repeat_n("WWWWW".to_string(), 5));
    expected.push("W".into());
    assert_eq!(pieces, expected);
    assert_eq!(
        wrap("ab WWWWWWW", font, 10.0, narrow),
        ["ab", "WWWWW", "WW"]
    );
    assert_eq!(wrap("WW", font, 10.0, 1.0), ["W", "W"]);
}

#[test]
fn characters_outside_winansi_are_replaced() {
    assert_eq!(substitute("Łódź ł"), ("Lódz l".to_string(), true));
    assert_eq!(substitute("Café €\n\r"), ("Café €\n\r".to_string(), false));
    assert_eq!(substitute("e\u{301}"), ("e".to_string(), true));
    let pairs: Vec<char> = "✓?ĳ?ĸ?ȘSțtſsĀAůuıiŊ?\t?ŒŒ".chars().collect();
    for pair in pairs.chunks(2) {
        assert_eq!(substitute(&pair[0].to_string()).0, pair[1].to_string());
    }
    assert_eq!(encode("€é A~"), [0x80, 0xE9, 0x20, 0x41, 0x7E]);
    assert_eq!(encode("✓"), [b'?']);
    let codes = [0x80, 0x82, 0x9F, 0x9A, 0x97, 0xA0, 0xFF, 0x20];
    for (c, code) in "€‚Ÿš—\u{a0}ÿ ".chars().zip(codes) {
        assert_eq!(winansi(c), Some(code), "{c}");
    }
    let outside = ['\u{7f}', '\u{9f}', '\u{1f}', 'ł', '\u{100}'];
    assert!(outside.into_iter().all(|c| winansi(c).is_none()));
}

#[test]
fn layout_reports_every_substitution() {
    let changes: [fn(&mut PdfModel); 31] = [
        |model| model.wordmark = "ł".into(),
        |model| model.sender[1] = "ł".into(),
        |model| model.return_line[0] = "ł".into(),
        |model| model.buyer_block[0] = "Łukasz".into(),
        |model| model.buyer_vat = Some("ł".into()),
        |model| model.meta[0].label = Some("Data ł".into()),
        |model| model.meta[0].value = "ł".into(),
        |model| model.meta.push(meta(None, "ł")),
        |model| model.title = "ł".into(),
        |model| model.draft_mark = Some("ł".into()),
        |model| model.subject = Some("ł".into()),
        |model| model.intro = Some("ł".into()),
        |model| model.headers[5] = "Kwota ł".into(),
        |model| model.lines[0].position = Some("ł".into()),
        |model| model.lines[0].title = "ł".into(),
        |model| model.lines[0].details[0] = "ł".into(),
        |model| model.lines[0].quantity = "ł".into(),
        |model| model.lines[0].amount = "ł".into(),
        |model| {
            model.optional_lines = vec![LineRow {
                title: "ł".into(),
                ..row(1)
            }]
        },
        |model| {
            model.optional_heading = "ł".into();
            model.optional_lines = vec![row(1)];
        },
        |model| model.totals[0].label = "ł".into(),
        |model| model.totals[2].amount = "ł".into(),
        |model| model.terms.heading = "ł".into(),
        |model| model.terms.rows[0].label = Some("ł".into()),
        |model| model.terms.rows[0].value = "ł".into(),
        |model| model.terms.text = Some("ł".into()),
        |model| model.vat_notes = vec!["ł".into()],
        |model| model.notes = Some("ł".into()),
        |model| model.acceptance = Some(acceptance("ł", "b", "c", "d")),
        |model| model.footer[0] = "ł".into(),
        |model| model.page_label = "ł {page}".into(),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = model(1);
        assert!(!laid(&changed).substituted);
        change(&mut changed);
        assert!(laid(&changed).substituted, "{index}");
    }
    let parts: [fn(&str) -> Acceptance; 4] = [
        |text| acceptance(text, "b", "c", "d"),
        |text| acceptance("a", text, "c", "d"),
        |text| acceptance("a", "b", text, "d"),
        |text| acceptance("a", "b", "c", text),
    ];
    for (index, part) in parts.into_iter().enumerate() {
        let mut changed = model(1);
        changed.acceptance = Some(part("a"));
        assert!(!laid(&changed).substituted, "{index}");
        changed.acceptance = Some(part("ł"));
        assert!(laid(&changed).substituted, "{index}");
    }
    let mut running = model(60);
    running.number = Some("ł".into());
    assert!(laid(&running).substituted);
    running.number = Some("F-1".into());
    assert!(!laid(&running).substituted);
    let mut buyer = model(1);
    buyer.buyer_block[0] = "Łukasz Wałęsa".into();
    let laid = laid(&buyer);
    assert_eq!(one(&laid, "Lukasz Walesa").1.font, BaseFont::HelveticaBold);
}

#[test]
fn every_text_and_unit_has_a_dutch_and_english_label() {
    assert_eq!(Text::ALL.len(), TEXTS.len());
    for (text, (key, dutch, english)) in Text::ALL.into_iter().zip(TEXTS) {
        assert_eq!(text.key(), key);
        assert_eq!(text.text(Locale::Nl), dutch);
        assert_eq!(text.text(Locale::En), english);
        assert!(key.starts_with("pdf.") && !dutch.is_empty() && !english.is_empty());
    }
    let keys: std::collections::BTreeSet<_> = TEXTS.iter().map(|(key, ..)| key).collect();
    assert_eq!(keys.len(), TEXTS.len());
    let units: Vec<Unit> = UNITS.iter().map(|(unit, ..)| *unit).collect();
    assert_eq!(units, Unit::ALL.to_vec());
    for (unit, dutch, english) in UNITS {
        assert_eq!(unit_label(unit, Locale::Nl), dutch);
        assert_eq!(unit_label(unit, Locale::En), english);
    }
    let values = [("a", "{b}"), ("b", "x")];
    assert_eq!(fill("{a}-{b}-{c}-{", &values), "{b}-x-{c}-{");
    assert_eq!(
        Text::Page.fill(Locale::En, &[("page", "1"), ("pages", "2")]),
        "Page 1 of 2"
    );
}

#[test]
fn cells_and_total_labels_wrap_inside_their_room() {
    let mut long = model(1);
    long.lines[0].title = "W".repeat(30);
    long.lines[0].details = vec!["W".repeat(32)];
    long.totals[0].label = "W".repeat(40);
    let laid = laid(&long);
    for (text, count) in [("W".repeat(28), 1), ("W".repeat(2), 1), ("W".repeat(20), 2)] {
        assert_eq!(find(&laid, &text).len(), count, "{text}");
    }
    let detail: Vec<usize> = layout_model::runs(&laid, 0)
        .into_iter()
        .filter(|run| run.size == 8.0 && run.text.starts_with('W'))
        .map(|run| run.text.len())
        .collect();
    assert_eq!(detail, [31, 1]);
}

#[test]
fn renderer_inconsistencies_are_internal_errors() {
    assert_eq!(
        pdf::format::inconsistent("kind"),
        kernel::AppError::Internal("pdf_inconsistent: kind".into())
    );
}

fn address() -> SnapshotAddress {
    SnapshotAddress {
        street: None,
        postal_code: None,
        city: None,
        country_code: "NL".into(),
    }
}

fn parties() -> Parties {
    Parties {
        seller: SellerSnapshot {
            legal_name: "Seller Test BV".into(),
            address: address(),
            vat_number: None,
            coc_number: None,
            iban: None,
            bic: None,
            email: None,
            phone: None,
            website: None,
        },
        buyer: BuyerSnapshot {
            name: "Koper Test BV".into(),
            kind: "company".into(),
            address: address(),
            vat_number: None,
            coc_number: None,
            email: Some("koper@example.com".into()),
        },
    }
}

fn tier(from_quantity: &str, unit_price: &str) -> LineTier {
    LineTier {
        from_quantity: from_quantity.into(),
        unit_price: unit_price.into(),
    }
}

fn flyers() -> DocumentLine {
    DocumentLine {
        id: Uuid::from_u128(1),
        position: 1,
        description: "Flyers".into(),
        quantity: "1000".into(),
        unit: Unit::Sheet,
        unit_price: "135".into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
        net: "135.00".into(),
        kind: "item".into(),
        optional: false,
        tiers: vec![tier("500", "95"), tier("1000", "135"), tier("2500", "195")],
        effective_unit_price: "0.135".into(),
        next_tier: Some(tier("2500", "195")),
        details: Some("Full colour, both sides".into()),
        period: Some(LinePeriod {
            start: "2026-03-01".into(),
            end: Some("2026-03-31".into()),
            label: Some("Periode".into()),
        }),
        tier_mode: TierMode::Package,
    }
}

fn quote(lines: Vec<DocumentLine>) -> Document {
    let money = |value: &str| value.to_string();
    Document {
        id: Uuid::from_u128(9),
        kind: documents::DocumentKind::Quote,
        status: documents::DocumentStatus::Draft,
        client_id: Uuid::from_u128(2),
        locale: Locale::Nl,
        currency: "EUR".into(),
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: None,
        intro: None,
        lines,
        totals: DocumentTotals {
            lines_net: money("135.00"),
            allowance_total: money("0.00"),
            tax_exclusive: money("135.00"),
            vat_total: money("28.35"),
            payable: money("163.35"),
            breakdown: Vec::new(),
        },
        source_totals: None,
        optional_lines_net: money("0.00"),
        number: None,
        issue_date: None,
        due_date: None,
        valid_until: None,
        issued_at: None,
        seller: None,
        buyer: None,
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: None,
        converted_to: None,
        acceptance: None,
        created_at: "2026-03-01T09:00:00.000000Z".into(),
        updated_at: "2026-03-01T09:00:00.000000Z".into(),
        version: 1,
    }
}

#[test]
fn details_and_the_period_print_under_the_description() {
    let built = build(&quote(vec![flyers()]), &parties(), Locale::Nl).unwrap();
    let row = &built.lines[0];
    assert_eq!(row.title, "Flyers");
    let period = "Periode 1 maart 2026 – 31 maart 2026";
    assert_eq!(row.details, ["Full colour, both sides", period]);
    let laid = laid(&built);
    let texts = [
        "Flyers",
        "Full colour, both sides",
        "Periode 1 maart 2026 – 31 maart 2026",
    ];
    for text in texts {
        assert_eq!(find(&laid, text).len(), 1, "{text}");
    }
    assert!(!laid.substituted);
}

#[test]
fn a_package_line_prints_its_quantity_unit_and_package_price() {
    let built = build(&quote(vec![flyers()]), &parties(), Locale::Nl).unwrap();
    let row = &built.lines[0];
    let printed = [&row.quantity, &row.unit_price, &row.amount];
    assert_eq!(printed, ["1.000 vel", "€ 135,00", "€ 135,00"]);
    assert_eq!(row.position.as_deref(), Some("1"));
    let mut unit = flyers();
    unit.tier_mode = TierMode::Unit;
    let built = build(&quote(vec![unit]), &parties(), Locale::En).unwrap();
    let row = &built.lines[0];
    assert_eq!([&row.quantity, &row.unit_price], ["1,000 sheet", "€0.135"]);
}

#[test]
fn a_period_prints_with_or_without_label_and_end() {
    let period = |end: Option<&str>, label: Option<&str>| LinePeriod {
        start: "2026-03-05".into(),
        end: end.map(String::from),
        label: label.map(String::from),
    };
    let cases = [
        (period(None, None), Locale::En, "5 March 2026"),
        (
            period(None, Some("Leverdatum")),
            Locale::Nl,
            "Leverdatum 5 maart 2026",
        ),
        (
            period(Some("2026-04-01"), None),
            Locale::En,
            "5 March 2026 – 1 April 2026",
        ),
    ];
    for (period, locale, expected) in cases {
        assert_eq!(period_text(&period, locale).unwrap(), expected);
    }
    let broken = period(Some("2026-13-01"), None);
    assert_eq!(
        period_text(&broken, Locale::En).unwrap_err().code(),
        "internal"
    );
    let mut plain = flyers();
    plain.details = None;
    plain.period = None;
    let built = build(&quote(vec![plain]), &parties(), Locale::Nl).unwrap();
    assert_eq!(
        (built.lines[0].title.as_str(), built.lines[0].details.len()),
        ("Flyers", 0)
    );
    let mut lines = flyers();
    lines.description = "Eerste regel\nTweede regel".into();
    lines.details = Some(" \n ".into());
    let (title, rest) = details(&lines, Locale::Nl).unwrap();
    assert_eq!(title, "Eerste regel");
    assert_eq!(
        rest,
        ["Tweede regel", "Periode 1 maart 2026 – 31 maart 2026"]
    );
    lines.description = String::new();
    assert_eq!(details(&lines, Locale::Nl).unwrap().0, "");
    lines.period = Some(LinePeriod {
        start: "x".into(),
        end: None,
        label: None,
    });
    assert_eq!(details(&lines, Locale::Nl).unwrap_err().code(), "internal");
}

#[test]
fn a_draft_prints_its_subject_and_intro_once_on_the_first_page() {
    let mut document = quote(vec![flyers()]);
    document.subject = Some("Huisstijl najaar".into());
    document.intro = Some("Regel één\nRegel twee".into());
    let built = build(&document, &parties(), Locale::Nl).unwrap();
    assert_eq!(built.subject.as_deref(), Some("Huisstijl najaar"));
    assert_eq!(built.intro.as_deref(), Some("Regel één\nRegel twee"));
    let laid = laid(&built);
    assert_eq!(one(&laid, "CONCEPT").0, 0);
    for text in ["Huisstijl najaar", "Regel één", "Regel twee"] {
        assert_eq!(one(&laid, text).0, 0, "{text}");
    }
    assert!(one(&laid, "Regel één").1.y > one(&laid, "Regel twee").1.y);
    document.subject = Some(" \t".into());
    document.intro = Some("\n ".into());
    let blank = build(&document, &parties(), Locale::Nl).unwrap();
    assert_eq!((blank.subject, blank.intro), (None, None));
    document.subject = None;
    document.intro = None;
    let none = build(&document, &parties(), Locale::Nl).unwrap();
    assert_eq!((none.subject, none.intro), (None, None));
}
