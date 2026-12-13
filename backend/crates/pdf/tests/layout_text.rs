#![cfg(test)]

use documents::Unit;
use kernel::Locale;
use layout_model::{CLOSE, find, model, one};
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

#[test]
fn renderer_inconsistencies_are_internal_errors() {
    assert_eq!(
        pdf::format::inconsistent("kind"),
        kernel::AppError::Internal("pdf_inconsistent: kind".into())
    );
}
