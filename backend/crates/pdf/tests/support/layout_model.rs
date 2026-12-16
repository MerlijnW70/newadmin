use pdf::layout::{Element, Layout, Run};
use pdf::model::{LineRow, MetaRow, PdfModel, Terms, TotalKind, TotalRow};

pub const CLOSE: f32 = 0.01;

pub fn row(index: usize) -> LineRow {
    LineRow {
        position: Some((index + 1).to_string()),
        title: format!("Regel {index:03}"),
        details: vec![format!("vervolg {index:03}")],
        quantity: "1 uur".into(),
        unit_price: "€ 10,00".into(),
        vat: "21%".into(),
        amount: "€ 10,00".into(),
    }
}

pub fn total(label: &str, amount: &str, kind: TotalKind) -> TotalRow {
    TotalRow {
        label: label.into(),
        amount: amount.into(),
        kind,
    }
}

pub fn meta(label: Option<&str>, value: &str) -> MetaRow {
    MetaRow {
        label: label.map(String::from),
        value: value.into(),
    }
}

pub fn model(lines: usize) -> PdfModel {
    let headers = ["#", "Omschrijving", "Aantal", "Prijs", "Btw", "Bedrag"];
    PdfModel {
        title: "Factuur".into(),
        draft_mark: None,
        number: Some("F-2026-0001".into()),
        meta: vec![
            meta(Some("Factuurnummer"), "F-2026-0001"),
            meta(Some("Factuurdatum"), "2 maart 2026"),
        ],
        wordmark: "Seller Test BV".into(),
        sender: vec!["Seller Test BV".into(), "Teststraat 1".into()],
        return_line: vec!["Seller Test BV".into(), "Teststraat 1".into()],
        buyer_block: vec!["Koper Test BV".into(), "Kopersweg 2".into()],
        buyer_vat: None,
        subject: None,
        intro: None,
        headers: headers.map(String::from),
        lines: (0..lines).map(row).collect(),
        optional_heading: "Optioneel · niet in het totaal".into(),
        optional_lines: Vec::new(),
        totals: vec![
            total("Subtotaal", "€ 100,00", TotalKind::Plain),
            total("Btw 21% over € 100,00", "€ 21,00", TotalKind::Plain),
            total("Totaal", "€ 121,00", TotalKind::Total),
        ],
        vat_notes: Vec::new(),
        terms: Terms {
            heading: "Betalen".into(),
            rows: vec![meta(Some("Bedrag"), "€ 121,00")],
            text: None,
        },
        notes: None,
        acceptance: None,
        footer: vec!["KvK 12345678".into(), "Btw NL000000000B01".into()],
        page_label: "Pagina {page} van {pages}".into(),
    }
}

pub fn runs(layout: &Layout, page: usize) -> Vec<&Run> {
    let elements = layout.pages[page].elements.iter();
    elements
        .filter_map(|element| match element {
            Element::Run(run) => Some(run),
            _ => None,
        })
        .collect()
}

pub fn find<'a>(layout: &'a Layout, text: &str) -> Vec<(usize, &'a Run)> {
    let pages = 0..layout.pages.len();
    let all = pages.flat_map(|page| runs(layout, page).into_iter().map(move |run| (page, run)));
    all.filter(|(_, run)| run.text == text).collect()
}

pub fn one<'a>(layout: &'a Layout, text: &str) -> (usize, &'a Run) {
    let found = find(layout, text);
    assert_eq!(found.len(), 1, "{text}");
    found[0]
}

pub fn at(run: &Run, x: f32, y: f32) {
    assert!((run.x - x).abs() < CLOSE, "{} x {} != {x}", run.text, run.x);
    assert!((run.y - y).abs() < CLOSE, "{} y {} != {y}", run.text, run.y);
}
