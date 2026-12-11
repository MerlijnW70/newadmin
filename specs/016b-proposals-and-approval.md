# 016b: AI Proposals with Human Approval (All-or-Nothing Apply)

## Overview
Second step of the AI layer (ARCHITECTURE §6.2, "AI-first with human control at every step"). The agent never changes data directly. It writes a **proposal**: a short summary plus an ordered list of **steps**, each a write tool from the 016a registry with its JSON input. A human then sees the proposal and decides:
- **edit** it;
- **reject** it;
- **apply** it.

Applying runs every step in **one** transaction. Either all steps succeed and the proposal becomes `applied`, or nothing is changed and the proposal becomes `failed`, recording which step failed and why.

A later step can use the result of an earlier one through a **step reference**. For example, step 1 creates a draft invoice, and step 2 adds a line to it using the new document's `id` and `version`.

**Rights.** A proposal grants no rights of its own: every step needs the permission of its tool, checked for the person who creates, edits or applies it.

**Audit.** On apply, the step commands run with `ActorKind::Ai` and the approver's user id, so the audit log shows that the AI acted, on whose approval.

**Not in this job:**
- No LLM call (016c).
- No UI.
- No i18n entries. The new codes are added to `@app/i18n` in the job that adds client-side handling, as with 014c–015b.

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
backend/migrations/0017_ai_proposals.sql
backend/crates/commands/src/lib.rs
backend/crates/commands/src/command.rs
backend/crates/commands/src/execute.rs
backend/crates/commands/src/batch.rs
backend/crates/commands/tests/batch.rs
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/src/dispatch.rs
backend/crates/tools/src/read.rs
backend/crates/tools/tests/dispatch.rs
backend/crates/proposals/Cargo.toml
backend/crates/proposals/src/lib.rs
backend/crates/proposals/src/model.rs
backend/crates/proposals/src/validate.rs
backend/crates/proposals/src/refs.rs
backend/crates/proposals/src/commands.rs
backend/crates/proposals/src/apply.rs
backend/crates/proposals/src/query.rs
backend/crates/proposals/tests/proposals.rs
backend/crates/proposals/tests/apply.rs
backend/crates/proposals/tests/refs.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/proposals.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/proposals_http.rs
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

R1: Migration `0017_ai_proposals.sql`.

**`ai_proposals`**

| Column | Definition |
|---|---|
| `id` | uuid PK, default `gen_random_uuid()` |
| `organization_id` | FK organizations |
| `created_by` | FK users |
| `summary` | text, 1..500 characters |
| `status` | text, CHECK in `pending`, `rejected`, `applied`, `failed` |
| `version` | int, default 1 |
| `failed_step` | int NULL |
| `error_code` | text NULL |
| `error_message` | text NULL |
| `decided_by` | FK users, NULL |
| `decided_at` | timestamptz NULL |
| `created_at`, `updated_at` | timestamptz, default `now()` |

**`ai_proposal_steps`**

| Column | Definition |
|---|---|
| `proposal_id` | FK, ON DELETE CASCADE |
| `organization_id` | |
| `position` | int, 0 or more |
| `tool` | text, 1..100 characters |
| `input` | jsonb |
| `output` | jsonb NULL |

The primary key is `(proposal_id, position)`.

**Row-level security**
- Both tables get ENABLE and FORCE ROW LEVEL SECURITY.
- Tenant policies for select, insert, update and delete follow the pattern of `0004_audit.sql` and the later tenant tables.
- Grants to `app_tenant`.
- An index on `(organization_id, created_at DESC, id DESC)`.

R2: Batch in `commands` (`batch.rs`).

A `Batch<'a>` runs several commands in **one** tenant transaction:

| Method | Behaviour |
|---|---|
| `Batch::begin(db, actor, tenant, role) -> AppResult<Batch>` | opens the transaction |
| `run<C: Command>(&mut self, cmd: C) -> AppResult<C::Output>` | Checks `role_allows(role, C::PERMISSION)` first, refusing with `Denied { code: PERMISSION_DENIED }`. Runs the command on the shared transaction. On success, writes its `ok` audit row **inside** the transaction, with input and output exactly as `execute` records them. |
| `conn(&mut self) -> &mut PgConnection` | for the caller's own statements in the same transaction |
| `commit(self) -> AppResult<()>` | commits |
| `fail(self, command: &str, input: &Value, error: &AppError)` | Rolls back. Then, in a separate transaction, records one audit row for the failed command: outcome `denied` for `permission_denied`, otherwise `error` with the error code. An audit-write failure is logged, not returned, as in `execute`. |

`execute` keeps its exact observable behaviour, and may be rewritten as a batch of one so the rules live in one place. `CommandCtx` gains whatever crate-private constructor or accessor the batch needs. All existing `commands` tests stay unchanged and pass.

R3: Tools inside a batch (`tools`).
- `dispatch_in(batch: &mut Batch<'_>, name: &str, input: Value) -> AppResult<Value>`, generated from the same single tool list as `registry()` and `dispatch()`.
- Write tools parse the input as in 016a (`invalid_tool_input`) and call `batch.run`.
- Read tools refuse with `BadRequest { code: "write_tool_required" }`.
- Unknown names give `unknown_tool`.

R4: Step references (`refs.rs`).

A step's input may contain, anywhere in its JSON, an object that is **exactly** `{"$step": <n>, "$pointer": "<json pointer>"}`. It means: the value at that pointer in the output of step `n`.

**Valid when**
- `n` is a non-negative integer smaller than the step's own position.
- The pointer is `""` or starts with `/`.

**At creation and edit**, an invalid reference is refused with field error `steps[<i>].input`, code `invalid_step_reference`.

**At apply**, the references in a step are resolved against the outputs of earlier steps just before the step runs. A pointer that resolves to nothing fails the apply at that step, with code `invalid_step_reference`.

**Plain values.** An object that merely contains a `$step` key alongside other keys is not a reference, and is left unchanged.

R5: Proposal commands (`commands.rs`, `validate.rs`).

Three `Command`s, each with `PERMISSION = Permission::AccountSelf`, because the real rights are the steps' (below):

| Command | Name | Input |
|---|---|---|
| `CreateProposal` | `ai.create_proposal` | `{ summary, steps: [{ tool, input }] }` |
| `UpdateProposal` | `ai.update_proposal` | `{ id, expected_version, summary, steps }` |
| `RejectProposal` | `ai.reject_proposal` | `{ id, expected_version }` |

**Validation for create and update**
- The summary is trimmed, 1..500 characters: field `summary`, code `invalid_length`.
- There are 1..50 steps: field `steps`, code `invalid_count`.
- Every tool exists: field `steps[<i>].tool`, code `unknown_tool`.
- Every tool is a write tool: field `steps[<i>].tool`, code `write_tool_required`.
- Every reference is valid (R4).
- All field errors are reported together as one `Validation` error.
- The caller's role must allow **every** step's tool permission, otherwise `Denied { code: PERMISSION_DENIED }`.

**Status rules**
- Create stores the proposal as `pending`, with version 1.
- Update is allowed from `pending` or `failed`. It replaces the summary and all steps, clears `failed_step`, `error_code`, `error_message` and every output, sets the status to `pending`, and increments the version.
- Reject is allowed from `pending` or `failed`. It sets `rejected`, `decided_by` and `decided_at`, and increments the version.

**Refusals**
- A wrong version gives `Conflict { code: "stale_version" }`.
- Any other status gives `Conflict { code: "proposal_not_open" }`.
- An unknown id, or one from another tenant, gives `NotFound`.

Each command's `audit_output` is `{ "id", "status", "version" }`.

R6: Apply (`apply.rs`).

`apply_proposal(db, user: UserId, tenant, role, id, expected_version) -> AppResult<Proposal>`

1. Open a `Batch` with actor `{ user_id: user, kind: Ai }`.
2. Load the proposal `FOR UPDATE`.
   - Not found: `NotFound`.
   - Wrong version: `stale_version`.
   - Not `pending`: `proposal_not_open`.
   - These refusals end the batch without any audit row for a step.
3. Run each step in order: resolve its references (R4), call `dispatch_in`, and keep its output.
4. **All steps succeed.**
   - In the same transaction, store every output, and set `applied`, `decided_by`, `decided_at` and version + 1.
   - Write one audit row `ai.apply_proposal`, with actor `{ user, Human }` and input `{ "id", "expected_version", "steps": <count> }`.
   - Commit.
   - Result: every step's change is visible, each with its own `ok` audit row, `actor_kind = "ai"`.
5. **Step `i` fails.**
   - `batch.fail(...)` for that step's command name, with its resolved input. A reference error uses the step's tool name with code `invalid_step_reference`.
   - Then, in a new tenant transaction, set the proposal to `failed`, with `failed_step = i`, `error_code`, `error_message` (the error's display text, cut to 500 characters) and version + 1.
   - Write an `ai.apply_proposal` audit row with outcome `error` and that code.
   - Return the updated proposal with HTTP 200: a failed apply is a recorded outcome, not a transport error.
   - **No step's change remains.**

R7: Queries (`query.rs`, `model.rs`).

**`Proposal`**

| Field | Notes |
|---|---|
| `id`, `summary`, `status`, `version` | |
| `created_by`, `created_at` | |
| `decided_by`, `decided_at` | |
| `failed_step`, `error_code`, `error_message` | |
| `steps` | `[{ position, tool, effect, input, output }]`, where `effect` comes from the registry |

**Functions**
- `get_proposal(db, tenant, id)`.
- `list_proposals(db, tenant, status: Option<String>, limit)`: newest first, limit clamped to 1..=100 with a default of 50. An unknown status gives `BadRequest { code: "invalid_status" }`.

R8: HTTP (`routes/proposals.rs`).

| Method and path | Rule | Success |
|---|---|---|
| `POST /api/v1/ai/proposals` | create | 201 |
| `GET /api/v1/ai/proposals?status=&limit=` | gated by `ClientsRead` or `DocumentsRead` | 200 `{ proposals }` |
| `GET /api/v1/ai/proposals/{id}` | same gate | 200 |
| `PUT /api/v1/ai/proposals/{id}` | update | 200 |
| `POST /api/v1/ai/proposals/{id}/apply` | `{ expected_version }` | 200 |
| `POST /api/v1/ai/proposals/{id}/reject` | `{ expected_version }` | 200 |

Errors map through the existing `ApiError`. Proposal inputs and outputs are documented as free-form objects.

**Contract**
- Regenerated: 60 operations.
- `contract.rs` is at 500 lines. Move its operation list unchanged to `tests/support/operations.rs`, included with `#[path = "support/operations.rs"] mod operations;`, and add the 6 new entries there.

R9: Tests.

**Batch (`commands/tests/batch.rs`)**
- Two commands in one batch both commit, with two `ok` rows.
- A failing second command leaves neither change, and gives exactly one `error` row (for the second command) and no `ok` rows.
- A permission refusal inside a batch gives a `denied` row and no change.
- The existing `execute` tests are untouched.

**Refs (`proposals/tests/refs.rs`)**
- Validation: forward and self references, a negative or non-integer `n`, and a pointer without `/`.
- Resolution: nested inside arrays and objects, a missing pointer, and the plain `$step`-plus-other-keys object.

**Proposals (`proposals/tests/proposals.rs`)**
- Create, get and list, with the status filter.
- Each validation code.
- A read-only role is refused for a step needing `ClientsWrite`.
- A bookkeeper can create a `documents.issue`-only proposal, but not a `clients.create` one.
- Update from `failed` returns to `pending` and clears outputs and errors.
- Reject, then update, gives `proposal_not_open`.
- `stale_version`.
- Tenant isolation.

**Apply (`proposals/tests/apply.rs`)**
- E1 to E4.

**HTTP (`api/tests/proposals_http.rs`)**
- Each route's success status.
- 401 signed out.
- 404 for another tenant.
- 409 on a stale version.
- 422 with field errors.
- The apply of E1 end to end.

**Dispatch (`tools/tests/dispatch.rs`)**
- `dispatch_in` with a read tool gives `write_tool_required`.

## Edge cases

E1: Chained draft invoice.
- **Steps:**
  - step 0 `clients.create` (a fictional client);
  - step 1 `documents.create` (an invoice whose `header.client_id` is `{"$step":0,"$pointer":"/id"}`);
  - step 2 `documents.add_line` (with `id` = `{"$step":1,"$pointer":"/id"}` and `expected_version` = `{"$step":1,"$pointer":"/version"}`).
- **Apply results in:**
  - status `applied`;
  - one client;
  - one draft with one line;
  - three `ok` step rows with `actor_kind = "ai"` and the approver's user id;
  - one `ai.apply_proposal` row with `actor_kind = "human"`.

E2: Rollback.
- **Steps:** the same, but step 2 has an invalid line (for example an empty description on a normal document).
- **Apply results in:**
  - status `failed`, `failed_step = 2`, `error_code = "validation_failed"`;
  - **no client and no document exist**;
  - exactly one `error` row for `documents.add_line`;
  - one `ai.apply_proposal` error row.

E3: Bad reference at apply. `{"$step":0,"$pointer":"/nope"}` fails at that step with `invalid_step_reference`, and leaves no change.

E4: Double apply.
- Applying an `applied` proposal gives `proposal_not_open`.
- Two concurrent applies of one `pending` proposal produce exactly one `applied` result. The other gets `proposal_not_open` or `stale_version`, never a second set of changes.

## Deviations
None.
