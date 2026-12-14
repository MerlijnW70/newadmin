use super::*;

fn s(text: &str) -> Option<String> {
    Some(text.into())
}

fn company() -> Contact {
    Contact {
        id: 7,
        is_individual: Some(false),
        is_supplier: Some(false),
        company_name: s("Voorbeeld BV"),
        contact_person_name: s("Test Contact"),
        contact_person_email_address: s("info@example.test"),
        address: s("Teststraat 1"),
        zipcode: s("1234 AB"),
        city: s("Teststad"),
        country_code: s("nl"),
        phone: s("+31 20 000 0000"),
        vat_number: s("NL000099998B57"),
        kvk_number: s("00000001"),
    }
}

fn line(vat_type_id: Option<i64>, vat_rate: &str) -> InvoiceLine {
    InvoiceLine {
        description: s("Werk"),
        extended_description: None,
        price_per_unit: s("50.0"),
        quantity: s("2.0"),
        vat_rate: s(vat_rate),
        vat_type_id,
    }
}

fn vat_type(id: i64, name: &str, value: &str) -> VatType {
    VatType {
        id,
        name: s(name),
        value: s(value),
    }
}

fn invoice(id: i64) -> SalesInvoice {
    SalesInvoice {
        id,
        invoice_number: s("2026-0001"),
        date: s("2026-01-05"),
        due_date: s("2026-02-04"),
        status: s("published"),
        payment_status: s("paid"),
        currency: s("eur"),
        contact_id: Some(7),
        description: s("Notities"),
        price_without_vat: s("100.0"),
        vat_amount: s("21.0"),
        price_with_vat: s("121.0"),
        invoice_lines: vec![line(Some(1), "0.21")],
    }
}

fn table(types: &[VatType]) -> VatTypes<'_> {
    types.iter().map(|t| (t.id, t)).collect()
}

#[test]
fn e3_companies_and_persons_map_to_clients() {
    let client = map_contact(&company()).unwrap();
    assert_eq!(client.external_id, "7");
    assert_eq!(
        (client.kind.as_str(), client.name.as_str()),
        ("company", "Voorbeeld BV")
    );
    assert_eq!(client.email, s("info@example.test"));
    assert_eq!(client.phone, s("+31 20 000 0000"));
    assert_eq!(client.vat_number, s("NL000099998B57"));
    assert_eq!(client.coc_number, s("00000001"));
    let address = AddressInput {
        street: s("Teststraat 1"),
        postal_code: s("1234 AB"),
        city: s("Teststad"),
        country_code: s("NL"),
    };
    assert_eq!(client.address, address);
    assert_eq!(
        (client.payment_term_days, client.document_locale),
        (None, None)
    );
    let person = Contact {
        is_individual: Some(true),
        ..company()
    };
    let mapped = map_contact(&person).unwrap();
    assert_eq!(
        (mapped.kind.as_str(), mapped.name.as_str()),
        ("person", "Test Contact")
    );
}

#[test]
fn e3_names_fall_back_and_suppliers_are_skipped() {
    let nameless = Contact {
        company_name: s(" "),
        ..company()
    };
    assert_eq!(map_contact(&nameless).unwrap().name, "Test Contact");
    let person = Contact {
        is_individual: Some(true),
        contact_person_name: None,
        ..company()
    };
    assert_eq!(map_contact(&person).unwrap().name, "Voorbeeld BV");
    let unknown = Contact {
        is_individual: None,
        is_supplier: None,
        ..company()
    };
    assert_eq!(map_contact(&unknown).unwrap().kind, "company");
    let supplier = Contact {
        is_supplier: Some(true),
        ..company()
    };
    assert_eq!(map_contact(&supplier), None);
}

#[test]
fn e5_descriptions_append_the_extended_text_and_are_cut() {
    let mut found = line(None, "0.21");
    assert_eq!(line_description(&found), "Werk");
    found.extended_description = s("");
    assert_eq!(line_description(&found), "Werk");
    found.extended_description = s("Meer");
    assert_eq!(line_description(&found), "Werk\nMeer");
    found.description = None;
    assert_eq!(line_description(&found), "\nMeer");
    found.extended_description = Some("é".repeat(2500));
    assert_eq!(line_description(&found).chars().count(), 2000);
}

#[test]
fn e4_lines_use_known_types_or_their_own_rate() {
    let types = [vat_type(1, "vat_reverse_charged", "0.0")];
    let known = table(&types);
    let vat = line_vat(&line(Some(1), "0.21"), &known).unwrap();
    assert_eq!((vat.category.as_str(), vat.basis_points), ("AE", 0));
    let vat = line_vat(&line(Some(9), "0.21"), &known).unwrap();
    assert_eq!((vat.category.as_str(), vat.basis_points), ("S", 2100));
    let vat = line_vat(&line(None, "0"), &known).unwrap();
    assert_eq!((vat.category.as_str(), vat.basis_points), ("Z", 0));
    assert_eq!(line_vat(&line(None, "x"), &known), None);
    let nameless = [VatType {
        id: 1,
        name: None,
        value: s("0.21"),
    }];
    assert_eq!(line_vat(&line(Some(1), "0.21"), &table(&nameless)), None);
}

#[test]
fn e5_invoices_map_every_field() {
    let types = [vat_type(1, "vat_high", "0.21")];
    let document = map_invoice(&invoice(5), &HashSet::new(), &table(&types)).unwrap();
    assert_eq!(document.external_id, "invoice-5");
    assert_eq!(
        (document.kind, document.number.as_str()),
        (DocumentKind::Invoice, "2026-0001")
    );
    assert_eq!(document.client_external_id, "7");
    assert_eq!(document.issue_date, "2026-01-05");
    assert_eq!(document.due_date, s("2026-02-04"));
    assert_eq!(document.valid_until, None);
    assert_eq!(document.source_status, s("paid"));
    assert_eq!((document.notes, document.locale), (s("Notities"), None));
    let totals = SourceTotals {
        tax_exclusive: "100.0".into(),
        vat_total: "21.0".into(),
        payable: "121.0".into(),
    };
    assert_eq!(document.source_totals, Some(totals));
    let expected = ImportLine {
        description: "Werk".into(),
        quantity: "2.0".into(),
        unit: s("piece"),
        unit_price: "50.0".into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
    };
    assert_eq!(document.lines, vec![expected]);
}

#[test]
fn e5_credits_statuses_totals_and_currency() {
    let types = [vat_type(1, "vat_high", "0.21")];
    let credits = HashSet::from([5]);
    let mut source = invoice(5);
    source.payment_status = None;
    source.price_with_vat = None;
    source.contact_id = None;
    source.currency = None;
    let document = map_invoice(&source, &credits, &table(&types)).unwrap();
    assert_eq!(
        (document.kind, document.external_id.as_str()),
        (DocumentKind::CreditNote, "credit_note-5")
    );
    assert_eq!(document.source_status, s("published"));
    assert_eq!(
        (document.source_totals, document.client_external_id),
        (None, String::new())
    );
    source.currency = s("EUR");
    assert!(map_invoice(&source, &credits, &table(&types)).is_ok());
    source.currency = s("usd");
    source.invoice_lines.push(line(Some(9), "abc"));
    let errors = map_invoice(&source, &credits, &table(&types)).unwrap_err();
    let error = |field: &str, code: Code| {
        ImportError::new(RecordKind::Document, "credit_note-5", field, code)
    };
    let expected = vec![
        error("currency", UNSUPPORTED_CURRENCY),
        error("line.vat", INVALID_RATE),
    ];
    assert_eq!(errors, expected);
    assert_eq!(
        (UNSUPPORTED_CURRENCY.as_str(), INVALID_RATE.as_str()),
        ("unsupported_currency", "invalid_rate")
    );
}
