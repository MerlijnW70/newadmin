#![cfg(test)]

use kernel::Locale;
use pdf::layout::{Element, Layout, Run, layout};
use pdf::text::width;
use pdf::theme::GREY;
use pdf::{Branding, Parties, PdfTheme, build, document_pdf};

#[path = "support/design.rs"]
pub mod fixtures;

fn raw(document: &documents::Document, parties: &Parties) -> String {
    let theme = PdfTheme::default();
    let branding = Branding::default();
    let file = document_pdf(document, parties, Locale::Nl, &theme, &branding).unwrap();
    String::from_utf8_lossy(&file.bytes).to_string()
}

fn render(document: &documents::Document, parties: &Parties) -> (usize, String) {
    let theme = PdfTheme::default();
    let branding = Branding::default();
    let file = document_pdf(document, parties, Locale::Nl, &theme, &branding).unwrap();
    assert!(!file.text_substituted);
    let loaded = lopdf::Document::load_mem(&file.bytes).unwrap();
    let pages: Vec<u32> = loaded.get_pages().keys().copied().collect();
    (pages.len(), loaded.extract_text(&pages).unwrap())
}

fn laid(document: &documents::Document, parties: &Parties) -> Layout {
    let model = build(document, parties, Locale::Nl).unwrap();
    layout(&model, &PdfTheme::default(), &Branding::default())
}

fn in_order(text: &str, expected: &[&str]) {
    let mut rest = text;
    for part in expected {
        let found = rest.find(part);
        assert!(found.is_some(), "{part:?} missing in order in {text}");
        rest = rest.get(found.unwrap() + part.len()..).unwrap();
    }
}

fn runs(laid: &Layout, page: usize) -> Vec<&Run> {
    let elements = laid.pages[page].elements.iter();
    elements
        .filter_map(|element| match element {
            Element::Run(run) => Some(run),
            _ => None,
        })
        .collect()
}

fn pages_of(laid: &Layout, text: &str) -> Vec<usize> {
    (0..laid.pages.len())
        .filter(|page| runs(laid, *page).iter().any(|run| run.text == text))
        .collect()
}

fn boxes(run: &Run) -> [f32; 4] {
    let wide = width(&run.text, run.font, run.size);
    [
        run.x,
        run.x + wide,
        run.y - 0.2 * run.size,
        run.y + 0.8 * run.size,
    ]
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[1] && b[0] < a[1] && a[2] < b[3] && b[2] < a[3]
}

fn no_overlap(laid: &Layout) {
    for page in 0..laid.pages.len() {
        let all = runs(laid, page);
        for (index, first) in all.iter().enumerate() {
            for second in all.iter().skip(index + 1) {
                let both = (boxes(first), boxes(second));
                assert!(!overlap(both.0, both.1), "{first:?} overlaps {second:?}");
            }
        }
    }
}

#[test]
fn r12_e8_the_design_quote_fits_one_page_in_reading_order() {
    let quote = fixtures::quote();
    let (pages, text) = render(&quote, &fixtures::quote_parties());
    assert_eq!(pages, 1);
    in_order(
        &text,
        &[
            "Studio Noorderlicht BV",
            "Offerte",
            "OF-2026-0005",
            "Jubileumuitgave en drukwerk",
            "Briefpapier A4, 90 gr",
            "OPTIONEEL",
            "Totaal",
            "Akkoord",
            "Pagina 1 van 1",
        ],
    );
    for part in [
        "1.000 vel",
        "€ 0,135",
        "€ 2.533,70",
        "Geldig tot en met 8 januari 2027",
        "Optionele regels, niet inbegrepen",
        "Naam en datum",
        "Handtekening",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let laid = laid(&quote, &fixtures::quote_parties());
    no_overlap(&laid);
    let banner = runs(&laid, 0)
        .into_iter()
        .filter(|run| run.text == "Roll-up banner 85 × 200 cm" || run.text == "€ 158,00")
        .map(|run| run.color)
        .collect::<Vec<_>>();
    assert_eq!(banner, [GREY, GREY, GREY]);
    let positions: Vec<&str> = runs(&laid, 0)
        .into_iter()
        .filter(|run| run.x == 50.0 && run.size == 9.0)
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(positions, ["1", "2", "3", "4", "5"]);
    let frames = laid.pages[0]
        .elements
        .iter()
        .filter(|element| matches!(element, Element::Frame(_)))
        .count();
    assert_eq!(frames, 1);
    let raw = raw(&quote, &fixtures::quote_parties());
    let frame = "0.88 0.88 0.88 RG\n0.8 w\n56 147.79";
    assert!(raw.contains(frame), "{raw}");
    assert_eq!(raw.matches(" c\n").count(), 4);
    for corner in [
        "\n545.28 198.91",
        "\n56 204.91",
        "\n50 153.79",
        "542.5938 147.79",
    ] {
        assert!(raw.contains(corner), "{corner}");
    }
    assert!(raw.contains("h\nS"));
}

#[test]
fn r12_the_design_invoice_fits_one_page_with_the_payment_block() {
    let invoice = fixtures::invoice();
    let (pages, text) = render(&invoice, &fixtures::invoice_parties());
    assert_eq!(pages, 1);
    in_order(
        &text,
        &[
            "Factuur",
            "Factuurnummer",
            "F-2026-0012",
            "Huisstijl en drukwerk najaar 2026",
            "Vaste-klantkorting",
            "BETALEN",
            "Bedrag",
            "€ 3.163,51",
            "Vóór",
            "2 december 2026",
            "IBAN",
            "DE89 3704 0044 0532 0130 00",
            "T.n.v.",
            "Studio Noorderlicht BV",
            "Kenmerk",
            "F-2026-0012",
            "Totaal",
            "€ 3.647,51",
            "Al betaald",
            "-€ 484,00",
            "Te betalen",
            "€ 3.163,51",
            "KvK 87654321",
            "Pagina 1 van 1",
        ],
    );
    assert!(!text.contains("Akkoord") && !text.contains("Gecrediteerd"));
    no_overlap(&laid(&invoice, &fixtures::invoice_parties()));
}

#[test]
fn r12_forty_lines_flow_over_pages_without_splitting_or_overlap() {
    let mut invoice = fixtures::invoice();
    let lines = invoice.lines.clone();
    invoice.lines = (0..40)
        .map(|index| {
            let mut line = lines[index % lines.len()].clone();
            line.description = format!("Regel {index:02}");
            line.position = i32::try_from(index).unwrap() + 1;
            line
        })
        .collect();
    let parties = fixtures::invoice_parties();
    let laid = laid(&invoice, &parties);
    let count = laid.pages.len();
    assert!(count > 1, "{count}");
    for page in 0..count {
        let texts: Vec<&str> = runs(&laid, page)
            .iter()
            .map(|run| run.text.as_str())
            .collect();
        let headers = texts.iter().filter(|text| **text == "OMSCHRIJVING").count();
        assert_eq!(headers, 1, "page {page}");
        let numbering = format!("Pagina {} van {count}", page + 1);
        assert!(texts.contains(&numbering.as_str()), "page {page}");
        assert!(
            texts.iter().any(|text| text.starts_with("KvK 87654321")),
            "page {page}"
        );
    }
    let bottom = [
        "BETALEN",
        "Bedrag",
        "Kenmerk",
        "Subtotaal",
        "Totaal",
        "Al betaald",
        "Te betalen",
    ];
    for text in bottom {
        assert_eq!(pages_of(&laid, text), [count - 1], "{text}");
    }
    let regels: Vec<usize> = (0..40)
        .map(|index| pages_of(&laid, &format!("Regel {index:02}")))
        .map(|pages| {
            assert_eq!(pages.len(), 1);
            pages[0]
        })
        .collect();
    assert!(regels.windows(2).all(|pair| pair[0] <= pair[1]));
    no_overlap(&laid);
    let (pages, text) = render(&invoice, &parties);
    assert_eq!(pages, count);
    assert!(text.contains(&format!("Pagina {count} van {count}")));
}
