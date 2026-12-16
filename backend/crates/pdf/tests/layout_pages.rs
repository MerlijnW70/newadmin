#![cfg(test)]

use layout_model::{CLOSE, at, find, model, one, runs};
use pdf::layout::{Area, Element, Layout, Rule, layout};
use pdf::text::width;
use pdf::theme::{BLACK, BaseFont, GREY, LIGHT_GREY, PdfTheme};
use pdf::{Branding, PdfModel};

#[path = "support/layout_model.rs"]
pub mod layout_model;

fn laid(model: &PdfModel) -> Layout {
    layout(model, &PdfTheme::default(), &Branding::default())
}

fn rules(laid: &Layout, page: usize) -> Vec<&Rule> {
    let elements = laid.pages[page].elements.iter();
    elements
        .filter_map(|element| match element {
            Element::Rule(rule) => Some(rule),
            _ => None,
        })
        .collect()
}

fn right(run: &pdf::layout::Run, edge: f32) {
    let end = run.x + width(&run.text, run.font, run.size);
    assert!((end - edge).abs() < CLOSE, "{} ends at {end}", run.text);
}

#[test]
fn r2_r3_the_first_page_has_the_brand_header_and_the_address_row() {
    let laid = laid(&model(3));
    let summary = (laid.pages.len(), laid.title.as_str(), laid.substituted);
    assert_eq!(summary, (1, "Factuur F-2026-0001", false));
    let bar = Area {
        x: 0.0,
        y: 838.89,
        width: 595.28,
        height: 3.0,
    };
    assert_eq!(laid.pages[0].elements[0], Element::Fill(bar, BLACK));
    let names = find(&laid, "Seller Test BV");
    assert_eq!(names.len(), 2);
    let wordmark = names[0].1;
    at(wordmark, 50.0, 787.89);
    let style = (wordmark.font, wordmark.size, wordmark.color);
    assert_eq!(style, (BaseFont::HelveticaBold, 14.0, BLACK));
    let sender = names[1].1;
    assert_eq!(
        (sender.font, sender.size, sender.color),
        (BaseFont::HelveticaBold, 8.0, BLACK)
    );
    right(sender, 545.28);
    assert!((sender.y - 793.89).abs() < CLOSE);
    let street = one(&laid, "Teststraat 1").1;
    assert_eq!(
        (street.font, street.size, street.color),
        (BaseFont::Helvetica, 8.0, GREY)
    );
    right(street, 545.28);
    assert!((street.y - 783.09).abs() < CLOSE);
    let back = one(&laid, "Seller Test BV · Teststraat 1").1;
    at(back, 50.0, 719.39);
    assert_eq!((back.size, back.color), (6.5, GREY));
    let lines = rules(&laid, 0);
    let under = lines[0];
    assert_eq!(
        (under.x1, under.x2, under.width, under.color),
        (50.0, 305.0, 0.5, LIGHT_GREY)
    );
    assert!((under.y - 715.115).abs() < CLOSE);
    let buyer = one(&laid, "Koper Test BV").1;
    at(buyer, 50.0, 699.615);
    assert_eq!(buyer.font, BaseFont::HelveticaBold);
    let from_top = 841.89 - (buyer.y + buyer.size);
    assert!((127.0..=142.0).contains(&from_top), "{from_top}");
    let street = one(&laid, "Kopersweg 2").1;
    at(street, 50.0, 686.79);
    assert_eq!((street.font, street.color), (BaseFont::Helvetica, BLACK));
    let kind = one(&laid, "Factuur").1;
    at(kind, 339.0, 703.89);
    assert_eq!((kind.font, kind.size), (BaseFont::HelveticaBold, 22.0));
    let label = one(&laid, "Factuurnummer").1;
    at(label, 339.0, 687.69);
    assert_eq!((label.size, label.color), (8.5, GREY));
    let number = one(&laid, "F-2026-0001").1;
    right(number, 545.28);
    assert!((number.y - 687.69).abs() < CLOSE);
    assert_eq!((number.size, number.color), (8.5, BLACK));
    at(one(&laid, "Factuurdatum").1, 339.0, 673.215);
    right(one(&laid, "2 maart 2026").1, 545.28);
}

#[test]
fn r5_r7_r10_the_table_totals_and_footer_sit_at_fixed_positions() {
    let laid = laid(&model(3));
    let header = one(&laid, "OMSCHRIJVING").1;
    at(header, 76.0, 643.74);
    assert_eq!(
        (header.font, header.size, header.color),
        (BaseFont::HelveticaBold, 7.5, GREY)
    );
    at(one(&laid, "#").1, 50.0, 643.74);
    for (text, edge) in [
        ("AANTAL", 377.28),
        ("PRIJS", 439.28),
        ("BTW", 475.28),
        ("BEDRAG", 545.28),
    ] {
        let run = one(&laid, text).1;
        right(run, edge);
        assert!((run.y - 643.74).abs() < CLOSE, "{text}");
    }
    let lines = rules(&laid, 0);
    let heavy = lines[1];
    assert_eq!(
        (heavy.x1, heavy.x2, heavy.width, heavy.color),
        (50.0, 545.28, 1.2, BLACK)
    );
    assert!((heavy.y - 638.115).abs() < CLOSE);
    let position = one(&laid, "1").1;
    at(position, 50.0, 624.115);
    assert_eq!((position.font, position.size), (BaseFont::Helvetica, 9.0));
    let title = one(&laid, "Regel 000").1;
    at(title, 76.0, 624.115);
    assert_eq!(
        (title.font, title.size, title.color),
        (BaseFont::HelveticaBold, 9.0, BLACK)
    );
    let detail = one(&laid, "vervolg 000").1;
    at(detail, 76.0, 612.965);
    assert_eq!(
        (detail.font, detail.size, detail.color),
        (BaseFont::Helvetica, 8.0, GREY)
    );
    let thin = lines[2];
    assert_eq!(
        (thin.x1, thin.x2, thin.width, thin.color),
        (50.0, 545.28, 0.5, LIGHT_GREY)
    );
    assert!((thin.y - 605.165).abs() < CLOSE);
    at(one(&laid, "Regel 001").1, 76.0, 591.165);
    assert_eq!(find(&laid, "1 uur").len(), 3);
    right(find(&laid, "1 uur")[0].1, 377.28);
    right(find(&laid, "€ 10,00")[0].1, 439.28);
    right(find(&laid, "21%")[0].1, 475.28);
    right(find(&laid, "€ 10,00")[1].1, 545.28);
    assert!((lines[4].y - 539.265).abs() < CLOSE);
    let heading = one(&laid, "BETALEN").1;
    at(heading, 50.0, 515.765);
    assert_eq!(
        (heading.font, heading.size, heading.color),
        (BaseFont::HelveticaBold, 7.5, GREY)
    );
    let amount = one(&laid, "Bedrag").1;
    at(amount, 50.0, 501.64);
    assert_eq!((amount.size, amount.color), (8.5, GREY));
    let subtotal = one(&laid, "Subtotaal").1;
    at(subtotal, 325.28, 514.265);
    assert_eq!((subtotal.size, subtotal.color), (9.0, GREY));
    right(one(&laid, "€ 100,00").1, 545.28);
    at(one(&laid, "Btw 21% over € 100,00").1, 325.28, 499.115);
    let total_rule = lines[5];
    assert_eq!((total_rule.width, total_rule.color), (1.2, BLACK));
    assert!((total_rule.x1 - 325.28).abs() < CLOSE && total_rule.x2 == 545.28);
    assert!((total_rule.y - 492.965).abs() < CLOSE);
    let total = one(&laid, "Totaal").1;
    at(total, 325.28, 475.965);
    assert_eq!(
        (total.font, total.size, total.color),
        (BaseFont::HelveticaBold, 12.0, BLACK)
    );
    let sums = find(&laid, "€ 121,00");
    assert_eq!(sums.len(), 2);
    assert_eq!((sums[0].1.size, sums[1].1.size), (8.5, 12.0));
    right(sums[1].1, 545.28);
    assert!((sums[1].1.y - 475.965).abs() < CLOSE);
    let footer = one(&laid, "KvK 12345678 · Btw NL000000000B01").1;
    at(footer, 50.0, 30.45);
    assert_eq!((footer.size, footer.color), (7.0, GREY));
    let page = one(&laid, "Pagina 1 van 1").1;
    right(page, 545.28);
    assert!((page.y - 30.45).abs() < CLOSE);
    let last = lines[lines.len() - 1];
    assert_eq!(
        (last.x1, last.x2, last.width, last.color),
        (50.0, 545.28, 0.5, LIGHT_GREY)
    );
    assert!((last.y - 43.45).abs() < CLOSE);
    assert_eq!(lines.len(), 7);
}

#[test]
fn r11_long_documents_repeat_the_header_and_show_the_running_title() {
    let theme = PdfTheme::default();
    let laid = laid(&model(120));
    let count = laid.pages.len();
    assert!(count > 2, "{count}");
    let floor = 43.45 + 16.0;
    for page in 0..count {
        let bar = &laid.pages[page].elements[0];
        assert!(
            matches!(bar, Element::Fill(area, _) if area.height == 3.0),
            "{page}"
        );
        let found = runs(&laid, page)
            .into_iter()
            .filter(|run| run.text == "OMSCHRIJVING");
        assert_eq!(found.count(), 1, "header on page {page}");
        let numbering = format!("Pagina {} van {count}", page + 1);
        assert_eq!(one(&laid, &numbering).0, page);
        let footer = find(&laid, "KvK 12345678 · Btw NL000000000B01");
        assert_eq!(footer[page].0, page);
        for run in runs(&laid, page) {
            let footer_line = run.size == theme.sizes.footer;
            assert!(footer_line || run.y >= floor - run.size, "{run:?}");
        }
    }
    let running = find(&laid, "Factuur F-2026-0001");
    assert_eq!(running.len(), count - 1);
    for (index, (page, run)) in running.into_iter().enumerate() {
        assert_eq!(page, index + 1);
        right(run, 545.28);
        assert!((run.y - 793.89).abs() < CLOSE);
        assert_eq!((run.size, run.color), (8.0, GREY));
        let header = runs(&laid, page)
            .into_iter()
            .find(|run| run.text == "OMSCHRIJVING")
            .map(|run| run.y);
        assert_eq!(header.map(|y| (y - 767.59).abs() < CLOSE), Some(true));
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
    assert_eq!(one(&laid, "Koper Test BV").0, 0);
    assert_eq!(one(&laid, "Totaal").0, count - 1);
}

#[test]
fn r8_the_bottom_row_moves_whole_to_the_next_page() {
    let theme = PdfTheme::default();
    let moved = (1..80).find_map(|lines| {
        let laid = layout(&model(lines), &theme, &Branding::default());
        let last_row = one(&laid, &format!("Regel {:03}", lines - 1)).0;
        (one(&laid, "Subtotaal").0 != last_row).then_some((lines, laid))
    });
    let (lines, laid) = moved.unwrap();
    let page = one(&laid, "Subtotaal").0;
    for text in [
        "BETALEN",
        "Bedrag",
        "Subtotaal",
        "€ 100,00",
        "Btw 21% over € 100,00",
        "Totaal",
    ] {
        assert_eq!(one(&laid, text).0, page, "{text}");
    }
    assert!(
        runs(&laid, page)
            .iter()
            .all(|run| !run.text.starts_with("Regel"))
    );
    let fewer = layout(&model(lines - 1), &theme, &Branding::default());
    assert_eq!(one(&fewer, "Subtotaal").0, page - 1);
    let subtotal = one(&laid, "Subtotaal").1;
    assert!((subtotal.y - (801.89 - 8.0 * 1.35 - 16.0 - 9.0)).abs() < CLOSE);
    let mut later = model(lines - 1);
    later.notes = Some("Dank".into());
    let shifted = layout(&later, &theme, &Branding::default());
    assert_eq!(one(&shifted, "Dank").0, one(&shifted, "Subtotaal").0);
}

#[test]
fn drafts_run_with_the_kind_word_and_show_the_mark() {
    let mut draft = model(60);
    draft.number = None;
    draft.meta.remove(0);
    draft.draft_mark = Some("CONCEPT".into());
    let laid = laid(&draft);
    assert_eq!(laid.title, "Factuur");
    let mark = one(&laid, "CONCEPT").1;
    let style = (mark.font, mark.size, mark.color);
    assert_eq!(style, (BaseFont::HelveticaBold, 14.0, GREY));
    at(mark, 339.0, 725.89 - 29.7 - 14.0);
    at(
        one(&laid, "Factuurdatum").1,
        339.0,
        725.89 - 29.7 - 18.9 - 8.5,
    );
    let running = find(&laid, "Factuur");
    assert_eq!(running.len(), laid.pages.len());
    assert_eq!(running[1].0, 1);
    assert!(find(&laid, "Factuurnummer").is_empty());
}

#[test]
fn r13_the_default_theme_is_the_new_layout() {
    let theme = PdfTheme::default();
    let shown = |value: &dyn std::fmt::Debug| format!("{value:?}");
    let expected = [
        "PageSize { width: 595.28, height: 841.89 }",
        "Margins { top: 40.0, right: 50.0, bottom: 28.0, left: 50.0 }",
        "Fonts { regular: Helvetica, bold: HelveticaBold }",
        "Sizes { title: 22.0, mark: 14.0, wordmark: 14.0, sender: 8.0, return_line: 6.5, meta: 8.5, body: 9.5, subject: 10.5, table: 9.0, detail: 8.0, caption: 7.5, total: 12.0, running: 8.0, footer: 7.0 }",
        "Colors { text: Rgb { r: 0.0, g: 0.0, b: 0.0 }, accent: Rgb { r: 0.45, g: 0.45, b: 0.45 }, line: Rgb { r: 0.88, g: 0.88, b: 0.88 } }",
        "Columns { position: 18.0, quantity: 62.0, price: 62.0, vat: 36.0, amount: 70.0 }",
        "Strokes { thin: 0.5, heavy: 1.2, frame: 0.8 }",
        "Header { bar: 3.0, logo_width: 150.0, logo_height: 34.0, wordmark_width: 240.0, address_top: 116.0, return_gap: 2.0, window_gap: 6.0, left_column: 255.0, column_gap: 34.0 }",
        "Spacing { leading: 1.35, block: 16.0, gap: 8.0, row: 3.0, pad: 5.0, section: 10.0, totals_width: 220.0, terms_width: 230.0, label_width: 70.0, box_pad: 10.0, radius: 6.0, sign_height: 24.0, footer_gap: 6.0, split: 0.5 }",
        "\" · \"",
    ];
    let found = [
        shown(&theme.page),
        shown(&theme.margins),
        shown(&theme.fonts),
        shown(&theme.sizes),
        shown(&theme.colors),
        shown(&theme.columns),
        shown(&theme.strokes),
        shown(&theme.header),
        shown(&theme.spacing),
        shown(&theme.separator),
    ];
    assert_eq!(found, expected);
    assert_eq!(
        theme.colors,
        pdf::theme::Colors {
            text: BLACK,
            accent: GREY,
            line: LIGHT_GREY
        }
    );
    let names = (theme.fonts.regular.name(), theme.fonts.bold.name());
    assert_eq!(names, ("Helvetica", "Helvetica-Bold"));
    assert_eq!(pdf::theme::KAPPA, 0.5523);
}
