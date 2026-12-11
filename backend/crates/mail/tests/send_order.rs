#![cfg(test)]

pub mod support;

use mail::list_mail;
use support::{World, request};
use uuid::Uuid;

#[tokio::test]
async fn r2_newest_first_ignores_clock_steps() {
    let w = World::new().await;
    let id = w.invoice(None).await.id;
    let first = w.run(request(id)).await.unwrap();
    let sql = "UPDATE mail_messages SET created_at = now() + interval '1 hour' WHERE id = $1";
    let query = sqlx::query(sql).bind(first.id);
    query.execute(w.db().pool()).await.unwrap();
    let second = w.run(request(id)).await.unwrap();
    let listed = list_mail(w.db(), w.org, id).await.unwrap();
    let ids: Vec<Uuid> = listed.iter().map(|mail| mail.id).collect();
    assert_eq!(ids, [second.id, first.id]);
    assert!(listed[1].created_at > listed[0].created_at);
    w.drop().await;
}
