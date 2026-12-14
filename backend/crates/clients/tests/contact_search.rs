#![cfg(test)]

pub mod support;

use clients::{Client, ContactInput, ListQuery, Purpose, list_clients, recipients};
use kernel::{AppError, AppResult, TenantId};
use sqlx::types::Uuid;
use support::{World, person};

async fn names(w: &World, q: &str, limit: Option<i64>) -> Vec<String> {
    let mut found = Vec::new();
    let mut cursor = None;
    loop {
        let query = ListQuery {
            q: Some(q.into()),
            limit,
            cursor,
            ..ListQuery::default()
        };
        let page = list_clients(w.db(), w.org, query).await.unwrap();
        for client in page.clients {
            assert_eq!(client.contacts, None);
            found.push(client.name);
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return found,
        }
    }
}

async fn resolve(w: &World, org: TenantId, id: Uuid, purpose: Purpose) -> AppResult<Vec<String>> {
    let mut tx = w.db().tenant_tx(org).await.unwrap();
    let found = recipients(tx.conn(), id, purpose).await;
    tx.commit().await.unwrap();
    found
}

async fn all(w: &World, client: &Client) -> [Vec<String>; 3] {
    let mut found = [Vec::new(), Vec::new(), Vec::new()];
    let purposes = [Purpose::Invoice, Purpose::Quote, Purpose::Reminder];
    for (slot, purpose) in found.iter_mut().zip(purposes) {
        *slot = resolve(w, w.org, client.id, purpose).await.unwrap();
    }
    found
}

fn role(name: &str, email: &str, edit: fn(&mut ContactInput)) -> ContactInput {
    let mut input = person(name, Some(email));
    edit(&mut input);
    input
}

#[tokio::test]
async fn r6_search_finds_a_client_once_by_its_contacts() {
    let w = World::new().await;
    let alpha = w.client("Alpha Fictional BV", None).await;
    let beta = w.client("Beta Fictional BV", None).await;
    let gamma = w.client("Gamma Fictional BV", None).await;
    w.client("Delta Fictional BV", None).await;
    w.add(&alpha, person("Zed Example", Some("zed@example.com")))
        .await;
    w.add(&alpha, person("Zed Other", Some("zed.other@example.com")))
        .await;
    w.add(&gamma, person("Yan", Some("finance.zed@example.com")))
        .await;
    w.add(&beta, person("Xi 50%", None)).await;
    let both = ["Alpha Fictional BV", "Gamma Fictional BV"];
    assert_eq!(names(&w, "zed", None).await, both);
    assert_eq!(names(&w, "ZED", Some(1)).await, both);
    assert_eq!(names(&w, "zed.other@", None).await, ["Alpha Fictional BV"]);
    assert_eq!(names(&w, "finance.zed", None).await, ["Gamma Fictional BV"]);
    assert_eq!(names(&w, "50%", None).await, ["Beta Fictional BV"]);
    assert_eq!(names(&w, "0_", None).await, Vec::<String>::new());
    assert_eq!(names(&w, "fictional", Some(1)).await.len(), 4);
    let mut other = names(&w, "", Some(3)).await;
    other.sort();
    assert_eq!(names(&w, "", None).await, other);
    w.drop().await;
}

#[tokio::test]
async fn r5_recipients_follow_the_contact_roles_with_fallbacks() {
    let w = World::new().await;
    let client = w.client("Fictional Bakery BV", None).await;
    let empty: [Vec<String>; 3] = Default::default();
    assert_eq!(all(&w, &client).await, empty);
    let client = w.set_email(&client, "office@example.com").await;
    let office = vec!["office@example.com".to_string()];
    let fallback = [office.clone(), office.clone(), office.clone()];
    assert_eq!(all(&w, &client).await, fallback);
    w.add(&client, person("Primary", Some("primary@example.com")))
        .await;
    let quote = vec!["primary@example.com".to_string()];
    assert_eq!(all(&w, &client).await, [office.clone(), quote, office]);
    w.add(
        &client,
        role("Inv", "inv@example.com", |i| i.receives_invoices = true),
    )
    .await;
    w.add(
        &client,
        role("Q", "q@example.com", |i| i.receives_quotes = true),
    )
    .await;
    w.add(
        &client,
        role("R", "r@example.com", |i| i.receives_reminders = true),
    )
    .await;
    let both = |i: &mut ContactInput| {
        i.receives_invoices = true;
        i.receives_reminders = true;
    };
    w.add(&client, role("Inv2", "INV@example.com", both)).await;
    let found = all(&w, &client).await;
    let expected = [
        vec!["inv@example.com".to_string()],
        vec!["q@example.com".to_string()],
        vec!["r@example.com".to_string(), "inv@example.com".to_string()],
    ];
    assert_eq!(found, expected);
    w.drop().await;
}

#[tokio::test]
async fn r5_recipients_of_unknown_or_foreign_clients_are_not_found() {
    let w = World::new().await;
    let client = w.client("Fictional Mill", Some("mill@example.com")).await;
    let foreign = resolve(&w, w.other, client.id, Purpose::Invoice).await;
    assert_eq!(foreign, Err(AppError::NotFound));
    let unknown = resolve(&w, w.org, Uuid::new_v4(), Purpose::Quote).await;
    assert_eq!(unknown, Err(AppError::NotFound));
    let own = resolve(&w, w.org, client.id, Purpose::Reminder).await;
    assert_eq!(own, Ok(vec!["mill@example.com".to_string()]));
    w.drop().await;
}
