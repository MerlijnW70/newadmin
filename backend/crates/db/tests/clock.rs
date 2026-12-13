#![cfg(test)]

use db::TestDb;
use db::clock::{business_date, business_start, today};
use kernel::date::Date;
use sqlx::PgConnection;

async fn text(conn: &mut PgConnection, sql: &str) -> String {
    sqlx::query_scalar(sql).fetch_one(conn).await.unwrap()
}

#[test]
fn builders_place_the_business_zone_around_the_expression() {
    assert_eq!(
        business_date("x.at"),
        "(x.at AT TIME ZONE 'Europe/Amsterdam')::date"
    );
    assert_eq!(
        business_start("$1::date"),
        "($1::date)::timestamp AT TIME ZONE 'Europe/Amsterdam'"
    );
}

#[tokio::test]
async fn e4_today_is_the_business_day_in_a_utc_session() {
    let test_db = TestDb::create().await.unwrap();
    let mut tx = test_db.db().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL timezone = 'UTC'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let late = "'2026-12-31 23:30:00'::timestamptz";
    let sql = format!("SELECT to_char({}, 'YYYY-MM-DD')", business_date(late));
    assert_eq!(text(&mut tx, &sql).await, "2027-01-01");
    let session = format!("SELECT to_char({late}::date, 'YYYY-MM-DD')");
    assert_eq!(text(&mut tx, &session).await, "2026-12-31");
    let start = business_start("'2027-01-01'::date");
    let sql = format!("SELECT to_char({start}, 'YYYY-MM-DD HH24:MI')");
    assert_eq!(text(&mut tx, &sql).await, "2026-12-31 23:00");
    let expected = text(
        &mut tx,
        "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date, 'YYYY-MM-DD')",
    )
    .await;
    let found = today(&mut tx).await.unwrap();
    assert_eq!(Some(found), Date::parse(&expected));
    tx.rollback().await.unwrap();
    test_db.drop_db().await.unwrap();
}
