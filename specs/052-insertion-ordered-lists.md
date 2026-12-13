# 052: Lists follow insertion order, not the wall clock

## Overview
A full gate run of job 115 failed once in `invoicing/tests/issue_effects.rs` (`e1_issuing_numbers_dates_and_freezes_the_parties`): the document list put the second invoice after the first. The list orders by `created_at DESC, id DESC`, and `created_at` comes from `now()`, which is wall-clock time. When the database host's clock is stepped backwards (a time sync on the container VM, seen before in 024c and 030j), a row inserted later can carry an earlier timestamp, and every "newest first" or "in order of creation" list is then wrong, including its keyset cursors.

024c fixed this for the Peppol and mail send logs with a monotonic insertion sequence. This job applies the same structural fix to every list whose order means "order of creation", so no list depends on the wall clock. Timestamps stay for display and for time-window filters.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.

```lightjob-scope
backend/migrations/0050_insertion_sequence.sql
backend/crates/agents/src/grants.rs
backend/crates/auth/src/account.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/passkey.rs
backend/crates/bank/src/matching.rs
backend/crates/bank/src/query.rs
backend/crates/commands/src/audit.rs
backend/crates/documents/src/query.rs
backend/crates/documents/src/relation.rs
backend/crates/importer/src/clients.rs
backend/crates/importer/src/report.rs
backend/crates/members/src/list.rs
backend/crates/outbox/src/admin.rs
backend/crates/outbox/src/dispatch.rs
backend/crates/payments/src/query.rs
backend/crates/proposals/src/query.rs
backend/crates/documents/tests/list_order.rs
backend/crates/db/src/testing.rs
backend/crates/ai/tests/support/agent.rs
backend/crates/documents/tests/documents_list.rs
backend/crates/auth/tests/auth.rs
backend/crates/api/tests/auth_http.rs
backend/crates/db/tests/template.rs
backend/crates/api/tests/outbox_http.rs
backend/crates/api/tests/security_http.rs
backend/crates/auth/tests/account_claim.rs
backend/crates/auth/tests/signup.rs
backend/crates/auth/tests/signup_mail.rs
backend/crates/extraction/tests/support/mod.rs
backend/crates/inbox/tests/store.rs
backend/crates/members/tests/members.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/api/tests/contract.rs
backend/crates/db/tests/db.rs
backend/crates/kernel/tests/code_registry.rs
backend/crates/db/tests/insertion_order.rs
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

R1: An insertion sequence (migration 0050).
- Every table that one of the listed queries orders by `created_at` to mean "order of creation" gets `seq bigint GENERATED ALWAYS AS IDENTITY` with a unique index, the same way 024c did for the send logs. Existing rows are numbered in their current `(created_at, id)` order, so lists do not reorder on upgrade.
- At least: `documents`, `agent_grants`, `memberships`, `passkeys`, `payments`, `bank_statements`, `audit_log`, `import_runs`, `ai_proposals`, the imported-clients source table used by `importer/src/clients.rs`, the outbox event table, and `invitations` if `members/src/list.rs` orders them by `created_at`. Add others only when a listed query needs them.
- Indexes that serve those lists are adjusted to the new order key, for example `(organization_id, seq DESC)` where the old index was on `created_at`.

R2: Queries order by the sequence.
- In every listed file, an `ORDER BY ... created_at ...` that means creation order becomes `ORDER BY ... seq ...` with the same direction. Keyset cursors that compare `(created_at, id)` compare `seq` instead; the cursor's external format may stay opaque and change.
- Orders that mean a real time stay on that time: `last_used_at`, `last_seen_at`, `paid_on` and the like. Where such an order uses `created_at` only as a tie-breaker (for example `paid_on, created_at, id`), the tie-breaker becomes `seq`.
- Outbox dispatch processes events in `seq` order.
- No JSON field is added or removed; `created_at` stays in every view.

R2b: Tests find the workspace at run time.
- A job-116 gate run failed in `kernel/tests/code_registry.rs` with "path not found": a shared cargo target directory reused a test binary built in another, since deleted clone, and `env!("CARGO_MANIFEST_DIR")` had baked that clone's path into it.
- Tests that read files of the repository (`api/tests/contract.rs`, `db/tests/db.rs`, `kernel/tests/code_registry.rs`) take the manifest directory at run time with `std::env::var("CARGO_MANIFEST_DIR")` (Cargo sets it when it runs a test), so a reused binary always reads the checkout it runs in. A missing variable fails the test with a clear message.

R2c: Test helpers read insertion order the same way.
- Test helpers that read rows `ORDER BY created_at` to mean the order they were written (for example `kinds` in `auth/tests/signup_mail.rs`, which failed once on the order of `verify_email` and `signup_existing`) order by `seq` instead. The tables they read (such as `account_mails` and `auth_events`) get `seq` as in R1.
- Only the ORDER BY of those helpers changes; their assertions stay.
- (v2) `ai_usage` gets `seq`; `ai/tests/support/agent.rs` `usage_rows` also drops `seq` from its compared JSON. A table whose `id` is already a monotonic identity (such as `auth_events` with its bigserial id) gets no `seq`: its readers order by `id`.

R2e (v3): The document list tests pin insertion order.
- In `documents/tests/documents_list.rs` the expected order is the reverse of creation, not a sort on `created_at`. The two tests that stamp `created_at` (all equal; reversed) assert that the list still follows creation, renamed to say so. Paging, page sizes, filters and cursor assertions stay.

R2f (v4): Membership order is insertion order.
- Login and the account's organization list follow the order memberships were written. In `auth/tests/auth.rs` the oldest-membership test becomes a first-membership test that keeps its backdated insert as a clock step; in `api/tests/auth_http.rs` `e8_switch_organization_rotates_the_session` expects the organizations in membership insertion order. Nothing else in these files changes.

R2d: No upper time bound in tests.
- The merge of job 118 failed in `db/tests/template.rs` `copy_returns_other_errors_at_once` on `started.elapsed() < 2 s`: under load the shared admin connection can be busy longer than that, although the copy did not retry.
- The retry decision in `db/src/testing.rs` becomes a pure function of the SQLSTATE and the attempt number that returns the back-off or none. A plain test checks it returns none for any code other than 55006 and for the last attempt, and the back-off otherwise.
- `copy_returns_other_errors_at_once` asserts the error and that no database was created, without a time bound. No test in the workspace asserts an upper bound on elapsed time.

R3: Tests.
- `db/tests/insertion_order.rs` (new): E1.
- `documents/tests/list_order.rs` (new): E2.
- Every existing test keeps passing, including `invoicing/tests/issue_effects.rs` and `api/tests/proposals_http.rs` (`attention_lists_unacknowledged_automatic_work_until_acknowledged`, which also failed once on ordering) without change.

## Edge cases

E1: Upgrade order. Rows that exist before the migration get `seq` values in `(created_at, id)` order for each table.

E2: Clock stepped back. Insert two documents, then set the second one's `created_at` an hour **earlier** than the first by direct SQL (simulating a clock step). The list still shows the second document first, and paging with a page size of 1 returns both exactly once, in that order. The same check for the audit log list.

## Deviations
None.
