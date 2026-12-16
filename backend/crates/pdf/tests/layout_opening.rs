#![cfg(test)]

use layout_model::{at, find, model, one, runs};
use pdf::Branding;
use pdf::layout::{Layout, Run, layout};
use pdf::model::PdfModel;
use pdf::theme::{BLACK, BaseFont, PdfTheme};

#[path = "support/layout_model.rs"]
pub mod layout_model;

const TABLE_TOP: f32 = 643.74;

fn laid(model: &PdfModel) -> Layout {
    layout(model, &PdfTheme::default(), &Branding::default())
}

fn opened(subject: Option<&str>, intro: Option<&str>, lines: usize) -> PdfModel {
    let mut model = model(lines);
    model.subject = subject.map(String::from);
    model.intro = intro.map(String::from);
    model
}

#[test]
fn r4_without_subject_and_intro_the_table_follows_the_address_row() {
    let plain = laid(&model(3));
    let empty = laid(&opened(None, None, 3));
    assert_eq!(plain, empty);
    let (page, top) = one(&empty, "OMSCHRIJVING");
    assert_eq!(page, 0);
    at(top, 76.0, TABLE_TOP);
}

#[test]
fn r4_subject_and_intro_sit_between_the_address_row_and_the_table() {
    let model = opened(Some("Huisstijl najaar"), Some("Regel één\nRegel twee"), 3);
    let laid = laid(&model);
    let (page, subject) = one(&laid, "Huisstijl najaar");
    assert_eq!(page, 0);
    at(subject, 50.0, 640.74);
    let style = (subject.font, subject.size, subject.color);
    assert_eq!(style, (BaseFont::HelveticaBold, 10.5, BLACK));
    let first = one(&laid, "Regel één").1;
    at(first, 50.0, 627.565);
    assert_eq!(
        (first.font, first.size, first.color),
        (BaseFont::Helvetica, 9.5, BLACK)
    );
    at(one(&laid, "Regel twee").1, 50.0, 614.74);
    at(one(&laid, "OMSCHRIJVING").1, 76.0, 611.415 - 16.0 - 7.5);
    let kind = one(&laid, "Factuurdatum").1;
    assert!(kind.y > subject.y + subject.size);
}

#[test]
fn r4_each_text_stands_alone_and_keeps_the_block_gap() {
    let subject = laid(&opened(Some("Huisstijl najaar"), None, 1));
    at(one(&subject, "Huisstijl najaar").1, 50.0, 640.74);
    at(one(&subject, "OMSCHRIJVING").1, 76.0, 637.065 - 16.0 - 7.5);
    let intro = laid(&opened(None, Some("Regel één"), 1));
    at(one(&intro, "Regel één").1, 50.0, 651.24 - 9.5);
    at(one(&intro, "OMSCHRIJVING").1, 76.0, 638.415 - 16.0 - 7.5);
}

#[test]
fn r4_a_long_intro_wraps_across_the_full_width_and_onto_the_next_page() {
    let words = vec!["woord"; 60].join(" ");
    let wrapped = laid(&opened(None, Some(&words), 1));
    let lines: Vec<&Run> = runs(&wrapped, 0)
        .into_iter()
        .filter(|run| run.text.starts_with("woord"))
        .collect();
    assert!(lines.len() > 1);
    let widest = lines.iter().map(|run| run.text.len()).max().unwrap_or(0);
    assert!(widest > 80, "{widest}");
    let paragraphs: Vec<String> = (0..60).map(|index| format!("Alinea {index:02}")).collect();
    let long = laid(&opened(Some("Huisstijl"), Some(&paragraphs.join("\n")), 2));
    assert_eq!(long.pages.len(), 2);
    assert_eq!(find(&long, "Huisstijl").len(), 1);
    for index in 0..60 {
        assert_eq!(find(&long, &format!("Alinea {index:02}")).len(), 1);
    }
    let last = one(&long, "Alinea 59");
    assert_eq!(last.0, 1);
    let (page, table) = one(&long, "OMSCHRIJVING");
    assert_eq!(page, 1);
    assert!(table.y + table.size < last.1.y, "{} {}", table.y, last.1.y);
    let below: Vec<&Run> = runs(&long, 1)
        .into_iter()
        .filter(|run| run.text.starts_with("Alinea"))
        .collect();
    assert!(below.iter().all(|run| run.y > table.y + table.size));
    let first = below[0];
    at(first, 50.0, 775.09 - 9.5);
    at(
        one(&long, "Regel 000").1,
        76.0,
        table.y + 7.5 - 10.125 - 3.0 - 5.0 - 9.0,
    );
}
