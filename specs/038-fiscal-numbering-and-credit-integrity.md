# 038: Fiscal numbering and credit-note integrity

## Overview
An integrity audit found four ways the issued records can break fiscal rules:

1. **Number order vs date order.** `ensure_chronological` runs before the counter is locked. Two concurrent issues can both pass the check, so a backdated invoice gets the later number. The check also ignores imported documents, although imports raise the counter.
2. **Shared numbers.** The unique index is per `(organization, kind, number)`. When the credit-note template equals the invoice template, the first credit note gets `F-2026-0001`, which the first invoice already has. For VAT a credit note is an invoice, so its number must be unique among invoices too.
3. **Credit notes can reverse more VAT than was charged.** Only the total payable is compared. With an invoice of 100.00 at 21% plus 100.00 at 0%, a credit note of one line of -182.64 at 21% passes, and reverses 38.36 of VAT where 21.00 was charged. A credit note may also be dated before its invoice.
4. **A credit-note draft can move to another client.** The issued buyer snapshot comes from the invoice, but `client_id` points elsewhere, so client lists and filters disagree with the document.

Each one gets an application rule with a clear error **and** a database guarantee as backstop, so no code path, present or future, can bypass it.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/migrations/0048_fiscal_integrity.sql
backend/crates/numbering/src/allocate.rs
backend/crates/numbering/src/lib.rs
backend/crates/numbering/src/series.rs
backend/crates/numbering/tests/numbering_series.rs
backend/crates/invoicing/src/codes.rs
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/src/rules.rs
backend/crates/invoicing/src/credit_check.rs
backend/crates/invoicing/src/lib.rs
backend/crates/invoicing/tests/chronology.rs
backend/crates/invoicing/tests/credit_vat.rs
backend/crates/invoicing/tests/credit_rules.rs
backend/crates/invoicing/tests/credit_amounts.rs
backend/crates/invoicing/tests/issue_checks.rs
backend/crates/invoicing/tests/support/credit_world.rs
backend/crates/invoicing/tests/support/issue_world.rs
backend/crates/importer/src/counters.rs
backend/crates/importer/src/documents.rs
backend/crates/kernel/src/codes.rs
backend/crates/importer/tests/chronology_lock.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/payments/tests/receivables.rs
backend/crates/tools/tests/price_tools.rs
backend/crates/documents/src/header.rs
backend/crates/documents/src/codes.rs
backend/crates/documents/tests/credit_client.rs
backend/crates/api/tests/credit_http.rs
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

R1: Serialized issuing per series (`numbering/src/allocate.rs`, `invoicing/src/issue.rs`, `invoicing/src/rules.rs`).
- Add `numbering::lock_series(conn, tenant, kind)`. It takes a transaction-scoped advisory lock keyed on organization and kind (`pg_advisory_xact_lock` with a stable key derived from both), and **invoice and credit_note share one key**, because they share one number space after R2.
- `issue` calls `lock_series` **before** `ensure_chronological`. Every other writer that raises or reads a counter for numbering takes the same lock first: `allocate` callers in issuing and the importer's counter raise (`importer/src/counters.rs`).
- `ensure_chronological` also counts documents with status `imported` (only `draft` is excluded).

R2: One number space for invoices and credit notes (migration, `issue.rs`, `series.rs`).
- Migration 0048 adds a unique index on `(organization_id, number)` for `kind IN ('invoice', 'credit_note')` and `number IS NOT NULL`. The existing per-kind index stays, so quotes keep theirs.
- At issue, a unique violation on the new index is answered as `Conflict { code: "number_taken" }`, reusing the importer's existing code (move its declaration to `kernel::codes` if two crates need it, per 035).
- `numbering.update_series` refuses, for `invoice` or `credit_note`, a template equal to the current template of the other of the two: field `template`, code `template_shared`.
- The importer's taken-number check uses the same space: an imported credit note whose number an invoice already has is refused with its existing `number_taken`.

R3: Credit notes per VAT group, and after their invoice (`invoicing/src/credit_check.rs`, new, used by `issue.rs`).
- Move the credit checks out of `issue.rs` into `credit_check.rs`, keeping the invoice row lock (`FOR UPDATE`) and the existing total check (`exceeds_invoice`).
- **Per VAT group.** Group by `(category, basis_points)` from the document totals' `breakdown`. For every group of the credit note being issued:
  - the invoice must have that group, otherwise field `lines`, code `credit_vat_group_unknown`;
  - the sum of `taxable` over the invoice's issued credit notes plus this one must not exceed the invoice's `taxable` for that group in absolute value, otherwise `Conflict { code: "credit_exceeds_vat_group" }`.
- **Date.** The credit note's issue date must be on or after the invoice's issue date: field `issue_date`, code `credit_before_invoice`.
- Imported invoices with source totals but no lines cannot be credited today; that does not change here.

R4: A credit note keeps its invoice's client (`documents/src/header.rs`, migration).
- `UpdateHeader` on a document with `relation = 'credits'` refuses a `client_id` different from the current one: field `client_id`, code `credit_note_client`.
- Migration 0048 adds a trigger on `documents` (insert and update) that rejects a row with `relation = 'credits'` whose `client_id` differs from the `client_id` of `related_document_id`.

R3b (v2): Order of the credit-note date check. In `issue`, after `lock_series` and before `ensure_chronological`, a credit note dated before its invoice returns `credit_before_invoice`; the remaining credit checks keep their place.

R5: Database backstop for chronology (migration).
- A trigger on `documents` rejects an update that moves a row from `draft` to another status when a non-draft row of the same organization and number space (invoice and credit_note together, quote on its own) has a later `issue_date`.
- The application check of R1 runs first, so users still see `date_before_last_issued`; the trigger only guards against code paths that skip it.

R6: Texts (en / nl).
- `template_shared`: `Invoices and credit notes need different number formats.` / `Facturen en creditnota's hebben een verschillend nummerformaat nodig.`
- `credit_vat_group_unknown`: `This VAT rate does not appear on the invoice.` / `Dit btw-tarief komt niet voor op de factuur.`
- `credit_exceeds_vat_group`: `The credit note reverses more than was invoiced at this VAT rate.` / `De creditnota draait meer terug dan er tegen dit btw-tarief is gefactureerd.`
- `credit_before_invoice`: `A credit note cannot be dated before its invoice.` / `Een creditnota kan niet vóór de factuur gedateerd zijn.`
- `credit_note_client`: `A credit note always belongs to the client of its invoice.` / `Een creditnota hoort altijd bij de klant van de factuur.`
- `number_taken` keeps its existing texts.

R7: Tests.
- `invoicing/tests/chronology.rs` (new): E1, E2, E7.
- `invoicing/tests/credit_vat.rs` (new): E4, E5.
- `numbering/tests/numbering_series.rs`: E3's template rule.
- `documents/tests/credit_client.rs` (new): E6.
- `importer/tests/chronology_lock.rs` (new): the importer takes the same lock (a concurrent issue waits for an import transaction, observed with two connections).
- `importer/tests/import_documents.rs` (v2): only the expectations R1 and R2 change. A credit note numbered like an existing invoice is a `number_taken` error, and an invoice dated before an imported document is refused with `date_before_last_issued`; rename the e6 test to say imported documents count for chronology.
- `payments/tests/receivables.rs` and `tools/tests/price_tools.rs` (v3): test fixtures that issue documents by direct SQL out of date order follow date order instead (credit notes finalized on their invoice's date; the accepted quote inserted before the sent one). Nothing else in them changes.
- `api/tests/credit_http.rs`: one HTTP case for `credit_exceeds_vat_group` and one for `credit_before_invoice`.
- Existing tests that issue a credit note dated before its invoice, or with a VAT group the invoice lacks, are corrected to valid data; change nothing else in them.

## Edge cases

E1: Concurrent issue. Two connections issue an invoice dated 2026-12-12 and one dated 2026-12-10, interleaved so both would have passed the old check before either allocates. Exactly one of the two outcomes holds: the backdated one is refused with `date_before_last_issued`, or it was issued first and got the lower number. Never a higher number with an earlier date. The test makes the interleaving deterministic with the lock (one transaction holds it while the other is started).

E2: Imported counts. Imported `F-2026-0050` dated 2026-12-11 is present. Issuing an invoice dated 2026-11-01 is refused with `date_before_last_issued`. Dated 2026-12-11 it gets the next number.

E3: Shared template. Setting the credit-note template to the invoice template is refused with `template_shared`. If the database still holds equal templates (set by direct SQL in the test), issuing a credit note whose number an invoice already has returns `number_taken`, and nothing is written.

E4: VAT group overflow. Invoice: 100.00 at 21% and 100.00 at 0%. A credit note with one line of -182.64 at 21% is refused with `credit_exceeds_vat_group`. A credit note of -100.00 at 21% and -100.00 at 0% is accepted. A second credit note of -0.01 at 21% after that is refused. A credit note with a line at 9% is refused with `credit_vat_group_unknown`.

E5: Date. An invoice dated 2026-12-10. A credit note dated 2026-12-09 is refused with `credit_before_invoice`; dated 2026-12-10 it is accepted.

E6: Client. Changing a credit-note draft's client is refused with `credit_note_client`. Changing other header fields still works. A direct SQL update of `client_id` on a credit note is rejected by the trigger.

E7: Backstop. A direct SQL update that issues a draft with an issue date before the latest issued invoice is rejected by the trigger.

## Deviations
None.
