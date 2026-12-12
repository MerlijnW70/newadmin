# 031b: MCP rate limit over the last 60 seconds (a sliding window)

## Overview
The MCP and agent tool-call limit (`APP_MCP_CALLS_PER_MINUTE`) counts per **calendar minute** (`date_trunc('minute')`). That has two problems:
1. **Product:** around a minute boundary a client can make twice the limit within a few seconds (the end of one minute plus the start of the next).
2. **Tests:** `api/tests/mcp_http.rs` `r5_r6_tool_calls_above_the_limit_are_429_with_retry_after` failed during the 028a merge, because its three calls fell across a minute boundary and the counter reset.

The fix is structural: count the calls in the **last 60 seconds**, using one bucket per second. A minute boundary no longer matters.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/migrations/0044_agent_rate_seconds.sql
backend/crates/agents/src/rate.rs
backend/crates/agents/tests/rate.rs
backend/crates/api/tests/mcp_http.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm --filter @app/web run build
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Storage. Migration `0044_agent_rate_seconds.sql` keeps the `agent_rate` table. From now on `window_start` holds the bucket start truncated to the **second**. Existing minute rows may be deleted in the migration, because they are short-lived counters. The retention and `prune_rate` stay as they are.

R2: Counting (`rate.rs`), `hit` and `hit_at`. These run in one transaction:
1. Take a transaction-level advisory lock per grant, for example `pg_advisory_xact_lock` on a hash of the grant id, so two concurrent calls are counted correctly.
2. Upsert the bucket for `date_trunc('second', at)`.
3. Sum `count` over the buckets with `window_start > at - 60 s`.

**Decision:**
- Limited when the sum is above the limit.
- `retry_after` = the seconds until the oldest bucket in the window leaves it: `ceil(oldest + 60 s - at)`, at least 1 and at most 60.
- `RATE_WINDOW_SECS` stays at 60.

A call that is refused is still counted, as it is today, so hammering does not shorten the wait.

R3: Tests.

| File | Covers |
|---|---|
| `agents/tests/rate.rs` (with `hit_at` and fixed times) | the limit is reached exactly; a boundary at `:59.5` then `:00.2` still counts as one window (the bug this job fixes); `retry_after` follows the oldest bucket; calls more than 60 s apart are allowed again; the advisory lock gives exactly limit + 1 counted calls for 10 concurrent calls; grants are separate; the existing prune behaviour |
| `api/tests/mcp_http.rs` | the rate test stays as it is and passes without depending on the time of day; change its assertions only if `retry_after` semantics require it |

## Edge cases

E1: A backward clock step means `at` can be earlier than existing buckets. The sum uses `window_start > at - 60 s`, so newer buckets still count. The client is never allowed more calls because of a backward step.

## Deviations
None.
