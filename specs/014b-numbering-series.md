# 014b: Numbering Series: Templates, Reset Periods, Gapless Counters, Adjustable Next Number

## Overview
Invoices and quotes get a number when they are **issued or sent** (014c), never as drafts. A discarded draft therefore never leaves a gap.

This job builds the numbering engine that 014c will call. Each organization has one **series** per document kind.

**Template**
A series has a template made of literal text and tokens. The owner wants these schemes to be possible:

| Template | Example |
|---|---|
| `F-{YYYY}-{SEQ:4}` | `F-2026-0001` (invoice default) |
| `O-{YYYY}-{SEQ:4}` | `O-2026-0001` (quote default) |
| `INV-{YYYY}{MM}-{SEQ:4}` | `INV-202612-0042` |
| `NL-Q-{YYYY}-{SEQ:5}` | `NL-Q-2026-00001` |

**Reset period**
A series has a reset period: `yearly`, `monthly` or `never`. A new period starts its counter again at 1.

**Gapless counter**
There is one counter per series and period. Allocation is a single atomic `INSERT … ON CONFLICT DO UPDATE … RETURNING` inside the caller's transaction:
- Concurrent allocations get distinct, consecutive numbers.
- A rolled-back transaction gives its number back.

Dutch law requires exactly this: a unique, consecutive number per series.

**Adjustable next number**
An organization moving from another package can continue its existing numbering by setting the next number. Lowering it, so that an already-used number would be issued again, is refused.

Dates are calendar dates in `Europe/Amsterdam` and are handled as ISO `YYYY-MM-DD` strings. This job adds no date crate. "Today" comes from Postgres: `(now() AT TIME ZONE 'Europe/Amsterdam')::date`.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0011_numbering.sql
backend/crates/numbering/Cargo.toml
backend/crates/numbering/src/lib.rs
backend/crates/numbering/src/template.rs
backend/crates/numbering/src/date.rs
backend/crates/numbering/src/series.rs
backend/crates/numbering/src/allocate.rs
backend/crates/numbering/tests/numbering.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/numbering.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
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

R1: Migration `0011_numbering.sql`.

**Table `number_series`**

| Column | Definition |
|---|---|
| `organization_id` | `uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE` |
| `kind` | `text NOT NULL CHECK (kind IN ('invoice','quote'))` |
| `template` | `text NOT NULL CHECK (char_length(template) BETWEEN 1 AND 60)` |
| `reset` | `text NOT NULL CHECK (reset IN ('yearly','monthly','never'))` |
| `version` | `integer NOT NULL DEFAULT 1` |

- The primary key is `(organization_id, kind)`.

**Table `number_counters`**

| Column | Definition |
|---|---|
| `organization_id` | `uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE` |
| `kind` | `text NOT NULL` |
| `period` | `text NOT NULL` (`'2026'`, `'2026-12'` or `'all'`) |
| `last_value` | `integer NOT NULL CHECK (last_value >= 0)` |

- The primary key is `(organization_id, kind, period)`.

**Access for both tables**
- RLS enabled and forced, with the standard fail-closed `FOR ALL` tenant policy.
- Grants to `app_tenant`: SELECT, INSERT, UPDATE. No DELETE.

**Missing series rows**
- Series rows are not seeded. A missing row means the default for its kind:
  - `invoice`: `F-{YYYY}-{SEQ:4}`, `yearly`;
  - `quote`: `O-{YYYY}-{SEQ:4}`, `yearly`.
- The read returns the default at version 0.
- The first update inserts the row at version 1, and only if the client sent `expected_version` 0.

R2: Template (`template.rs`). This is a pure parser and renderer.

**Tokens**

| Token | Renders as |
|---|---|
| `{YYYY}` | four-digit year |
| `{YY}` | two-digit year |
| `{MM}` | two-digit month |
| `{SEQ:n}` | the counter, zero-padded to `n` digits; `n` is 1 to 8 |

**Literal characters**
- `A–Z`, `a–z`, `0–9`, `-`, `_`, `/` and `.`.

**Validation**
- `{SEQ:n}` must appear exactly once.
- The rendered number may be at most 40 characters at the maximum counter, so `n` is fully filled.
- Any other brace or character gives the field error `template` / `invalid_template`.
- The template must contain the tokens its reset period needs, otherwise numbers would repeat. A missing token gives `reset` / `reset_needs_period_token`:
  - `yearly` needs `{YYYY}` or `{YY}`;
  - `monthly` needs a year token and `{MM}`;
  - `never` needs nothing.

**Functions**
- `render(template, date, seq) -> String`.
  - A counter wider than `n` is rendered in full, never truncated. The number stays unique, merely longer.
- `period_key(reset, date)` returns:
  - `"YYYY"` for yearly;
  - `"YYYY-MM"` for monthly;
  - `"all"` for never.

R3: Date (`date.rs`). A pure, strict ISO date parser: `parse_date("YYYY-MM-DD") -> Option<(i32, u32, u32)>`.
- It validates leap years and month lengths.
- Years 2000 to 2999 only.
- Anything else, such as `"2026-02-29"` or `"2026-13-01"`, gives `invalid_date`.

R4: Series (`series.rs`). All commands run through `execute`.

| Command | Permission | Input | Effect |
|---|---|---|---|
| `numbering.update_series` | `OrgManage` | `UpdateSeries { kind, expected_version, template, reset }` | upsert, with optimistic concurrency (`stale_version`) |
| `numbering.set_next` | `OrgManage` | `SetNext { kind, period_date: Option<String>, next: u32 }` | sets the counter of the period that contains `period_date` (today if omitted), so the next allocation yields `next` |

`numbering.set_next` details:
- `next` must be at least 1, and `next - 1` must be at least the stored `last_value`. A lower value gives `Conflict { code: "would_reuse_number" }`.
- It stores `last_value = next - 1`.

Read: `get_numbering(db, tenant)` returns, per kind:
- `{ kind, template, reset, version }`;
- `next_number`: the number the next allocation **today** would produce, computed without allocating;
- `period`: today's period key.

R5: Allocation (`allocate.rs`).
- Signature: `pub async fn allocate(conn: &mut PgConnection, tenant: TenantId, kind: &str, date: &str) -> AppResult<String>`.
- It runs inside the caller's transaction, which 014c provides.
- Steps:
  1. Read the series, or the default.
  2. Compute the period key from `date`.
  3. Run `INSERT INTO number_counters … VALUES (…, 1) ON CONFLICT (organization_id, kind, period) DO UPDATE SET last_value = number_counters.last_value + 1 RETURNING last_value`.
  4. Render the number.
- A rollback of the caller's transaction undoes the increment, so no gap is left.

R6: Crate `numbering`.
- Dependencies, all from the workspace: `kernel`, `db`, `commands`, `sqlx`, `serde`, `serde_json`, `utoipa`.
- Add it as a workspace member and an `api` dependency.
- No new external crates.

R7: HTTP (`routes/numbering.rs`).

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| GET | `/api/v1/numbering` | `DocumentsRead` | none | 200 `{ series: [...] }` |
| PUT | `/api/v1/numbering/{kind}` | `numbering.update_series` | `{ version, template, reset }` | 200 the series view |
| PUT | `/api/v1/numbering/{kind}/next` | `numbering.set_next` | `{ period_date?, next }` | 200 the series view |

- An unknown `{kind}` gives 400 `invalid_kind`.
- Writes are protected by CSRF and declare `session_cookie` and `csrf_header`.
- The contract is regenerated, and `contract.rs` lists 38 operations.

## Edge cases

E1: Defaults. A new organization's GET shows:
- invoice `F-{YYYY}-{SEQ:4}`, yearly, version 0, next `F-<this year>-0001`;
- quote `O-<this year>-0001`.

E2: Rendering, for the date 2026-12-10 and counter 42:

| Template | Result |
|---|---|
| `INV-{YYYY}{MM}-{SEQ:4}` | `INV-202612-0042` |
| `NL-Q-{YY}-{SEQ:5}` | `NL-Q-26-00042` |
| `{SEQ:2}`, counter 123, reset never | `123` |

E3: Template validation. Each of these is rejected with the error shown:

| Template | Reset | Error |
|---|---|---|
| `F-{SEQ:4}` | yearly | `reset_needs_period_token` |
| `F-{YYYY}-{SEQ:4}` | monthly | `reset_needs_period_token` |
| `F-{YYYY}` | yearly | `invalid_template` (no SEQ) |
| `F-{SEQ:4}-{SEQ:4}` | never | `invalid_template` |
| `F {YYYY}-{SEQ:4}` | yearly | `invalid_template` (space) |
| `{SEQ:9}` | never | `invalid_template` |

E4: Allocation.
- Three allocations on 2026-12-31 give `0001`, `0002` and `0003`.
- An allocation on 2027-01-01 gives `F-2027-0001`.
- An allocation in a transaction that rolls back is reused by the next allocation, so there is no gap.

E5: Concurrency. Twenty concurrent transactions each allocate an invoice number and commit. The result is exactly `F-2026-0001` through `F-2026-0020`, each once.

E6: `set_next`.
- After two allocations in 2026, setting next = 2 gives `would_reuse_number`.
- Setting next = 845 makes the next allocation `F-2026-0845`.
- Setting next = 10 for a future period (`period_date` `"2027-03-01"`) with reset yearly affects only 2027.

E7: Concurrency, isolation and permissions.
- `update_series` with a stale version gives `stale_version`.
- A `member` gets `permission_denied` on both commands, and a `bookkeeper` can GET.
- Tenant B's counters never influence tenant A's numbers.

E8: Over HTTP:
- GET returns 200.
- PUT with a bad template returns 422.
- PUT `/numbering/foo` returns 400 `invalid_kind`.
- A write without `x-csrf-token` returns 403 `csrf_failed`.

## Deviations
None.
