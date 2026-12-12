use std::collections::{HashMap, HashSet};

use clients::{ValidClient, validate};
use db::DbError;
use kernel::Code;
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::batch::{ImportBatch, ImportClient, client_input, external_id_fits};
use crate::report::{
    Action, ClientPlan, DROPPED_INVALID, ImportError, ImportWarning, MatchField, RecordKind,
};

pub const INVALID_EXTERNAL_ID: Code = Code::new("invalid_external_id");
pub const DUPLICATE_EXTERNAL_ID: Code = Code::new("duplicate_external_id");
pub const POSTAL_CODE_FIELD: &str = "address.postal_code";

pub(crate) fn lenient(client: &ImportClient) -> (ImportClient, Option<ImportWarning>) {
    let mut kept = client.clone();
    let Err(AppError::Validation { fields }) = validate(&client_input(client)) else {
        return (kept, None);
    };
    if !fields.iter().any(|found| found.field == POSTAL_CODE_FIELD) {
        return (kept, None);
    }
    let warning = ImportWarning {
        code: DROPPED_INVALID.to_string(),
        external_id: client.external_id.clone(),
        field: POSTAL_CODE_FIELD.into(),
        ours: String::new(),
        theirs: kept.address.postal_code.take().unwrap_or_default(),
    };
    (kept, Some(warning))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Existing {
    vat_number: HashMap<String, Uuid>,
    coc_number: HashMap<String, Uuid>,
    email: HashMap<String, Uuid>,
}

type ExistingRow = (Uuid, Option<String>, Option<String>, Option<String>);

impl Existing {
    fn from_rows(rows: Vec<ExistingRow>) -> Existing {
        let mut existing = Existing::default();
        for (id, vat_number, coc_number, email) in rows {
            let slots = [
                (&mut existing.vat_number, vat_number),
                (&mut existing.coc_number, coc_number),
                (&mut existing.email, email),
            ];
            for (map, key) in slots {
                if let Some(key) = key {
                    map.entry(key).or_insert(id);
                }
            }
        }
        existing
    }

    pub(crate) fn find(&self, client: &ValidClient) -> Option<(Uuid, MatchField)> {
        let lookups = [
            (&self.vat_number, &client.vat_number, MatchField::VatNumber),
            (&self.coc_number, &client.coc_number, MatchField::CocNumber),
            (&self.email, &client.email, MatchField::Email),
        ];
        lookups.into_iter().find_map(|(map, key, field)| {
            let id = map.get(key.as_deref()?)?;
            Some((*id, field))
        })
    }
}

async fn existing(conn: &mut PgConnection, valid: &[&ValidClient]) -> AppResult<Existing> {
    let keys = |pick: fn(&ValidClient) -> &Option<String>| -> Vec<String> {
        valid.iter().filter_map(|c| pick(c).clone()).collect()
    };
    let rows: Vec<ExistingRow> = sqlx::query_as(
        "SELECT id, vat_number, coc_number, lower(email::text) FROM clients \
         WHERE vat_number = ANY($1) OR coc_number = ANY($2) OR email = ANY($3::citext[]) \
         ORDER BY created_at, id",
    )
    .bind(keys(|c| &c.vat_number))
    .bind(keys(|c| &c.coc_number))
    .bind(keys(|c| &c.email))
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(Existing::from_rows(rows))
}

pub(crate) fn repeated<'a>(ids: impl Iterator<Item = &'a str>) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    ids.filter(|id| !seen.insert(*id)).collect()
}

pub(crate) fn id_errors(kind: RecordKind, id: &str, repeated: &HashSet<&str>) -> Vec<ImportError> {
    let mut errors = Vec::new();
    if !external_id_fits(id) {
        errors.push(ImportError::new(
            kind,
            id,
            "external_id",
            INVALID_EXTERNAL_ID,
        ));
    }
    if repeated.contains(id) {
        errors.push(ImportError::new(
            kind,
            id,
            "external_id",
            DUPLICATE_EXTERNAL_ID,
        ));
    }
    errors
}

fn plan_entry(
    external_id: &str,
    action: Action,
    target_id: Option<Uuid>,
    matched_on: Option<MatchField>,
) -> ClientPlan {
    ClientPlan {
        external_id: external_id.into(),
        action,
        target_id,
        matched_on,
    }
}

pub(crate) async fn plan_clients(
    conn: &mut PgConnection,
    batch: &ImportBatch,
    refs: &HashMap<String, Uuid>,
) -> AppResult<(Vec<ClientPlan>, Vec<ImportError>, Vec<ImportWarning>)> {
    let repeated = repeated(batch.clients.iter().map(|c| c.external_id.as_str()));
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut checked = Vec::new();
    for client in &batch.clients {
        let id = client.external_id.as_str();
        if refs.contains_key(id) {
            checked.push(None);
            continue;
        }
        let mut found = id_errors(RecordKind::Client, id, &repeated);
        let (client, warning) = lenient(client);
        warnings.extend(warning);
        let valid = match validate(&client_input(&client)) {
            Ok(valid) => Some(valid),
            Err(error) => {
                found.extend(ImportError::from_fields(RecordKind::Client, id, error));
                None
            }
        };
        let valid = valid.filter(|_| found.is_empty());
        checked.push(Some(valid));
        errors.extend(found);
    }
    let valid: Vec<&ValidClient> = checked.iter().flatten().flatten().collect();
    let existing = existing(conn, &valid).await?;
    let plans = batch.clients.iter().zip(&checked).map(|(client, checked)| {
        let id = client.external_id.as_str();
        match checked {
            None => plan_entry(id, Action::AlreadyImported, refs.get(id).copied(), None),
            Some(None) => plan_entry(id, Action::Error, None, None),
            Some(Some(valid)) => match existing.find(valid) {
                Some((target, field)) => plan_entry(id, Action::Link, Some(target), Some(field)),
                None => plan_entry(id, Action::Create, None, None),
            },
        }
    });
    Ok((plans.collect(), errors, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clients::AddressInput;

    fn import_client(postal: Option<&str>, country: Option<&str>, email: &str) -> ImportClient {
        ImportClient {
            external_id: "k1".into(),
            kind: "company".into(),
            name: "Testbedrijf".into(),
            email: Some(email.into()),
            phone: None,
            vat_number: None,
            coc_number: None,
            address: AddressInput {
                postal_code: postal.map(String::from),
                country_code: country.map(String::from),
                ..AddressInput::default()
            },
            payment_term_days: None,
            document_locale: None,
        }
    }

    #[test]
    fn invalid_postal_codes_are_dropped_with_a_warning() {
        let (kept, warning) = lenient(&import_client(Some("9723"), Some("NL"), "a@example.test"));
        assert_eq!(kept.address.postal_code, None);
        assert_eq!(kept.address.country_code.as_deref(), Some("NL"));
        let expected = ImportWarning {
            code: "dropped_invalid".into(),
            external_id: "k1".into(),
            field: "address.postal_code".into(),
            ours: String::new(),
            theirs: "9723".into(),
        };
        assert_eq!(warning, Some(expected));
        let kept_as_is = [
            (Some("9723 AB"), Some("NL")),
            (Some("9723"), Some("BE")),
            (None, Some("NL")),
        ];
        for (postal, country) in kept_as_is {
            let client = import_client(postal, country, "a@example.test");
            assert_eq!(lenient(&client), (client.clone(), None));
        }
        let other = import_client(Some("9723 AB"), Some("NL"), "not-an-email");
        assert_eq!(lenient(&other), (other.clone(), None));
        let both = import_client(Some("9723"), Some("NL"), "not-an-email");
        let (kept, warning) = lenient(&both);
        assert_eq!(kept.address.postal_code, None);
        assert_eq!(kept.email, both.email);
        assert_eq!(warning.map(|w| w.theirs), Some("9723".into()));
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn s(value: &str) -> Option<String> {
        Some(value.into())
    }

    fn client(vat: Option<&str>, coc: Option<&str>, email: Option<&str>) -> ValidClient {
        ValidClient {
            vat_number: vat.map(String::from),
            coc_number: coc.map(String::from),
            email: email.map(String::from),
            ..ValidClient::default()
        }
    }

    #[test]
    fn matches_go_vat_then_coc_then_email_and_the_oldest_wins() {
        let existing = Existing::from_rows(vec![
            (id(1), s("NL000099998B57"), None, s("a@example.test")),
            (id(2), s("NL000099998B57"), s("00000002"), None),
            (id(3), None, s("00000003"), s("b@example.test")),
        ]);
        let all = client(
            Some("NL000099998B57"),
            Some("00000003"),
            Some("b@example.test"),
        );
        assert_eq!(existing.find(&all), Some((id(1), MatchField::VatNumber)));
        let coc = client(
            Some("DE000000001"),
            Some("00000002"),
            Some("a@example.test"),
        );
        assert_eq!(existing.find(&coc), Some((id(2), MatchField::CocNumber)));
        let email = client(None, Some("00000009"), Some("b@example.test"));
        assert_eq!(existing.find(&email), Some((id(3), MatchField::Email)));
        assert_eq!(existing.find(&client(None, None, None)), None);
        assert_eq!(
            existing.find(&client(Some("x"), Some("y"), Some("z"))),
            None
        );
    }

    #[test]
    fn external_ids_must_fit_and_be_unique() {
        let repeated = repeated(["a", "b", "a", "c", "a"].into_iter());
        assert_eq!(repeated, HashSet::from(["a"]));
        let kind = RecordKind::Client;
        assert_eq!(id_errors(kind, "b", &repeated), Vec::new());
        let duplicate = ImportError::new(kind, "a", "external_id", DUPLICATE_EXTERNAL_ID);
        assert_eq!(id_errors(kind, "a", &repeated), vec![duplicate]);
        let invalid = ImportError::new(kind, "", "external_id", INVALID_EXTERNAL_ID);
        assert_eq!(id_errors(kind, "", &repeated), vec![invalid]);
    }
}
