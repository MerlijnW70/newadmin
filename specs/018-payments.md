# 018: Payments, Payment Status and Receivables

## Overview
First Phase 2 job (ROADMAP 018). Issued and imported **invoices** can have **payments** recorded against them. A payment is never edited; a wrong one is **voided** with a reason. Each invoice gets a derived **payment summary** with these fields:
- **amount due:** the source payable for imported documents with source totals, otherwise the payable plus credited, as today's `open_amount`;
- **paid:** the sum of non-voided payments;
- **outstanding;**
- a **status:** `open`, `partial`, `settled` or `overpaid`;
- **overdue** and **days overdue**.

A **receivables** overview lists invoices with their summaries, with totals.

Payments and receivables become AI tools. Recording and voiding are write tools, so with 016b/016c they go through a proposal and a human approval.

**Computation.** Amounts due are computed in **batch**: one query for the rows, one for all their lines, and one for all their credit notes. A stored payable on issued documents is a later roadmap item.

**Not in this job:**
- No bank import (019).
- No UI.
- No i18n for error codes. They are added with client-side handling, as before.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.
- Fictional test data only.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0019_payments.sql
backend/crates/documents/src/lib.rs
backend/crates/documents/src/due.rs
backend/crates/documents/tests/due.rs
backend/crates/payments/Cargo.toml
backend/crates/payments/src/lib.rs
backend/crates/payments/src/model.rs
backend/crates/payments/src/validate.rs
backend/crates/payments/src/commands.rs
backend/crates/payments/src/status.rs
backend/crates/payments/src/query.rs
backend/crates/payments/tests/payments.rs
backend/crates/payments/tests/receivables.rs
backend/crates/tools/Cargo.toml
backend/crates/tools/src/registry.rs
backend/crates/tools/src/read.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/dispatch.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/payments.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/payments_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/ai/tests/agent.rs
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

R1: Migration `0019_payments.sql`, table `payments`.

| Column | Definition |
|---|---|
| `id` | uuid PK, default `gen_random_uuid()` |
| `organization_id` | |
| `document_id` | FK documents |
| `amount` | numeric(14,2), CHECK `<> 0` |
| `paid_on` | date |
| `method` | text, CHECK in `bank_transfer`, `cash`, `card`, `direct_debit`, `payment_provider`, `other` |
| `reference` | text NULL, 1..140 characters |
| `note` | text NULL, 1..500 characters |
| `created_by` | FK users |
| `created_at` | timestamptz, default `now()` |
| `voided_at` | timestamptz NULL |
| `voided_by` | FK users, NULL |
| `void_reason` | text NULL, 1..200 characters |

**Void consistency.** A CHECK keeps the void fields all null or all set.

**Row-level security**
- ENABLE and FORCE, with tenant policies for select, insert and update.
- No delete policy: payments are never deleted.
- Grants to `app_tenant`.
- An index on `(organization_id, document_id)`.

R2: Amounts due (`documents/src/due.rs`).

`amounts_due(conn, ids: &[Uuid]) -> AppResult<HashMap<Uuid, Money>>`, exported from `documents`, runs a fixed number of queries whatever the number of ids: the document rows, the credit notes, and one `load_lines` call (which itself runs its own fixed statements):
- the document rows;
- all their lines, through the existing `load_lines(&ids)`;
- all issued credit notes that `credits` them, with those credit notes' lines.

**Per invoice**
- When `source_payable` is present, that is the amount due.
- Otherwise it is the payable plus the credited total, exactly as `open_amount` computes it.

Ids that are not invoices are absent from the map. A test checks that, for documents without source totals, `amounts_due` equals `open_amount` for every invoice.

R3: Commands (`commands.rs`, `validate.rs`).

**`RecordPayment`**: `payments.record`, permission `InvoicesIssue`.
- **Input:** `{ document_id, amount, paid_on, method, reference?, note? }`.
- **Rules:**
  - `amount` is a decimal string with at most 2 decimals, non-zero, with an absolute value of at most `999999999.99`: field `amount`, code `invalid_amount`. A negative amount is a refund to the client.
  - `paid_on` is `YYYY-MM-DD`, between `2000-01-01` and today in Europe/Amsterdam: field `paid_on`, code `invalid_date`.
  - `method` is from the list: field `method`, code `invalid_method`.
  - `reference` is trimmed, 1..140 characters or empty, which means none: field `reference`, code `invalid_length`. `note` follows the same rule with 1..500 characters.
- **Target document:**
  - It must be an invoice with status `issued` or `imported`, otherwise `Conflict { code: "not_payable_document" }`.
  - An unknown id, or one from another tenant, gives `NotFound`.
- **Output:** the `Payment`.

**`VoidPayment`**: `payments.void`, permission `InvoicesIssue`.
- **Input:** `{ id, reason }`, where the reason is trimmed, 1..200 characters.
- **Effect:** sets `voided_at`, `voided_by` and `void_reason`.
- **Refusals:**
  - Already voided: `Conflict { code: "payment_voided" }`.
  - Unknown id: `NotFound`.

Both derive `Serialize`, `Deserialize` and `ToSchema`, as the 016a commands do.

R4: Status (`status.rs`), pure.

`summarize(due: Money, paid: Money, due_date: Option<Date>, today: Date) -> PaymentSummary`

**Fields**
- `due`, `paid`, `outstanding = due - paid`, all as plain strings.
- `status`, chosen in this order:
  - `outstanding == 0`: `settled`;
  - `outstanding < 0`: `overpaid`;
  - `paid == 0`: `open`;
  - otherwise: `partial`.
- `overdue`: true when `outstanding > 0` and `due_date < today`.
- `days_overdue`: today minus `due_date` in days when overdue, otherwise 0.

A fully credited, unpaid invoice is therefore `settled`. An invoice paid and then fully credited is `overpaid`.

R5: Queries (`query.rs`).

**`document_payments(db, tenant, document_id) -> DocumentPayments { payments, summary }`**
- Payments are listed oldest first, voided ones included and marked.
- The summary counts only non-voided payments.
- The same document rule as R3 applies, but as `NotFound` for non-invoices, so that reads never conflict.

**`receivables(db, tenant, ReceivablesQuery { status?, client_id?, limit?, offset? }) -> ReceivablesPage`**

| Field | Values |
|---|---|
| `status` | `unsettled` (the default: open and partial), `open`, `partial`, `overdue` (unsettled and overdue), `overpaid`, `settled`, `all`; anything else gives `BadRequest { code: "invalid_status" }` |
| `limit` | 1..=200, default 50 |
| `offset` | 0 or more |

**Behaviour**
- It loads every issued or imported invoice of the tenant, optionally for one client, and their non-voided payment sums in one grouped query. It computes `amounts_due` in batch and summarizes with R4.
- It filters, then sorts by `due_date` ascending (nulls last), then `number`.
- It pages with `offset` and `limit`.

**`ReceivablesPage`**
- `items`, each with: `document_id`, `number`, `client_id`, `client_name`, `issue_date`, `due_date`, plus the summary fields.
- `count`: matches before paging.
- `total_outstanding`: the sum over all matches.
- `total_overdue`: the sum of the overdue items' outstanding amounts, over all matches.

R6: AI tools (`tools`).

Add these to the single tool list, in this order after the invoicing tools:

| Tool | Kind | Input | Permission |
|---|---|---|---|
| `payments.record` | write | `RecordPayment` | |
| `payments.void` | write | `VoidPayment` | |
| `payments.list` | read | `IdInput`, the document id | `DocumentsRead` |
| `receivables.list` | read | `ReceivablesQuery` | `DocumentsRead` |

The registry now has 24 tools. Update the exact-name and count tests in `tools/tests/registry.rs` and `api/tests/ai_tools_http.rs` accordingly. `ai/tests/agent.rs` test e6 lists the read-only tool names literally. Replace that literal with a list derived from `tools_for(ReadOnly)` mapped through `to_api`. Also assert that every tool in it has `Effect::Read` and that it contains no write tool, so new read tools no longer break it. Nothing else in that file changes.

R7: HTTP (`routes/payments.rs`).

| Method and path | Rule | Success |
|---|---|---|
| `POST /api/v1/documents/{id}/payments` | | 201 `Payment` |
| `GET /api/v1/documents/{id}/payments` | `DocumentsRead` | 200 `DocumentPayments` |
| `POST /api/v1/payments/{id}/void` | | 200 `Payment` |
| `GET /api/v1/receivables?status=&client_id=&limit=&offset=` | `DocumentsRead` | 200 `ReceivablesPage` |

Contract regenerated with 4 more operations, and the list in `tests/support/operations.rs` extended.

R8: Tests.

**`documents/tests/due.rs`**
- The R2 equivalence with `open_amount`.
- Source-payable precedence for an imported invoice.
- A credited invoice.
- A batch of 30 invoices matches the per-invoice results.

**`payments/tests/payments.rs`**
- Every R3 rule and code.
- Void and double void.
- A role without `InvoicesIssue` (`member`) is refused, with a `denied` audit row.
- Tenant isolation.
- Pure R4 table tests for every status, overdue and `days_overdue`.

**`payments/tests/receivables.rs`**
- E1 to E4.

**HTTP**
- Each route's success status.
- 401.
- 404 for another tenant.
- 409 `not_payable_document` on a quote and on a draft invoice.
- 422 field errors.

**Tools**
- The registry name list and count.
- `payments.record` through `dispatch` with `ActorKind::Ai`, with an audit row.
- `receivables.list` through `dispatch`.

## Edge cases

E1: Partial, then settled. An issued invoice of `121.00`:
- after a payment of `50.00`, it is `partial`, with outstanding `71.00`;
- after a second payment of `71.00`, it is `settled`;
- after voiding the second payment, it is `partial` again.

E2: Overdue. An issued invoice with `due_date` 10 days before today and no payment is `open`, `overdue` and `days_overdue = 10`. It appears under `status=overdue`, and its outstanding amount counts in `total_overdue`.

E3: Credits and refunds.
- An invoice of `121.00` paid in full, then fully credited, is `overpaid` with outstanding `-121.00`.
- A refund payment of `-121.00` makes it `settled`.

E4: Imported invoice. An imported invoice whose `source_payable` (`100.01`) differs from its computed payable (`100.00`) uses `100.01` as the amount due. A payment of `100.01` settles it.

E5: Ordering and totals. Across 5 fictional invoices, with mixed due dates and one null, receivables are sorted by due date with the null last. `count`, `total_outstanding` and `total_overdue` cover all matches, not just the page (`limit=2`).

## Deviations
None.
