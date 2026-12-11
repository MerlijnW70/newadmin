#![cfg(test)]

use kernel::Locale;
use mail::templates::{
    DISCLOSURE_EN, DISCLOSURE_NL, Draft, Fill, disclosure, draft, with_disclosure,
};

fn fill(kind: &'static str) -> Fill<'static> {
    Fill {
        kind,
        number: "F-2026-0001",
        organization: "Fictional Seller BV",
        client: "Fictional Buyer BV",
        total: "1234.5",
        due_date: Some("2026-04-01"),
        valid_until: Some("2026-05-31"),
    }
}

fn expect(subject: &str, body: &str) -> Draft {
    Draft {
        subject: subject.into(),
        body: body.into(),
    }
}

#[test]
fn r5_invoices_name_the_amount_and_the_due_date() {
    let nl = draft(&fill("invoice"), Locale::Nl).unwrap();
    let body = "Beste Fictional Buyer BV,\n\n\
                Hierbij ontvang je factuur F-2026-0001 van € 1.234,50. \
                Graag ontvangen we je betaling uiterlijk 1 april 2026.\n\n\
                Met vriendelijke groet,\nFictional Seller BV";
    assert_eq!(
        nl,
        expect("Factuur F-2026-0001 van Fictional Seller BV", body)
    );
    let en = draft(&fill("invoice"), Locale::En).unwrap();
    let body = "Dear Fictional Buyer BV,\n\n\
                Please find attached invoice F-2026-0001 for €1,234.50. \
                We kindly ask you to pay it by 1 April 2026.\n\n\
                Kind regards,\nFictional Seller BV";
    assert_eq!(
        en,
        expect("Invoice F-2026-0001 from Fictional Seller BV", body)
    );
}

#[test]
fn r5_credit_notes_name_the_amount() {
    let credit = Fill {
        number: "C-2026-0002",
        total: "-121.00",
        due_date: None,
        valid_until: None,
        ..fill("credit_note")
    };
    let nl = draft(&credit, Locale::Nl).unwrap();
    let body = "Beste Fictional Buyer BV,\n\n\
                Hierbij ontvang je creditnota C-2026-0002 van -€ 121,00.\n\n\
                Met vriendelijke groet,\nFictional Seller BV";
    assert_eq!(
        nl,
        expect("Creditnota C-2026-0002 van Fictional Seller BV", body)
    );
    let en = draft(&credit, Locale::En).unwrap();
    let body = "Dear Fictional Buyer BV,\n\n\
                Please find attached credit note C-2026-0002 for -€121.00.\n\n\
                Kind regards,\nFictional Seller BV";
    assert_eq!(
        en,
        expect("Credit note C-2026-0002 from Fictional Seller BV", body)
    );
}

#[test]
fn r5_quotes_name_the_amount_and_the_valid_until_date() {
    let quote = Fill {
        number: "O-2026-0003",
        total: "9876543.21",
        due_date: None,
        ..fill("quote")
    };
    let nl = draft(&quote, Locale::Nl).unwrap();
    let body = "Beste Fictional Buyer BV,\n\n\
                Hierbij ontvang je offerte O-2026-0003 van € 9.876.543,21. \
                Deze offerte is geldig tot en met 31 mei 2026.\n\n\
                Met vriendelijke groet,\nFictional Seller BV";
    assert_eq!(
        nl,
        expect("Offerte O-2026-0003 van Fictional Seller BV", body)
    );
    let en = draft(&quote, Locale::En).unwrap();
    let body = "Dear Fictional Buyer BV,\n\n\
                Please find attached quote O-2026-0003 for €9,876,543.21. \
                This quote is valid until 31 May 2026.\n\n\
                Kind regards,\nFictional Seller BV";
    assert_eq!(
        en,
        expect("Quote O-2026-0003 from Fictional Seller BV", body)
    );
}

#[test]
fn r5_missing_dates_unknown_kinds_and_bad_amounts_are_errors() {
    for locale in Locale::ALL {
        let no_due = Fill {
            due_date: None,
            ..fill("invoice")
        };
        assert_eq!(draft(&no_due, locale).unwrap_err().code(), "internal");
        let no_validity = Fill {
            valid_until: None,
            ..fill("quote")
        };
        assert_eq!(draft(&no_validity, locale).unwrap_err().code(), "internal");
        let bad_date = Fill {
            due_date: Some("2026-13-01"),
            ..fill("invoice")
        };
        assert_eq!(draft(&bad_date, locale).unwrap_err().code(), "internal");
        assert_eq!(
            draft(&fill("letter"), locale).unwrap_err().code(),
            "internal"
        );
        let bad_total = Fill {
            total: "a lot",
            ..fill("credit_note")
        };
        assert_eq!(draft(&bad_total, locale).unwrap_err().code(), "internal");
    }
}

#[test]
fn r5_the_ai_disclosure_is_appended_after_a_blank_line() {
    assert_eq!(
        DISCLOSURE_NL,
        "Deze tekst is opgesteld met hulp van AI en gecontroleerd voordat hij werd verstuurd."
    );
    assert_eq!(
        DISCLOSURE_EN,
        "This text was drafted with the help of AI and reviewed before it was sent."
    );
    assert_eq!(disclosure(Locale::Nl), DISCLOSURE_NL);
    assert_eq!(disclosure(Locale::En), DISCLOSURE_EN);
    let nl = with_disclosure("Beste klant,\nTot ziens", Locale::Nl, true);
    assert_eq!(nl, format!("Beste klant,\nTot ziens\n\n{DISCLOSURE_NL}"));
    let en = with_disclosure("Dear client", Locale::En, true);
    assert_eq!(en, format!("Dear client\n\n{DISCLOSURE_EN}"));
    for locale in Locale::ALL {
        assert_eq!(with_disclosure("Plain text", locale, false), "Plain text");
    }
}
