# 019: Autonomy Policy: Trust Levels, Auto-Approval Rules and Proposal Deadlines

## Overview
Second Phase 2 job (ROADMAP 019). It follows the market and regulation study of 2026-12-11: without a policy, every AI proposal waits for a human, and the review queue becomes a box-ticking exercise.

The organization sets a **trust level per tool**:

| Level | Behaviour |
|---|---|
| `propose` | the default; a human approves |
| `notify` | applied automatically; it stays visible until a human acknowledges it |
| `autonomous` | applied automatically, with no acknowledgement needed |

There is one optional rule: a **maximum amount** for tools whose input has a top-level `amount`.

**What policy can never automate.** Some tools always need a human:
- issuing;
- crediting;
- the quote status transitions;
- voiding payments.

The registry marks these, and the server refuses a policy that tries to automate them.

**Recording approval.** Every proposal records how it was approved: `pending_review`, `human_approved` or `auto_approved`. An automatic approval cites the policy version, and is never recorded as a person's decision. **The AI never approves its own proposal**: it can only fall under a policy that a human with `OrgManage` set.

**Deadlines.** Every proposal gets a deadline, by default 3 days and configurable from 1 to 10 days. This follows the 10-day invoice rule in the NL e-invoicing bill. An overdue, still-pending proposal is flagged.

**Not in this job:**
- No notifications channel (mail comes in 025).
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
backend/migrations/0020_ai_autonomy.sql
backend/crates/tools/src/registry.rs
backend/crates/tools/tests/registry.rs
backend/crates/proposals/Cargo.toml
backend/crates/proposals/src/lib.rs
backend/crates/proposals/src/model.rs
backend/crates/proposals/src/commands.rs
backend/crates/proposals/src/apply.rs
backend/crates/proposals/src/query.rs
backend/crates/proposals/src/policy.rs
backend/crates/proposals/src/autonomy.rs
backend/crates/proposals/src/settle.rs
backend/crates/proposals/tests/proposals.rs
backend/crates/proposals/tests/apply.rs
backend/crates/proposals/tests/policy.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/ai/src/agent.rs
backend/crates/ai/tests/agent.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/proposals.rs
backend/crates/api/src/routes/autonomy.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/proposals_http.rs
backend/crates/api/tests/autonomy_http.rs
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

R1: Registry flag (`tools`).

`ToolSpec` gains `auto_allowed: bool`, set in the single tool list.
- **`false`** for: `documents.issue`, `documents.credit_invoice`, `documents.send_quote`, `documents.accept_quote`, `documents.decline_quote` and `payments.void`.
- **`true`** for every other write tool.
- **Read tools:** `false`; they never appear in proposals.

The registry test fixes this exact set.

R2: Migration `0020_ai_autonomy.sql`.

**`ai_autonomy`**, one row per organization:

| Column | Definition |
|---|---|
| `organization_id` | PK, FK organizations |
| `deadline_days` | int, 1..10, default 3 |
| `version` | int, default 1 |
| `updated_by` | FK users, NULL |
| `updated_at` | timestamptz |

**`ai_tool_autonomy`**

| Column | Definition |
|---|---|
| `organization_id` | |
| `tool` | text |
| `level` | text, CHECK in `propose`, `notify`, `autonomous` |
| `max_amount` | numeric(14,2) NULL, CHECK `> 0` |

The primary key is `(organization_id, tool)`. A missing row means `propose`, with no limit.

**`ai_proposals` gains**

| Column | Definition |
|---|---|
| `approval` | text NOT NULL, default `pending_review`, CHECK in `pending_review`, `human_approved`, `auto_approved` |
| `policy_version` | int NULL |
| `due_at` | timestamptz NOT NULL |
| `acknowledged_at` | timestamptz NULL |
| `acknowledged_by` | FK users, NULL |

**Backfill of existing rows**
- `due_at = created_at + 3 days`.
- Applied proposals get `approval = 'human_approved'`, and `acknowledged_at = decided_at` with `acknowledged_by = decided_by`.

**Consistency CHECKs**
- `auto_approved` implies `policy_version IS NOT NULL`.
- `human_approved` implies `decided_by IS NOT NULL`.

**Row-level security**
- Both new tables get ENABLE and FORCE, with tenant select, insert and update policies.
- Grants to `app_tenant`.

R3: Policy evaluation (`policy.rs`), pure.

`evaluate(policy: &AutonomyPolicy, steps: &[ProposalStepInput]) -> Decision`, where `Decision` is `Review`, `AutoNotify` or `Autonomous`.

1. **Review** when any of these holds:
   - there are no steps;
   - a step's tool is unknown, not a write tool, or has `auto_allowed = false`;
   - a step's level is `propose`;
   - a step's tool has a `max_amount` and its input has a top-level `amount` whose absolute value is greater, or that is not a valid amount.
2. **Otherwise**, `AutoNotify` if any step is `notify`, else `Autonomous`.

A step whose input contains a step reference (016b R4) is still evaluated on its literal `amount`. An `amount` that is itself a reference means **Review**.

R4: Autonomy settings (`autonomy.rs`).

**Reading**
- `load_policy(conn) -> AutonomyPolicy`, with defaults when no row exists: version 0 and 3 days.
- `autonomy_view(db, tenant) -> AutonomyView { version, deadline_days, tools: [{ tool, level, max_amount, auto_allowed }] }`, listing **every write tool** in registry order with its effective level.

**Updating: `UpdateAutonomy`**, command `ai.update_autonomy`, permission `OrgManage`.
- **Input:** `{ expected_version, deadline_days, tools: [{ tool, level, max_amount? }] }`.
- **Effect:** replaces the organization's whole tool set and increments the version. It upserts `ai_autonomy`, with an expected version of 0 creating the row.
- **Validation**, all field errors reported together:

| Field | Code | When |
|---|---|---|
| `deadline_days` | `invalid_range` | outside 1..10 |
| `tools[i].tool` | `unknown_tool` | not in the registry |
| `tools[i].tool` | `write_tool_required` | not a write tool |
| `tools[i].level` | `invalid_level` | not one of the three levels |
| `tools[i].level` | `approval_required` | above `propose` for a tool with `auto_allowed = false` |
| `tools[i].max_amount` | `invalid_amount` | not a positive amount with at most 2 decimals |
| `tools` | `duplicate_tool` | a tool listed twice |

- **Refusal:** a wrong version gives `stale_version`.
- **Audit output:** `{ "version" }`.

R5: Settle (`settle.rs`).

`settle(db, user, tenant, role, proposal_id) -> AppResult<Proposal>` runs right after a proposal is created:
1. Load the policy, and evaluate the proposal's stored steps.
2. **Review:** return it unchanged.
3. **Auto:** apply it through the 016b all-or-nothing path, with **approval `auto_approved`** and `policy_version` set to the policy's version.
   - `decided_by` stays NULL and `decided_at` is set.
   - The step commands still run as actor `{ user, Ai }`.
   - The `ai.apply_proposal` audit row is written with actor `{ user, Ai }`, and its input adds `"approval": "auto_approved"` and `"policy_version"`.
   - For `Autonomous`, also set `acknowledged_at = now()`, with `acknowledged_by` NULL.
4. **A failed auto-apply** leaves the proposal `failed` with approval `pending_review`, so a human sees it.

Create (016b R5) now sets `due_at = now() + deadline_days`.

**A human apply** (016b `apply_proposal`) now also sets `approval = 'human_approved'`, `acknowledged_at` and `acknowledged_by`. Its behaviour is otherwise unchanged.

R6: Acknowledge.

**`AcknowledgeProposal`**, command `ai.acknowledge_proposal`, permission `AccountSelf`, for an `applied` + `auto_approved` proposal not yet acknowledged.
- **Input:** `{ id, expected_version }`.
- **Effect:** sets `acknowledged_at` and `acknowledged_by`, and increments the version.
- **Refusals:**
  - Any other state: `Conflict { code: "nothing_to_acknowledge" }`.
  - A wrong version: `stale_version`.

R7: Proposal view and list.

**New `Proposal` fields**
- `approval`, `policy_version`, `due_at` and `acknowledged_at`/`acknowledged_by`.
- `overdue`: true when `status = 'pending'` and `due_at < now()`.

**`list_proposals`** gains `attention: Option<bool>`. When true, it returns only:
- pending proposals;
- failed proposals;
- applied proposals with approval `auto_approved` and `acknowledged_at IS NULL`.

They are sorted with overdue first, then newest first.

R8: Callers.
- `ai::run_turn` calls `settle` after a successful `CreateProposal`. `ChatOutcome.proposal` is the settled proposal.
- `POST /api/v1/ai/proposals` calls `settle` after create, and returns 201 with the settled proposal.

R9: HTTP.

| Method and path | Rule | Success |
|---|---|---|
| `GET /api/v1/ai/autonomy` | any member | 200 `AutonomyView` |
| `PUT /api/v1/ai/autonomy` | the command | 200 `AutonomyView` |
| `POST /api/v1/ai/proposals/{id}/acknowledge` | `{ expected_version }` | 200 `Proposal` |
| `GET /api/v1/ai/proposals` | gains the query `attention` | |

Contract regenerated with 3 more operations, and the operation list extended.

R10: Tests.

**`proposals/tests/policy.rs`** (pure)
- Every R3 branch.
- The not-allowed set.
- A `max_amount` boundary: equal is allowed, a cent above goes to review.
- A negative amount compares by absolute value.
- A reference amount.

**`proposals/tests/autonomy.rs`**
- Defaults.
- Update and version.
- Every validation code.
- `OrgManage` refusal for `member`.
- Tenant isolation.

**`proposals/tests/apply.rs`, `proposals/tests/proposals.rs`**
- The new fields on human apply.
- The deadline.
- `overdue`.
- The `attention` filter.
- Acknowledge, and its refusals.

**`ai/tests/agent.rs`**
- E1 and E2 through `run_turn`.

**HTTP**
- Autonomy routes: 200, 401, 403 for `member` on PUT, 409 stale, and 422.
- Acknowledge.
- `attention`.
- E3.

**Registry**
- R1.

## Edge cases

E1: Autonomous client creation.
- **Policy:** `clients.create = autonomous`.
- **Turn:** a chat turn whose script calls `clients_create`.
- **Result:**
  - the proposal comes back `applied` + `auto_approved`, with `policy_version` set and `decided_by` null;
  - the client exists;
  - the audit shows `clients.create` and `ai.apply_proposal` with `actor_kind = "ai"`;
  - the proposal is not in `attention`.

E2: Mixed levels.
- **Policy:** `clients.create = autonomous`, `documents.create = notify`.
- **Result:** a proposal with both is applied as `auto_approved`, unacknowledged, and appears in `attention` until acknowledged.

E3: Never automatic. `PUT /ai/autonomy` with `documents.issue = autonomous` gives 422 `approval_required`. A proposal containing `documents.issue` stays `pending` even when every other step is autonomous.

E4: Amount limit.
- **Policy:** `payments.record = autonomous`, `max_amount 500.00`.
- **Result:**
  - a `500.00` payment is auto-applied;
  - a `500.01` payment stays `pending_review`;
  - a `-600.00` refund stays `pending_review`.

E5: Failed auto-apply. An autonomous step that fails validation leaves the proposal `failed`, `pending_review`, in `attention`, with no change applied.

E6: Policy change after creation. Changing the policy does not touch existing proposals: settlement happens only at creation.

## Deviations
None.
