# 012a: Documents Module Core: Draft Quotes and Invoices, Lines, Units, Per-Line VAT, Document Discount, Totals via 009

## Overview
Quotes and invoices are the heart of NewAdmin. This job adds the `documents` backend module for **drafts**.

**Documents and lines**
- A document is a quote or an invoice for one client, written in a document language.
- It holds ordered lines. Each line has a description, a quantity, a unit, a unit price and a VAT rate.
- A document may carry a percentage discount.

**Totals**
- Totals are never stored. Every read computes them with `kernel::money` (009), the EN 16931 rules: line nets are rounded to cents, VAT is computed per VAT group, and the discount is spread as an allowance per group.
- Amounts, quantities and prices cross the API as **plain dot-decimal strings** (for example `"1234.50"`), never as JSON numbers, so no client can lose precision. The frontend formats them with `@app/i18n` (008f).

**Not in this job**
- Issuing, numbering, statuses beyond `draft`, and quote-to-invoice conversion come in 014.
- Tiers (staffels), optional lines and discount lines come in 012b.

**Patterns**
- **Commands.** Every change goes through a command and `execute`, so it is checked against the user's role and recorded in the audit log.
- **Isolation.** All data is tenant-scoped with RLS (row-level security).
- **Concurrent edits.** Every change carries the document's `version`. A stale write is refused with `stale_version`, the same rule as for clients (010).
- **Full view.** Every change returns the full, freshly computed document, so the caller always holds the current version and totals.

**Ground rules (as before)**
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0008_documents.sql
backend/crates/documents/Cargo.toml
backend/crates/documents/src/lib.rs
backend/crates/documents/src/unit.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/validate.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/header.rs
backend/crates/documents/src/lines.rs
backend/crates/documents/src/query.rs
backend/crates/documents/tests/documents.rs
backend/crates/documents/tests/lines.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/documents.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/documents_http.rs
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

R1: Dependencies.
- Enable sqlx's `rust_decimal` feature in the workspace dependency, so `numeric` columns map to `rust_decimal::Decimal`.
- New crate `documents`. Its dependencies are `kernel`, `db`, `commands`, `sqlx`, `serde`, `serde_json`, `utoipa`, `base64` and `rust_decimal`, all taken from the workspace.
- The `documents` crate is a workspace member and a dependency of `api`.
- No new external crates.

R2: Migration `0008_documents.sql`.

**Table `documents`**

| Column | Definition |
|---|---|
| `id` | uuid PK, default `gen_random_uuid()` |
| `organization_id` | uuid, not null, references `organizations(id)` on delete cascade |
| `kind` | text, not null, `CHECK (kind IN ('quote','invoice'))` |
| `status` | text, not null, default `'draft'`, `CHECK (status IN ('draft'))`; 014 extends it |
| `client_id` | uuid, not null, references `clients(id)` |
| `locale` | text, not null, `CHECK (locale IN ('nl','en'))` |
| `currency` | text, not null, default `'EUR'`, `CHECK (currency = 'EUR')` |
| `discount_basis_points` | integer, null, `CHECK (discount_basis_points BETWEEN 0 AND 10000)` |
| `notes` | text, null, `CHECK (char_length(notes) <= 4000)` |
| `created_at` | timestamptz, not null, default `now()` |
| `updated_at` | timestamptz, not null, default `now()` |
| `version` | integer, not null, default 1, `CHECK (version >= 1)` |

Index: `(organization_id, created_at DESC, id DESC)`.

**Table `document_lines`**

| Column | Definition |
|---|---|
| `id` | uuid PK, default `gen_random_uuid()` |
| `organization_id` | uuid, not null, references `organizations(id)` on delete cascade |
| `document_id` | uuid, not null, references `documents(id)` on delete cascade |
| `position` | integer, not null, `CHECK (position >= 1)` |
| `description` | text, not null, `CHECK (char_length(description) BETWEEN 1 AND 2000)` |
| `quantity` | numeric(16,4), not null |
| `unit` | text, not null |
| `unit_price` | numeric(18,4), not null |
| `vat_category` | text, not null, `CHECK (vat_category IN ('S','Z','E','AE','K','G','O'))` |
| `vat_basis_points` | integer, not null, `CHECK (vat_basis_points BETWEEN 0 AND 10000)` |

- Constraint `UNIQUE (document_id, position) DEFERRABLE INITIALLY DEFERRED`, so that reordering inside one transaction works.

**Access for `app_tenant`**
- RLS is enabled and forced on both tables, with the standard fail-closed `FOR ALL` tenant policy.
- Grants on `documents`: SELECT, INSERT, UPDATE.
- Grants on `document_lines`: SELECT, INSERT, UPDATE, DELETE. Lines of a draft may be removed.

R3: Units (`unit.rs`).
- `enum Unit` is serialized as snake_case codes. Each unit maps to its UN/ECE Recommendation 20 code via `uncefact_code()`, which UBL needs in 015:

  | Unit | Code |
  |---|---|
  | `piece` | C62 |
  | `hour` | HUR |
  | `day` | DAY |
  | `week` | WEE |
  | `month` | MON |
  | `year` | ANN |
  | `kilometre` | KMT |
  | `metre` | MTR |
  | `square_metre` | MTK |
  | `cubic_metre` | MTQ |
  | `kilogram` | KGM |
  | `litre` | LTR |
  | `lump_sum` | LS |

- An unknown unit gives the field error code `invalid_unit`.
- `Unit` is a named string-enum schema in the contract.

R4: Validation (`validate.rs`). All field errors are collected into one `AppError::Validation`. Field names use dotted paths, such as `line.quantity`.

**Line input `LineInput { description, quantity, unit, unit_price, vat: { category, basis_points } }`**

| Field | Rule | Error code |
|---|---|---|
| `description` | trimmed, 1 to 2000 characters | `invalid_length` |
| `quantity` | `Quantity::parse` | `invalid_quantity` |
| `unit` | see R3 | `invalid_unit` |
| `unit_price` | `UnitPrice::parse(…, Eur)` | `invalid_price` |
| `vat` | `VatRate::new` with the category from its code | `invalid_rate` |

- The VAT category code must be one of 009's codes.

**Header input `HeaderInput { client_id, locale: Option<String>, discount_basis_points: Option<u32>, notes: Option<String> }`**

| Field | Rule | Error code |
|---|---|---|
| `client_id` | the client must exist in this tenant | `unknown_client` |
| `client_id` | the client must not be archived | `client_archived` |
| `locale` | `Locale::parse_field(…, "locale")`; when `None`, the client's `document_locale` is used | `invalid_locale` |
| `discount_basis_points` | 0 to 10000 | `invalid_discount` |
| `notes` | trimmed; empty means `None`; at most 4000 characters | `invalid_length` |

R5: View (`view.rs`). `Document` is serialized as:

```
{ id, kind, status, client_id, locale, currency, discount_basis_points, notes,
  lines: [ { id, position, description, quantity, unit, unit_price, vat: { category, basis_points }, net } ],
  totals: { lines_net, allowance_total, tax_exclusive, vat_total, payable,
            breakdown: [ { category, basis_points, lines_net, allowance, taxable, tax } ] },
  created_at, updated_at, version }
```

- `quantity` and `unit_price` are canonical strings with their stored scale trimmed of trailing zeros, but always with at least one digit before the point.
- `net` and every totals amount come from `Money::to_plain_string()` (two decimals).
- `net` is `line_net(quantity, unit_price)`.
- Totals come from `compute_totals`. A `MoneyError` while computing maps through the existing `From<MoneyError> for AppError`.
- A document has at most **500 lines**. Adding the 501st gives `Conflict { code: "too_many_lines" }`.

R6: Commands. All commands run through `execute`.

| Command | Permission | Input | Effect |
|---|---|---|---|
| `documents.create` | `DocumentsWrite` | `CreateDocument { kind, header: HeaderInput }` | inserts a draft at version 1 with no lines |
| `documents.update_header` | `DocumentsWrite` | `UpdateHeader { id, expected_version, header }` | full replace of the header fields; a `None` locale takes the client's document language |
| `documents.add_line` | `DocumentsWrite` | `AddLine { id, expected_version, line: LineInput, position: Option<u32> }` | inserts the line at `position` (1-based), or at the end when the position is `None` or larger than the line count; the following lines shift |
| `documents.update_line` | `DocumentsWrite` | `UpdateLine { id, expected_version, line_id, line }` | replaces the line's fields; its position is kept |
| `documents.remove_line` | `DocumentsWrite` | `RemoveLine { id, expected_version, line_id }` | deletes the line and renumbers the rest |
| `documents.move_line` | `DocumentsWrite` | `MoveLine { id, expected_version, line_id, position }` | moves the line to `position`, clamped to `1..=count` |

- `kind` is `quote` or `invoice`. Anything else gives `invalid_kind`.
- **Version claim.** Every command except create first claims the document with `UPDATE documents SET version = version + 1, updated_at = now() WHERE id = $1 AND version = $2 AND status = 'draft' RETURNING …`. When no row comes back, a single follow-up query tells apart:
  - `NotFound`;
  - `Conflict { code: "stale_version" }`;
  - `Conflict { code: "not_editable" }`, for a status other than draft, which 014 introduces.
- **Unknown line.** A `line_id` that does not belong to the document gives `NotFound`.
- **Positions.** After every line command, positions are exactly `1..=n` with no gaps.
- **Output.** Every command returns the full `Document` view (R5), recomputed after the change.
- **Audit.** The audit input records the normalized input.

R7: Reads (`query.rs`). Reads are not commands; they use `tenant_tx`.
- `get_document(db, tenant, id)` returns the `Document` view, or `NotFound`.
- `list_documents(db, tenant, DocumentQuery { kind: Option<String>, client_id: Option<Uuid>, limit, cursor })`:
  - It returns items `{ id, kind, status, client_id, client_name, locale, payable, created_at, updated_at }`.
  - `payable` is computed through 009, exactly as in the full view.
  - Order is `created_at DESC, id DESC`.
  - Pagination is keyset: an opaque URL-safe base64 cursor, `limit` clamped to `1..=100` with a default of 50, and `next_cursor` on the response.
  - A bad cursor gives `invalid_cursor`. A bad `kind` gives `invalid_kind`.

R8: HTTP (`routes/documents.rs`).

| Method | Path | Gate | Body / query | Success |
|---|---|---|---|---|
| GET | `/api/v1/documents` | `DocumentsRead` | `kind`, `client_id`, `limit`, `cursor` | 200 `{documents, next_cursor}` |
| POST | `/api/v1/documents` | `documents.create` | `{ kind, header }` | 201 `Document` |
| GET | `/api/v1/documents/{id}` | `DocumentsRead` | none | 200 `Document` |
| PUT | `/api/v1/documents/{id}` | `documents.update_header` | `{ version, header }` | 200 `Document` |
| POST | `/api/v1/documents/{id}/lines` | `documents.add_line` | `{ version, line, position? }` | 201 `Document` |
| PUT | `/api/v1/documents/{id}/lines/{line_id}` | `documents.update_line` | `{ version, line }` | 200 `Document` |
| DELETE | `/api/v1/documents/{id}/lines/{line_id}` | `documents.remove_line` | query `version` | 200 `Document` |
| POST | `/api/v1/documents/{id}/lines/{line_id}/move` | `documents.move_line` | `{ version, position }` | 200 `Document` |

- Reads check `DocumentsRead` with `role_allows`.
- Writes go through `execute` with the session's `Human` actor, are protected by CSRF, and declare `session_cookie` and `csrf_header` in the contract.
- A malformed path id gives 400 `invalid_id`, using the existing `members::path_id`.
- The contract is regenerated:
  - `contract.rs` lists 33 operations;
  - the `Unit` schema is asserted;
  - `schema.d.ts` is regenerated.

R9: Tests.
- `documents/tests/documents.rs` covers E1–E4 and E8.
- `documents/tests/lines.rs` covers E5–E7.
- `api/tests/documents_http.rs` covers E9.
- `validate.rs` and `unit.rs` have unit tests for every rule and code in R3 and R4.

## Edge cases

E1: Create.
- A quote created for an English client (`document_locale = en`) without a `locale` gets `locale = en`, version 1, no lines, and all totals `"0.00"`.
- Creating for an archived client gives `client_archived`.
- Creating for another tenant's client, or for a random id, gives `unknown_client`.

E2: The worked example from 009's E2, entered as lines (100.00 at S 21%, 50.00 at S 9%, 10.00 at Z 0%, with a discount of 500 basis points), gives `payable` `"176.23"` and the same breakdown in the same order.

E3: Precision. A line with quantity `"2500000"` and unit price `"0.0125"` has `net` `"31250.00"`. The quantity reads back as `"2500000"` and the unit price as `"0.0125"`.

E4: Validation. One `add_line` with an empty description, quantity `"1,5"`, unit `"bucket"`, price `"abc"` and VAT `S 0` gives one 422 that lists all five field errors.

E5: Positions.
- Adding A, B and C, then adding D at position 2, gives A, D, B, C.
- Moving C to position 1 gives C, A, D, B.
- Removing A gives C, D, B with positions 1, 2, 3.
- Moving to position 99 clamps to the end.

E6: Concurrency.
- Two `add_line` calls based on the same version: the first succeeds, the second gives `stale_version` and adds nothing.
- An `update_line` with a line id from another document gives `NotFound`.

E7: Line limit. Adding a 501st line gives `too_many_lines`.

E8: Tenant isolation and permissions.
- Tenant B cannot get, list, or change tenant A's documents; it gets `NotFound`, or the item is absent from the list.
- `readonly` and `bookkeeper` users can read, but `documents.create` gives `permission_denied` for them.
- A `member` can create and edit.
- `list_documents` pages 7 documents in pages of 3, 3 and 1, newest first, each exactly once.
- The `client_id` and `kind` filters work.

E9: HTTP.
- An owner creates a document (201), adds two lines (201, version 3), updates one, moves it, and deletes it with `?version=` (200).
- Every response carries the recomputed totals.
- A stale version gives 409 `stale_version`.
- A `readonly` user's POST gives 403 `permission_denied`.
- A write without `x-csrf-token` gives 403 `csrf_failed`.
- A malformed `line_id` gives 400 `invalid_id`.

## Deviations
None.
