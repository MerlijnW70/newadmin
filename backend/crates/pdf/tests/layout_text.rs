#![cfg(test)]

use documents::Unit;
use kernel::Locale;
use layout_model::{CLOSE, find, model, one};
use pdf::format;
use pdf::labels::{TEXTS, Text, UNITS, fill, unit_label};
use pdf::layout::layout;
use pdf::model::PdfModel;
use pdf::text::{encode, substitute, units, width, winansi, wrap};
use pdf::theme::{BaseFont, PdfTheme};

#[path = "support/layout_model.rs"]
pub mod layout_model;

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
fn e7_layout_reports_every_substitution() {
    let changes: [fn(&mut PdfModel); 9] = [
        |model| model.buyer_block[0] = "Łukasz".into(),
        |model| model.headers[5] = "Kwota ł".into(),
        |model| model.meta[0].label = Some("Data ł".into()),
        |model| model.meta[0].value = "ł".into(),
        |model| model.totals[2].amount = "ł".into(),
        |model| model.footer[0] = "ł".into(),
        |model| model.page_label = "ł {page}".into(),
        |model| model.lines[0].marker = Some("ł".into()),
        |model| model.title = "ł".into(),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = model(1);
        change(&mut changed);
        assert!(
            layout(&changed, &PdfTheme::default()).substituted,
            "{index}"
        );
    }
    let mut buyer = model(1);
    buyer.buyer_block[0] = "Łukasz Wałęsa".into();
    let laid = layout(&buyer, &PdfTheme::default());
    assert_eq!(one(&laid, "Lukasz Walesa").1.font, BaseFont::HelveticaBold);
}

#[test]
fn money_dates_quantities_and_percentages_follow_the_locale() {
    let money = [
        ("1234.56", "€ 1.234,56", "€1,234.56"),
        ("-1234.56", "-€ 1.234,56", "-€1,234.56"),
        ("0", "€ 0,00", "€0.00"),
        ("-0.001", "€ 0,00", "€0.00"),
        ("0.005", "€ 0,01", "€0.01"),
        ("999", "€ 999,00", "€999.00"),
        ("1000", "€ 1.000,00", "€1,000.00"),
        ("1234567.8", "€ 1.234.567,80", "€1,234,567.80"),
    ];
    for (amount, dutch, english) in money {
        assert_eq!(format::money(amount, Locale::Nl).unwrap(), dutch);
        assert_eq!(format::money(amount, Locale::En).unwrap(), english);
    }
    assert_eq!(
        format::money("x", Locale::Nl).unwrap_err().code(),
        "internal"
    );
    assert_eq!(
        format::date("2026-03-02", Locale::Nl).unwrap(),
        "2 maart 2026"
    );
    assert_eq!(
        format::date("2026-03-02", Locale::En).unwrap(),
        "2 March 2026"
    );
    for (index, (dutch, english)) in format::MONTHS.iter().enumerate() {
        let iso = format!("2026-{:02}-31", index + 1);
        let shown = |locale| format::date(&iso, locale).unwrap();
        assert_eq!(shown(Locale::Nl), format!("31 {dutch} 2026"));
        assert_eq!(shown(Locale::En), format!("31 {english} 2026"));
    }
    for bad in [
        "2026-13-01",
        "2026-00-01",
        "2026-03-32",
        "2026-03-00",
        "x",
        "2026-03",
    ] {
        assert!(format::date(bad, Locale::Nl).is_err(), "{bad}");
    }
    let quantities = [
        ("2.000", "2", "2"),
        ("2.50", "2,5", "2.5"),
        ("-3", "-3", "-3"),
    ];
    for (value, dutch, english) in quantities {
        assert_eq!(format::quantity(value, Locale::Nl).unwrap(), dutch);
        assert_eq!(format::quantity(value, Locale::En).unwrap(), english);
    }
    assert!(format::quantity("two", Locale::Nl).is_err());
    let percents = [
        (2100, "21%", "21%"),
        (550, "5,5%", "5.5%"),
        (1205, "12,05%", "12.05%"),
    ];
    for (basis_points, dutch, english) in percents {
        assert_eq!(format::percent(basis_points, Locale::Nl), dutch);
        assert_eq!(format::percent(basis_points, Locale::En), english);
    }
    assert_eq!(format::percent(0, Locale::Nl), "0%");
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
    long.lines[0].description = "W".repeat(30);
    long.totals[0].label = "W".repeat(40);
    let laid = layout(&long, &PdfTheme::default());
    let lines = [
        "W".repeat(22),
        "W".repeat(8),
        "W".repeat(21),
        "W".repeat(19),
    ];
    assert!(lines.iter().all(|line| find(&laid, line).len() == 1));
}
