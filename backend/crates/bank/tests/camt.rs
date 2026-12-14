#![cfg(test)]

pub mod support;

use bank::camt::{MAX_ENTRIES, MAX_FILE_BYTES, supported_namespace};
use bank::camt_fields::{clean, day, remittance};
use bank::model::BALANCE_MISMATCH;
use bank::model::INVALID_CAMT;
use bank::{CamtError, ParsedStatement, ParsedTransaction, parse_camt053};
use kernel::AppError;
use kernel::money::{Cents, Fraction, MAX_AMOUNT_CENTS, Sign};
use support::{
    ACCOUNT, PAYEE, PAYER, Version, balance, credit, debit, document, document_in, paying,
    statement, with_tx,
};

fn parse(xml: &str) -> Result<Vec<ParsedStatement>, CamtError> {
    parse_camt053(xml.as_bytes())
}

fn invalid(element: &str) -> Result<Vec<ParsedStatement>, CamtError> {
    Err(CamtError::Invalid(element.into()))
}

fn foreign(code: &str) -> Result<Vec<ParsedStatement>, CamtError> {
    Err(CamtError::UnsupportedCurrency(code.into()))
}

fn inconsistent(entry: &str) -> Result<Vec<ParsedStatement>, CamtError> {
    Err(CamtError::InconsistentEntry(entry.into()))
}

fn base_tx() -> ParsedTransaction {
    ParsedTransaction {
        booking_date: "2026-01-15".into(),
        value_date: Some("2026-01-16".into()),
        amount: 12100,
        counterparty_name: Some("Fictional Bakery BV".into()),
        counterparty_iban: Some(PAYER.into()),
        remittance: Some("Invoice F-2026-0001".into()),
        structured_ref: None,
        end_to_end_id: Some("E2E-0001".into()),
        bank_ref: Some("BANKREF-1".into()),
    }
}

#[test]
fn version_02_statement_with_balances_and_one_detailed_credit() {
    let mut tx = paying("Invoice");
    tx.unstructured.push("  F-2026-0001 ".into());
    tx.unstructured.push("   ".into());
    tx.structured = Some("RF18FICTIONAL0001".into());
    let mut stmt = statement("STMT-0001", vec![with_tx(credit("121.00"), tx)]);
    stmt.balances = vec![
        balance("OPBD", "1000.00", "CRDT"),
        balance("CLBD", "1121.00", "CRDT"),
    ];
    let parsed = parse(&document(Version::V02, &[stmt])).unwrap();
    let expected = ParsedStatement {
        statement_ref: "STMT-0001".into(),
        account_iban: ACCOUNT.into(),
        from_date: Some("2026-01-01".into()),
        to_date: Some("2026-01-31".into()),
        opening_balance: Some(100000),
        closing_balance: Some(112100),
        transactions: vec![ParsedTransaction {
            structured_ref: Some("RF18FICTIONAL0001".into()),
            ..base_tx()
        }],
    };
    assert_eq!(parsed, [expected]);
}

#[test]
fn version_08_reads_party_names_direct_amounts_and_cut_datetimes() {
    let mut entry = with_tx(credit("121.00"), paying("Invoice F-2026-0001"));
    entry.details[0].amount = Some("121.00".into());
    entry.booking = "<DtTm>2026-01-15T10:11:12+01:00</DtTm>".into();
    let stmt = statement("STMT-0008", vec![entry]);
    let parsed = parse(&document(Version::V08, &[stmt])).unwrap();
    assert_eq!(parsed[0].statement_ref, "STMT-0008");
    assert_eq!(parsed[0].opening_balance, None);
    assert_eq!(parsed[0].closing_balance, None);
    assert_eq!(parsed[0].transactions, [base_tx()]);
}

#[test]
fn a_batch_entry_with_three_details_becomes_three_transactions() {
    let mut entry = credit("600.00");
    for (index, value) in ["100.00", "200.00", "300.00"].into_iter().enumerate() {
        let mut tx = paying(&format!("Invoice F-2026-000{index}"));
        tx.amount = Some(value.into());
        tx.end_to_end = Some(format!("E2E-{index}"));
        tx.debtor = Some((format!("Fictional Payer {index}"), PAYER.into()));
        entry.details.push(tx);
    }
    entry.details[2].bank_ref = Some("OWNREF-2".into());
    let mut stmt = statement("STMT-BATCH", vec![entry]);
    stmt.balances = vec![
        balance("PRCD", "50.00", "DBIT"),
        balance("CLBD", "550.00", "CRDT"),
    ];
    for version in [Version::V02, Version::V08] {
        let parsed = parse(&document(version, std::slice::from_ref(&stmt))).unwrap();
        assert_eq!(parsed[0].opening_balance, Some(-5000));
        assert_eq!(parsed[0].closing_balance, Some(55000));
        let found: Vec<String> = parsed[0]
            .transactions
            .iter()
            .map(|tx| {
                let text = |value: &Option<String>| value.clone().unwrap_or_default();
                let name = text(&tx.counterparty_name);
                let ids = (text(&tx.end_to_end_id), text(&tx.bank_ref));
                format!("{} {name} {} {}", tx.amount, ids.0, ids.1)
            })
            .collect();
        assert_eq!(
            found,
            [
                "10000 Fictional Payer 0 E2E-0 BANKREF-1",
                "20000 Fictional Payer 1 E2E-1 BANKREF-1",
                "30000 Fictional Payer 2 E2E-2 OWNREF-2",
            ]
        );
    }
}

#[test]
fn opening_booked_wins_over_previous_closing() {
    let mut stmt = statement("STMT-BAL", vec![credit("1.00")]);
    stmt.balances = vec![
        balance("PRCD", "7.00", "CRDT"),
        balance("OPBD", "0.00", "CRDT"),
        balance("ITBD", "9.99", "CRDT"),
        balance("CLBD", "1.00", "CRDT"),
    ];
    let parsed = parse(&document(Version::V02, &[stmt])).unwrap();
    assert_eq!(parsed[0].opening_balance, Some(0));
    assert_eq!(parsed[0].closing_balance, Some(100));
}

#[test]
fn a_debit_takes_the_creditor_and_drops_notprovided() {
    for version in [Version::V02, Version::V08] {
        let mut tx = paying("Refund");
        tx.end_to_end = Some("NOTPROVIDED".into());
        tx.creditor = Some(("Fictional Supplier".into(), PAYEE.into()));
        let stmt = statement("STMT-DEBIT", vec![with_tx(debit("15.50"), tx)]);
        let parsed = parse(&document(version, &[stmt])).unwrap();
        let tx = &parsed[0].transactions[0];
        assert_eq!(tx.amount, -1550);
        assert_eq!(tx.counterparty_name.as_deref(), Some("Fictional Supplier"));
        assert_eq!(tx.counterparty_iban.as_deref(), Some(PAYEE));
        assert_eq!(tx.end_to_end_id, None);
    }
}

#[test]
fn an_entry_without_details_is_the_transaction_itself() {
    let mut entry = debit("3");
    entry.value = None;
    entry.bank_ref = None;
    let parsed = parse(&document(Version::V02, &[statement("S", vec![entry])])).unwrap();
    let expected = ParsedTransaction {
        booking_date: "2026-01-15".into(),
        amount: -300,
        ..ParsedTransaction::default()
    };
    assert_eq!(parsed[0].transactions, [expected]);
    assert_eq!(parsed[0].from_date.as_deref(), Some("2026-01-01"));
}

#[test]
fn several_statements_entities_and_cdata_are_read() {
    let mut first = statement("S-1", vec![credit("1.00")]);
    first.period = None;
    let mut tx = paying("Fictional &amp; Partners &#65;");
    let cdata = "<![CDATA[Fictional <Bakery>]]>";
    tx.debtor = Some((cdata.into(), "be68 5390 0754 7034".into()));
    let second = statement("S-2", vec![with_tx(credit("2.00"), tx)]);
    let parsed = parse(&document(Version::V02, &[first, second])).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!((&parsed[0].from_date, &parsed[0].to_date), (&None, &None));
    let tx = &parsed[1].transactions[0];
    assert_eq!(tx.remittance.as_deref(), Some("Fictional & Partners A"));
    assert_eq!(tx.counterparty_name.as_deref(), Some("Fictional <Bakery>"));
    assert_eq!(tx.counterparty_iban.as_deref(), Some(ACCOUNT));
}

#[test]
fn long_texts_are_cut_and_bad_counterparty_ibans_dropped() {
    let mut tx = paying(&"r".repeat(300));
    tx.unstructured.push("s".repeat(300));
    tx.debtor = Some(("n".repeat(150), "NOT-AN-ACCOUNT".into()));
    tx.end_to_end = Some("e".repeat(40));
    let stmt = statement("S", vec![with_tx(credit("1.00"), tx)]);
    let parsed = parse(&document(Version::V02, &[stmt])).unwrap();
    let tx = &parsed[0].transactions[0];
    let expected = format!("{} {}", "r".repeat(300), "s".repeat(199));
    assert_eq!(tx.remittance.as_deref(), Some(expected.as_str()));
    assert_eq!(
        tx.counterparty_name.as_deref(),
        Some("n".repeat(140).as_str())
    );
    assert_eq!(tx.counterparty_iban, None);
    assert_eq!(tx.end_to_end_id.as_deref(), Some("e".repeat(35).as_str()));
}

#[test]
fn foreign_currencies_are_unsupported() {
    let mut entry = credit("1.00");
    entry.currency = "USD".into();
    let xml = document(Version::V02, &[statement("S", vec![entry])]);
    assert_eq!(parse(&xml), foreign("USD"));
    let mut stmt = statement("S", vec![credit("1.00")]);
    let mut opening = balance("OPBD", "1.00", "CRDT");
    opening.currency = "GBP".into();
    stmt.balances = vec![opening];
    let xml = document(Version::V02, &[stmt]);
    assert_eq!(parse(&xml), foreign("GBP"));
    let mut tx = paying("x");
    tx.amount = Some("1.00".into());
    let xml = document(
        Version::V08,
        &[statement("S", vec![with_tx(credit("1.00"), tx)])],
    );
    let xml = xml.replace("</Refs><Amt Ccy=\"EUR\">", "</Refs><Amt Ccy=\"CHF\">");
    assert_eq!(parse(&xml), foreign("CHF"));
    let xml = document(Version::V02, &[statement("S", vec![credit("1.00")])]);
    let xml = xml.replace("<Amt Ccy=\"EUR\">", "<Amt>");
    assert_eq!(parse(&xml), invalid("Amt/@Ccy"));
}

#[test]
fn balances_must_add_up_with_entry_amounts() {
    let mut stmt = statement("S-BAD", vec![credit("10.00"), debit("2.50")]);
    stmt.balances = vec![
        balance("OPBD", "1.00", "CRDT"),
        balance("CLBD", "8.49", "CRDT"),
    ];
    let xml = document(Version::V02, std::slice::from_ref(&stmt));
    assert_eq!(parse(&xml), Err(CamtError::BalanceMismatch("S-BAD".into())));
    assert_eq!(
        AppError::from(CamtError::BalanceMismatch("S-BAD".into())),
        AppError::BadRequest {
            code: BALANCE_MISMATCH,
            message: "Statement S-BAD: opening balance plus entries is not the closing balance"
                .into(),
        }
    );
    stmt.balances[1] = balance("CLBD", "8.50", "CRDT");
    assert!(parse(&document(Version::V02, &[stmt])).is_ok());
}

#[test]
fn details_must_add_up_to_their_entry() {
    let mut entry = credit("300.00");
    for value in ["100.00", "199.99"] {
        let mut tx = paying("x");
        tx.amount = Some(value.into());
        entry.details.push(tx);
    }
    let xml = document(Version::V02, &[statement("S", vec![entry.clone()])]);
    let error = CamtError::InconsistentEntry("BANKREF-1".into());
    assert_eq!(parse(&xml), Err(error.clone()));
    assert_eq!(error.code(), "inconsistent_entry");
    entry.details.truncate(1);
    entry.bank_ref = None;
    let xml = document(Version::V08, &[statement("S", vec![entry.clone()])]);
    assert_eq!(parse(&xml), inconsistent("2026-01-15"));
    entry.details[0].amount = Some("300.00".into());
    entry.details[0].indicator = Some("DBIT".into());
    let xml = document(Version::V08, &[statement("S", vec![entry.clone()])]);
    assert_eq!(parse(&xml), inconsistent("2026-01-15"));
    entry.details[0].indicator = Some("CRDT".into());
    let xml = document(Version::V08, &[statement("S", vec![entry.clone()])]);
    assert_eq!(parse(&xml).unwrap()[0].transactions[0].amount, 30000);
    entry.details.push(paying("no amount"));
    let xml = document(Version::V08, &[statement("S", vec![entry.clone()])]);
    assert_eq!(parse(&xml), invalid("TxDtls/Amt"));
    entry.details[1].amount = Some("0.00".into());
    let xml = document(Version::V08, &[statement("S", vec![entry])]);
    assert_eq!(parse(&xml), invalid("TxDtls/Amt"));
}

#[test]
fn files_over_the_limits_are_too_large() {
    let big = vec![b' '; MAX_FILE_BYTES + 1];
    assert_eq!(parse_camt053(&big), Err(CamtError::FileTooLarge));
    let exact = vec![b' '; MAX_FILE_BYTES];
    assert_eq!(parse_camt053(&exact), invalid("Stmt"));
    let entries = vec![credit("0.01"); MAX_ENTRIES];
    let xml = document(Version::V02, &[statement("S", entries.clone())]);
    assert_eq!(parse(&xml).unwrap()[0].transactions.len(), MAX_ENTRIES);
    let mut more = entries;
    more.push(credit("0.01"));
    let xml = document(Version::V02, &[statement("S", more)]);
    assert_eq!(parse(&xml), Err(CamtError::FileTooLarge));
    assert_eq!(CamtError::FileTooLarge.code(), "file_too_large");
}

#[test]
fn e1_malformed_input_is_a_clean_invalid_camt() {
    let good = document(Version::V02, &[statement("S", vec![credit("1.00")])]);
    assert!(parse(&good).is_ok());
    assert_eq!(
        parse(good.get(..good.len() - 20).unwrap()),
        invalid("BkToCstmrStmt")
    );
    assert_eq!(
        parse(good.get(..good.len() / 2).unwrap())
            .unwrap_err()
            .code(),
        "invalid_camt"
    );
    assert_eq!(parse(""), invalid("Stmt"));
    assert_eq!(parse_camt053(&[0xff, 0xfe, 0x00]), invalid("Document"));
    let wrong = document_in(
        "urn:iso:std:iso:20022:tech:xsd:camt.052.001.02",
        Version::V02,
        &[],
    );
    assert_eq!(parse(&wrong), invalid("Document"));
    let bare = good.replace(
        " xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\"",
        "",
    );
    assert_eq!(parse(&bare), invalid("Document"));
    let mut missing = credit("1.00");
    missing.amount = None;
    let xml = document(Version::V02, &[statement("S", vec![missing])]);
    assert_eq!(parse(&xml), invalid("Ntry/Amt"));
    let xml = document(Version::V02, &[statement("S", vec![credit("12,50")])]);
    assert_eq!(parse(&xml), invalid("Ntry/Amt"));
    let error = AppError::from(CamtError::Invalid("Ntry/Amt".into()));
    assert_eq!(error.status_code(), 400);
    assert_eq!(error.code(), "invalid_camt");
    assert_eq!(
        error,
        AppError::BadRequest {
            code: INVALID_CAMT,
            message: "Invalid or missing CAMT.053 element Ntry/Amt".into(),
        }
    );
}

#[test]
fn e1_structural_problems_name_the_element() {
    let ok = || statement("S", vec![credit("1.00")]);
    let parse_one = |stmt| parse(&document(Version::V02, &[stmt]));
    let mut stmt = ok();
    stmt.id = " ".into();
    assert_eq!(parse_one(stmt), invalid("Stmt/Id"));
    let mut stmt = ok();
    stmt.id = "i".repeat(36);
    assert_eq!(parse_one(stmt), invalid("Stmt/Id"));
    let mut stmt = ok();
    stmt.iban = "INVALID-ACCOUNT".into();
    assert_eq!(parse_one(stmt), invalid("Stmt/Acct/Id/IBAN"));
    let mut stmt = ok();
    stmt.period = Some(("2026-01-01".into(), "2026-01-31T00:00:00".into()));
    assert_eq!(parse_one(stmt), invalid("FrToDt/FrDtTm"));
    let mut stmt = ok();
    stmt.period = Some(("2026-01-01T00:00:00".into(), "2026-02-30T00:00:00".into()));
    assert_eq!(parse_one(stmt), invalid("FrToDt/ToDtTm"));
    let mut entry = credit("1.00");
    entry.indicator = "BOTH".into();
    assert_eq!(
        parse_one(statement("S", vec![entry])),
        invalid("Ntry/CdtDbtInd")
    );
    let mut entry = credit("1.00");
    entry.booking = "<Dt>2026-13-01</Dt>".into();
    assert_eq!(
        parse_one(statement("S", vec![entry])),
        invalid("Ntry/BookgDt/Dt")
    );
    let mut entry = credit("1.00");
    entry.booking = "<DtTm>2026-01-01</DtTm>".into();
    assert_eq!(
        parse_one(statement("S", vec![entry])),
        invalid("Ntry/BookgDt/DtTm")
    );
    let mut entry = credit("1.00");
    entry.booking = "<Other>x</Other>".into();
    assert_eq!(
        parse_one(statement("S", vec![entry])),
        invalid("Ntry/BookgDt")
    );
    let mut entry = credit("1.00");
    entry.value = Some("someday".into());
    assert_eq!(
        parse_one(statement("S", vec![entry])),
        invalid("Ntry/ValDt/Dt")
    );
    for zero in ["0", "0.00"] {
        assert_eq!(
            parse_one(statement("S", vec![credit(zero)])),
            invalid("Ntry/Amt")
        );
    }
    let mut stmt = ok();
    stmt.balances = vec![balance("OPBD", "1.00", "")];
    assert_eq!(parse_one(stmt), invalid("Bal/CdtDbtInd"));
    let mut stmt = ok();
    stmt.balances = vec![balance("OPBD", "1.5.0", "CRDT")];
    assert_eq!(parse_one(stmt), invalid("Bal/Amt"));
    let mut tx = paying("x");
    tx.amount = Some("-1.00".into());
    let xml = document(
        Version::V08,
        &[statement("S", vec![with_tx(credit("1.00"), tx)])],
    );
    assert_eq!(parse(&xml), invalid("Ntry/NtryDtls/TxDtls/Amt"));
    let mut tx = paying("x");
    tx.amount = Some("1.00".into());
    tx.indicator = Some("NONE".into());
    let xml = document(
        Version::V02,
        &[statement("S", vec![with_tx(credit("1.00"), tx)])],
    );
    assert_eq!(parse(&xml), invalid("TxDtls/CdtDbtInd"));
}

#[test]
fn unknown_entities_second_roots_and_missing_balances_amounts_are_invalid() {
    let stmt = statement("S", vec![with_tx(credit("1.00"), paying("&custom;"))]);
    let xml = document(Version::V02, &[stmt]);
    assert_eq!(parse(&xml), invalid("Ustrd"));
    let good = document(Version::V02, &[statement("S", vec![credit("1.00")])]);
    let twice = format!("{good}<Document/>");
    assert_eq!(parse(&twice), invalid("Document"));
    assert_eq!(parse("<"), invalid("Document"));
    let noise = "<GrpHdr><Ntry><Amt Ccy=\"USD\">x</Amt></Ntry><Bal><Amt>x</Amt></Bal></GrpHdr>";
    let quiet = good.replace("<GrpHdr>", noise).replacen("</GrpHdr>", "", 1);
    assert_eq!(parse(&quiet).unwrap()[0].transactions.len(), 1);
    let mut stmt = statement("S", vec![credit("1.00")]);
    stmt.balances = vec![balance("OPBD", "1.00", "CRDT")];
    let xml = document(Version::V02, &[stmt]).replace(
        "<Amt Ccy=\"EUR\">1.00</Amt><CdtDbtInd>CRDT</CdtDbtInd><Dt>",
        "<CdtDbtInd>CRDT</CdtDbtInd><Dt>",
    );
    assert_eq!(parse(&xml), invalid("Bal/Amt"));
    let empty = good.replace("<Amt Ccy=\"EUR\">1.00</Amt>", "<Amt Ccy=\"EUR\"/>");
    assert_eq!(parse(&empty), invalid("Ntry/Amt"));
}

#[test]
fn namespaces_two_through_thirteen_are_supported() {
    let prefix = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.";
    for version in 2..=13 {
        assert!(
            supported_namespace(&format!("{prefix}{version:02}")),
            "{version}"
        );
    }
    for wrong in ["01", "14", "2", "002", "1x", ""] {
        assert!(!supported_namespace(&format!("{prefix}{wrong}")), "{wrong}");
    }
    let stmt = statement("S", vec![credit("1.00")]);
    let xml = document_in(&format!("{prefix}13"), Version::V08, &[stmt]);
    assert_eq!(parse(&xml).unwrap().len(), 1);
}

#[test]
fn value_helpers_parse_strictly() {
    let cents = |text: &str| {
        Cents::parse_max(
            text.trim(),
            Fraction::UpTo2,
            Sign::Unsigned,
            MAX_AMOUNT_CENTS,
        )
    };
    let valid = [("12.50", 1250), ("12.5", 1250), (" 7 ", 700), ("0", 0)];
    for (text, expected) in valid {
        assert_eq!(cents(text), Some(expected), "{text}");
    }
    assert_eq!(cents("999999999.99"), Some(99_999_999_999));
    let wrong = "1000000000.00|12,50|12.|.5|1.234|-1|+1||99999999999999999999";
    for text in wrong.split('|') {
        assert_eq!(cents(text), None, "{text}");
    }
    assert_eq!(day("2026-01-02", false).as_deref(), Some("2026-01-02"));
    assert_eq!(
        day("2026-01-02T03:04:05Z", true).as_deref(),
        Some("2026-01-02")
    );
    assert_eq!(day("2026-01-02T03:04:05Z", false), None);
    assert_eq!(day("2026-01-02", true), None);
    assert_eq!(clean("  ab  ", 1).as_deref(), Some("a"));
    assert_eq!(clean("   ", 5), None);
    let parts = [" a ".to_string(), String::new(), "b".to_string()];
    assert_eq!(remittance(&parts).as_deref(), Some("a b"));
    assert_eq!(remittance(&[]), None);
}
