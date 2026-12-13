#![cfg(test)]

use ai::budget::{check, exhausted, spent_today};
use ai::{ensure_within, run_turn};
use config::AiSettings;
use kernel::{AppError, MembershipRole as R, TenantId};
use support::agent::{World, chat, client_input, one};
use support::{Scripted, end, tool_use, usage};

pub mod support;

const TODAY: &str = "now()";
const MIDNIGHT: &str =
    "date_trunc('day', now() AT TIME ZONE 'Europe/Amsterdam') AT TIME ZONE 'Europe/Amsterdam'";
const YESTERDAY: &str = "(date_trunc('day', now() AT TIME ZONE 'Europe/Amsterdam') \
                         AT TIME ZONE 'Europe/Amsterdam') - interval '1 second'";

async fn spend(w: &World, org: TenantId, (input, output, cache): (i64, i64, i64), at: &str) {
    let sql = format!(
        "INSERT INTO ai_usage (organization_id, user_id, mode, model, rounds, input_tokens, \
         output_tokens, cache_read_input_tokens, cache_creation_input_tokens, created_at) \
         VALUES ($1, $2, 'live', 'scripted-model', 1, $3, $4, $5, $5, {at})"
    );
    sqlx::query(&sql)
        .bind(org.as_uuid())
        .bind(w.owner.as_uuid())
        .bind(input)
        .bind(output)
        .bind(cache)
        .execute(w.db().pool())
        .await
        .unwrap();
}

async fn within(w: &World, budget: u64) -> Result<(), AppError> {
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let result = ensure_within(tx.conn(), w.org, budget).await;
    tx.commit().await.unwrap();
    result
}

async fn spent(w: &World) -> u64 {
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let spent = spent_today(tx.conn(), w.org).await.unwrap();
    tx.commit().await.unwrap();
    spent
}

fn budgeted(budget: u64) -> AiSettings {
    AiSettings {
        max_tokens: 4096,
        daily_token_budget: Some(budget),
        ..AiSettings::default()
    }
}

async fn other_org(w: &World) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Other Fictional BV', 'other-fictional') \
               RETURNING id";
    TenantId::from_uuid(one(w.db(), sql).await)
}

#[tokio::test]
async fn r5_the_budget_counts_input_and_output_tokens_since_amsterdam_midnight() {
    let w = World::new().await;
    assert_eq!(spent(&w).await, 0);
    within(&w, 1).await.unwrap();
    spend(&w, w.org, (600, 300, 5000), TODAY).await;
    spend(&w, w.org, (50, 49, 0), MIDNIGHT).await;
    spend(&w, w.org, (7000, 7000, 0), YESTERDAY).await;
    let other = other_org(&w).await;
    spend(&w, other, (9000, 9000, 0), TODAY).await;
    assert_eq!(spent(&w).await, 999);
    within(&w, 1000).await.unwrap();
    assert_eq!(within(&w, 999).await, Err(exhausted()));
    assert_eq!(within(&w, 998).await, Err(exhausted()));
    assert_eq!(
        exhausted(),
        AppError::LimitReached {
            code: kernel::codes::AI_BUDGET_EXHAUSTED
        }
    );
    assert_eq!(exhausted().status_code(), 429);
    assert_eq!(exhausted().code().as_str(), "ai_budget_exhausted");
    check(w.db(), w.org, None, u64::MAX).await.unwrap();
    check(w.db(), w.org, Some(1100), 100).await.unwrap();
    assert_eq!(
        check(w.db(), w.org, Some(1100), 101).await,
        Err(exhausted())
    );
    assert_eq!(check(w.db(), w.org, Some(50), 100).await, Err(exhausted()));
    w.drop().await;
}

#[tokio::test]
async fn e5_a_used_up_budget_refuses_the_turn_before_the_provider() {
    let w = World::new().await;
    spend(&w, w.org, (600, 400, 0), TODAY).await;
    spend(&w, w.org, (5000, 5000, 0), YESTERDAY).await;
    let provider = Scripted::new(vec![end(&["Hello."])]);
    let input = chat("How many clients?", None);
    let refused = run_turn(
        w.db(),
        &provider,
        &budgeted(1000),
        w.owner,
        w.org,
        R::Owner,
        input,
    )
    .await;
    assert_eq!(refused, Err(exhausted()));
    assert!(provider.requests().is_empty());
    assert_eq!(w.count("ai_usage").await, 2);
    let input = chat("How many clients?", None);
    let settings = budgeted(1001);
    let allowed = run_turn(
        w.db(),
        &provider,
        &settings,
        w.owner,
        w.org,
        R::Owner,
        input,
    );
    assert_eq!(allowed.await.unwrap().reply, "Hello.");
    assert_eq!(provider.requests().len(), 1);
    assert_eq!(w.count("ai_usage").await, 3);
    w.drop().await;
}

#[tokio::test]
async fn e6_a_turn_that_reaches_the_budget_stops_after_its_round() {
    let w = World::new().await;
    spend(&w, w.org, (10, 10, 0), TODAY).await;
    let provider = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client_input()),
        end(&["Done."]),
    ]);
    let input = chat("Add a client", None);
    let settings = budgeted(35);
    let stopped = run_turn(
        w.db(),
        &provider,
        &settings,
        w.owner,
        w.org,
        R::Owner,
        input,
    )
    .await;
    assert_eq!(stopped, Err(exhausted()));
    assert_eq!(provider.requests().len(), 1);
    let rows = w.usage_rows().await;
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&w.row("live", "scripted-model", 1, usage(1))));
    assert_eq!(w.count("ai_proposals").await, 0);
    assert_eq!(w.count("clients").await, 0);
    let provider = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client_input()),
        end(&["Done."]),
    ]);
    let input = chat("Add a client", None);
    let settings = budgeted(51);
    let outcome = run_turn(
        w.db(),
        &provider,
        &settings,
        w.owner,
        w.org,
        R::Owner,
        input,
    );
    let outcome = outcome.await.unwrap();
    assert_eq!(outcome.rounds, 2);
    assert!(outcome.proposal.is_some());
    w.drop().await;
}
