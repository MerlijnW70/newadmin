use db::{Db, DbError};
use kernel::page::{Limit, Page, PageSize, decode_cursor, encode_cursor};
use kernel::{AppError, AppResult, TenantId};
use serde::Deserialize;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::contact_query::contacts_of;
use crate::model::{CLIENT_COLUMNS, Client, ClientPage, ClientRow};

pub const PAGE_SIZE: PageSize = PageSize::new(50, 100);

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, ToSchema)]
pub struct ListQuery {
    pub q: Option<String>,
    #[serde(default)]
    pub archived: bool,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

pub fn escape_like(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

fn pattern(q: Option<&str>) -> Option<String> {
    let q = q.map(str::trim).filter(|q| !q.is_empty())?;
    Some(format!("%{}%", escape_like(q)))
}

fn page(rows: Vec<ClientRow>, limit: Limit) -> ClientPage {
    let page = Page::from_overfetch(rows, limit, |row| encode_cursor(row.id, &row.sort_key));
    ClientPage {
        clients: page.items.into_iter().map(Client::from).collect(),
        next_cursor: page.next_cursor,
    }
}

pub async fn get_client(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<Client> {
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!("SELECT {CLIENT_COLUMNS} FROM clients WHERE id = $1");
    let row: Option<ClientRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(tx.conn())
        .await
        .map_err(DbError::from)?;
    let mut client = row.map(Client::from).ok_or(AppError::NotFound)?;
    let contacts = contacts_of(tx.conn(), id).await?;
    client.contacts = Some(contacts).filter(|found| !found.is_empty());
    tx.commit().await?;
    Ok(client)
}

pub async fn list_clients(db: &Db, tenant: TenantId, query: ListQuery) -> AppResult<ClientPage> {
    let (id, key) = query
        .cursor
        .as_deref()
        .map(decode_cursor)
        .transpose()?
        .unzip();
    let limit = PAGE_SIZE.limit(query.limit);
    let sql = format!(
        "SELECT {CLIENT_COLUMNS} FROM clients WHERE (archived_at IS NOT NULL) = $1 \
         AND ($2::text IS NULL OR name ILIKE $2 OR email::text ILIKE $2 \
         OR vat_number ILIKE $2 OR coc_number ILIKE $2 OR city ILIKE $2 \
         OR EXISTS (SELECT 1 FROM client_contacts c WHERE c.client_id = clients.id \
         AND (c.name ILIKE $2 OR c.email::text ILIKE $2))) \
         AND ($3::text IS NULL OR (lower(name), id) > ($3::text, $4::uuid)) \
         ORDER BY lower(name), id LIMIT $5"
    );
    let mut tx = db.tenant_tx(tenant).await?;
    let rows: Vec<ClientRow> = sqlx::query_as(&sql)
        .bind(query.archived)
        .bind(pattern(query.q.as_deref()))
        .bind(key)
        .bind(id)
        .bind(limit.overfetch())
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(page(rows, limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use kernel::Locale;
    use kernel::page::invalid_cursor;

    fn row(name: &str, id: u128) -> ClientRow {
        ClientRow {
            id: Uuid::from_u128(id),
            kind: "person".into(),
            name: name.into(),
            email: None,
            phone: None,
            vat_number: None,
            coc_number: None,
            street: None,
            postal_code: None,
            city: None,
            country_code: "NL".into(),
            payment_term_days: 30,
            notes: None,
            document_locale: Locale::Nl,
            archived_at: None,
            created_at: "c".into(),
            updated_at: "u".into(),
            version: 1,
            sort_key: name.to_lowercase(),
        }
    }

    #[test]
    fn limits_default_to_fifty_and_clamp_to_one_through_a_hundred() {
        let cases = [
            (None, 50),
            (Some(i64::MIN), 1),
            (Some(0), 1),
            (Some(1), 1),
            (Some(2), 2),
            (Some(99), 99),
            (Some(100), 100),
            (Some(101), 100),
            (Some(i64::MAX), 100),
        ];
        for (limit, clamped) in cases {
            assert_eq!(PAGE_SIZE.limit(limit).get(), clamped, "{limit:?}");
        }
    }

    #[test]
    fn search_terms_are_trimmed_and_escaped() {
        assert_eq!(escape_like(r"50%_a\b"), r"50\%\_a\\b");
        assert_eq!(pattern(Some(" 50% ")).as_deref(), Some(r"%50\%%"));
        assert_eq!(pattern(Some("_")).as_deref(), Some(r"%\_%"));
        assert_eq!(pattern(Some("Acme")).as_deref(), Some("%Acme%"));
        assert_eq!(pattern(Some("   ")), None);
        assert_eq!(pattern(None), None);
    }

    #[test]
    fn cursors_round_trip_and_reject_garbage() {
        let id = Uuid::from_u128(42);
        for key in ["", "acme bv", "ébène"] {
            let cursor = encode_cursor(id, key);
            assert!(!cursor.contains(['+', '/', '=']), "{cursor}");
            assert_eq!(decode_cursor(&cursor), Ok((id, key.to_string())));
        }
        let mut bad_utf8 = id.as_bytes().to_vec();
        bad_utf8.push(0xff);
        let short = URL_SAFE_NO_PAD.encode([1u8; 15]);
        for garbage in [
            "not a cursor",
            "!!",
            &short,
            &URL_SAFE_NO_PAD.encode(bad_utf8),
        ] {
            assert_eq!(decode_cursor(garbage), Err(invalid_cursor()), "{garbage}");
        }
        assert_eq!(invalid_cursor().code(), "invalid_cursor");
        assert_eq!(invalid_cursor().status_code(), 400);
    }

    #[test]
    fn pages_carry_a_cursor_only_when_more_rows_follow() {
        let rows = vec![row("Ann", 1), row("Bob", 2), row("Cas", 3)];
        let full = page(rows.clone(), PAGE_SIZE.limit(Some(2)));
        let names: Vec<_> = full.clients.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Ann", "Bob"]);
        let next = full.next_cursor.unwrap();
        assert_eq!(decode_cursor(&next), Ok((Uuid::from_u128(2), "bob".into())));
        let last = page(rows.clone(), PAGE_SIZE.limit(Some(3)));
        assert_eq!(last.clients.len(), 3);
        assert_eq!(last.next_cursor, None);
        assert_eq!(
            page(Vec::new(), PAGE_SIZE.limit(Some(1))),
            ClientPage {
                clients: Vec::new(),
                next_cursor: None
            }
        );
    }
}
