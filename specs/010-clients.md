# 010: Clients Module (Backend): Create, Update, Archive and Restore, Search, Tenant-Scoped, Audited, Optimistic Concurrency

## Overview
Phase 1 continues: quotes and invoices are addressed to **clients**. This job adds the `clients` backend module. It follows every pattern that already exists:
- **Changes** run only through commands and `execute`, so they are permission-checked and audited. Clients and AI use the same path.
- **Data** lives in RLS-protected, tenant-scoped tables.
- **Lists** are reads outside commands, gated by `ClientsRead`.
- **The HTTP layer** is typed and documented in the OpenAPI contract. The contract and the generated TypeScript types are regenerated, and their drift tests pass.

Several users of one organization edit the same records, so updates use **optimistic concurrency**. Every write carries the `version` it was based on. A stale write is refused instead of silently overwriting a colleague's change.

Clients are **archived, never deleted**, because later invoices must keep pointing at them.

The job also removes one bit of coupling. Email normalization currently lives in `auth::signup`, and `members` imports it from there. Clients need it too, so it moves to `kernel`. `auth` keeps re-exporting it, so the API does not change.

Ground rules, as before:
- Add only what is listed.
- No Rust file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments, except generated headers.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0006_clients.sql
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/email.rs
backend/crates/auth/src/signup.rs
backend/crates/clients/Cargo.toml
backend/crates/clients/src/lib.rs
backend/crates/clients/src/model.rs
backend/crates/clients/src/validate.rs
backend/crates/clients/src/commands.rs
backend/crates/clients/src/query.rs
backend/crates/clients/tests/clients.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/clients.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/clients_http.rs
backend/crates/api/tests/contract.rs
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

R1: Email normalization moves to kernel.
- `kernel/src/email.rs` holds `normalize_email` and `MAX_EMAIL_CHARS`, with the same behaviour as today.
- `auth/src/signup.rs` removes its own copy and re-exports the kernel function as `pub use kernel::email::normalize_email;`, so `auth::signup::normalize_email` keeps working and `members` stays untouched.
- The existing tests must keep passing unchanged.

R2: Migration `0006_clients.sql`.

**Table `clients`:**

| Column | Definition |
|---|---|
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` |
| `organization_id` | `uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE` |
| `kind` | `text NOT NULL CHECK (kind IN ('company','person'))` |
| `name` | `text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200)` |
| `email` | `citext NULL` |
| `phone` | `text NULL CHECK (char_length(phone) <= 40)` |
| `vat_number` | `text NULL` |
| `coc_number` | `text NULL` |
| `street` | `text NULL CHECK (char_length(street) <= 200)` |
| `postal_code` | `text NULL CHECK (char_length(postal_code) <= 20)` |
| `city` | `text NULL CHECK (char_length(city) <= 100)` |
| `country_code` | `text NOT NULL DEFAULT 'NL' CHECK (country_code ~ '^[A-Z]{2}$')` |
| `payment_term_days` | `integer NOT NULL DEFAULT 30 CHECK (payment_term_days BETWEEN 0 AND 365)` |
| `notes` | `text NULL CHECK (char_length(notes) <= 2000)` |
| `archived_at` | `timestamptz NULL` |
| `created_at` | `timestamptz NOT NULL DEFAULT now()` |
| `updated_at` | `timestamptz NOT NULL DEFAULT now()` |
| `version` | `integer NOT NULL DEFAULT 1 CHECK (version >= 1)` |

**Indexes:**
- `(organization_id, lower(name), id)`, used for listing and keyset pagination.

**Access for `app_tenant`:**
- ENABLE and FORCE row-level security.
- One `FOR ALL` tenant policy, with `USING` and `WITH CHECK` set to the standard fail-closed expression.
- `GRANT SELECT, INSERT, UPDATE`, with no `DELETE`.

R3: Validation and normalization (`validate.rs`). These are pure functions. All field errors are collected into one `AppError::Validation`.

| Field | Normalization | Rule | Error code |
|---|---|---|---|
| `name` | trimmed | 1 to 200 characters | `invalid_length` |
| `kind` | — | `company` or `person` | `invalid_kind` |
| `email` | trimmed; an empty value becomes `None`; otherwise `normalize_email` | must normalize | `invalid_email` |
| `phone` | trimmed; an empty value becomes `None` | at most 40 characters, only digits, spaces, `+ - ( ) .` | `invalid_phone` |
| `vat_number` | uppercase; spaces, dots and hyphens removed; empty becomes `None` | must match `^[A-Z]{2}[0-9A-Z]{2,13}$`; when it starts with `NL`, it must match `^NL[0-9]{9}B[0-9]{2}$` | `invalid_vat_number` |
| `coc_number` (KvK) | spaces removed; empty becomes `None` | when `country_code` is `NL`, exactly 8 digits; for other countries 1 to 20 characters of `[0-9A-Za-z]` | `invalid_coc_number` |
| `country_code` | uppercase | `^[A-Z]{2}$` | `invalid_country` |
| `postal_code` | — | when the country is `NL`, normalized to `1234 AB` from inputs such as `1234ab` or `1234 ab`; for other countries trimmed, at most 20 characters | `invalid_postal_code` |
| `street`, `city`, `notes` | trimmed; empty becomes `None` | the length limits from R2 | `invalid_length` |
| `payment_term_days` | — | 0 to 365 | `invalid_range` |

R4: Model (`model.rs`).
- `Client` serializes as:
  `{ id, kind, name, email, phone, vat_number, coc_number, address: { street, postal_code, city, country_code }, payment_term_days, notes, archived_at, created_at, updated_at, version }`
  - Timestamps are RFC 3339 strings formatted in SQL, as in 005 and 006.
- `ClientInput` holds the editable fields with the same nesting:
  - `email`, `phone`, `vat_number`, `coc_number`, `notes` and the address parts are optional strings;
  - `kind` is a string;
  - `payment_term_days` is an optional integer that defaults to 30.
- All of these derive `ToSchema`.

R5: Commands (`commands.rs`). All are `Command`s run through `execute`.

| Command | Permission | Input | Behaviour | Output |
|---|---|---|---|---|
| `clients.create` | `ClientsWrite` | `CreateClient { input: ClientInput }` | inserts with version 1 | `Client` |
| `clients.update` | `ClientsWrite` | `UpdateClient { id, expected_version, input }` | full replace of the editable fields; `version = version + 1` and `updated_at = now()` | `Client` |
| `clients.archive` | `ClientsWrite` | `ArchiveClient { id, expected_version }` | sets `archived_at = now()`; bumps the version | `Client` |
| `clients.restore` | `ClientsWrite` | `RestoreClient { id, expected_version }` | clears `archived_at`; bumps the version | `Client` |

- **Update errors.**
  - If the id does not exist in this tenant, return `NotFound`.
  - If `expected_version` does not match the stored version, return `Conflict { code: "stale_version" }`.
  - Check the version with a single `UPDATE … WHERE id = $1 AND version = $2 RETURNING …`. When no row comes back, tell `NotFound` and `stale_version` apart with one follow-up `SELECT`.
- **Archive and restore errors.**
  - Archiving an archived client returns `Conflict { code: "already_archived" }`.
  - Restoring an active client returns `Conflict { code: "not_archived" }`.
- **Audit input.** Every command's `audit_input` records the normalized input, so the audit log shows what was actually stored.

R6: Reads (`query.rs`). These are not commands; they use `tenant_tx`.

**`get_client(db, tenant, id)`**
- Returns `Client` or `NotFound`.

**`list_clients(db, tenant, ListQuery { q, archived: bool, limit, cursor })`**
- **Archived filter.** `archived = false` returns active clients only. `archived = true` returns archived clients only.
- **Search (`q`).** A case-insensitive substring match on `name`, `email`, `vat_number`, `coc_number` and `city`.
  - `%`, `_` and `\` in `q` are escaped, so they match literally.
  - `q` is trimmed; an empty `q` means no filter.
- **Order.** `lower(name), id`.
- **Keyset pagination.**
  - `limit` is clamped to `1..=100`, default 50.
  - `cursor` is an opaque, URL-safe base64 encoding of the last row's `(lower(name), id)`.
  - The result is `{ clients, next_cursor }`, where `next_cursor` is `None` on the last page.
  - A malformed cursor returns `BadRequest { code: "invalid_cursor" }`.

R7: HTTP (`api/src/routes/clients.rs`).

| Method | Path | Gate | Body / query | Success |
|---|---|---|---|---|
| GET | `/api/v1/clients` | `ClientsRead` | query `q`, `archived`, `limit`, `cursor` | 200 `{clients, next_cursor}` |
| POST | `/api/v1/clients` | `clients.create` | `ClientInput` | 201 `Client` |
| GET | `/api/v1/clients/{id}` | `ClientsRead` | — | 200 `Client` |
| PUT | `/api/v1/clients/{id}` | `clients.update` | `{ version, client: ClientInput }` | 200 `Client` |
| POST | `/api/v1/clients/{id}/archive` | `clients.archive` | `{ version }` | 200 `Client` |
| POST | `/api/v1/clients/{id}/restore` | `clients.restore` | `{ version }` | 200 `Client` |

- **Reads** use `CurrentTenant` and check `ClientsRead` with `role_allows`. Without it they return 403 `permission_denied`.
- **Writes** go through `execute` with a `Human` actor. They are protected by CSRF and declare `session_cookie` and `csrf_header` in the contract.
- **Malformed UUIDs** in the path return 400 `invalid_id`, as in the members routes.
- **Contract.**
  - All six operations carry `#[utoipa::path]` and are registered in `openapi.rs`.
  - `contract/openapi.json` is regenerated with `server openapi`.
  - `packages/api-client/src/generated/schema.d.ts` is regenerated with `pnpm --filter @app/api-client generate`.
  - `api/tests/contract.rs`'s operation list grows from 17 to 23 entries.

R8: Crate `clients`.
- Dependencies: `kernel`, `db`, `commands`, `sqlx`, `serde`, `serde_json`, `utoipa` and `base64`, all from the workspace.
- It is a workspace member and an api dependency.
- No new external crates.

R9: Tests.
- `clients/tests/clients.rs` covers E1 to E8 against a `TestDb`.
- `api/tests/clients_http.rs` covers E9 and E10.
- `validate.rs` has unit tests for every normalization rule and error code in R3.

## Edge cases

E1: Creating a client gives version 1. The values are normalized:
- `" nl 1234.56.789.b01 "` becomes `NL123456789B01`;
- KvK `"1234 5678"` becomes `12345678`;
- postal code `1234ab` becomes `1234 AB`;
- email `" Info@Example.NL "` becomes `info@example.nl`.

The audit row holds the normalized values.

E2: A create with several bad fields returns one 422 listing every bad field:
- name empty;
- `vat_number` `NL123`;
- KvK `123` with country NL;
- `payment_term_days` 400;
- email `x`.

E3: Optimistic concurrency.
- Two updates are both based on version 1. The first succeeds and gives version 2. The second fails with `stale_version` and leaves no change.
- An update of a non-existent id returns `NotFound`, not `stale_version`.

E4: Archive and restore.
- Archiving hides the client from the default list and shows it in `archived=true`.
- Archiving again returns `already_archived`.
- Restoring brings it back.
- Restoring an active client returns `not_archived`.
- There is no DELETE: inside a `tenant_tx`, `DELETE FROM clients` fails with a permission error.

E5: Search.
- `q = "50%"` matches only a client literally named `50% korting BV`, not every client.
- `q = "_"` matches only names containing an underscore.
- Search finds clients by VAT number, KvK number and city.

E6: Pagination. With 7 clients and `limit = 3`, the pages hold 3, 3 and 1 clients. Together they contain every client exactly once, in name order (case-insensitive), and the last page has `next_cursor = null`. A garbage cursor returns `invalid_cursor`.

E7: Tenant isolation. Tenant A's list, get, update, archive and restore never see or change tenant B's clients. The id-based operations return `NotFound`.

E8: Permissions through `execute`.
- `readonly` and `bookkeeper` can list and get, but create returns `permission_denied`.
- `member` can create and update.

E9: Over HTTP, an owner creates (201), then gets, updates with the right version (200, version 2), updates with the stale version (409 `stale_version`), archives and restores. The list response's `next_cursor` round-trips through the query string.

E10: Over HTTP, a `readonly` user's `POST /api/v1/clients` returns 403 `permission_denied`, and the same user's `GET /api/v1/clients` returns 200. A write without `x-csrf-token` returns 403 `csrf_failed`. A malformed id in the path returns 400 `invalid_id`.

## Deviations
None.
