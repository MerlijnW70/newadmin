use db::DbError;
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::contact::Contact;
use crate::contact_query::contacts_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Invoice,
    Quote,
    Reminder,
}

fn addresses<'a>(found: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut unique: Vec<String> = Vec::new();
    for address in found {
        if !unique.iter().any(|seen| seen.eq_ignore_ascii_case(address)) {
            unique.push(address.to_string());
        }
    }
    unique
}

fn with_role(contacts: &[Contact], role: fn(&Contact) -> bool) -> Vec<String> {
    let chosen = contacts.iter().filter(|contact| role(contact));
    addresses(chosen.filter_map(|contact| contact.email.as_deref()))
}

fn or_else(chosen: Vec<String>, fallback: impl FnOnce() -> Vec<String>) -> Vec<String> {
    if chosen.is_empty() {
        fallback()
    } else {
        chosen
    }
}

pub fn resolve(contacts: &[Contact], client_email: Option<&str>, purpose: Purpose) -> Vec<String> {
    let invoice = || {
        let chosen = with_role(contacts, |contact| contact.receives_invoices);
        or_else(chosen, || addresses(client_email.into_iter()))
    };
    match purpose {
        Purpose::Invoice => invoice(),
        Purpose::Quote => {
            let chosen = with_role(contacts, |contact| contact.receives_quotes);
            let primary = || with_role(contacts, |contact| contact.is_primary);
            or_else(chosen, || or_else(primary(), invoice))
        }
        Purpose::Reminder => {
            let chosen = with_role(contacts, |contact| contact.receives_reminders);
            or_else(chosen, invoice)
        }
    }
}

pub async fn recipients(
    conn: &mut PgConnection,
    client_id: Uuid,
    purpose: Purpose,
) -> AppResult<Vec<String>> {
    let email: Option<Option<String>> =
        sqlx::query_scalar("SELECT email::text FROM clients WHERE id = $1")
            .bind(client_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(DbError::from)?;
    let email = email.ok_or(AppError::NotFound)?;
    let contacts = contacts_of(conn, client_id).await?;
    Ok(resolve(&contacts, email.as_deref(), purpose))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(email: Option<&str>, roles: [bool; 4]) -> Contact {
        let [
            is_primary,
            receives_invoices,
            receives_quotes,
            receives_reminders,
        ] = roles;
        Contact {
            id: Uuid::nil(),
            client_id: Uuid::nil(),
            name: "Ann".into(),
            job_title: None,
            email: email.map(String::from),
            phone: None,
            is_primary,
            receives_invoices,
            receives_quotes,
            receives_reminders,
            created_at: "c".into(),
            updated_at: "u".into(),
            version: 1,
        }
    }

    fn all(contacts: &[Contact], email: Option<&str>) -> [Vec<String>; 3] {
        [Purpose::Invoice, Purpose::Quote, Purpose::Reminder]
            .map(|purpose| resolve(contacts, email, purpose))
    }

    const EMPTY: Vec<String> = Vec::new();
    const NONE: [bool; 4] = [false; 4];
    const PRIMARY: [bool; 4] = [true, false, false, false];
    const INVOICES: [bool; 4] = [false, true, false, false];
    const QUOTES: [bool; 4] = [false, false, true, false];
    const REMINDERS: [bool; 4] = [false, false, false, true];

    #[test]
    fn e3_nothing_known_gives_an_empty_list() {
        assert_eq!(all(&[], None), [EMPTY, EMPTY, EMPTY]);
        let silent = [contact(Some("a@example.com"), NONE), contact(None, PRIMARY)];
        assert_eq!(all(&silent, None), [EMPTY, EMPTY, EMPTY]);
    }

    #[test]
    fn the_client_email_is_the_last_fallback() {
        let found = all(&[], Some("office@example.com"));
        let office = vec!["office@example.com".to_string()];
        assert_eq!(found, [office.clone(), office.clone(), office]);
    }

    #[test]
    fn each_purpose_prefers_its_own_role() {
        let contacts = [
            contact(Some("p@example.com"), PRIMARY),
            contact(Some("i@example.com"), INVOICES),
            contact(Some("q@example.com"), QUOTES),
            contact(Some("r@example.com"), REMINDERS),
        ];
        let found = all(&contacts, Some("office@example.com"));
        assert_eq!(
            found,
            [
                vec!["i@example.com".to_string()],
                vec!["q@example.com".to_string()],
                vec!["r@example.com".to_string()],
            ]
        );
    }

    #[test]
    fn quotes_fall_back_to_the_primary_then_to_invoices() {
        let primary = [
            contact(Some("i@example.com"), INVOICES),
            contact(Some("p@example.com"), PRIMARY),
        ];
        let found = resolve(&primary, Some("office@example.com"), Purpose::Quote);
        assert_eq!(found, ["p@example.com"]);
        let no_mail = [
            contact(None, PRIMARY),
            contact(Some("i@example.com"), INVOICES),
        ];
        let found = resolve(&no_mail, Some("office@example.com"), Purpose::Quote);
        assert_eq!(found, ["i@example.com"]);
        let found = resolve(
            &[contact(None, PRIMARY)],
            Some("o@example.com"),
            Purpose::Quote,
        );
        assert_eq!(found, ["o@example.com"]);
    }

    #[test]
    fn reminders_fall_back_to_the_invoice_result() {
        let contacts = [
            contact(Some("p@example.com"), PRIMARY),
            contact(Some("i@example.com"), INVOICES),
        ];
        let found = resolve(&contacts, Some("office@example.com"), Purpose::Reminder);
        assert_eq!(found, ["i@example.com"]);
    }

    #[test]
    fn e4_addresses_appear_once_in_contact_order() {
        let both = [true, true, true, true];
        let contacts = [
            contact(Some("b@example.com"), both),
            contact(Some("a@example.com"), INVOICES),
            contact(Some("B@example.com"), INVOICES),
            contact(None, INVOICES),
            contact(Some("a@example.com"), both),
        ];
        let found = resolve(&contacts, None, Purpose::Invoice);
        assert_eq!(found, ["b@example.com", "a@example.com"]);
        let found = resolve(&contacts, None, Purpose::Quote);
        assert_eq!(found, ["b@example.com", "a@example.com"]);
    }
}
