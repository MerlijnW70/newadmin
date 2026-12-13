# 051: Imported invoices carry their paid amount as an opening balance

## Overview
An integrity audit found that imported invoices stay open for ever. The import keeps the source's payment state only as display text (`source_status`), and the amount due of an imported invoice is its source payable. So an invoice that was paid long ago in the previous system shows as `open` or `overdue` in receivables, appears in reminders, and is an open item in bank matching. Through the `amount_only` rule, any bank credit of the same amount can become an auto-matchable suggestion for it.

The previous system's export does carry the paid amount: the spreadsheet export has a paid column (already read as `paid_total`), and the API gives a payment status.

Structural fix: the import records what was already paid as an **opening-balance payment** on the imported invoice, in the import's own transaction, with its own payment method so it is always recognizable and can be voided like any payment. Receivables, reminders and bank matching then see the true outstanding amount through the existing payment logic, without special cases.

Not in this job: linking imported credit notes to imported invoices. The source data carries no reference from a credit note to its invoice, so there is nothing reliable to link on.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes. The importer crate's existing name stays as it is.
- Fictional test data only. Never use real export files.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/migrations/0055_opening_balance.sql
backend/crates/importer/src/plan.rs
backend/crates/importer/tests/import_clients.rs
packages/api-client/src/generated/error-codes.ts
backend/crates/importer/Cargo.toml
backend/Cargo.lock
backend/crates/payments/src/model.rs
backend/crates/payments/src/validate.rs
backend/crates/importer/src/batch.rs
backend/crates/importer/src/documents.rs
backend/crates/importer/src/commit.rs
backend/crates/importer/src/report.rs
backend/crates/importer/tests/opening_balance.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/rompslomp/src/xlsx_map.rs
backend/crates/rompslomp/src/xlsx_map_tests.rs
backend/crates/rompslomp/src/map.rs
backend/crates/rompslomp/src/map_tests.rs
backend/crates/rompslomp/tests/xlsx.rs
backend/crates/rompslomp/tests/rompslomp.rs
backend/crates/api/tests/rompslomp_xlsx_http.rs
backend/crates/api/src/openapi.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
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

R1: Payment method `opening_balance` (migration 0055, `payments`).
- The `payments.method` check allows `opening_balance`.
- `payments.record` (users, AI tools) does **not** accept it: it stays reserved for the import. Its validation keeps refusing it with `invalid_method`.
- The method is shown like any other in payment lists; i18n gets its label (R5).

R2: The import batch carries the paid amount (`importer/src/batch.rs`, `documents.rs`).
- `ImportDocument` gets `source_paid: Option<String>`: the amount already paid in the source, a non-negative decimal with at most 2 decimals.
- Validation: only on documents of kind `invoice` with `source_totals`; it must not exceed the source payable. Otherwise a document error on field `source_paid` with code `invalid_amount` (existing code) or `source_paid_exceeds_payable` (new).
- Regenerate the contract and client types for the batch schema change.

R3: Mapping (`rompslomp/src/xlsx_map.rs`, `map.rs`).
- Spreadsheet: `source_paid` is the parsed paid column (empty means 0), next to the existing `source_status` derivation, which stays.
- API: when the payment status is `paid`, `source_paid` equals the source payable; when it is unpaid, `0`; when it is partially paid and no amount is given, `source_paid` stays `None` and the import report lists the document under a new warning `paid_amount_unknown`, so the user knows to record the payment by hand.

R4: Commit (`importer/src/commit.rs`).
- For each imported invoice with `source_paid > 0`, in the same transaction as the document, insert one payment: amount `source_paid`, method `opening_balance`, `paid_on` the import date (today in the business time zone), reference `NULL`, note `Opening balance from import`, `created_by` the importing user.
- A dry run reports how many opening balances it would record and their total; a commit reports the same numbers.
- Re-importing the same documents (already present by `import_refs`) records nothing again.

R5: Texts (en / nl).
- `payment.method.opening_balance`: `Opening balance` / `Beginsaldo` (follow the existing key family for payment methods if it exists; otherwise add the family for all methods).
- `source_paid_exceeds_payable`: `The paid amount is higher than the invoice total.` / `Het betaalde bedrag is hoger dan het factuurtotaal.`
- `paid_amount_unknown`: `Partly paid in the previous system; record the payment yourself.` / `Deels betaald in het vorige systeem; leg de betaling zelf vast.`

R6: Tests.
- `importer/tests/opening_balance.rs` (new): E1 to E4.
- `rompslomp/tests/xlsx.rs` and `rompslomp/tests/rompslomp.rs`: E5.
- `api/tests/rompslomp_xlsx_http.rs`: the dry-run report contains the opening-balance count and total.

## Edge cases

E1: Paid in full. An imported invoice with payable 605.00 and `source_paid` 605.00 has one `opening_balance` payment of 605.00; its summary is `settled`; it is not in unsettled receivables, not an open item for bank matching, and gets no reminder.

E2: Partly paid. `source_paid` 200.00 on 605.00: summary `partial`, outstanding 405.00.

E3: Unpaid. `source_paid` 0 or `None`: no payment is recorded; the invoice stays `open` as today.

E4: Re-import and void. Importing the same batch twice records the opening balance once. Voiding the opening-balance payment reopens the invoice, as any void does. `payments.record` with method `opening_balance` is refused with `invalid_method`.

E5: Mapping. A spreadsheet row with paid `605.00` and payable `605.00` maps to `source_paid` `605.00`; an empty paid cell maps to `0`. An API invoice with status `paid` maps to its payable; `partially_paid` without amount maps to `None` with the `paid_amount_unknown` warning.

## Deviations
None.
