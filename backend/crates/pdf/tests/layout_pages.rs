#![cfg(test)]

use layout_model::{CLOSE, find, model, one, runs};
use pdf::layout::{Element, Run, layout};
use pdf::text::width;
use pdf::theme::{Align, BLACK, BaseFont, Block, GREY, PdfTheme};

#[path = "support/layout_model.rs"]
pub mod layout_model;

fn at(run: &Run, x: f32, y: f32) {
    assert!((run.x - x).abs() < CLOSE, "{} x {} != {x}", run.text, run.x);
    assert!((run.y - y).abs() < CLOSE, "{} y {} != {y}", run.text, run.y);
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
fn the_default_theme_is_the_sober_layout() {
    let theme = PdfTheme::default();
    let shown = |value: &dyn std::fmt::Debug| format!("{value:?}");
    let expected = [
        "PageSize { width: 595.28, height: 841.89 }",
        "Margins { top: 56.0, right: 50.0, bottom: 40.0, left: 50.0 }",
        "Fonts { regular: Helvetica, bold: HelveticaBold }",
        "Sizes { title: 20.0, mark: 14.0, body: 9.5, subject: 10.5, table: 9.0, footer: 7.5 }",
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
