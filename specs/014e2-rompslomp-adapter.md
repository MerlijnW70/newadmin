# 014e2: Rompslomp Adapter: Fetch Contacts, Invoices, Credit Invoices and Quotes over the Rompslomp API into the Import Core

## Overview
The owner moves from **Rompslomp** (rompslomp.nl, Professional plan). This job adds a read-only adapter that fetches their data and produces the **canonical `ImportBatch`** of 014e1. The existing dry-run and commit pipeline then handles validation, linking, idempotency and the all-or-nothing commit.

**Rompslomp API**

Sources: the public developer docs at `https://app.rompslomp.nl/developer` and the Swagger 2.0 spec at `https://app.rompslomp.nl/developer/swagger/v1/swagger.yaml`. The worker **must** confirm every path and field below against that Swagger spec, and ask on any mismatch.

- **Base URL:** `https://api.rompslomp.nl/api/v1`.
- **Resources:** company-scoped, at `/companies/{company_id}/<resource>`.
- **Authentication:** a personal API token sent as `Authorization: Bearer <token>`. The owner creates the token in Rompslomp under *Mijn account → Mijn API tokens*, with read scopes.
- **Pagination:**
  - query parameters `page` (from 1) and `per_page` (at most 100);
  - response headers `X-Page`, `X-Per-Page` and `X-Total`.
- **Responses:** a list is wrapped under its resource name, for example `{"contacts": [...]}`.
- **Rate limiting:** HTTP 429 with a `Retry-After` header in seconds.
- **Errors:** JSON `{"error": {"message", "type"}}`. Status 401 means an invalid token, 402 means a subscription limit, and 403 means a scope problem.

**Data used**

| Resource | Path | Selection |
|---|---|---|
| Contacts | `GET …/contacts?selection=customers` | Suppliers are not imported. |
| Sales invoices | `GET …/sales_invoices?selection=all` | All invoices. |
| Credit invoices | `GET …/sales_invoices?selection=credit_invoices` | Used to tell credit invoices apart. |
| VAT types | `GET …/vat_types` | All VAT types. |
| Quotes | `Quotation` definition in Swagger | The path must be confirmed from Swagger. |

**Security**
- **The token is never stored.** It is not written to the database or the audit log, it is not logged, and it is not echoed in any response.
- **Lifetime:** the token travels in the request body of one import call and lives only for that call.
- **No SSRF:** the base URL comes from configuration, never from the request, so callers cannot redirect the backend to another host.
- **Input validation:** `company_id` must be digits only.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name, except "Rompslomp", which names the external source.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/config/src/settings.rs
backend/crates/rompslomp/Cargo.toml
backend/crates/rompslomp/src/lib.rs
backend/crates/rompslomp/src/client.rs
backend/crates/rompslomp/src/model.rs
backend/crates/rompslomp/src/vat.rs
backend/crates/rompslomp/src/map.rs
backend/crates/rompslomp/src/fetch.rs
backend/crates/rompslomp/tests/mock.rs
backend/crates/rompslomp/tests/rompslomp.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/imports.rs
backend/crates/api/src/routes/rompslomp.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/rompslomp_http.rs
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

R1: Dependencies and configuration.
- Add `reqwest` **0.12** as a workspace dependency with `default-features = false` and the features `json` and `rustls-tls`, so TLS uses ring like sqlx already does. It is the only new external crate (v2).
- `Settings` gains `rompslomp_base_url`:
  - It is read from `APP_ROMPSLOMP_BASE_URL`, with the default `https://api.rompslomp.nl`.
  - It must start with `https://`. In the `development` and `test` environments, `http://127.0.0.1` and `http://localhost` are also accepted, for the mock server.
  - Any other value is a startup configuration error.
- `Settings` gains `import_timeout`:
  - It is read from `APP_IMPORT_TIMEOUT_SECS`, with a default of 600 and a range of 30 to 3600.
  - It is used only for the Rompslomp routes.

R2: HTTP client (`client.rs`).
- `RompslompClient::new(base_url, token, company_id)` builds a `reqwest` client with:
  - a 30-second timeout per request;
  - the header `Authorization: Bearer <token>`;
  - `Accept: application/json`.
- The token is held in a type whose `Debug` output is `"***"`.
- `get_all<T>(resource, query)` pages through results:
  - It requests `per_page=100`, starting at `page=1`.
  - It stops when it has collected `X-Total` items, or when a page is empty.
  - It never requests more than 1000 pages; reaching that cap is the error `source_too_large`.
- On a 429 response it waits `Retry-After` seconds, capped at 60, and retries. After 5 retries for the same page it fails with `source_rate_limited`.
- Errors map to `AppError` with stable codes. `source_too_large` is a 409 Conflict; every other `source_*` code is a 400 BadRequest, so a source failure never looks like a failure of the user's own session (v2):

  | Status | Code |
  |---|---|
  | 401 | `source_auth_failed` |
  | 402 | `source_plan_limit` |
  | 403 | `source_forbidden` |
  | 404 | `source_not_found` (wrong company id or path) |
  | other non-2xx, or a network failure | `source_unavailable` |

- The error message never contains the token.

R3: Source model (`model.rs`).
- Serde structs for exactly the fields used. Unknown fields are ignored.
- **Contact:** `id`, `is_individual`, `is_supplier`, `company_name`, `contact_person_name`, `contact_person_email_address`, `address`, `zipcode`, `city`, `country_code`, `phone`, `vat_number`, `kvk_number`.
- **Sales invoice:** `id`, `invoice_number`, `date`, `due_date`, `status`, `payment_status`, `currency`, `contact_id`, `description`, `price_without_vat`, `vat_amount`, `price_with_vat`, and `invoice_lines`.
  - Each invoice line has `description`, `extended_description`, `price_per_unit`, `quantity`, `vat_rate` and `vat_type_id`.
- **Quotation:** the same line shape, plus `invoice_number`, `date`, `contact_id` and `status`. Confirm against Swagger which list path and which validity or expiry field exist.
- **VAT type:** `id`, `name` and `value`.
- **Nullable fields:** every string that is not an id is `Option<String>`.
- **Lines:** Swagger confirms `invoice_lines` are part of both list responses, so no detail fetches are made (v2).
- **Quotations:** list path `/companies/{company_id}/quotations`. They have no expiry, currency or totals fields, so `valid_until` and `source_totals` stay empty and quotes are treated as EUR (v2).
- **Paging:** `X-Total` is used when the response carries it; otherwise paging stops at the first empty page (v2).

R4: VAT mapping (`vat.rs`). A pure function maps `(vat type name, value)` to a 009 `VatRate`.

| Rompslomp `name` | Category | Rate |
|---|---|---|
| `vat_high`, `vat_low`, `vat_low_new`, `vat_custom` | `S` | `value × 10000` basis points, rounded to an integer; a value of 0 becomes `Z 0` |
| `vat_zero` | `Z` | 0 |
| `vat_reverse_charged` | `AE` | 0 |
| `vat_none` | `O` | 0 |

- If a line's `vat_type_id` is not among the fetched VAT types, the adapter falls back to the line's `vat_rate`: a value greater than 0 gives `S` with that rate, and 0 gives `Z`.
- An unparseable rate is the record error `line.vat` / `invalid_rate`, reported through the 014e1 report.

R5: Mapping to `ImportBatch` (`map.rs`). Pure functions with no I/O.

**Contacts become `ImportClient`:**

| Import field | Source |
|---|---|
| `external_id` | `contact.id` as text |
| `kind` | `person` when `is_individual` is true, otherwise `company` |
| `name` | `company_name` for companies, `contact_person_name` for persons, falling back to the other field |
| `email` | `contact_person_email_address` |
| `address.street` | `address` |
| `address.postal_code` | `zipcode` |
| `address.city` | `city` |
| `address.country_code` | `country_code`, uppercased |
| `phone`, `vat_number` | taken over unchanged |
| `coc_number` | `kvk_number` |

Suppliers are skipped.

**Invoices become `ImportDocument`:**
- `kind` is `credit_note` when the id is in the credit-invoice set, otherwise `invoice`.
- `number` is `invoice_number`.
- `issue_date` is `date`, and `due_date` is `due_date`.
- `source_status` is `payment_status`, falling back to `status`.
- `client_external_id` is `contact_id`.
- `notes` is `description`.
- `source_totals` is `{ tax_exclusive: price_without_vat, vat_total: vat_amount, payable: price_with_vat }`.
- Lines:
  - `description` is `description`, with `extended_description` appended after a newline when it is present, cut at 2000 characters;
  - `quantity` and `unit_price` come from `quantity` and `price_per_unit`;
  - `unit` is `piece`;
  - `vat` comes from R4.
- Rompslomp `status = concept` documents (drafts) are **skipped** and counted in the adapter summary as `skipped_drafts`.
- Any currency other than EUR (case-insensitive) is the record error `currency` / `unsupported_currency`.

**Quotes become `ImportDocument` with `kind = "quote"`:**
- The mapping follows the invoice mapping.
- `valid_until` is filled when Swagger provides an expiry field.
- `source_status` is the quote `status`, for example `approved`, `denied` or `invoiced`.

R6: Fetch (`fetch.rs`).
- `fetch_batch(client) -> AppResult<(ImportBatch, AdapterSummary, Vec<ImportError>)>` (v2). Documents with an adapter-level error (`line.vat` / `invalid_rate`, `currency` / `unsupported_currency`) are left out of the batch, and their errors are returned in the third element using the 014e1 error shape.
- The routes merge these adapter errors into the 014e1 report as `error` document plans and recompute the counts. On commit, any adapter error returns 409 `import_has_errors` before `imports.commit` runs, so the import stays all or nothing (v2).
- Order of calls:
  1. VAT types;
  2. contacts with `selection=customers`;
  3. the credit-invoice ids;
  4. all invoices;
  5. quotes.
- `AdapterSummary` holds `{ contacts, invoices, credit_notes, quotes, skipped_drafts, skipped_suppliers }`.

R7: HTTP (`routes/rompslomp.rs`).

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| POST | `/api/v1/imports/rompslomp/dry-run` | `OrgManage` | `{ token, company_id }` | 200 `{ adapter: AdapterSummary, report: ImportReport }` |
| POST | `/api/v1/imports/rompslomp` | `imports.commit` with `source = "rompslomp"` | `{ token, company_id }` | 201 `{ adapter, run_id, report }` |

- **Body schema:** the request body is `RompslompImportRequest`. In the contract, `token` is `writeOnly` with `format: password`.
- **CSRF:** both routes are CSRF-protected.
- **Timeout:** the global timeout layer moves onto each route group in `api/src/lib.rs`. The Rompslomp routes get `import_timeout`, and every other route keeps the configured request timeout (v2).
- **Token stays out of the audit:** the audit input of the commit stays the 014e1 summary. It never includes the token.
- **Contract:** regenerated. `contract.rs` lists 49 operations. The `token` `writeOnly` assertion lives in `api/tests/rompslomp_http.rs`, because `contract.rs` is close to the file-size limit (v2).

R8: Tests.
- **Mock server.** `tests/mock.rs` is an axum mock of the Rompslomp endpoints on a random local port. It serves:
  - **fictional** fixtures only;
  - two pages of contacts (`X-Total` = 3, `per_page` forced to 2 by the mock);
  - one supplier;
  - invoices including one credit invoice and one concept;
  - quotes;
  - VAT types.
- **Sharing the mock:** `api/tests/rompslomp_http.rs` includes the same mock through `#[path]` rather than copying it (v2).
- **Fault injection.** The mock can be told to return 429 with `Retry-After: 0` once, or to return 401.
- **Unit tests** cover every R4 row and every R5 rule.
- **Test data.** No real names, tokens, VAT numbers, KvK numbers or IBANs. The test token is a fixed fake string such as `test-token-not-real`.

## Edge cases

E1: Paging.
- Contacts across two pages are all fetched exactly once, with three requests.
- A run whose page cap is set to 1 by a test-only constructor returns `source_too_large`.

E2: Rate limit and errors.
- One 429 with `Retry-After: 0` is retried, and the run succeeds.
- Six consecutive 429s return `source_rate_limited`.
- A 401 returns `source_auth_failed`, and the error message does not contain the token.

E3: Mapping.
- A company contact and a person contact map to the right `kind` and `name`.
- The supplier is skipped and counted.
- Country `nl` becomes `NL`.
- `kvk_number` lands in `coc_number`.

E4: VAT. `vat_high 0.21` maps to `S 2100`, `vat_low_new 0.09` to `S 900`, `vat_reverse_charged` to `AE 0`, and `vat_none` to `O 0`. An unknown type with rate `"0.21"` falls back to `S 2100`.

E5: Documents.
- The credit invoice maps to `credit_note`.
- The concept invoice is skipped and counted in `skipped_drafts`.
- `extended_description` is appended to the line description.
- `source_totals` are carried over.
- A USD invoice gives `unsupported_currency` in the dry-run report.

E6: End to end against the mock, through the 014e1 pipeline.
- The dry run returns an adapter summary and a report with `create` actions and no writes.
- The commit creates the clients and the imported documents with their original numbers.
- A second commit reports everything as `already_imported`.

E7: HTTP.
- Both routes work against the mock base URL, which is configured in the test settings.
- A request without `x-csrf-token` returns 403 `csrf_failed`.
- A `company_id` of `"12a"` returns 422 `company_id` / `invalid_id`.
- No response body, log line or `audit_log` row contains the token string. The test checks the audit table for this.

E8: Configuration.
- `APP_ROMPSLOMP_BASE_URL=http://evil.example` is rejected at startup.
- `http://127.0.0.1:1234` is accepted only in development and test.

## Deviations
None.
