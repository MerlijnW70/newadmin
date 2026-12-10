# 014e1: Import Core: Canonical Batch, Dry Run and Commit, Idempotent References, Imported Documents

## Overview
The owner is moving from another bookkeeping package (Rompslomp). They need their **clients, existing invoices, credit notes and quotes** in NewAdmin.

This job builds the source-independent **import core**. 014e2 then adds the Rompslomp adapter, which fetches from the Rompslomp API and produces the same canonical batch.

**Canonical batch**
- A JSON document of clients and documents, each carrying the **external id** it has in the source system.

**Dry run, then commit**
- The same endpoint first validates and reports exactly what would happen, without writing anything.
- Committing applies the whole batch **in one transaction**. It refuses if the dry run has any error, so it is all or nothing.

**Idempotency**
- Every imported record is linked to its external id in `import_refs`.
- Running the same batch again creates nothing new. Those records are reported as `already_imported`.

**Matching existing clients**
- Before creating a client, the import looks for an existing one with the same VAT number, then KvK number, then email.
- When found, the import **links** to it instead of creating a duplicate.

**Imported documents**
- They keep their **original number, dates and lines**, with the new status `imported`.
- They are read-only, like issued documents.
- They never take a number from NewAdmin's series, and they are ignored by the chronology check of new issues.

**Numbering**
- When an imported number fits the organization's current template for that kind (for example `F-2026-0042` against `F-{YYYY}-{SEQ:4}`), the counter for that period is raised past it.
- A newly issued document therefore can never collide with an imported one. The unique number index stays the final guard.

**Totals check**
- NewAdmin computes the totals of each imported document with its own engine (009).
- When the source supplied totals and they differ, the report lists a **warning** per document. A warning does not block the commit.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0014_import.sql
backend/crates/numbering/src/lib.rs
backend/crates/numbering/src/template.rs
backend/crates/numbering/src/series.rs
backend/crates/api/src/lib.rs
backend/crates/invoicing/src/rules.rs
backend/crates/importer/Cargo.toml
backend/crates/importer/src/lib.rs
backend/crates/importer/src/batch.rs
backend/crates/importer/src/plan.rs
backend/crates/importer/src/clients.rs
backend/crates/importer/src/documents.rs
backend/crates/importer/src/counters.rs
backend/crates/importer/src/commit.rs
backend/crates/importer/src/report.rs
backend/crates/importer/tests/import_clients.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/imports.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/import_http.rs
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

R1: Migration `0014_import.sql`.

**`documents` table**
- The status check allows `'imported'`.
- The kind/status check allows `imported` for every kind.
- The credit-reference check becomes `kind <> 'credit_note' OR status = 'imported' OR relation IS NOT DISTINCT FROM 'credits'`. Imported credit notes may lack a link, because the source rarely provides one.
- New column `source_status text NULL CHECK (char_length(source_status) <= 40)`. It holds the status the document had in the source, for display only (for example `paid` or `approved`).

**New table `import_refs`**

| Column | Definition |
|---|---|
| `organization_id` | `uuid NOT NULL` FK, on delete cascade |
| `source` | `text NOT NULL CHECK (source IN ('manual','rompslomp'))` |
| `record_kind` | `text NOT NULL CHECK (record_kind IN ('client','document'))` |
| `external_id` | `text NOT NULL CHECK (char_length(external_id) BETWEEN 1 AND 100)` |
| `target_id` | `uuid NOT NULL` |
| `created_at` | `timestamptz NOT NULL DEFAULT now()` |

- Primary key: `(organization_id, source, record_kind, external_id)`.

**New table `import_runs`**

| Column | Definition |
|---|---|
| `id` | `uuid PK` |
| `organization_id` | `uuid NOT NULL` |
| `source` | `text NOT NULL` |
| `report` | `jsonb NOT NULL` |
| `created_at` | `timestamptz NOT NULL DEFAULT now()` |

**Security and grants**
- Both tables have RLS enabled and forced, with the standard fail-closed tenant policy.
- `import_refs` grants `SELECT, INSERT`.
- `import_runs` grants `SELECT, INSERT`.

R2: Canonical batch (`batch.rs`). This is the JSON body type, and it is named in the contract.

```
ImportBatch {
  clients: [ImportClient {
    external_id, kind, name, email?, phone?, vat_number?, coc_number?,
    address { street?, postal_code?, city?, country_code? },
    payment_term_days?, document_locale? }],
  documents: [ImportDocument {
    external_id, kind ("invoice"|"quote"|"credit_note"), number,
    client_external_id, issue_date, due_date?, valid_until?,
    source_status?, locale?, notes?,
    lines: [{ description, quantity, unit?, unit_price, vat: { category, basis_points } }],
    source_totals?: { tax_exclusive, vat_total, payable } }]
}
```

- **Limits:** at most 5000 clients, 20000 documents, and 500 lines per document. A larger batch returns `Conflict { code: "batch_too_large" }`.
- **Validation:** every client is validated with the **same rules as `clients.create`** (010/014a validators). Every line is validated with the **same rules as `add_line`** (012a/b); `unit` defaults to `piece`.
- **Error format:** errors are collected per record as `{ record_kind, external_id, field, code }`.
- **Additional document rules:**
  - `number`: 1 to 40 characters, otherwise `invalid_number`.
  - `issue_date`, `due_date` and `valid_until` are parsed with 014b `parse_date`, otherwise `invalid_date`.
  - `client_external_id` must match a client in the batch or an existing import ref, otherwise `unknown_client`.
  - Within the batch, the pair `(kind, number)` must be unique, otherwise `duplicate_number`.
  - A number already used by **any** document of the same kind in the organization (imported or not) returns `number_taken`. The only exception is the document that this record's own import ref points to, which is `already_imported` (v2).

R3: Plan (`plan.rs`, `clients.rs`, `documents.rs`). A pure, read-only planning step: `plan(conn, source, &batch) -> ImportReport`.

**Client actions**

| Action | When |
|---|---|
| `already_imported` | an import ref exists |
| `link` | an existing client matches on normalized VAT number, then KvK number, then email; the report names the matched client id and the field that matched |
| `create` | otherwise |
| `error` | the client fails validation |

**Document actions**

| Action | When |
|---|---|
| `already_imported` | an import ref exists |
| `create` | otherwise |
| `error` | the document fails validation |

**Warnings**
- Totals are computed with `kernel::money`.
- `totals_mismatch { external_id, field, ours, theirs }` is added for every field in `source_totals` that differs from NewAdmin's computed value.

**Counters**
- The report includes `counters: [{ kind, period, next }]`. These are the counter raises R5 will apply.

R4: Commit (`commit.rs`). The command `imports.commit` requires permission `OrgManage` and takes `CommitImport { source, batch }`.

**Steps, in one transaction**
1. Re-plan inside the transaction.
2. If any record has the `error` action, return `Conflict { code: "import_has_errors" }`. Nothing is written.
3. Insert the `create` clients and record their refs.
4. Record refs for the `link` clients.
5. Insert the `create` documents:
   - status `imported`;
   - the original `number` and dates, and the lines;
   - `buyer` taken from the client's normalized data;
   - `seller` taken from the current organization profile (014a), even when it is incomplete;
   - `locale` from the input, otherwise the client's document locale.
6. Record the document refs.
7. Apply the counter raises.
8. Store an `import_runs` row holding the report.

**Audit**
- The audit input is a **summary only**, never the full batch: `{ source, clients: <count>, documents: <count> }`, counted from the batch (v2).
- The audit output (014c hook) is `{ run_id, counts }`. `counts` holds the per-action numbers from the committed plan (v2).

R5: Counter raise (`counters.rs`, `numbering/src/template.rs`).
- `numbering::series::load_series` (the current template and reset, with the default fallback) becomes public and is re-exported from `numbering`. The importer reuses it rather than querying `number_series` itself (v2).
- Add `template::parse(&Template, number) -> Option<(Date-like period parts, seq)>`. It is the exact inverse of `render`.
- When an imported number parses against the organization's **current** template for its kind, the counter for that period is raised. It uses `GREATEST`, so it is never lowered: `last_value = GREATEST(last_value, seq)`.
- Numbers that do not fit the template are left alone, because they cannot collide with numbers the template renders.

R6: Chronology (`invoicing/src/rules.rs`). The date check in 014c/014d compares only against documents whose status is **not** `draft` and **not** `imported`. Historic imports must not block today's issuing.

R7: Crate `importer`.
- Dependencies, all from the workspace: `kernel`, `db`, `commands`, `documents`, `clients`, `numbering`, `org`, `invoicing` (to reuse its seller and buyer snapshot helpers instead of duplicating them, v2), `sqlx`, `serde`, `serde_json`, `utoipa`, `rust_decimal`.
- It is a workspace member and an `api` dependency.
- No new external crates.

R8: HTTP (`routes/imports.rs`).

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| POST | `/api/v1/imports/dry-run` | `OrgManage` (read-only, checked with `role_allows`) | `{ source, batch }` | 200 `ImportReport` |
| POST | `/api/v1/imports` | `imports.commit` | `{ source, batch }` | 201 `{ run_id, report }` |
| GET | `/api/v1/imports` | `OrgManage` | none | 200 `{ runs: [{ id, source, created_at, summary }] }`, newest first, at most 50 |

- Both POST routes are protected by CSRF and declare `session_cookie` and `csrf_header`.
- The JSON body limit for these routes is **25 MB** (v2). `api/src/lib.rs` currently applies one global body limit, so it is restructured to apply the limit per route group: the import routes get 25 MB, and every other route keeps the configured limit unchanged.
- The contract is regenerated. `contract.rs` lists 47 operations.

R9: Test data.
- Fictional only: no real names, IBANs, VAT numbers or KvK numbers.
- Valid fictional VAT numbers and KvK numbers that pass the validators may be used.
- Fixed dates.

## Edge cases

E1: Dry run creates nothing. A batch of 3 clients and 4 documents reports 3 `create` and 4 `create`, and afterwards the client and document counts are unchanged.

E2: Commit and idempotency.
- Committing the E1 batch creates 3 clients and 4 `imported` documents, each with its original number.
- Committing the same batch again reports `already_imported` for all 7 records and changes nothing.

E3: Linking. An existing client with VAT number `NL000099998B57` and an import client with ` nl 0000.99998.b57 ` give the action `link`, matched on `vat_number`. No new client is created, and a second import of the same batch reports `already_imported`.

E4: Errors block the commit. One client has VAT number `NL123` and one document has quantity `"1,5"`.
- The dry run lists both errors, each with its external id and field.
- The commit returns `import_has_errors` and writes nothing at all, so the valid records are not written either.

E5: Numbers.
- With the template `F-{YYYY}-{SEQ:4}`, importing `F-2026-0042` and `F-2026-0017` raises the 2026 counter, so the next issued invoice is `F-2026-0043`.
- Importing `2025-118`, which does not fit the template, leaves the counters unchanged.
- An import containing the number of an already **issued** NewAdmin invoice returns `number_taken`.
- Two batch documents with the same kind and number return `duplicate_number`.

E6: Imported documents are read-only.
- `add_line` and `update_header` on an imported document return `not_editable`.
- `documents.issue` on one returns `not_editable`.
- An imported invoice dated `2026-11-30` does not block issuing a new invoice dated `2026-03-02`, so R6 holds.

E7: Totals warning. A document with `source_totals.payable` `"121.01"` whose lines compute to `"121.00"` gets one `totals_mismatch` warning. The commit still succeeds.

E8: Permissions and isolation.
- A `bookkeeper` or `member` gets `permission_denied` on the dry run and on the commit.
- Tenant B's import refs never match tenant A's records.

E9: HTTP.
- `POST /imports/dry-run` returns 200 with a report.
- `POST /imports` returns 201.
- `GET /imports` lists the run.
- A commit without `x-csrf-token` returns 403 `csrf_failed`.
- A batch of 5001 clients returns `batch_too_large`.

## Deviations
None.
