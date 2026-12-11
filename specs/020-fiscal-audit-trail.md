# 020: Fiscal Audit Trail and Database-Enforced Immutability

## Overview
Third Phase 2 job (ROADMAP 020). Dutch fiscal record-keeping requires 7 years of records in original form, with a **control trail** (*controlespoor*) that traces derived data back to its source. From 2030/31, invoices are also reported at issue. Two things follow:

1. **Every change is traceable per subject.** Every domain command records:
   - **what** it changed: a subject type and id, plus the state after the change;
   - **on whose behalf:** the actor, human or AI;
   - **through which AI proposal**, with which model and which rationale.

   Before-values follow from the previous entry for the same subject, so the chain of after-states is the trail.
2. **Finalized records can never be overwritten.** Today only the application code guards this. This job adds **database triggers** that refuse any change to finalized documents, their lines, and payments, except the explicitly allowed transitions. Corrections go only through credit notes and voids.

The trail is exportable in pages, and readable per subject.

**Privacy.** No prompt text is stored anywhere. Only the decision, the rationale the model gave and the model name are kept, in line with GDPR minimization.

**Not in this job:**
- No retention deletion. Records are kept, and nothing deletes them.
- No UI.
- No i18n for error codes.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.
- Fictional test data only.

```lightjob-scope
backend/Cargo.lock
backend/migrations/0021_audit_trail.sql
backend/crates/db/src/lib.rs
backend/crates/commands/src/lib.rs
backend/crates/commands/src/audit.rs
backend/crates/commands/src/command.rs
backend/crates/commands/src/batch.rs
backend/crates/commands/src/execute.rs
backend/crates/commands/src/trail.rs
backend/crates/commands/tests/trail.rs
backend/crates/clients/src/commands.rs
backend/crates/documents/src/header.rs
backend/crates/documents/src/lines.rs
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/src/credit.rs
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/src/quote.rs
backend/crates/payments/src/commands.rs
backend/crates/proposals/src/model.rs
backend/crates/proposals/src/commands.rs
backend/crates/proposals/src/apply.rs
backend/crates/proposals/src/query.rs
backend/crates/proposals/tests/trail.rs
backend/crates/ai/src/agent.rs
backend/crates/ai/tests/agent_trail.rs
backend/crates/documents/tests/immutability.rs
backend/crates/clients/tests/clients.rs
backend/crates/documents/tests/documents.rs
backend/crates/documents/tests/lines.rs
backend/crates/invoicing/tests/issue.rs
backend/crates/invoicing/tests/quote.rs
backend/crates/invoicing/tests/credit.rs
backend/crates/invoicing/tests/convert.rs
backend/crates/proposals/tests/apply.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/proposals/tests/proposals.rs
backend/crates/ai/src/usage.rs
backend/crates/importer/tests/import_xlsx.rs
backend/crates/documents/tests/due.rs
backend/crates/payments/tests/payments.rs
backend/crates/payments/tests/receivables.rs
backend/crates/api/tests/payments_http.rs
backend/crates/tools/tests/dispatch.rs
backend/crates/api/src/routes/audit.rs
backend/crates/api/src/routes/proposals.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/audit_trail_http.rs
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

R1: Migration `0021_audit_trail.sql`, columns.

**`audit_log` gains** (all NULL):

| Column | Definition |
|---|---|
| `subject_type` | text, CHECK in `client`, `document`, `payment`, `proposal` |
| `subject_id` | uuid |
| `proposal_id` | uuid |
| `ai_model` | text, 1..100 characters |

A CHECK keeps `subject_type` and `subject_id` both null or both set. An index on `(organization_id, subject_type, subject_id, id)`. The grants stay SELECT and INSERT only.

**`ai_proposals` gains**

| Column | Definition |
|---|---|
| `origin` | text NOT NULL, default `api`, CHECK in `chat`, `api`, `mcp` |
| `model` | text NULL, 1..100 characters |
| `rationale` | text NULL, 1..4000 characters |
| `usage_id` | uuid NULL, FK `ai_usage` |

R2: Migration `0021_audit_trail.sql`, immutability triggers.

Each trigger raises with SQLSTATE `P0001` and a message starting with `immutable:`.

**`documents_finalized_guard`** (BEFORE UPDATE OR DELETE on `documents`), when `OLD.status <> 'draft'`:
- **DELETE:** refused.
- **UPDATE:** refused when anything other than `status`, `version` and `updated_at` differs. Compare `to_jsonb(OLD)` and `to_jsonb(NEW)` minus those keys.
- **Status changes:** allowed only for `sent → accepted` and `sent → declined`. Any other status change of a non-draft document is refused.

**`document_lines_finalized_guard`** (BEFORE INSERT OR UPDATE OR DELETE on `document_lines`) refuses when the parent document is not `draft`. The same guard applies to `document_line_tiers`, through the tier's line.

**Exception: an import creating its own document.** An INSERT is allowed when the parent document has `status = 'imported'`, `version = 1`, and `xmin = pg_current_xact_id()::xid`, which means it was created in the current transaction and has not been updated since. This lets the importer insert an imported document together with its lines and tiers in one transaction. Rows that are already committed stay immutable. There is no other exception, and the documents guard has none.

**`payments_guard`** (BEFORE UPDATE OR DELETE on `payments`) refuses:
- any DELETE;
- an UPDATE that changes anything other than setting `voided_at`, `voided_by` and `void_reason` from NULL.

**Error mapping (`db/src/lib.rs`).** Map `P0001` with the `immutable:` prefix to a new `DbError::Immutable`, which becomes `AppError::Conflict { code: "finalized_immutable" }`. Existing mappings stay unchanged.

R3: Command subject and after-state (`commands`).

The `Command` trait gains:

```
fn audit_subject(output: &Self::Output) -> Option<(SubjectType, Uuid)>
```

with default `None`, and `SubjectType` = `Client`, `Document`, `Payment` or `Proposal`. When it is `Some`:
- `execute` and `Batch` store `subject_type` and `subject_id` on the `ok` row.
- `audit_output` must return the **full** serialized output, as the after-state.

Implement both methods for:

| Commands | Subject |
|---|---|
| the 4 client commands | `Client` |
| `CreateDocument`, `UpdateHeader` and the 4 line commands | `Document` |
| `IssueInvoice`, `SendQuote`, `AcceptQuote`, `DeclineQuote` | `Document` |
| `CreditInvoice` | `Document`, the credit note |
| `ConvertQuote` | `Document`, the new invoice |
| `RecordPayment`, `VoidPayment` | `Payment` |
| `CreateProposal`, `UpdateProposal`, `RejectProposal`, `AcknowledgeProposal` | `Proposal` |

Existing `audit_output` values that recorded less become the full output. Tests that assert the old audit shape may be updated only where they are in scope; any other breaking test is raised as a question first.

R4: AI context on audit rows.
- `Batch` gains `with_trail(proposal_id, ai_model: Option<String>)`. Every `ok` and failure row written through that batch then carries `proposal_id` and `ai_model`.
- `apply_proposal` (human or auto) and `settle` use it, with the proposal's `model`.
- The `ai.apply_proposal` row carries `proposal_id` too.

R5: Proposal provenance.
- `CreateProposal` gains the optional fields `rationale` (trimmed, 1..4000 characters, or empty for none; field error `rationale` / `invalid_length`) and `origin`, `model` and `usage_id`.
  - `origin`, `model` and `usage_id` are **not** taken from HTTP input: they are set by the caller.
  - `POST /api/v1/ai/proposals` sets `origin = api`, and never takes these fields from the body.
  - `run_turn` sets `origin = chat`, `model` to the provider's model, and `usage_id` to the turn's usage row. Write the usage row before creating the proposal, so the id exists.
  - `rationale` is the reply text.
- `Proposal` exposes `origin`, `model`, `rationale` and `usage_id`.

R6: Trail reading (`trail.rs`).

**`subject_trail(db, tenant, SubjectType, id) -> Vec<TrailEntry>`** returns every audit row for that subject, oldest first. A `TrailEntry` is the `AuditEntry` plus `subject_type`, `subject_id`, `proposal_id` and `ai_model`.

**`export_trail(db, tenant, after_id: Option<i64>, limit) -> TrailPage { entries, next_after_id }`**
- Every audit row of the tenant, by ascending id, with `limit` clamped to 1..=5000 (default 1000).
- `next_after_id` is the last id when the page is full, otherwise null.

R7: HTTP (`routes/audit.rs`).

Both routes are gated by `AuditRead`.

| Method and path | Success |
|---|---|
| `GET /api/v1/audit/subjects/{subject_type}/{id}` | 200 `{ entries }`. An unknown `subject_type` gives 400 `invalid_subject_type`. |
| `GET /api/v1/audit/export?after_id=&limit=` | 200 `TrailPage` |

Contract regenerated with 2 more operations, and the operation list extended.

R8: Tests.

**`documents/tests/immutability.rs`**, using direct SQL as the tenant role:
- E1 to E3.
- E4 runs through the commands.

**`commands/tests/trail.rs`**
- Subject columns are written by `execute` and by `Batch`.
- `with_trail` stamps `ok` and failure rows.
- `export_trail` paging.
- `subject_trail` order.
- The `finalized_immutable` mapping.

**`proposals/tests/trail.rs`**
- E5 for a human apply and for an auto apply (019).
- `origin`, `rationale`, and the HTTP refusal to take `origin`/`model` from the body.

**`ai/tests/agent_trail.rs`**
- E6.
- This is a new file, because `agent.rs` is at 500 lines.

**HTTP**
- Both routes: 200, 401, 403 for `member` (no `AuditRead`), and 400.
- Every new field, as a contract check.

## Edge cases

E1: Issued invoice.
- A direct `UPDATE documents SET notes = 'x'` on an issued invoice fails with `immutable:`. So does `DELETE`.
- Inserting, updating or deleting a line of it fails.
- Through the API, the same attempts are refused before reaching SQL, as today.

E2: Quote transitions.
- On a sent quote, `status → accepted` succeeds.
- On an accepted quote, `status → declined` fails.
- On a sent quote, changing `notes` fails.

E3: Payments.
- Updating `amount` on a payment fails, and `DELETE` fails.
- Voiding (setting the three void columns from NULL) succeeds.
- Voiding again at the SQL level, changing `void_reason`, fails.

E4b: Test fixtures. Fixtures that built finalized documents with separate direct-SQL statements are changed:
- an issued fixture is inserted as `draft`, gets its lines and tiers, then is finalized with one UPDATE from draft;
- an imported fixture inserts the document, its source totals and its lines in one transaction.

Their assertions do not change. This applies to `documents/tests/due.rs`, `payments/tests/payments.rs`, `payments/tests/receivables.rs`, `api/tests/payments_http.rs` and `tools/tests/dispatch.rs`.

E4c: Allowed test updates (q2). Each of these files may change only as listed:
- The 7 client, document and invoicing test files listed in the scope may change **only** their audit-shape assertions, to the full output (R3).
- `proposals/tests/{apply,autonomy,proposals}.rs` may set the new `CreateProposal` fields to None/`Api`. They may also update their audit-shape assertions to R3: the proposal command outputs become the full proposal, and the step input moves under `input`.
- `ai/src/usage.rs` `record_usage` returns the inserted id (R5).
- `importer/tests/import_xlsx.rs` lines 253–260 now expect `P0001` for writes to a committed imported document. They re-check the description and source-total guards inside one transaction that inserts a fresh imported document.

E4: Draft freedom. A draft document can be updated and deleted, and its lines changed, exactly as before. The whole existing test suite passes unchanged except where R3 allows it.

E5: Proposal trail.
- **Steps:** a fictional `clients.create` and `documents.create`.
- **Result after applying:**
  - `subject_trail(Client, id)` holds one `clients.create` row with `actor_kind = "ai"`, the `proposal_id` and the full client as output;
  - `subject_trail(Document, id)` holds `documents.create` with the same `proposal_id`;
  - `subject_trail(Proposal, pid)` holds `ai.create_proposal`.

E6: Chat provenance. A scripted chat turn that proposes a client stores `origin = chat`, the scripted model name, a `usage_id` that resolves to the turn's `ai_usage` row, and the reply as `rationale`. No table contains the user's message text.

## Deviations
None.
