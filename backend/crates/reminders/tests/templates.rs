#![cfg(test)]

use kernel::Locale;
use reminders::templates::PERSON;
use reminders::{ReminderFill, ReminderText, reminder_text};

const IBAN: &str = "BE68 5390 0754 7034";

const FACTS_NL: &str = "Factuur F-2026-0007 van 2 maart 2026 had uiterlijk 1 april 2026 betaald \
     moeten zijn. Het openstaande bedrag is € 1.234,50. Aantal dagen na de vervaldatum: 23.";
const FACTS_EN: &str = "Invoice F-2026-0007 of 2 March 2026 was due on 1 April 2026. The amount \
     outstanding is €1,234.50. Days past the due date: 23.";
const PAY_NL: &str = "Maak € 1.234,50 over naar BE68 5390 0754 7034 ten name van Fictional \
     Seller BV, onder vermelding van betalingskenmerk F-2026-0007.";
const PAY_EN: &str = "Please transfer €1,234.50 to BE68 5390 0754 7034 in the name of Fictional \
     Seller BV, quoting payment reference F-2026-0007.";

const ASK: [(i32, &str, &str, &str); 4] = [
    (
        1,
        "company",
        "Wellicht is deze betaling aan uw aandacht ontsnapt. Wilt u het bedrag alsnog \
         overmaken? Heeft u al betaald, dan kunt u deze herinnering negeren.",
        "This payment may have slipped your attention. Could you please pay the amount? If \
         you have already paid, please ignore this reminder.",
    ),
    (
        2,
        "company",
        "Wij stuurden u eerder een herinnering, maar hebben uw betaling nog niet ontvangen. \
         Wilt u het bedrag binnen 7 dagen betalen?",
        "We sent you a reminder earlier but have not yet received your payment. Please pay \
         the amount within 7 days.",
    ),
    (
        3,
        "company",
        "Dit is onze laatste herinnering. Wij verzoeken u € 1.234,50 binnen 7 dagen te \
         betalen. Daarna dragen wij de vordering over voor incasso.",
        "This is our final reminder. Please pay €1,234.50 within 7 days. After that we will \
         hand the claim over for collection.",
    ),
    (
        3,
        "person",
        "Dit is onze laatste herinnering. U krijgt 14 dagen na ontvangst van deze herinnering \
         om € 1.234,50 te betalen. Betaalt u niet binnen deze 14 dagen, dan brengen wij \
         buitengerechtelijke incassokosten in rekening.",
        "This is our final reminder. You have 14 days after receiving this reminder to pay \
         €1,234.50. If you do not pay within these 14 days, we will charge extrajudicial \
         collection costs.",
    ),
];

fn fill(level: i32, buyer_kind: &str) -> ReminderFill<'_> {
    ReminderFill {
        level,
        number: "F-2026-0007",
        issue_date: "2026-03-02",
        due_date: "2026-04-01",
        outstanding: "1234.50",
        days_overdue: 23,
        organization: "Fictional Seller BV",
        iban: Some(IBAN),
        buyer_kind,
    }
}

fn subject(level: i32, locale: Locale) -> String {
    let prefix = match (level, locale) {
        (1, Locale::Nl) => "Herinnering",
        (2, Locale::Nl) => "Tweede herinnering",
        (3, Locale::Nl) => "Laatste herinnering",
        (1, Locale::En) => "Reminder",
        (2, Locale::En) => "Second reminder",
        _ => "Final reminder",
    };
    match locale {
        Locale::Nl => format!("{prefix}: factuur F-2026-0007 van Fictional Seller BV"),
        Locale::En => format!("{prefix}: invoice F-2026-0007 from Fictional Seller BV"),
    }
}

fn body(locale: Locale, ask: &str, pay: &str) -> String {
    match locale {
        Locale::Nl => format!(
            "Beste klant,\n\n{FACTS_NL}\n\n{ask}\n\n{pay}\n\n\
             Met vriendelijke groet,\nFictional Seller BV"
        ),
        Locale::En => format!(
            "Dear customer,\n\n{FACTS_EN}\n\n{ask}\n\n{pay}\n\nKind regards,\nFictional Seller BV"
        ),
    }
}

#[test]
fn r4_every_level_in_dutch_and_english() {
    for (level, kind, nl, en) in ASK {
        for (locale, ask, pay) in [(Locale::Nl, nl, PAY_NL), (Locale::En, en, PAY_EN)] {
            let text = reminder_text(&fill(level, kind), locale).unwrap();
            let expected = ReminderText {
                subject: subject(level, locale),
                body: body(locale, ask, pay),
            };
            assert_eq!(text, expected, "{level} {kind} {locale:?}");
        }
    }
}

#[test]
fn r4_only_a_person_gets_the_fourteen_day_wording_at_level_three() {
    assert_eq!(PERSON, "person");
    for level in [1, 2, 3] {
        for kind in ["company", "person"] {
            for locale in [Locale::Nl, Locale::En] {
                let text = reminder_text(&fill(level, kind), locale).unwrap();
                let fourteen = text.body.contains("14 ");
                assert_eq!(fourteen, level == 3 && kind == PERSON, "{level} {kind}");
            }
        }
    }
}

#[test]
fn r4_without_an_iban_the_reference_still_names_the_invoice() {
    let without = ReminderFill {
        iban: None,
        ..fill(1, "company")
    };
    let nl = reminder_text(&without, Locale::Nl).unwrap();
    let pay = "Betaal € 1.234,50 onder vermelding van betalingskenmerk F-2026-0007.";
    assert_eq!(nl.body, body(Locale::Nl, ASK[0].2, pay));
    let en = reminder_text(&without, Locale::En).unwrap();
    let pay = "Please pay €1,234.50, quoting payment reference F-2026-0007.";
    assert_eq!(en.body, body(Locale::En, ASK[0].3, pay));
    assert!(!en.body.contains("BE68"));
}

#[test]
fn r4_an_unknown_level_or_bad_input_is_an_error() {
    for level in [0, 4] {
        assert!(reminder_text(&fill(level, "company"), Locale::Nl).is_err());
    }
    let bad = ReminderFill {
        due_date: "2026-13-01",
        ..fill(1, "company")
    };
    assert!(reminder_text(&bad, Locale::En).is_err());
    let issued = ReminderFill {
        issue_date: "someday",
        ..fill(1, "company")
    };
    assert!(reminder_text(&issued, Locale::En).is_err());
    let amount = ReminderFill {
        outstanding: "twelve",
        ..fill(1, "company")
    };
    assert!(reminder_text(&amount, Locale::En).is_err());
}
