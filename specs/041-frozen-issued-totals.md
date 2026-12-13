# 041: Issued totals are frozen, and amounts have one business maximum

## Overview
An integrity audit found two money problems.

1. **Issued totals are never stored.** Payable, VAT, the VAT breakdown and the open amount of an issued document are recomputed from its lines with the **current** code on every read: views, PDF, UBL, credit checks, amounts due, receivables and bank matching. A later change to rounding or tier pricing would silently change every invoice already issued, which fiscal law does not allow.
2. **Overflow is a 500.** A quantity of up to 1e9 and a price of up to 1e10 multiply past the i64 cent range. `MoneyError::Overflow` then becomes `AppError::Internal`, so the user gets HTTP 500 instead of a validation error. Payments, meanwhile, cap at 999,999,999.99, so a document above that can never be settled.

Structural fix:
- When a document leaves `draft` (issue of an invoice, credit note or quote, and import), its computed totals are stored on the row, under the existing immutability guard. Every reader of a non-draft document uses the stored totals. Recomputing is for drafts only.
- One business maximum for every amount: 999,999,999.99 in absolute value, the payments limit. Line nets and document totals above it are refused with a validation error at write time.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit, as `documents/src/validate_tests.rs` does.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/crates/ai/tests/price_check.rs
backend/crates/api/tests/ai_quote_http.rs
backend/crates/api/tests/bank_http.rs
backend/crates/api/tests/payments_http.rs
backend/crates/api/tests/support/idempotency.rs
backend/crates/bank/tests/support/mod.rs
backend/crates/documents/tests/due.rs
backend/crates/documents/tests/immutability.rs
backend/crates/invoicing/tests/chronology.rs
backend/crates/payments/tests/events.rs
backend/crates/payments/tests/receivables.rs
backend/crates/payments/tests/support/payment_world.rs
backend/crates/reminders/tests/support/mod.rs
backend/crates/server/src/reminders.rs
backend/crates/tools/tests/dispatch.rs
backend/crates/tools/tests/price_tools.rs
backend/crates/server/Cargo.toml
backend/crates/payments/src/validate.rs
backend/crates/bank/src/camt_fields.rs
backend/crates/documents/src/query.rs
backend/Cargo.lock
backend/migrations/0051_frozen_totals.sql
backend/crates/kernel/src/money/decimal.rs
backend/crates/kernel/src/money/mod.rs
backend/crates/kernel/src/money/limits.rs
backend/crates/kernel/src/codes.rs
backend/crates/documents/src/lib.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/view_tests.rs
backend/crates/documents/src/frozen.rs
backend/crates/documents/src/relation.rs
backend/crates/documents/src/due.rs
backend/crates/documents/src/lines.rs
backend/crates/documents/src/lines_tests.rs
backend/crates/documents/src/extras.rs
backend/crates/documents/src/header.rs
backend/crates/documents/tests/frozen_totals.rs
backend/crates/documents/tests/amount_limits.rs
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/tests/issue_effects.rs
backend/crates/importer/src/commit.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/payments/src/query.rs
backend/crates/bank/src/query.rs
backend/crates/server/src/main.rs
backend/crates/server/src/freeze.rs
backend/crates/api/tests/documents_http.rs
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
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

R1: Storage (migration 0051).
- `documents` gets `frozen_totals jsonb NULL`. It holds exactly the serialized `DocumentTotals` (lines_net, allowance_total, tax_exclusive, vat_total, payable, breakdown) plus `optional_net` if the view has it.
- A trigger rejects a transition from `draft` to any other status when `frozen_totals` is NULL in the new row.
- The finalized guard (`documents_finalized_guard`) keeps rejecting any change to `frozen_totals` of a non-draft row, with **one** exception: NULL to a value, which the legacy freeze of R4 needs. A value, once set, never changes.
- Drafts keep `frozen_totals` NULL; the draft consistency check gets that condition too.

R2: Freezing (`documents/src/frozen.rs`).
- One function computes the totals of a document from its lines exactly as the view does today, and returns the JSON to store. Issuing (`invoicing/src/issue.rs`) stores it in the same `UPDATE` that moves the row out of `draft`. The importer stores it when it finalizes an imported document; for imported documents with source totals, `source_*` stays the amount due rule of 018 R2, unchanged.
- Credit notes and quotes are frozen the same way.

R3: Readers use frozen totals.
- `build` in the view uses the stored totals for any non-draft document and recomputes only for drafts. A non-draft row without stored totals is `AppError::Internal("document without frozen totals")`, which R4 makes unreachable.
- `payable_of`, `open_amount`, `amounts_due` and the credit sums read the stored payable of invoices and credit notes. They no longer load lines for non-draft documents.
- PDF, UBL, mail, reminders and bank read totals through the document view, so they follow automatically. Check that no other crate recomputes totals of a non-draft document; if one does, ask before changing it.
- Line amounts in the view (per-line net) stay computed from the immutable lines; only the document totals are frozen.

R4: Legacy rows (`server/src/freeze.rs`).
- The server's migrate step, both `server migrate` and migrate-on-start, runs a freeze pass after the SQL migrations: every non-draft document with NULL `frozen_totals` gets them, computed by R2, in batches of at most 200 per transaction.
- It is idempotent: a second run changes nothing.
- It logs one line with the number of documents frozen.

R5: One business maximum (`kernel/src/money/limits.rs`).
- `MAX_AMOUNT_CENTS = 99_999_999_999` (999,999,999.99). Payments use this constant instead of their own.
- Adding or updating a line (and its tiers or extras) computes the draft's totals. When any line net, the tax exclusive amount, the VAT total or the payable exceeds the maximum in absolute value, or the computation overflows, the write is refused with `AppError::Validation`, field `lines`, code `amount_too_large`, and nothing is written.
- `MoneyError::Overflow` no longer reaches users as a 500 from these paths.

R6: Texts (en / nl).
- `amount_too_large`: `This amount is too large. The maximum is 999,999,999.99.` / `Dit bedrag is te groot. Het maximum is 999.999.999,99.`

R7: Tests.
- `documents/tests/frozen_totals.rs` (new): E1 to E4.
- `documents/tests/amount_limits.rs` (new): E5, E6.
- `invoicing/tests/issue_effects.rs`: issuing stores totals equal to the view's totals right before issuing.
- `importer/tests/import_documents.rs`: imported documents are frozen.
- `api/tests/documents_http.rs`: one 422 `amount_too_large`.
- A test in `server` (inline or in `server/src/freeze.rs` tests) covers R4 on a database where `frozen_totals` was set back to NULL by direct SQL after disabling the guard trigger in that test.

R7 (v2): Everything else that reads or writes finalized totals.
- Test fixtures that move a document out of draft by direct SQL call `documents::freeze` on the same connection and set `frozen_totals` in the same UPDATE; nothing else in them changes. The draft-exit check lives in `documents_finalized_guard`, with no new trigger.
- `server` depends on `documents` for the legacy freeze step.
- `payments/src/validate.rs` and `bank/src/camt_fields.rs` drop their own amount limits and use `kernel::money::MAX_AMOUNT_CENTS`. E6 for payments is covered by the existing `payments/tests/payments_record.rs`.
- The document list (`documents/src/query.rs`) reads the stored payable for non-draft documents and loads lines only for drafts, with a test that a non-draft summary uses the stored payable.

## Edge cases

E1: Frozen equals computed. For an invoice with a document discount, mixed VAT rates, a tiered line and an optional line, the stored totals equal what the view computed before issuing, field by field.

E2: Readers use the stored values. The test overwrites `frozen_totals` of an issued document by direct SQL with the guard disabled, and the view, `open_amount` and `amounts_due` all report the overwritten payable.

E3: Immutable. A direct update of `frozen_totals` on an issued document from a value to another value is rejected. Issuing with `frozen_totals` left NULL (direct SQL status change) is rejected.

E4: Credit. A credit note is frozen at issue. The invoice's open amount equals its stored payable plus the stored payables of its issued credit notes.

E5: Limit. A line with quantity 1000000000 and price 100000000 is refused with `amount_too_large`, not a 500. Lines that each stay under the maximum but whose sum passes it are refused on the line that would pass it, and the earlier lines remain.

E6: Payments share the limit. `payments.record` accepts 999999999.99 and refuses 1000000000.00, with its existing `invalid_amount`.

## Deviations
None.
