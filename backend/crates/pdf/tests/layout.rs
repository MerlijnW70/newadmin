#![cfg(test)]

use documents::Unit;
use kernel::Locale;
use pdf::format;
use pdf::labels::{TEXTS, Text, UNITS, fill, unit_label};
use pdf::layout::{Element, Layout, Run, layout};
use pdf::model::{LineRow, MetaRow, PdfModel, TotalRow};
use pdf::text::{encode, substitute, units, width, winansi, wrap};
use pdf::theme::{Align, BLACK, BaseFont, Block, GREY, PdfTheme};

const CLOSE: f32 = 0.01;

fn row(index: usize) -> LineRow {
    LineRow {
        description: format!("Regel {index:03}\nvervolg {index:03}"),
        quantity: "1".into(),
        unit: "uur".into(),
        unit_price: "€ 10,00".into(),
        vat: "21%".into(),
        amount: "€ 10,00".into(),
        marker: None,
    }
}

fn total(label: &str, amount: &str, strong: bool) -> TotalRow {
    TotalRow {
        label: label.into(),
        amount: amount.into(),
        strong,
    }
}

fn model(lines: usize) -> PdfModel {
    let headers = [
        "Omschrijving",
        "Aantal",
        "Eenheid",
        "Prijs",
        "Btw",
        "Bedrag",
    ];
    PdfModel {
        title: "Factuur".into(),
        draft_mark: None,
        number: Some("F-2026-0001".into()),
        meta: vec![MetaRow {
            label: Some("Factuurdatum".into()),
            value: "2 maart 2026".into(),
        }],
        seller_block: vec!["Seller Test BV".into(), "Teststraat 1".into()],
        buyer_block: vec!["Koper Test BV".into()],
        headers: headers.map(String::from),
        lines: (0..lines).map(row).collect(),
        totals: vec![
            total("Subtotaal", "€ 100,00", false),
            total("Btw 21% over € 100,00", "€ 21,00", false),
            total("Totaal", "€ 121,00", true),
        ],
        vat_notes: Vec::new(),
        payment: Some("Gelieve € 121,00 over te maken.".into()),
        notes: None,
        footer: vec!["KvK 12345678".into(), "info@seller.test".into()],
        page_label: "Pagina {page} van {pages}".into(),
    }
}

fn runs(layout: &Layout, page: usize) -> Vec<&Run> {
    let elements = layout.pages[page].elements.iter();
    elements
        .filter_map(|element| match element {
            Element::Run(run) => Some(run),
            Element::Rule(_) => None,
        })
        .collect()
}

fn find<'a>(layout: &'a Layout, text: &str) -> Vec<(usize, &'a Run)> {
    let pages = 0..layout.pages.len();
    let all = pages.flat_map(|page| runs(layout, page).into_iter().map(move |run| (page, run)));
    all.filter(|(_, run)| run.text == text).collect()
}

fn one<'a>(layout: &'a Layout, text: &str) -> (usize, &'a Run) {
    let found = find(layout, text);
    assert_eq!(found.len(), 1, "{text}");
    found[0]
}

fn at(run: &Run, x: f32, y: f32) {
    assert!((run.x - x).abs() < CLOSE, "{} x {} != {x}", run.text, run.x);
    assert!((run.y - y).abs() < CLOSE, "{} y {} != {y}", run.text, run.y);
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
fn the_default_layout_places_blocks_at_fixed_positions() {
    let laid = layout(&model(3), &PdfTheme::default());
    let summary = (laid.pages.len(), laid.title.as_str(), laid.substituted);
    assert_eq!(summary, (1, "Factuur F-2026-0001", false));
    let title = one(&laid, "Factuur").1;
    at(title, 297.64, 765.89);
    assert_eq!((title.font, title.size), (BaseFont::HelveticaBold, 20.0));
    at(one(&laid, "F-2026-0001").1, 297.64, 749.39);
    let seller = one(&laid, "Seller Test BV").1;
    at(seller, 50.0, 776.39);
    assert_eq!(seller.font, BaseFont::HelveticaBold);
    let street = one(&laid, "Teststraat 1").1;
    at(street, 50.0, 763.565);
    assert_eq!(street.font, BaseFont::Helvetica);
    at(one(&laid, "Koper Test BV").1, 50.0, 732.74);
    let label = one(&laid, "Factuurdatum").1;
    at(label, 297.64, 718.565);
    assert_eq!(label.color, GREY);
    let date = width("2 maart 2026", BaseFont::Helvetica, 9.5);
    at(one(&laid, "2 maart 2026").1, 545.28 - date, 718.565);
    let header = one(&laid, "Omschrijving").1;
    at(header, 53.0, 688.24);
    assert_eq!((header.font, header.size), (BaseFont::HelveticaBold, 9.0));
    let amount = width("Bedrag", BaseFont::HelveticaBold, 9.0);
    at(one(&laid, "Bedrag").1, 542.28 - amount, 688.24);
    at(one(&laid, "Regel 000").1, 53.0, 672.09);
    at(one(&laid, "vervolg 000").1, 53.0, 659.94);
    at(one(&laid, "Regel 001").1, 53.0, 643.79);
    assert_eq!(find(&laid, "uur").len(), 3);
    let total = one(&laid, "Totaal").1;
    assert_eq!(total.font, BaseFont::HelveticaBold);
    assert!((total.x - 297.64).abs() < CLOSE);
    let sum = one(&laid, "€ 121,00").1;
    let shown = width("€ 121,00", BaseFont::HelveticaBold, 9.5);
    assert!((sum.x + shown - 545.28).abs() < CLOSE);
    assert!((sum.y - total.y).abs() < CLOSE);
    let footer = one(&laid, "KvK 12345678 · info@seller.test").1;
    at(footer, 50.0, 52.75);
    let page = width("Pagina 1 van 1", BaseFont::Helvetica, 7.5);
    at(one(&laid, "Pagina 1 van 1").1, 545.28 - page, 42.625);
    let rules: Vec<_> = laid.pages[0]
        .elements
        .iter()
        .filter_map(|element| match element {
            Element::Rule(rule) => Some(rule),
            Element::Run(_) => None,
        })
        .collect();
    assert_eq!(rules.len(), 4);
    assert!((rules[0].y - 685.09).abs() < CLOSE);
    assert!((rules[0].x1 - 50.0).abs() < CLOSE && (rules[0].x2 - 545.28).abs() < CLOSE);
    assert!((rules[2].x1 - 297.64).abs() < CLOSE);
    assert!((rules[3].y - 60.25).abs() < CLOSE);
    assert!(
        rules
            .iter()
            .all(|rule| rule.width == 0.6 && rule.color == GREY)
    );
}

#[test]
fn e6_long_invoices_repeat_the_header_and_never_split_rows() {
    let theme = PdfTheme::default();
    let laid = layout(&model(120), &theme);
    let count = laid.pages.len();
    let floor = 40.0 + 7.5 * 1.35 * 2.0 + theme.spacing.block;
    for page in 0..count {
        for header in &model(0).headers {
            let found = runs(&laid, page)
                .into_iter()
                .filter(|run| &run.text == header);
            assert_eq!(found.count(), 1, "{header} on page {page}");
        }
        let numbering = format!("Pagina {} van {count}", page + 1);
        assert_eq!(one(&laid, &numbering).0, page);
        let footer = find(&laid, "KvK 12345678 · info@seller.test");
        assert_eq!(footer[page].0, page);
        for run in runs(&laid, page) {
            let footer_line = run.size == theme.sizes.footer;
            assert!(footer_line || run.y >= floor - theme.sizes.table, "{run:?}");
        }
    }
    let mut last = 0;
    for index in 0..120 {
        let (page, _) = one(&laid, &format!("Regel {index:03}"));
        let (next, _) = one(&laid, &format!("vervolg {index:03}"));
        assert_eq!(page, next, "row {index} split");
        assert!(page >= last);
        last = page;
    }
    assert_eq!(one(&laid, "Factuur").0, 0);
    assert_eq!(one(&laid, "Totaal").0, count - 1);
    assert!(count > 2, "{count}");
}

#[test]
fn the_totals_block_moves_whole_to_the_next_page() {
    let theme = PdfTheme::default();
    let moved = (1..80).find_map(|lines| {
        let laid = layout(&model(lines), &theme);
        let last_row = one(&laid, &format!("Regel {:03}", lines - 1)).0;
        (one(&laid, "Subtotaal").0 != last_row).then_some((lines, laid))
    });
    let (lines, laid) = moved.unwrap();
    let page = one(&laid, "Subtotaal").0;
    for text in [
        "Subtotaal",
        "€ 100,00",
        "Btw 21% over € 100,00",
        "€ 21,00",
        "Totaal",
        "€ 121,00",
    ] {
        assert_eq!(one(&laid, text).0, page, "{text}");
    }
    assert!(
        runs(&laid, page)
            .iter()
            .all(|run| !run.text.starts_with("Regel"))
    );
    let fewer = layout(&model(lines - 1), &theme);
    assert_eq!(one(&fewer, "Subtotaal").0, page - 1);
    let subtotal = one(&laid, "Subtotaal").1;
    assert!((subtotal.y - (841.89 - 56.0 - 18.0 - 9.5)).abs() < CLOSE);
}

#[test]
fn page_numbers_follow_the_model_label() {
    let mut english = model(30);
    english.page_label = "Page {page} of {pages}".into();
    let laid = layout(&english, &PdfTheme::default());
    assert_eq!(laid.pages.len(), 2);
    assert_eq!(one(&laid, "Page 1 of 2").0, 0);
    assert_eq!(one(&laid, "Page 2 of 2").0, 1);
    let mut draft = model(1);
    draft.number = None;
    draft.draft_mark = Some("CONCEPT".into());
    let laid = layout(&draft, &PdfTheme::default());
    assert_eq!(laid.title, "Factuur");
    let mark = one(&laid, "CONCEPT").1;
    assert_eq!(
        (mark.font, mark.size, mark.color),
        (BaseFont::HelveticaBold, 14.0, GREY)
    );
    at(mark, 297.64, 785.89 - 27.0 - 14.0);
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
fn sections_flow_after_the_totals_and_across_pages() {
    let mut long = model(2);
    long.vat_notes = vec!["Btw verlegd".into()];
    long.notes = Some((0..60).map(|n| format!("Notitie {n}\n")).collect());
    long.lines[1].marker = Some("Optioneel".into());
    let laid = layout(&long, &PdfTheme::default());
    assert_eq!(laid.pages.len(), 2);
    let note = one(&laid, "Btw verlegd").1;
    let payment = one(&laid, "Gelieve € 121,00 over te maken.").1;
    assert!(one(&laid, "Totaal").1.y > note.y && note.y > payment.y);
    assert!((note.y - payment.y - 9.5 * 1.35 - 4.0).abs() < CLOSE);
    assert_eq!(one(&laid, "Notitie 0").0, 0);
    assert_eq!(one(&laid, "Notitie 59").0, 1);
    assert!((one(&laid, "Notitie 59").1.x - 50.0).abs() < CLOSE);
    let marker = one(&laid, "Optioneel").1;
    assert_eq!(marker.color, GREY);
    at(marker, 53.0, one(&laid, "vervolg 001").1.y - 9.0 * 1.35);
    let swapped = PdfTheme {
        top_left: vec![Block::Title, Block::Meta],
        top_right: vec![Block::Seller, Block::Buyer],
        ..PdfTheme::default()
    };
    let laid = layout(&model(1), &swapped);
    at(one(&laid, "Factuur").1, 50.0, 765.89);
    at(one(&laid, "Seller Test BV").1, 297.64, 776.39);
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
fn the_default_theme_is_the_sober_layout() {
    let theme = PdfTheme::default();
    let shown = |value: &dyn std::fmt::Debug| format!("{value:?}");
    let expected = [
        "PageSize { width: 595.28, height: 841.89 }",
        "Margins { top: 56.0, right: 50.0, bottom: 40.0, left: 50.0 }",
        "Fonts { regular: Helvetica, bold: HelveticaBold }",
        "Sizes { title: 20.0, mark: 14.0, body: 9.5, table: 9.0, footer: 7.5 }",
        "Colors { text: Rgb { r: 0.0, g: 0.0, b: 0.0 }, accent: Rgb { r: 0.45, g: 0.45, b: 0.45 } }",
        "Spacing { leading: 1.35, block: 18.0, cell: 3.0, row: 4.0, top_split: 0.5, totals_width: 0.5 }",
        "([Seller, Buyer], [Title, Meta], 0.6, \" · \")",
    ];
    let blocks = (
        &theme.top_left,
        &theme.top_right,
        theme.rule,
        &theme.separator,
    );
    let found = [
        shown(&theme.page),
        shown(&theme.margins),
        shown(&theme.fonts),
        shown(&theme.sizes),
        shown(&theme.colors),
        shown(&theme.spacing),
        shown(&blocks),
    ];
    assert_eq!(found, expected);
    assert_eq!((theme.colors.text, theme.colors.accent), (BLACK, GREY));
    let names = (theme.fonts.regular.name(), theme.fonts.bold.name());
    assert_eq!(names, ("Helvetica", "Helvetica-Bold"));
    let widths: Vec<f32> = theme.columns.iter().map(|column| column.width).collect();
    assert_eq!(widths, [0.40, 0.09, 0.11, 0.14, 0.09, 0.17]);
    let aligns: Vec<Align> = theme.columns.iter().map(|column| column.align).collect();
    let (left, right) = (Align::Left, Align::Right);
    assert_eq!(aligns, [left, right, left, right, right, right]);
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
