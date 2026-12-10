# 014d: Credit Notes and Quote-to-Invoice Conversion

## Overview
This job adds the last two steps of the invoicing core.

**Credit notes.** An issued invoice is immutable (014c). A mistake is corrected with a credit note.
- A credit note is its own document kind, `credit_note`, with its own gapless series. The default series is `C-{YYYY}-{SEQ:4}`.
- It always references the invoice it credits.
- `documents.credit_invoice` creates a draft credit note from an issued invoice. Every line is copied with a **negated quantity**, so the draft fully reverses the invoice.
- The user may then remove or adjust lines for a partial credit.
- Issuing goes through the same `documents.issue` command as an invoice. The checks differ slightly, as listed in R5.

**Quote to invoice.** An accepted quote becomes a **draft invoice**:
- for the same client, with the same language, discount and notes;
- with the quote's lines;
- optional lines are dropped, unless the client chose them. The chosen ones become normal lines.

A quote converts at most once. The database guarantees this.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.lock
backend/migrations/0013_credit_and_conversion.sql
backend/crates/numbering/src/series.rs
backend/crates/numbering/tests/numbering.rs
backend/crates/documents/src/lib.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/relation.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/query.rs
backend/crates/invoicing/Cargo.toml
backend/crates/invoicing/src/lib.rs
backend/crates/invoicing/src/rules.rs
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/src/copy.rs
backend/crates/invoicing/src/credit.rs
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/tests/credit.rs
backend/crates/invoicing/tests/convert.rs
backend/crates/api/src/routes/issuing.rs
backend/crates/api/src/routes/numbering.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/credit_http.rs
backend/crates/api/tests/numbering_http.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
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

R1: Migration `0013_credit_and_conversion.sql`.

**`documents` table**
- `kind` allows `'credit_note'`. Replace the kind check with this one.
- Replace the kind/status check: `credit_note` documents allow the statuses `('draft','issued')`.
- New column `related_document_id uuid NULL REFERENCES documents(id)`.
- New column `relation text NULL CHECK (relation IN ('credits','converted_from'))`.
- Add the check `(relation IS NULL) = (related_document_id IS NULL)`.
- Add the check `kind <> 'credit_note' OR relation IS NOT DISTINCT FROM 'credits'`, so a credit note always references an invoice. The NULL-safe comparison is required (v2): a plain `=` evaluates to NULL when `relation` is NULL, and a CHECK that evaluates to NULL passes.
- Add a unique partial index on `(related_document_id) WHERE relation = 'converted_from'`. A quote converts at most once.

**`number_series` table**
- `kind` allows `'credit_note'`.

R2: Numbering (`numbering/src/series.rs`).
- `Kind` gains `CreditNote`, with the code `credit_note`. Its default series is `C-{YYYY}-{SEQ:4}`, reset `yearly`.
- `Kind::ALL` has 3 entries. `GET /api/v1/numbering` lists all three kinds.
- `/api/v1/numbering/credit_note` and `/api/v1/numbering/credit_note/next` accept the new kind.
- The existing numbering tests, including `api/tests/numbering_http.rs` (series count 2 becomes 3), are updated for the third kind, and nothing else in them changes.

R3: Document view (`documents/src/relation.rs`; `view.rs` is near its limit, so the new code goes here).
- `Document` gains `related: { id, kind, number, relation } | null`. For a credit note it points to the credited invoice. For a converted invoice it points to the source quote.
- An invoice view also gains these fields:
  - `credit_notes: [{ id, number, status, payable }]`;
  - `credited_total`: the sum of the **issued** credit notes' `payable`, as a plain string;
  - `open_total`: `payable + credited_total`, as a plain string. Credit totals are negative, so they reduce the open amount.
- For every other kind, `credit_notes` is `[]`, and `credited_total` and `open_total` are `null`.
- A quote view gains `converted_to: { id, number } | null`.
- `DocumentSummary` gains `related_document_id`.
- `list_documents` accepts `kind=credit_note`.

R4: Credit (`invoicing/src/credit.rs`, `copy.rs`).

`documents.credit_invoice`
- Permission: `InvoicesIssue`.
- Input: `CreditInvoice { id, expected_version }`.
- Checks:
  - The source must be an **issued invoice**. Otherwise it returns `invalid_transition`.
  - `expected_version` must equal the source's version. The source is only read, never claimed or modified.
- It creates a **draft** credit note with:
  - the source's `client_id`, `locale`, `discount_basis_points` and `notes`;
  - `relation = 'credits'` and `related_document_id = <invoice>`;
  - a copy of every line, keeping its position, description, unit, unit price, VAT, kind and tiers, with a **negated quantity**.
- Several credit drafts per invoice are allowed.
- It returns the new `Document`. The audit output is `{ credit_note_id }`.

`copy.rs` holds the line-copy helper, which conversion (R6) shares.

R5: Issuing a credit note (`issue.rs`, `rules.rs`). `documents.issue` accepts `kind = credit_note` as well as `invoice`. For a credit note:
- The total check is reversed. `payable` must be **≤ 0**, otherwise it returns `totals.payable` / `positive_total`. `negative_total` applies only to invoices.
- `|payable|` may not exceed the invoice's `payable + credited_total`, counting issued credit notes only. Otherwise it returns `Conflict { code: "exceeds_invoice" }`. This is checked in the issuing transaction, with the source invoice row locked `FOR UPDATE`, so two credit notes cannot both pass.
- The number comes from the `credit_note` series. The chronology check compares against issued credit notes. There is no `due_date`.
- The seller and buyer snapshots are **copied from the credited invoice**. The profile check (`missing_for_invoicing`) still applies.
- An empty credit note still returns `empty_document`.

R6: Conversion (`invoicing/src/convert.rs`).

`documents.convert_quote`
- Permission: `DocumentsWrite`.
- Input: `ConvertQuote { id, expected_version, include_optional: Option<Vec<Uuid>> }`.
- Checks:
  - The source must be an **accepted quote**. Otherwise it returns `invalid_transition`.
  - The version check is the same read-only check as in R4.
  - Every id in `include_optional` must be an optional line of that quote. Otherwise it returns `include_optional` / `unknown_line`.
- It creates a **draft invoice** with `relation = 'converted_from'`, copying the header fields and:
  - the non-optional lines;
  - the optional lines listed in `include_optional`, with `optional = false`;
  - quantities are not negated;
  - positions are renumbered 1..n in the original order.
- A second conversion returns `Conflict { code: "already_converted" }`. The unique index maps to this code, so it also holds under concurrency.
- The audit output is `{ invoice_id }`.

R7: HTTP (`routes/issuing.rs`).

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| POST | `/api/v1/documents/{id}/credit` | `documents.credit_invoice` | `{ version }` | 201 `Document` (the new credit note) |
| POST | `/api/v1/documents/{id}/convert` | `documents.convert_quote` | `{ version, include_optional? }` | 201 `Document` (the new invoice) |

- Both routes require CSRF.
- Regenerate the contract and `schema.d.ts`. `contract.rs` lists 44 operations, and its numbering-kind assertion includes `credit_note`.

R8: Test data. As in 014c:
- IBANs are built at runtime.
- No real data.
- Issue dates are fixed and in the past.

## Edge cases

E1: Full credit.
- Start from an invoice `F-2026-0001` with lines 100.00 at 21% and 50.00 at 9%, payable `"175.50"`.
- `credit_invoice` gives a draft credit note with quantities `-1` and `-1`, payable `"-175.50"` and `related.number` `F-2026-0001`.
- Issuing it on the invoice's date or later gives `C-2026-0001`.
- The invoice then shows `credited_total` `"-175.50"`, `open_total` `"0.00"`, and one entry in `credit_notes`.

E2: Partial credit and limits.
- A credit draft where one line is removed and the other keeps quantity `-1` (`-50.00` at 9%, payable `"-54.50"`) issues as a partial credit. `open_total` becomes `"121.00"`.
- A second credit draft of the full amount (`"-175.50"`) then returns `exceeds_invoice`.
- A credit draft whose lines were edited to a positive payable returns `positive_total`.

E3: Credit refusals.
- Crediting a **draft** invoice returns `invalid_transition`.
- Crediting a quote returns `invalid_transition`.
- `credit_invoice` with a stale version returns `stale_version`.
- A `member` gets `permission_denied`.

E4: Snapshots. After the invoice is issued, the client is renamed. The credit note issued afterwards still carries the **invoice's** buyer name.

E5: Conversion.
- Start from an accepted quote `O-2026-0001` with lines A (100.00), B (optional, 30.00) and C (optional, 20.00).
- Converting with `include_optional = [C]` gives a draft invoice with:
  - lines A and C, at positions 1 and 2;
  - C no longer optional;
  - `related.relation` `converted_from`;
  - payable equal to `(100 + 20) × 1.21` = `"145.20"`.
- The quote shows `converted_to`.
- A second conversion returns `already_converted`.

E6: Conversion refusals.
- Converting a **sent** but not yet accepted quote returns `invalid_transition`.
- Converting an invoice returns `invalid_transition`.
- `include_optional` with a non-optional line's id, or with an id from another document, returns `unknown_line`.

E7: Concurrency.
- Two concurrent conversions of the same quote: exactly one succeeds, and the other returns `already_converted`.
- Two concurrent issues of two credit notes that together exceed the invoice: exactly one succeeds, and the other returns `exceeds_invoice`.

E8: HTTP.
- `POST …/credit` returns 201.
- `POST …/convert` returns 201.
- A request without `x-csrf-token` returns 403 `csrf_failed`.
- `GET /api/v1/numbering` lists `credit_note` with next `C-<this year>-0001`.

## Deviations
None.
