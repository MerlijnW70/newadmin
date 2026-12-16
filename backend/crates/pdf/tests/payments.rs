#![cfg(test)]

use documents::SnapshotAddress;
use invoice::*;
use kernel::Locale;
use pdf::build;
use pdf::model::{TotalKind, TotalRow};

#[path = "support/invoice.rs"]
pub mod invoice;

fn settled(open: Option<&str>, credited: Option<&str>) -> Vec<TotalRow> {
    let mut document = invoice(Locale::Nl);
    document.open_total = open.map(String::from);
    document.credited_total = credited.map(String::from);
    let model = nl(&document);
    assert_eq!(model.totals[3].kind, TotalKind::Total);
    model.totals.into_iter().skip(4).collect()
}

#[test]
fn r7_e6_credits_and_payments_follow_the_total() {
    let due = |amount: &str| total("Te betalen", amount, TotalKind::Due);
    assert_eq!(settled(Some("1234.56"), None), []);
    assert_eq!(settled(Some("1234.56"), Some("0.00")), []);
    assert_eq!(settled(None, Some("-121.00")), []);
    assert_eq!(
        settled(Some("1113.56"), Some("-121.00")),
        [plain("Gecrediteerd", "-€ 121,00"), due("€ 1.113,56")]
    );
    assert_eq!(
        settled(Some("734.56"), None),
        [plain("Al betaald", "-€ 500,00"), due("€ 734,56")]
    );
    assert_eq!(
        settled(Some("613.56"), Some("-121.00")),
        [
            plain("Gecrediteerd", "-€ 121,00"),
            plain("Al betaald", "-€ 500,00"),
            due("€ 613,56")
        ]
    );
    assert_eq!(
        settled(Some("0.00"), Some("0.00")),
        [plain("Al betaald", "-€ 1.234,56"), due("€ 0,00")]
    );
    assert_eq!(settled(Some("1334.56"), None), [due("€ 1.334,56")]);
    let mut document = invoice(Locale::Nl);
    document.open_total = Some("0.00".into());
    assert_eq!(nl(&document).terms.rows[0], meta(Some("Bedrag"), "€ 0,00"));
    let model = en(&document);
    let labels: Vec<_> = model
        .totals
        .iter()
        .skip(4)
        .map(|row| row.label.as_str())
        .collect();
    assert_eq!(labels, ["Already paid", "Amount due"]);
    document.credited_total = Some("-1.00".into());
    document.open_total = Some("1233.56".into());
    assert_eq!(en(&document).totals[4].label, "Credited");
    document.credited_total = Some("x".into());
    assert_eq!(nl_error(&document), "internal");
    document.credited_total = None;
    document.open_total = Some("x".into());
    assert_eq!(nl_error(&document), "internal");
}

#[test]
fn e4_payment_rows_leave_out_what_is_missing() {
    let mut document = invoice(Locale::Nl);
    let mut parties = parties("Koper Test BV");
    parties.seller.iban = None;
    let model = build(&document, &parties, Locale::Nl).unwrap();
    let labels: Vec<_> = model
        .terms
        .rows
        .iter()
        .map(|row| row.label.clone().unwrap())
        .collect();
    assert_eq!(labels, ["Bedrag", "Vóór", "Kenmerk"]);
    assert_eq!(model.terms.heading, "Betalen");
    assert_eq!(
        model.footer,
        strings(&["KvK 12345678", "Btw NL000000000B01", "BIC ZZZZDEFF"])
    );
    document.status = documents::DocumentStatus::Draft;
    document.due_date = None;
    let model = build(&document, &parties, Locale::Nl).unwrap();
    assert_eq!(model.terms.rows, vec![meta(Some("Bedrag"), "€ 1.234,56")]);
    assert_eq!(model.number, None);
}

#[test]
fn e9_prices_quantities_and_ibans_are_formatted() {
    use pdf::format::{grouped, iban, number, price, quantity};
    let cases = [
        ("0.1350", "€ 0,135", "€0.135"),
        ("12.5000", "€ 12,50", "€12.50"),
        ("85", "€ 85,00", "€85.00"),
        ("1234.5678", "€ 1.234,5678", "€1,234.5678"),
        ("0.12345", "€ 0,1235", "€0.1235"),
        ("-0.135", "-€ 0,135", "-€0.135"),
        ("-50.00", "-€ 50,00", "-€50.00"),
        ("0", "€ 0,00", "€0.00"),
    ];
    for (stored, dutch, english) in cases {
        assert_eq!(price(stored, Locale::Nl).unwrap(), dutch);
        assert_eq!(price(stored, Locale::En).unwrap(), english);
    }
    assert_eq!(price("x", Locale::Nl).unwrap_err().code(), "internal");
    assert_eq!(quantity("1234567.50", Locale::Nl).unwrap(), "1.234.567,5");
    assert_eq!(quantity("1000", Locale::En).unwrap(), "1,000");
    assert_eq!(quantity("-12", Locale::Nl).unwrap(), "-12");
    assert_eq!(quantity("999", Locale::Nl).unwrap(), "999");
    assert_eq!(quantity("x", Locale::Nl).unwrap_err().code(), "internal");
    assert_eq!(grouped("1234567", '.'), "1.234.567");
    assert_eq!(grouped("123456", ','), "123,456");
    assert_eq!(grouped("", '.'), "");
    let value = rust_decimal::Decimal::new(-15, 1);
    assert_eq!(number(value, 3, Locale::Nl), "-1,500");
    assert_eq!(iban(IBAN), GROUPED);
    assert_eq!(iban(" BE68 5390 0754 7034 "), "BE68 5390 0754 7034");
    let mut document = invoice(Locale::Nl);
    document.lines[0].effective_unit_price = "0.1350".into();
    assert_eq!(nl(&document).lines[0].unit_price, "€ 0,135");
}

#[test]
fn r2_r3_addresses_show_what_is_present() {
    let mut parties = parties("Koper Test BV");
    parties.buyer.address = SnapshotAddress {
        street: None,
        postal_code: None,
        city: Some("Brussel".into()),
        country_code: "BE".into(),
    };
    parties.seller.address.postal_code = None;
    parties.seller.address.street = None;
    parties.seller.coc_number = None;
    parties.seller.vat_number = None;
    parties.seller.iban = None;
    parties.seller.bic = None;
    parties.seller.phone = Some("+31 000 000000".into());
    parties.seller.website = Some("seller.test".into());
    let model = build(&invoice(Locale::Nl), &parties, Locale::Nl).unwrap();
    assert_eq!(
        model.buyer_block,
        strings(&["Koper Test BV", "Brussel", "BE"])
    );
    let sender = [
        "Seller Test BV",
        "Teststad",
        "+31 000 000000",
        "info@seller.test",
        "seller.test",
    ];
    assert_eq!(model.sender, strings(&sender));
    assert_eq!(model.return_line, strings(&["Seller Test BV", "Teststad"]));
    assert!(model.footer.is_empty());
    parties.seller.address.city = None;
    parties.seller.address.country_code = "BE".into();
    parties.seller.email = None;
    let model = build(&invoice(Locale::Nl), &parties, Locale::Nl).unwrap();
    assert_eq!(
        model.sender,
        strings(&["Seller Test BV", "+31 000 000000", "seller.test"])
    );
    assert_eq!(model.return_line, strings(&["Seller Test BV"]));
}

#[test]
fn broken_documents_are_refused() {
    let mut document = invoice(Locale::Nl);
    document.issue_date = Some("2026-02-30x".into());
    assert_eq!(nl_error(&document), "internal");
    let mut document = invoice(Locale::Nl);
    document.totals.payable = "lots".into();
    assert_eq!(nl_error(&document), "internal");
    let mut document = invoice(Locale::Nl);
    document.lines[0].effective_unit_price = "lots".into();
    assert_eq!(nl_error(&document), "internal");
    let mut document = invoice(Locale::Nl);
    document.lines[0].quantity = "lots".into();
    assert_eq!(nl_error(&document), "internal");
}

#[test]
fn discounts_and_multi_line_descriptions_show_as_stored() {
    let mut document = invoice(Locale::Nl);
    document.discount_basis_points = Some(550);
    document.totals.allowance_total = "56.84".into();
    document.lines[0].description = "Eerste regel\nTweede regel".into();
    document.lines[2].unit_price = "-10.00".into();
    document.lines[2].effective_unit_price = "-10.00".into();
    document.lines[2].net = "-10.00".into();
    let model = nl(&document);
    assert_eq!(model.totals[1], plain("Korting 5,5%", "-€ 56,84"));
    assert_eq!(model.lines[0].title, "Eerste regel");
    assert_eq!(model.lines[0].details, ["Tweede regel"]);
    assert_eq!(model.lines[2].unit_price, "-€ 10,00");
    assert_eq!(model.lines[2].amount, "-€ 10,00");
    assert_eq!(en(&document).totals[1].label, "Discount 5.5%");
    document.discount_basis_points = Some(0);
    assert_eq!(nl(&document).totals[1].label, "Btw 21% over € 900,00");
}
