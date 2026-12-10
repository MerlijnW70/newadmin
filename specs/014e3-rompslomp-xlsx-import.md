# 014e3: Rompslomp XLSX Import, Authoritative Source Totals, Lenient Postal Codes

## Overview
The owner has no Rompslomp API key, but they do have Rompslomp's **invoice export** as an `.xlsx` file. A local dry run of a real export through the 014e1 pipeline (via a throwaway script, outside the repo) found four things:

1. **Export format.** The file holds one sheet, with one row per invoice and Dutch headers (R2). The lines of each invoice are packed into one cell (R3). Clients only exist as columns on the invoice rows.
2. **Partial invoices and VAT rounding.** Some invoices bill only a share of their lines, such as a 50% advance or 85%. The export carries every line but not the share. Rompslomp also rounds VAT **per line**, while NewAdmin follows EN 16931 and rounds **per VAT group**. So for historic documents, NewAdmin's recomputed totals can differ from what was actually sent. That differs by thousands of euros for partial invoices and by about €0.01 otherwise.
3. **Line format variants.** Some lines have no quantity, such as a discount line `Herstelkorting | € -50,00 …`. Some have an empty description, such as a rounding line of €0.01.
4. **Bad postal codes.** Some clients have a postal code that is not valid for their country, such as `9723` with country NL.

**Owner decisions (2026-12-10)**
- NewAdmin starts a **new** numbering series, F-2026-0001.
- Imported documents keep their Rompslomp numbers, for example `2026010007`.
- Clients with an invalid postal code are imported **without** the postal code, and the report carries a warning. They are not blocked.

**This job**
- **(a) XLSX adapter.** It turns the Rompslomp invoice export into the canonical `ImportBatch`. The existing dry-run and commit pipeline from 014e1 then handles it.
- **(b) Authoritative source totals.** For imported documents, the totals the source supplied are stored and shown as the authoritative amounts. They are what the customer received. The recomputed totals and the `totals_mismatch` warnings remain as information.
- **(c) Lenient postal codes.** An invalid client postal code becomes a warning plus a dropped value, not an error.
- **(d) Faithful lines.** Imported lines may have an empty description.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name, except "Rompslomp", which names the external source.
- **No real data:** the owner's export never enters the repository, specs, tests or commits. All fixtures are fictional.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0015_import_xlsx.sql
backend/crates/importer/src/batch.rs
backend/crates/importer/src/clients.rs
backend/crates/importer/src/documents.rs
backend/crates/importer/src/commit.rs
backend/crates/importer/src/report.rs
backend/crates/importer/src/plan.rs
backend/crates/importer/tests/import_xlsx.rs
backend/crates/importer/tests/import_clients.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/documents/src/lib.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/source.rs
backend/crates/documents/src/validate.rs
backend/crates/documents/src/extras.rs
backend/crates/documents/src/relation.rs
backend/crates/rompslomp/Cargo.toml
backend/crates/rompslomp/src/lib.rs
backend/crates/rompslomp/src/xlsx.rs
backend/crates/rompslomp/src/xlsx_lines.rs
backend/crates/rompslomp/src/xlsx_map.rs
backend/crates/rompslomp/src/countries.rs
backend/crates/rompslomp/tests/xlsx.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/rompslomp_xlsx.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/rompslomp_xlsx_http.rs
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

R1: Dependencies and migration.
- **Dependencies:**
  - Add `calamine` at its current major version as a workspace dependency, with the smallest feature set that reads `.xlsx`. It is the only new runtime crate.
  - Add `rust_xlsxwriter` as a **dev-dependency** of `rompslomp` and `api`, used only to build fictional fixtures in tests.
- **Migration `0015_import_xlsx.sql`:**
  - The `import_refs.source` check allows `'rompslomp_xlsx'`.
  - `documents` gains `source_tax_exclusive numeric(14,2) NULL`, `source_vat_total numeric(14,2) NULL` and `source_payable numeric(14,2) NULL`. The three are either all null or all set, enforced by a CHECK.
  - The line description check from `0008` (`char_length BETWEEN 1 AND 2000`) cannot see the parent document. It becomes `char_length <= 2000`, and a trigger on line insert/update rejects an empty description unless the line's document has status `imported`, with the same `check_violation` behaviour (v2).

R2: Header mapping (`xlsx.rs`).
- `read_invoice_export(bytes) -> AppResult<Vec<ExportRow>>` reads the **first sheet**.
- **Columns are found by exact header text**, never by position:

  | Header | Required |
  |---|---|
  | `Factuurnummer` | yes |
  | `Status` | no |
  | `Datum` | yes |
  | `Beschrijving` | no |
  | `Bedrag excl. BTW` | yes |
  | `Bedrag incl. BTW` | yes |
  | `BTW` | yes |
  | `Factuurregels` | yes |
  | `Klantnummer` | yes |
  | `Klant bedrijfsnaam` | yes |
  | `Klant naam` | no |
  | `Klant emailadres` | no |
  | `Klant adres` | no |
  | `Klant postcode` | no |
  | `Klant plaats` | no |
  | `Klant land` | yes |
  | `Klant btw-nummer` | no |
  | `Vervaldatum` | no |
  | `Opmerking op factuur` | no |
  | `Betaald Totaal` | no |

  - A missing required header returns 422, field `file`, code `missing_column:<header>`.
  - A file that is not a readable xlsx returns 422 `file` / `invalid_file`.
  - Unknown columns are ignored.
- **Dates** may be Excel serial numbers or date cells; both are converted to a calendar date.
- **Amounts** may be numeric cells or text. They are parsed exactly to two decimals, with no float rounding: numeric cells go through their shortest decimal representation.
- **Row limits:** more than 20000 rows is `batch_too_large`. Fully empty rows are skipped.

R3: Line grammar (`xlsx_lines.rs`). A pure function parses the `Factuurregels` cell. Lines are separated by newlines. Each line is split on `" | "` and read **from the right**.

The last four segments are, in order:

| Segment | Form | Example |
|---|---|---|
| Unit price | `€ <amount> <unit>` | `€ 4,15 p.st.` |
| Line net | `€ <amount> excl. btw` | `€ 124,50 excl. btw` |
| VAT label | `Btw: <label> (<n>%)` | `Btw: hoog (21%)` |
| Line gross | `€ <amount> incl. btw` | `€ 150,65 incl. btw` |

- Amounts are in Dutch notation, with `.` for thousands, `,` for decimals and an optional `-`.
- **First segment:** if it matches `^-?\d+(\.\d+)?x$`, it is the quantity (the `x` stripped). Otherwise the quantity is `1`, and that segment is part of the description.
- **Description:** the remaining middle segments, joined with `" | "`. It may be empty.
- **Unit:** `p.st.` maps to `piece`. Any other unit text is the record error `lines[i].unit` / `unsupported_unit`.
- **VAT label:**

  | Label | Result |
  |---|---|
  | contains `verlegd` | `AE 0` |
  | percent > 0 | `S <percent×100>` |
  | percent 0, otherwise | `Z 0` |
  | no percentage | error `lines[i].vat` / `invalid_rate` |

- A line with fewer than 5 segments, or a malformed amount, is the error `lines[i]` / `invalid_line`.
- `quantity × unit price` is **not** checked against the line net. The line totals of the source are informational.

R4: Mapping (`xlsx_map.rs`, `countries.rs`). Pure functions.

**Clients** are one per distinct `Klantnummer`. When a number appears with different data, the row with the latest `Datum` wins.

| Client field | Source |
|---|---|
| `external_id` | `Klantnummer` |
| `kind` | `company` when `Klant bedrijfsnaam` is non-empty, otherwise `person` |
| `name` | `Klant bedrijfsnaam`, falling back to `Klant naam` |
| `email` | `Klant emailadres` |
| `vat_number` | `Klant btw-nummer` |
| `address.street` | `Klant adres` |
| `address.postal_code` | `Klant postcode` |
| `address.city` | `Klant plaats` |
| `address.country_code` | `Klant land`, via `countries.rs` |

`countries.rs` maps Dutch country names, case-insensitively, to ISO 3166-1 alpha-2 codes. It covers at least the 27 EU member states plus the United Kingdom, Switzerland, Norway and the United States. An unknown name is the client error `address.country_code` / `unknown_country`.

**Documents** are one per row.

| Document field | Source |
|---|---|
| `kind` | `invoice` |
| `external_id` | `invoice-<Factuurnummer>` |
| `number` | `Factuurnummer` |
| `issue_date` | `Datum` |
| `due_date` | `Vervaldatum` |
| `client_external_id` | `Klantnummer` |
| `notes` | `Opmerking op factuur` |
| `lines` | R3 |
| `source_totals` | `{ tax_exclusive: Bedrag excl. BTW, vat_total: BTW, payable: Bedrag incl. BTW }` |
| `source_status` | `paid` when `Betaald Totaal ≥ Bedrag incl. BTW`, `partially_paid` when it is greater than 0, `unpaid` otherwise; when the column is absent, the `Status` text |

- Batch-level errors in a document's lines become that document's errors, using the 014e1 error shape.

R5: Importer changes (`importer`).
- `ImportSource` gains `RompslompXlsx` (`rompslomp_xlsx`).
- **Lenient postal code:** a client postal code that fails the 010 validator for its country is **dropped**, both in the plan and in the commit's client input (v2). `plan_clients` returns its warnings next to its plans and errors, and `plan.rs` merges client and document warnings into the report (v2). The plan adds the warning `{ code: "dropped_invalid", external_id, field: "address.postal_code", ours: "", theirs: <original> }`. The client is otherwise valid. Every other client field keeps its existing error behaviour.
- **Empty descriptions:** an imported line with an empty description is accepted. This is an explicit option next to `validate_line_for` in `extras.rs`, `validate_line_with(kind, input, Descriptions::{Required, MayBeEmpty})`, with `validate_line_for` delegating with `Required`. It is never a silent default. Existing tests are not compacted to make room; when a file would exceed 500 lines, new code goes into a new module of the same crate (v2).
- **Source totals:** on commit, `source_totals`, when present, are stored in the three new `documents` columns.

R6: Document view (`documents`).
- `DocumentView` gains `source_totals: Option<{ tax_exclusive, vat_total, payable }>` as plain decimal strings. It is set only when the stored columns are set.
- The contract documents it as "Totals as issued by the source system; authoritative for imported documents".
- `totals` stays the engine's computation, unchanged.
- `view.rs` is near the file-size limit, so the new mapping lives in `source.rs`. The three columns are added to `DocumentRow` and its column list, which `relation.rs` (`load_document`, test literals) follows (v2).

R7: HTTP (`routes/rompslomp_xlsx.rs`).

| Method | Path | Permission | Success |
|---|---|---|---|
| POST | `/api/v1/imports/rompslomp-xlsx/dry-run` | `OrgManage` | 200 `ImportReport` |
| POST | `/api/v1/imports/rompslomp-xlsx` | `imports.commit` with source `rompslomp_xlsx` | 201 `{ run_id, report }` |

- **Request body:** the raw `.xlsx` bytes, with content type `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet`. Any other content type returns 415.
- **Limits:** the routes use the 25 MB import route group and the import timeout.
- **CSRF:** the routes are CSRF-protected.
- **Errors:** record errors from parsing are merged into the report, as the 014e2 adapter errors are. A commit with any error returns 409 `import_has_errors`.
- **Contract:** regenerated with 51 operations. The body schema is a binary string.

R8: Tests. All fixtures are built in the test with `rust_xlsxwriter` from **fictional** data, with fixed dates.
- **Unit tests** cover every R3 rule (normal line, quantity-less discount line, empty description, multi-segment description, `verlegd`, 9%, unknown unit, malformed line) and every R4 rule.
- **Integration tests** cover the importer changes (R5) and the HTTP routes (R7). Importer tests that do not fit `import_documents.rs` go in `importer/tests/import_xlsx.rs` (v2).

## Edge cases

E1: Parsing.
- `"30.0x | Item | € 4,15 p.st. | € 124,50 excl. btw | Btw: hoog (21%) | € 150,65 incl. btw"` gives quantity `30.0`, unit price `4.15`, `S 2100` and description `Item`.
- `"Herstelkorting | € -50,00 p.st. | € -50,00 excl. btw | Btw: hoog (21%) | € -60,50 incl. btw"` gives quantity `1`, description `Herstelkorting` and unit price `-50.00`.
- `"1.0x | € 0,01 p.st. | € 0,01 excl. btw | Btw: hoog (21%) | € 0,01 incl. btw"` gives an empty description.
- `"1.0x | A | B | C | € 1,00 p.st. | …"` gives the description `A | B | C`.

E2: VAT. `Btw: verlegd (0%)` maps to `AE 0`, `Btw: laag (9%)` to `S 900`, and `Btw: nul (0%)` to `Z 0`.

E3: Headers.
- A file without `Factuurregels` returns 422 `missing_column:Factuurregels`.
- Random bytes sent with the xlsx content type return 422 `invalid_file`.
- Shuffled column order parses identically.

E4: Clients.
- Two rows with the same `Klantnummer` and different e-mail addresses give one client, with the newer row's e-mail.
- `Ierland` maps to `IE`.
- `Atlantis` gives `unknown_country`.

E5: Lenient postal code. A client with `Klant postcode` `9723` and country `Nederland`:
- the dry run shows action `create` and one `dropped_invalid` warning;
- the committed client has no postal code;
- the client's invoices import normally.

E6: Source totals.
- An invoice whose lines sum to `6000.00` but whose `Bedrag excl. BTW` is `3000.00`, with `BTW` `630.00` and `Bedrag incl. BTW` `3630.00`:
  - the dry run carries `totals_mismatch` warnings;
  - the commit succeeds;
  - `GET /documents/{id}` returns `source_totals` `{3000.00, 630.00, 3630.00}`, and `totals` still holds the engine's values.
- A manually created document has `source_totals` null.

E7: End to end. A fictional export of 3 clients and 4 invoices, with one partial invoice, one discount line and one empty-description line:
- the dry run reports `create` for everything and writes nothing;
- the commit creates 3 clients and 4 imported invoices with their original numbers;
- a second commit reports everything as `already_imported`;
- the next issued invoice is still `F-2026-0001`.

E8: HTTP.
- A wrong content type returns 415.
- A request without `x-csrf-token` returns 403 `csrf_failed`.
- A `bookkeeper` gets `permission_denied`.
- A fixture file just under the 25 MB limit is accepted; the test may build it from many rows.

## Deviations
None.
