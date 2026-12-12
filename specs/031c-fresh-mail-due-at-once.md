# 031c: A freshly queued account mail is due at once, whatever the clock does

## Overview
`auth::deliver_due` picks rows with `next_attempt_at <= now()`. A new mail gets `next_attempt_at = now()` at insert. When the database clock steps backward between the insert and the delivery round (seen in Docker/WSL2 under load), a fresh mail is skipped and goes out one round later:
- **In production:** a verification or reset mail goes out a few seconds late.
- **In tests:** `api/tests/account_mail_http.rs` saw 0 mails sent, then 2. This failed the first gate run of job 104.

The structural fix is in the delivery query, not in the tests. A mail that has **never been attempted** (`attempts = 0`) is due at once. Backoff after a failed attempt keeps using `next_attempt_at`.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/crates/auth/src/account_mail.rs
backend/crates/auth/tests/account_mail.rs
backend/crates/api/tests/account_mail_http.rs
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

R1: In `deliver_due`, the selection becomes `status = 'queued' AND (attempts = 0 OR next_attempt_at <= now())`.
- The order stays `next_attempt_at, id`, so a fresh mail is not starved by retries and the reverse does not happen either.
- `FOR UPDATE SKIP LOCKED` and the batch size stay unchanged.

R2: Tests.

| File | Covers |
|---|---|
| `auth/tests/account_mail.rs` | a fresh mail with `next_attempt_at` set 1 hour in the **future** (simulating a backward clock step) is still delivered in the next round; a mail that failed once with a future `next_attempt_at` is **not** delivered; existing backoff, dead-letter and wipe tests stay green |
| `api/tests/account_mail_http.rs` | unchanged; it must pass 5 runs in a row in the worker's clone. Report the results in the notes. |

## Edge cases

E1: Two pollers at once. `SKIP LOCKED` still prevents a double send. The existing concurrency test, if there is one, stays green; if there is none, add one in `auth/tests/account_mail.rs`, bounded by `tokio::time::timeout`.

## Deviations
None.
