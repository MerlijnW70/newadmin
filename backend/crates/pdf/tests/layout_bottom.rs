#![cfg(test)]

use kernel::Locale;
use layout_model::{CLOSE, at, find, meta, model, one, row, runs};
use pdf::layout::{Area, Element, Frame, Layout, Rule, Run, layout};
use pdf::text::width;
use pdf::theme::{BLACK, BaseFont, GREY, LIGHT_GREY, PdfTheme};
use pdf::{Branding, PdfModel, build};

#[path = "support/layout_model.rs"]
pub mod layout_model;

#[path = "support/design.rs"]
pub mod fixtures;

fn arrange(model: &PdfModel) -> Layout {
    layout(model, &PdfTheme::default(), &Branding::default())
}

fn quote() -> Layout {
    let model = build(&fixtures::quote(), &fixtures::quote_parties(), Locale::Nl).unwrap();
    arrange(&model)
}

fn style(run: &Run) -> (BaseFont, f32, pdf::theme::Rgb) {
    (run.font, run.size, run.color)
}

fn close(found: f32, expected: f32) {
    assert!((found - expected).abs() < CLOSE, "{found} != {expected}");
}

fn rules(laid: &Layout) -> Vec<&Rule> {
    let elements = laid.pages[0].elements.iter();
    elements
        .filter_map(|element| match element {
            Element::Rule(rule) => Some(rule),
            _ => None,
        })
        .collect()
}

#[test]
fn r6_optional_lines_follow_a_section_row_in_grey() {
    let laid = quote();
    let section = one(&laid, "OPTIONEEL · NIET IN HET TOTAAL").1;
    at(section, 76.0, 371.09);
    assert_eq!(style(section), (BaseFont::HelveticaBold, 7.5, GREY));
    let banner = one(&laid, "Roll-up banner 85 × 200 cm").1;
    at(banner, 76.0, 354.465);
    assert_eq!(style(banner), (BaseFont::HelveticaBold, 9.0, GREY));
    let amounts = find(&laid, "€ 158,00");
    assert_eq!(style(amounts[0].1), (BaseFont::Helvetica, 9.0, GREY));
    assert!(runs(&laid, 0).iter().all(|run| run.text != "6"));
    let mut long = model(1);
    long.optional_lines = vec![row(70)];
    let fitting = (1..60).find_map(|count| {
        let mut changed = long.clone();
        changed.lines = (0..count).map(row).collect();
        let laid = arrange(&changed);
        let heading = one(
            &laid,
            "Optioneel · niet in het totaal".to_uppercase().as_str(),
        )
        .0;
        (heading == 1).then_some(laid)
    });
    let moved = fitting.unwrap();
    assert_eq!(one(&moved, "Regel 070").0, 1);
    let page_rules = rules(&moved);
    let last_row = page_rules[page_rules.len() - 2];
    assert!(last_row.y > 43.45 + 16.0 + 10.0 + 10.125, "{}", last_row.y);
    let header = find(&moved, "OMSCHRIJVING");
    assert_eq!(header.len(), 2);
    let first = runs(&moved, 1)
        .into_iter()
        .find(|run| run.text == "OPTIONEEL · NIET IN HET TOTAAL");
    close(
        first.unwrap().y,
        header[1].1.y + 7.5 - 10.125 - 3.0 - 10.0 - 7.5,
    );
}

#[test]
fn r7_r8_the_quote_bottom_row_shows_terms_and_the_optional_total() {
    let laid = quote();
    let heading = one(&laid, "VOORWAARDEN").1;
    at(heading, 50.0, 312.015);
    assert_eq!(style(heading), (BaseFont::HelveticaBold, 7.5, GREY));
    let valid = one(&laid, "Geldig tot en met 8 januari 2027").1;
    at(valid, 50.0, 297.89);
    assert_eq!(style(valid), (BaseFont::Helvetica, 8.5, BLACK));
    let note = one(&laid, "Optionele regels, niet inbegrepen").1;
    at(note, 325.28, 226.715);
    assert_eq!(style(note), (BaseFont::Helvetica, 8.0, GREY));
    let amount = find(&laid, "€ 158,00")[1].1;
    assert_eq!(style(amount), (BaseFont::Helvetica, 8.0, GREY));
    close(
        amount.x + width("€ 158,00", BaseFont::Helvetica, 8.0),
        545.28,
    );
    close(amount.y, 226.715);
    let mut notes = model(1);
    notes.terms.text = Some("Tekst".into());
    notes.vat_notes = vec!["Btw verlegd".into()];
    notes.notes = Some("Dank".into());
    let laid = arrange(&notes);
    let value = find(&laid, "€ 121,00")[0].1;
    let text = one(&laid, "Tekst").1;
    let vat = one(&laid, "Btw verlegd").1;
    let thanks = one(&laid, "Dank").1;
    at(text, 50.0, value.y - 11.475);
    at(vat, 50.0, text.y - 11.475 - 3.0);
    at(thanks, 50.0, vat.y - 11.475 - 3.0);
    assert_eq!(style(thanks), (BaseFont::Helvetica, 8.5, BLACK));
}

#[test]
fn r9_the_quote_ends_with_an_acceptance_box() {
    let laid = quote();
    let heading = one(&laid, "Akkoord").1;
    at(heading, 60.0, 185.915);
    assert_eq!(style(heading), (BaseFont::HelveticaBold, 9.0, BLACK));
    let text = one(&laid, "Voor akkoord: naam, datum en handtekening").1;
    at(text, 60.0, 174.765);
    assert_eq!(style(text), (BaseFont::Helvetica, 8.0, GREY));
    let name = one(&laid, "Naam en datum").1;
    at(name, 297.64, 160.415);
    assert_eq!(style(name), (BaseFont::Helvetica, 7.5, GREY));
    at(one(&laid, "Handtekening").1, 420.46, 160.415);
    let lines = rules(&laid);
    let signs: Vec<&&Rule> = lines.iter().filter(|rule| rule.color == GREY).collect();
    assert_eq!(signs.len(), 2);
    for (rule, start) in signs.iter().zip([297.64, 420.46]) {
        close(rule.x1, start);
        close(rule.x2, start + 114.82);
        close(rule.y, 170.915);
        assert_eq!(rule.width, 0.5);
    }
    let frames: Vec<&Frame> = laid.pages[0]
        .elements
        .iter()
        .filter_map(|element| match element {
            Element::Frame(frame) => Some(frame),
            _ => None,
        })
        .collect();
    assert_eq!(frames.len(), 1);
    let frame = frames[0];
    assert_eq!(
        (frame.radius, frame.width, frame.color),
        (6.0, 0.8, LIGHT_GREY)
    );
    let Area {
        x,
        y,
        width,
        height,
    } = frame.area;
    close(x, 50.0);
    close(y, 147.79);
    close(width, 495.28);
    close(height, 57.125);
    let totals = one(&laid, "Optionele regels, niet inbegrepen").1;
    close(y + height, totals.y + 8.0 - 10.8 - 3.0 - 16.0);
    let mut tall = model(1);
    tall.acceptance = build(&fixtures::quote(), &fixtures::quote_parties(), Locale::Nl)
        .unwrap()
        .acceptance;
    let moved = (1..60).find_map(|count| {
        let mut changed = tall.clone();
        changed.lines = (0..count).map(row).collect();
        let laid = arrange(&changed);
        (one(&laid, "Akkoord").0 == 1).then_some(laid)
    });
    let moved = moved.unwrap();
    assert_eq!(one(&moved, "Subtotaal").0, 0);
    for text in [
        "Voor akkoord: naam, datum en handtekening",
        "Naam en datum",
        "Handtekening",
    ] {
        assert_eq!(one(&moved, text).0, 1, "{text}");
    }
}

#[test]
fn r3_a_tall_sender_pushes_the_address_row_down() {
    let mut tall = model(1);
    tall.sender = (0..12).map(|index| format!("Regel {index}")).collect();
    let laid = arrange(&tall);
    let back = one(&laid, "Seller Test BV · Teststraat 1").1;
    at(back, 50.0, 801.89 - 12.0 * 10.8 - 16.0 - 6.5);
    let mut credit = model(1);
    credit.meta.push(meta(None, "Creditnota voor factuur F-1"));
    let laid = arrange(&credit);
    at(one(&laid, "Creditnota voor factuur F-1").1, 339.0, 658.74);
    let mut long = model(1);
    long.wordmark = "Woordmerk ".repeat(8);
    let laid = arrange(&long);
    let wordmark: Vec<&Run> = runs(&laid, 0)
        .into_iter()
        .filter(|run| run.size == 14.0)
        .collect();
    assert!(wordmark.len() > 1);
    assert!(
        wordmark
            .iter()
            .all(|run| run.x + width(&run.text, run.font, 14.0) <= 290.0)
    );
    let mut wide = model(1);
    wide.sender[1] = "Lang ".repeat(30);
    let laid = arrange(&wide);
    let lines: Vec<&Run> = runs(&laid, 0)
        .into_iter()
        .filter(|run| run.text.starts_with("Lang"))
        .collect();
    assert!(lines.len() > 1);
    assert!(lines.iter().all(|run| run.x >= 50.0 + 240.0 + 16.0 - CLOSE));
}

#[test]
fn r10_an_empty_footer_keeps_the_rule_and_the_page_number() {
    let mut bare = model(1);
    bare.footer.clear();
    let laid = arrange(&bare);
    let small: Vec<&str> = runs(&laid, 0)
        .into_iter()
        .filter(|run| run.size == 7.0)
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(small, ["Pagina 1 van 1"]);
    let last = *rules(&laid).last().unwrap();
    assert_eq!((last.y, last.color), (43.45, LIGHT_GREY));
}
