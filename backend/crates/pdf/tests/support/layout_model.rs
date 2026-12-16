use pdf::layout::{Element, Layout, Run};
use pdf::model::{LineRow, MetaRow, PdfModel, TotalRow};

pub const CLOSE: f32 = 0.01;

pub fn row(index: usize) -> LineRow {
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

pub fn total(label: &str, amount: &str, strong: bool) -> TotalRow {
    TotalRow {
        label: label.into(),
        amount: amount.into(),
        strong,
    }
}

pub fn model(lines: usize) -> PdfModel {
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
        subject: None,
        intro: None,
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

pub fn runs(layout: &Layout, page: usize) -> Vec<&Run> {
    let elements = layout.pages[page].elements.iter();
    elements
        .filter_map(|element| match element {
            Element::Run(run) => Some(run),
            Element::Rule(_) => None,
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
