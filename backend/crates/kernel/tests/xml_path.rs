#![cfg(test)]

use kernel::xml_path::{MAX_XML_DEPTH, MAX_XML_ELEMENTS, XmlPath, XmlTooDeep};

fn joined(stack: &[&str]) -> String {
    stack.get(1..).unwrap_or_default().join("/")
}

#[test]
fn e1_paths_match_the_old_join() {
    let names = [
        "Invoice",
        "AccountingSupplierParty",
        "Party",
        "PartyLegalEntity",
        "RegistrationName",
    ];
    let mut path = XmlPath::new(MAX_XML_DEPTH);
    assert_eq!((path.as_str(), path.depth()), ("", 0));
    for (index, name) in names.iter().enumerate() {
        assert_eq!(path.open(name), Ok(()));
        assert_eq!(path.as_str(), joined(&names[..=index]));
        assert_eq!(path.depth(), index + 1);
    }
    assert_eq!(
        path.as_str(),
        "AccountingSupplierParty/Party/PartyLegalEntity/RegistrationName"
    );
    for index in (0..names.len()).rev() {
        path.close();
        assert_eq!(path.as_str(), joined(&names[..index]));
        assert_eq!(path.depth(), index);
    }
    path.close();
    assert_eq!((path.as_str(), path.depth()), ("", 0));
}

#[test]
fn e1_siblings_replace_each_other() {
    let mut path = XmlPath::new(MAX_XML_DEPTH);
    for name in ["Invoice", "TaxTotal", "TaxAmount"] {
        path.open(name).unwrap();
    }
    path.close();
    path.open("TaxSubtotal").unwrap();
    assert_eq!(path.as_str(), "TaxTotal/TaxSubtotal");
    path.close();
    path.close();
    path.open("LegalMonetaryTotal").unwrap();
    assert_eq!(path.as_str(), "LegalMonetaryTotal");
    path.close();
    path.close();
    assert_eq!(path.as_str(), "");
    path.open("CreditNote").unwrap();
    path.open("ID").unwrap();
    assert_eq!((path.as_str(), path.depth()), ("ID", 2));
}

#[test]
fn e1_depth_sixty_four_opens_and_sixty_five_is_refused() {
    assert_eq!(MAX_XML_DEPTH, 64);
    assert_eq!(MAX_XML_ELEMENTS, 1_000_000);
    let mut path = XmlPath::new(MAX_XML_DEPTH);
    for _ in 0..64 {
        assert_eq!(path.open("a"), Ok(()));
    }
    assert_eq!(path.depth(), 64);
    let before = path.as_str().to_string();
    assert_eq!(before.len(), 63 * 2 - 1);
    assert_eq!(path.open("b"), Err(XmlTooDeep));
    assert_eq!((path.as_str(), path.depth()), (before.as_str(), 64));
    path.close();
    assert_eq!(path.open("b"), Ok(()));
    assert!(path.as_str().ends_with("a/b"));
}

#[test]
fn e1_a_small_limit_is_kept() {
    let mut path = XmlPath::new(2);
    assert_eq!(path.open("Document"), Ok(()));
    assert_eq!(path.open("Stmt"), Ok(()));
    assert_eq!(path.open("Ntry"), Err(XmlTooDeep));
    let mut none = XmlPath::new(0);
    assert_eq!(none.open("Document"), Err(XmlTooDeep));
    assert_eq!(none.depth(), 0);
    let mut wide = XmlPath::new(usize::MAX);
    assert_eq!(wide.open("Document"), Ok(()));
    assert_eq!(wide.open("Stmt"), Ok(()));
    assert_eq!(wide.as_str(), "Stmt");
}

#[test]
fn e1_close_on_an_empty_path_does_nothing() {
    let mut path = XmlPath::new(MAX_XML_DEPTH);
    path.close();
    path.close();
    assert_eq!((path.as_str(), path.depth()), ("", 0));
    path.open("Invoice").unwrap();
    path.open("ID").unwrap();
    assert_eq!(path.as_str(), "ID");
}

#[test]
fn e1_ten_thousand_pairs_keep_the_capacity_bounded() {
    let mut path = XmlPath::new(MAX_XML_DEPTH);
    assert_eq!(path.capacity(), 0);
    path.open("Invoice").unwrap();
    path.open("InvoiceLine").unwrap();
    path.open("Item").unwrap();
    let grown = path.capacity();
    assert!(grown >= "InvoiceLine/Item".len());
    path.close();
    for _ in 0..10_000 {
        path.open("Item").unwrap();
        assert_eq!(path.as_str(), "InvoiceLine/Item");
        path.close();
    }
    assert_eq!(path.capacity(), grown);
    assert_eq!(path.as_str(), "InvoiceLine");
    assert_eq!(path.depth(), 2);
    let copy = path.clone();
    assert_eq!(copy, path);
    assert!(format!("{path:?}").contains("InvoiceLine"));
}
