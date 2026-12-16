#![cfg(test)]

use layout_model::{CLOSE, find, model, one, runs};
use pdf::layout::{Layout, Run, layout};
use pdf::model::PdfModel;
use pdf::theme::{BLACK, BaseFont, PdfTheme};

#[path = "support/layout_model.rs"]
pub mod layout_model;

const TABLE_TOP: f32 = 688.24;

fn at(run: &Run, x: f32, y: f32) {
    assert!((run.x - x).abs() < CLOSE, "{} x {} != {x}", run.text, run.x);
    assert!((run.y - y).abs() < CLOSE, "{} y {} != {y}", run.text, run.y);
}

fn opened(subject: Option<&str>, intro: Option<&str>, lines: usize) -> PdfModel {
    let mut model = model(lines);
    model.subject = subject.map(String::from);
    model.intro = intro.map(String::from);
    model
}

fn header(laid: &Layout) -> Vec<(usize, &Run)> {
    find(laid, "Omschrijving")
}

#[test]
fn without_subject_and_intro_the_table_starts_where_it_always_did() {
    let theme = PdfTheme::default();
    let plain = layout(&model(3), &theme);
    let empty = layout(&opened(None, None, 3), &theme);
    assert_eq!(plain, empty);
    let (page, top) = one(&empty, "Omschrijving");
    assert_eq!(page, 0);
    at(top, 53.0, TABLE_TOP);
}

#[test]
fn subject_and_intro_sit_between_the_top_blocks_and_the_table() {
    let theme = PdfTheme::default();
    let model = opened(Some("Huisstijl najaar"), Some("Regel één\nRegel twee"), 3);
    let laid = layout(&model, &theme);
    let (page, subject) = one(&laid, "Huisstijl najaar");
    assert_eq!(page, 0);
    at(subject, 50.0, 686.74);
    let style = (subject.font, subject.size, subject.color);
    assert_eq!(style, (BaseFont::HelveticaBold, 10.5, BLACK));
    let first = one(&laid, "Regel één").1;
    at(first, 50.0, 673.565);
    assert_eq!(
        (first.font, first.size, first.color),
        (BaseFont::Helvetica, 9.5, BLACK)
    );
    let second = one(&laid, "Regel twee").1;
    at(second, 50.0, 660.74);
    assert_eq!((second.font, second.size), (BaseFont::Helvetica, 9.5));
    at(one(&laid, "Omschrijving").1, 53.0, 639.415 - 9.0);
    let blocks = one(&laid, "Koper Test BV").1;
    assert!(blocks.y > subject.y + subject.size);
}

#[test]
fn each_text_stands_alone_and_keeps_the_block_gap() {
    let theme = PdfTheme::default();
    let subject = layout(&opened(Some("Huisstijl najaar"), None, 1), &theme);
    at(one(&subject, "Huisstijl najaar").1, 50.0, 686.74);
    at(one(&subject, "Omschrijving").1, 53.0, 683.065 - 18.0 - 9.0);
    let intro = layout(&opened(None, Some("Regel één"), 1), &theme);
    at(one(&intro, "Regel één").1, 50.0, 697.24 - 9.5);
    at(one(&intro, "Omschrijving").1, 53.0, 684.415 - 18.0 - 9.0);
}

#[test]
fn a_long_intro_wraps_across_the_full_width_and_onto_the_next_page() {
    let theme = PdfTheme::default();
    let words = vec!["woord"; 60].join(" ");
    let wrapped = layout(&opened(None, Some(&words), 1), &theme);
    let lines: Vec<&Run> = runs(&wrapped, 0)
        .into_iter()
        .filter(|run| run.text.starts_with("woord"))
        .collect();
    assert!(lines.len() > 1);
    let widest = lines.iter().map(|run| run.text.len()).max().unwrap_or(0);
    assert!(widest > 80, "{widest}");
    let paragraphs: Vec<String> = (0..60).map(|index| format!("Alinea {index:02}")).collect();
    let long = layout(
        &opened(Some("Huisstijl"), Some(&paragraphs.join("\n")), 2),
        &theme,
    );
    assert_eq!(long.pages.len(), 2);
    assert_eq!(find(&long, "Huisstijl").len(), 1);
    for index in 0..60 {
        assert_eq!(find(&long, &format!("Alinea {index:02}")).len(), 1);
    }
    let last = one(&long, "Alinea 59");
    assert_eq!(last.0, 1);
    let (page, table) = header(&long)[0];
    assert_eq!(page, 1);
    assert!(table.y + table.size < last.1.y, "{} {}", table.y, last.1.y);
    let below: Vec<&Run> = runs(&long, 1)
        .into_iter()
        .filter(|run| run.text.starts_with("Alinea"))
        .collect();
    assert!(below.iter().all(|run| run.y > table.y + table.size));
    at(one(&long, "Regel 000").1, 53.0, table.y - 16.15);
}
