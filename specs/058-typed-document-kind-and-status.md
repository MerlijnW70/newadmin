# 058: Document kind, status and relation are typed, once

## Overview
A document's kind (`quote`, `invoice`, `credit_note`), status (`draft`, `sent`, `accepted`, `declined`, `issued`, `imported`) and relation (`converted_from`, `credits`) are plain strings. Each crate that needs one declares its own constant: `DRAFT` exists twice in the documents crate, `INVOICE` and `QUOTE` live in different modules, and `IMPORTED` is declared in `payments/src/query.rs`. The contract shows `kind` and `status` as free strings, so the TypeScript client cannot check them and the UI's per-value texts are not tied to the real value set.

Structural fix: one enum per family in the documents crate, used by every crate. The database keeps its text columns and CHECK constraints; the enums map to and from them in one place. The contract exposes the value sets, so the generated TypeScript types are unions.

Not in this job: other string families (client kind, line kind, inbox and bank statuses), any database migration, any UI change beyond what the stricter types require.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- Wire values (JSON, database, audit, events, evals) stay exactly the same strings as today.

```lightjob-scope
backend/Cargo.lock
backend/crates/documents/**
backend/crates/invoicing/**
backend/crates/payments/**
backend/crates/numbering/**
backend/crates/mail/**
backend/crates/reminders/**
backend/crates/peppol/**
backend/crates/pdf/**
backend/crates/einvoice/**
backend/crates/importer/**
backend/crates/rompslomp/**
backend/crates/bank/**
backend/crates/tools/**
backend/crates/ai/**
backend/crates/proposals/**
backend/crates/api/**
backend/crates/server/**
backend/crates/evals/src/**
contract/openapi.json
packages/api-client/src/generated/**
packages/logic/**
packages/design-web/**
packages/i18n/**
apps/web/**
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

R1: The enums, in the documents crate (one new module, for example `documents/src/kind.rs`).
- `DocumentKind { Quote, Invoice, CreditNote }`, `DocumentStatus { Draft, Sent, Accepted, Declined, Issued, Imported }` and `DocumentRelation { ConvertedFrom, Credits }`.
- Each has `as_str()`, a fallible parse from the stored text (an unknown stored value is an internal error, never a panic), `ALL` (every value), serde as the snake_case wire string, and `ToSchema` so OpenAPI shows an enum.
- `DocumentKind::statuses(self)` gives the statuses a kind may have, matching the database constraint: quote → draft, sent, accepted, declined, imported; invoice and credit note → draft, issued, imported.

R2: One source of truth.
- Every string constant for these values is removed (the duplicate `DRAFT`, `ISSUED`, `INVOICE`, `QUOTE`, `CREDIT_NOTE`, `IMPORTED`, `ACCEPTED`, `CONVERTED_FROM`, `CREDITS` and any equal literal in non-test code). Code that needs the text uses `as_str()`; SQL binds `as_str()` instead of embedding the literal.
- Constants with the same spelling that mean something else stay: UBL/inbox document types (`inbox/src/ubl_read.rs`), CAMT credit indicators, event topic names, route paths.
- Rust types carry the enums: `Document`, `DocumentSummary`, `RelatedDocument`, `CreditNoteEntry`, `ConvertedTo`, the document list filter, and the internal rows and functions in the crates in scope that today take or return `&str`/`String` for these values.

R3: Contract and clients.
- Regenerate `contract/openapi.json` and the TypeScript `api-client`. `kind`, `status` and `relation` are string unions.
- The UI's per-value text keys (`documents.kind.*`, `documents.status.*` or equivalent) are typed against the generated unions, so a missing text for a value is a type error; adjust `logic`, `design-web` and `apps/web` only where the stricter types require it.

R4: Tests.
- Unit tests: `as_str`/parse round trip for every value of every enum; an unknown text is refused; `statuses()` per kind.
- A database test: for every kind and every status, inserting a document with that pair succeeds exactly when `statuses()` allows it (the enums and the CHECK constraint cannot drift apart).
- Existing tests that compare kind/status/relation with string literals compare with the enum values instead.

## Edge cases
E1: `GET /api/v1/documents/{id}` returns exactly the same JSON as before for a draft quote, an issued invoice, a credit note and an imported invoice.
E2: The document list filter `kind=credit_note` works as before; `kind=other` is refused with the same error as today.
E3: A stored status the enum does not know (simulated in a test by a value-level parse, not by breaking the constraint) gives an internal error, not a panic.
E4: Audit rows, domain events and eval cases keep the same strings; the existing audit, events and evals tests pass unchanged apart from R4's literal-to-enum replacements.

## Deviations
