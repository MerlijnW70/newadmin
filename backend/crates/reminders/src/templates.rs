use kernel::format::{date, inconsistent, money};
use kernel::{AppResult, Locale};

pub const PERSON: &str = "person";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReminderFill<'a> {
    pub level: i32,
    pub number: &'a str,
    pub issue_date: &'a str,
    pub due_date: &'a str,
    pub outstanding: &'a str,
    pub days_overdue: i64,
    pub organization: &'a str,
    pub iban: Option<&'a str>,
    pub buyer_kind: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderText {
    pub subject: String,
    pub body: String,
}

struct Shown<'a> {
    number: &'a str,
    issued: String,
    due: String,
    amount: String,
    days: i64,
    organization: &'a str,
}

fn subject(fill: &ReminderFill<'_>, locale: Locale) -> AppResult<String> {
    let (number, organization) = (fill.number, fill.organization);
    Ok(match (fill.level, locale) {
        (1, Locale::Nl) => format!("Herinnering: factuur {number} van {organization}"),
        (1, Locale::En) => format!("Reminder: invoice {number} from {organization}"),
        (2, Locale::Nl) => format!("Tweede herinnering: factuur {number} van {organization}"),
        (2, Locale::En) => format!("Second reminder: invoice {number} from {organization}"),
        (3, Locale::Nl) => format!("Laatste herinnering: factuur {number} van {organization}"),
        (3, Locale::En) => format!("Final reminder: invoice {number} from {organization}"),
        _ => return Err(inconsistent("level")),
    })
}

fn facts(shown: &Shown<'_>, locale: Locale) -> String {
    let Shown {
        number,
        issued,
        due,
        amount,
        days,
        ..
    } = shown;
    match locale {
        Locale::Nl => format!(
            "Factuur {number} van {issued} had uiterlijk {due} betaald moeten zijn. \
             Het openstaande bedrag is {amount}. Aantal dagen na de vervaldatum: {days}."
        ),
        Locale::En => format!(
            "Invoice {number} of {issued} was due on {due}. \
             The amount outstanding is {amount}. Days past the due date: {days}."
        ),
    }
}

fn payment(shown: &Shown<'_>, iban: Option<&str>, locale: Locale) -> String {
    let Shown {
        number,
        amount,
        organization,
        ..
    } = shown;
    match (iban, locale) {
        (Some(iban), Locale::Nl) => format!(
            "Maak {amount} over naar {iban} ten name van {organization}, \
             onder vermelding van betalingskenmerk {number}."
        ),
        (Some(iban), Locale::En) => format!(
            "Please transfer {amount} to {iban} in the name of {organization}, \
             quoting payment reference {number}."
        ),
        (None, Locale::Nl) => {
            format!("Betaal {amount} onder vermelding van betalingskenmerk {number}.")
        }
        (None, Locale::En) => {
            format!("Please pay {amount}, quoting payment reference {number}.")
        }
    }
}

fn request(fill: &ReminderFill<'_>, amount: &str, locale: Locale) -> AppResult<String> {
    let person = fill.buyer_kind == PERSON;
    Ok(match (fill.level, person, locale) {
        (1, _, Locale::Nl) => {
            "Wellicht is deze betaling aan uw aandacht ontsnapt. Wilt u het bedrag \
             alsnog overmaken? Heeft u al betaald, dan kunt u deze herinnering negeren."
                .to_string()
        }
        (1, _, Locale::En) => "This payment may have slipped your attention. Could you \
             please pay the amount? If you have already paid, please ignore this reminder."
            .to_string(),
        (2, _, Locale::Nl) => "Wij stuurden u eerder een herinnering, maar hebben uw \
             betaling nog niet ontvangen. Wilt u het bedrag binnen 7 dagen betalen?"
            .to_string(),
        (2, _, Locale::En) => "We sent you a reminder earlier but have not yet received \
             your payment. Please pay the amount within 7 days."
            .to_string(),
        (3, true, Locale::Nl) => format!(
            "Dit is onze laatste herinnering. U krijgt 14 dagen na ontvangst van deze \
             herinnering om {amount} te betalen. Betaalt u niet binnen deze 14 dagen, dan \
             brengen wij buitengerechtelijke incassokosten in rekening."
        ),
        (3, true, Locale::En) => format!(
            "This is our final reminder. You have 14 days after receiving this reminder \
             to pay {amount}. If you do not pay within these 14 days, we will charge \
             extrajudicial collection costs."
        ),
        (3, false, Locale::Nl) => format!(
            "Dit is onze laatste herinnering. Wij verzoeken u {amount} binnen 7 dagen te \
             betalen. Daarna dragen wij de vordering over voor incasso."
        ),
        (3, false, Locale::En) => format!(
            "This is our final reminder. Please pay {amount} within 7 days. After that we \
             will hand the claim over for collection."
        ),
        _ => return Err(inconsistent("level")),
    })
}

pub fn reminder_text(fill: &ReminderFill<'_>, locale: Locale) -> AppResult<ReminderText> {
    let shown = Shown {
        number: fill.number,
        issued: date(fill.issue_date, locale)?,
        due: date(fill.due_date, locale)?,
        amount: money(fill.outstanding, locale)?,
        days: fill.days_overdue,
        organization: fill.organization,
    };
    let subject = subject(fill, locale)?;
    let lines = [
        facts(&shown, locale),
        request(fill, &shown.amount, locale)?,
        payment(&shown, fill.iban, locale),
    ]
    .join("\n\n");
    let organization = fill.organization;
    let body = match locale {
        Locale::Nl => format!("Beste klant,\n\n{lines}\n\nMet vriendelijke groet,\n{organization}"),
        Locale::En => format!("Dear customer,\n\n{lines}\n\nKind regards,\n{organization}"),
    };
    Ok(ReminderText { subject, body })
}
