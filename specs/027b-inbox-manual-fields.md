# 027b: Inbox fields entered by hand (the manual path and the target for AI extraction)

## Overview
A PDF or image in the inbox (027a: `pending_extraction`) needs its fields: supplier, number, dates, amounts and lines.

This job builds the **manual path**: a person enters the fields, the same deterministic checks as for UBL run, and the document becomes `received`. The command `inbox.record_fields` is also what AI extraction (027c) will *propose*; a person then approves or edits the proposal. The roadmap rule "every AI step has a manual path" is met before any AI exists.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/migrations/0041_inbox_fields.sql
backend/crates/inbox/src/lib.rs
backend/crates/inbox/src/checks.rs
backend/crates/inbox/src/fields.rs
backend/crates/inbox/src/record.rs
backend/crates/inbox/src/store.rs
backend/crates/inbox/src/query.rs
backend/crates/inbox/src/ubl_read.rs
backend/crates/inbox/tests/checks.rs
backend/crates/inbox/tests/ubl_read.rs
backend/crates/inbox/tests/upload.rs
backend/crates/inbox/tests/record.rs
backend/crates/inbox/tests/store.rs
backend/crates/commands/src/event.rs
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/src/inbox_tools.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/tools/tests/inbox_tools.rs
backend/crates/tools/tests/mail_tools.rs
backend/crates/tools/tests/reminder_tools.rs
backend/crates/agents/tests/resolve.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/mcp/tests/call.rs
backend/crates/api/src/routes/inbox.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/inbox_fields_http.rs
backend/crates/api/tests/agents_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/api/tests/reminders_http.rs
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

R1: Migration `0041_inbox_fields.sql`.
- Add `fields_source` text NULL with CHECK `IN ('ubl', 'manual', 'ai')`. Existing `received` and `invalid` rows are backfilled to `ubl`; `pending_extraction` rows stay NULL.
- Add `fields_by` (user id NULL) and `fields_at` (timestamptz NULL).
- Add a CHECK: `status = 'received'` requires `fields_source` to be set.

R2: Shared fields (`fields.rs`, `checks.rs`).
- Add a struct `DocumentFields` with: `kind`, `number`, `issue_date`, `due_date?`, `currency`, `supplier_name`, `supplier_vat?`, `supplier_coc?`, `payee_iban?`, `lines` (`ReadLine`), `line_extension_cents`, `tax_exclusive_cents`, `tax_cents`, `tax_inclusive_cents` and `payable_cents`.
- `checks::check` runs on `DocumentFields`, with the same rules and codes as today (line sum, tax sum, payable, IBAN, currency).
- The UBL path converts its `ReadDocument` to `DocumentFields` and must produce exactly the same check failures as before. The existing UBL and check tests stay green; they are updated only where the input type changed.

R3: The command `inbox.record_fields { inbox_id, fields }` (`record.rs`), with `DocumentsWrite`.

Hard validation (422 `validation_failed`, with one field error per field, as `AppError::Validation` does everywhere else):

| Field | Rule |
|---|---|
| `kind` | `invoice` or `credit_note` |
| `number` | 1..=100 characters |
| dates | valid ISO dates |
| `currency` | 3 upper-case letters |
| amounts | totals are integers ≥ 0; line amounts may be negative (discount lines) |
| `lines` | 1..=500 lines; each description 1..=500 characters; each quantity a decimal |
| `supplier_name` | 1..=200 characters |

Further rules:
- Only `pending_extraction` rows can be filled. Any other status gives 409 `inbox_fields_not_pending`.
- Soft checks (R2) are stored as `check_failures`, as in UBL. They do not block.
- The row becomes `received`, with `fields_source = 'manual'`, `fields_by` set to the actor's user, and `fields_at = now()`.
- Emit `inbox.fields_recorded`, and audit it with the subject `inbox_document` if that subject exists, otherwise with no subject. Never put the file in the audit.

R4: API, tool and i18n.

**API:** `PUT /api/v1/inbox/{id}/fields`, with CSRF and `Idempotency-Key`. It answers with the inbox view. It is in the contract, and the api-client is regenerated.

**Views:** list and detail gain `fields_source`.

**Tool:** `inbox.record_fields` (Write, `DocumentsWrite`, `auto_allowed: false`). Existing tests that count or list tools only get their expected values updated: 37 tools, 12 read, 11 read-only, 25 write.

**i18n:** NL and EN for `error.inbox_fields_not_pending`, `inbox.fields_source.ubl`, `inbox.fields_source.manual` and `inbox.fields_source.ai`.

R5: Tests.

| File | Covers |
|---|---|
| `inbox/tests/record.rs` (command level) plus a `#[cfg(test)]` module in `src/record.rs` (the per-field limits) | a happy path to `received` with no failures; soft failures stored (wrong line sum, bad IBAN); a hard 422 per field; 409 when not pending; tenant isolation; the audit holds no file bytes |
| `inbox/tests/checks.rs` | UBL and manual give identical failures for the same values |
| `inbox/tests/store.rs` | the new CHECK constraints; the 027a upload-check test moves unchanged to `inbox/tests/upload.rs` to keep both files under 500 lines |
| `api/tests/inbox_fields_http.rs` | upload a PDF, PUT the fields, and the detail shows `received` and `manual`; read-only gets 403; an idempotent replay |
| `tools/tests/inbox_tools.rs` | the tool works and is never autonomous |

## Edge cases

E1: A credit note entered by hand keeps positive amounts, as in UBL; the kind carries the sign.

E2: Entering fields for the same document twice gives 409 the second time. Corrections after `received` are out of scope.

## Deviations
None.
