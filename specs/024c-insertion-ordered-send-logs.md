# 024c: Insertion-ordered send logs

## Overview
A merge run of 025a failed once in `peppol/tests/send.rs::r4_e4_only_live_transmissions_are_unique`. A transmission inserted later got an earlier `created_at` than a row inserted before it, so the "newest first" list put the wrong row on top. `created_at` comes from `now()`, which is wall-clock time. When the database host's clock is stepped backwards, for example by a time sync on a container VM, later rows can carry earlier timestamps.

The Peppol transmission log and the mail send log are per-document histories, where the order of insertion is the meaning: "the last attempt". Their order must not depend on the wall clock. This job gives both tables a monotonic insertion sequence and orders by it. Timestamps stay for display.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.

```lightjob-scope
backend/migrations/0037_send_log_sequence.sql
backend/crates/peppol/src/transmissions.rs
backend/crates/peppol/tests/send.rs
backend/crates/mail/src/query.rs
backend/crates/mail/tests/send.rs
backend/crates/mail/tests/support/mod.rs
backend/crates/mail/tests/send_order.rs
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

R1: Migration `0037_send_log_sequence.sql`.
- Add `seq bigint GENERATED ALWAYS AS IDENTITY` to `peppol_transmissions` and `mail_messages`. Existing rows get values in the order of `created_at, id`.
- Each table gets a unique index on `(tenant_id, document_id, seq DESC)`, replacing its `created_at` listing index where one exists.

R2: Ordering.
- `peppol::list_transmissions` orders by `seq DESC`.
- The mail send log query in `mail/src/query.rs` orders by `seq DESC`.
- `seq` is not exposed in the API views, so the contract does not change.

R3: Tests.
- `peppol/tests/send.rs::r4_e4_only_live_transmissions_are_unique` keeps its assertions.
- One new test per crate forces the wall-clock problem without depending on real time. It inserts a row, sets that row's `created_at` one hour into the future with SQL, sends again, and asserts that the newer send is still listed first:
  - `peppol/tests/send.rs::r2_newest_first_ignores_clock_steps`;
  - `mail/tests/send_order.rs::r2_newest_first_ignores_clock_steps`.
- `mail/tests/send.rs` is at 492 lines, so do not squeeze it. Move its shared test fixture (the `World` type and its helpers) into `mail/tests/support/mod.rs`, used through `mod support;` by both `send.rs` and the new `send_order.rs`. The existing tests in `send.rs` stay as they are, in their current formatting.

## Edge cases

E1: Identity values are never reused after a rollback. That is fine: only their order matters, not gaps.

## Deviations
None.
