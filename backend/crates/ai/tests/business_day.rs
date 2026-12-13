#![cfg(test)]

use db::clock::today;
use kernel::MembershipRole as R;
use support::agent::World;
use support::{Scripted, end};

pub mod support;

#[tokio::test]
async fn e5_the_prompt_date_is_the_business_day_in_a_utc_session() {
    let w = World::new().await;
    let shown: String = sqlx::query_scalar("SHOW timezone")
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(shown, "UTC");
    let script = Scripted::new(vec![end(&["Hello."])]);
    w.turn(&script, R::Owner, "Which day is it?").await.unwrap();
    let mut conn = w.db().pool().acquire().await.unwrap();
    let expected = today(&mut conn).await.unwrap();
    let system = &script.requests()[0].system;
    let line = format!("Today's date is {expected}.");
    assert!(system.contains(&line), "{system}");
}
