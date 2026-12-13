# 050: Shared builders for errors, pages and request context

## Overview
A code-health audit counted the same small helpers copied across the backend:

- **Field errors.** 73 hand-built `FieldError { field, code, detail, message }` literals in 44 files, and nine identical private `field` / `invalid` / `field_error` helpers. `kernel::FieldError` has no constructor.
- **Stale versions.** Eight `stale_version()` copies that differ only in a noun.
- **Pagination.** `DEFAULT_LIMIT`, `MAX_LIMIT` and clamp functions in about eight crates, with different maxima (100 or 200). `bank` imports `payments::query::{clamp_limit, clamp_offset}` and `inbox` imports `documents::query::{clamp_limit, encode_cursor, ...}` only for these helpers, which couples unrelated domains. The page-and-cursor function is copied three times, `invalid_cursor()` twice.
- **Route plumbing.** `db_of(state)` in 7 route files plus 56 inline `state.db.as_ref().ok_or(AppError::Unavailable)`; 27 literal `Actor { user_id, kind: ActorKind::Human }` and three `fn human()` copies.

Structural fix: one constructor or type for each in `kernel` and `api`, every copy replaced, and the cross-domain imports removed. No behaviour changes: the same codes, messages, limits per endpoint and JSON.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.

```lightjob-scope
backend/crates/kernel/Cargo.toml
backend/crates/api/src/routes/account_mail.rs
backend/crates/api/src/routes/mfa.rs
backend/crates/api/src/routes/passkeys.rs
backend/crates/api/src/routes/security.rs
backend/crates/api/src/routes/ai.rs
backend/crates/api/src/routes/ai_chat.rs
backend/crates/api/src/routes/ai_quote.rs
backend/crates/api/src/routes/einvoice.rs
backend/crates/api/src/routes/oauth.rs
backend/crates/api/src/routes/pdf.rs
backend/crates/api/src/routes/health.rs
backend/crates/api/src/session/bearer.rs
backend/crates/api/src/extract.rs
backend/crates/documents/src/frozen.rs
backend/crates/invoicing/src/credit_check.rs
backend/crates/kernel/src/date.rs
backend/crates/numbering/tests/numbering_series.rs
backend/crates/org/tests/profile_store.rs
backend/crates/documents/src/lib.rs
backend/crates/invoicing/src/copy.rs
backend/crates/proposals/src/lib.rs
backend/crates/outbox/tests/admin.rs
backend/crates/proposals/tests/proposals_create.rs
backend/crates/documents/tests/documents_list.rs
backend/crates/inbox/tests/store.rs
backend/Cargo.lock
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/error.rs
backend/crates/kernel/src/page.rs
backend/crates/kernel/src/page_tests.rs
backend/crates/kernel/tests/page.rs
backend/crates/kernel/tests/builders.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/context.rs
backend/crates/bank/Cargo.toml
backend/crates/inbox/Cargo.toml
backend/crates/agents/src/grants.rs
backend/crates/ai/src/agent.rs
backend/crates/ai/src/quote_draft.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/routes/account.rs
backend/crates/api/src/routes/agents.rs
backend/crates/api/src/routes/audit.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/autonomy.rs
backend/crates/api/src/routes/bank.rs
backend/crates/api/src/routes/clients.rs
backend/crates/api/src/routes/documents.rs
backend/crates/api/src/routes/imports.rs
backend/crates/api/src/routes/inbox.rs
backend/crates/api/src/routes/inbox_upload.rs
backend/crates/api/src/routes/issuing.rs
backend/crates/api/src/routes/mail.rs
backend/crates/api/src/routes/members.rs
backend/crates/api/src/routes/numbering.rs
backend/crates/api/src/routes/oauth_consent.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/routes/outbox.rs
backend/crates/api/src/routes/payments.rs
backend/crates/api/src/routes/peppol.rs
backend/crates/api/src/routes/proposals.rs
backend/crates/api/src/routes/reminders.rs
backend/crates/api/src/routes/rompslomp.rs
backend/crates/api/src/routes/rompslomp_xlsx.rs
backend/crates/auth/src/mfa.rs
backend/crates/auth/src/passkey.rs
backend/crates/auth/src/password.rs
backend/crates/auth/src/password_change.rs
backend/crates/auth/src/reauth.rs
backend/crates/auth/src/screening.rs
backend/crates/auth/src/signup.rs
backend/crates/bank/src/link.rs
backend/crates/bank/src/model.rs
backend/crates/bank/src/query.rs
backend/crates/clients/src/commands.rs
backend/crates/clients/src/query.rs
backend/crates/clients/src/validate.rs
backend/crates/commands/src/audit.rs
backend/crates/commands/src/lib.rs
backend/crates/config/src/peppol.rs
backend/crates/config/src/webauthn.rs
backend/crates/documents/src/header.rs
backend/crates/documents/src/price_history.rs
backend/crates/documents/src/query.rs
backend/crates/documents/src/tiers.rs
backend/crates/documents/src/unit.rs
backend/crates/documents/src/validate.rs
backend/crates/evals/src/case.rs
backend/crates/evals/src/run.rs
backend/crates/evals/src/world.rs
backend/crates/importer/src/report.rs
backend/crates/inbox/src/query.rs
backend/crates/inbox/src/record.rs
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/src/rules.rs
backend/crates/kernel/src/codes.rs
backend/crates/kernel/src/error.rs
backend/crates/kernel/src/locale.rs
backend/crates/kernel/src/permissions.rs
backend/crates/mail/src/message.rs
backend/crates/mail/src/send.rs
backend/crates/mcp/src/call.rs
backend/crates/members/src/accept.rs
backend/crates/members/src/invite.rs
backend/crates/members/src/rules.rs
backend/crates/numbering/src/date.rs
backend/crates/numbering/src/series.rs
backend/crates/numbering/src/template.rs
backend/crates/oauth/src/codes.rs
backend/crates/org/src/locale.rs
backend/crates/org/src/profile.rs
backend/crates/org/src/rename.rs
backend/crates/outbox/src/admin.rs
backend/crates/payments/src/query.rs
backend/crates/payments/src/validate.rs
backend/crates/proposals/src/apply.rs
backend/crates/proposals/src/autonomy.rs
backend/crates/proposals/src/commands.rs
backend/crates/proposals/src/query.rs
backend/crates/proposals/src/validate.rs
backend/crates/reminders/src/policy.rs
backend/crates/reminders/src/schedule.rs
backend/crates/rompslomp/src/xlsx.rs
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

R1: Error builders (`kernel/src/error.rs`).
- `FieldError::new(field, code, message)` (detail `None`) and `FieldError::with_detail(...)`.
- `AppError::invalid(field, code, message)`: a `Validation` with that one field error.
- `AppError::stale_version(noun)`: the exact `Conflict` the copies return today, with the noun in the message. If the copies differ in more than the noun, keep each crate's exact code and message and say so in the delivery notes.
- Every non-test `FieldError { ... }` literal and every private copy of these helpers in the listed files is replaced. Tests may keep literals.

R2: Pages (`kernel/src/page.rs`).
- `Limit::new(Option<i64>, default, max) -> Limit` and `Offset::new(Option<i64>)`, giving `usize` through `try_from`, never `as`.
- One cursor codec (`encode_cursor`, `decode_cursor`, one `invalid_cursor` error) and `Page::from_overfetch(rows, limit, key)` for the truncate-and-next-cursor pattern.
- Each endpoint keeps its own default and maximum, passed as arguments, so no limit changes.
- `bank` no longer imports pagination from `payments`, and `inbox` none from `documents`; drop those dependencies where pagination was their only use.

R3: Request context (`api/src/context.rs`, `api/src/lib.rs`).
- `AppState::db() -> AppResult<&Db>` replaces `db_of` and the inline `ok_or(AppError::Unavailable)`.
- `Actor::human(user)` in kernel (or the crate that defines `Actor`) replaces the literals and the `fn human()` copies.
- A `TenantCtx` extractor is **not** required; add it only if it removes duplication without changing any route's permission checks.

R4: Tests.
- `kernel/tests/builders.rs` (new): E1.
- `kernel/tests/page.rs` (new): E2, E3.
- Every existing test keeps passing unchanged; that is the proof that behaviour did not change.

R9 (v2): Decisions.
- kernel depends on base64 for the cursor codec; cursors stay byte-identical.
- Every route reaches the database through `state.db()`; `auth::db_of` and every inline `state.db.as_ref().ok_or(AppError::Unavailable)` are removed.
- Every non-test `FieldError` literal uses the kernel constructors, including `api/src/extract.rs`, `documents/src/frozen.rs`, `invoicing/src/credit_check.rs` and `kernel/src/date.rs`.
- No per-crate forwarding functions remain. Each crate keeps only its own data: its noun for stale versions and its default and maximum page size as one kernel limits value. Callers and tests use the kernel builders with that data directly; re-exports of the old helpers are removed.
- inbox does not depend on documents; if a test still needs documents, it is only a dev-dependency.
- kernel tests prove the builders equal the old literals; the API HTTP tests prove the JSON.

## Edge cases

E1: Builders. `AppError::invalid("email", REQUIRED, "Email is required")` serializes to the same JSON as the old literal. `AppError::stale_version("client")` equals the old clients conflict.

E2: Limits. `Limit::new(None, 50, 200)` is 50; `Some(0)` and `Some(-5)` clamp the way the current endpoints clamp; `Some(10_000)` is 200; `i64::MAX` never panics.

E3: Cursor. A cursor encoded and decoded round-trips; a malformed cursor gives the existing `invalid_cursor` error; `from_overfetch` with `limit + 1` rows returns `limit` rows and a next cursor, with `limit` rows none.

## Deviations
None.
