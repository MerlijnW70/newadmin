# 028a: The published automation metric

## Overview
The roadmap asks for a published automation metric: the share of AI proposals approved **without edits**, plus the corrections made afterwards. This job measures it from real data. The proposals table already stores origin, model, approval and status. What is missing is a reliable "edited by a human" marker; today `version` also increases when an AI or agent refines its own proposal.

Nothing here scores people or clients. The metric describes the AI's output only.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/migrations/0043_proposal_edits.sql
backend/crates/proposals/src/lib.rs
backend/crates/proposals/src/commands.rs
backend/crates/proposals/src/metrics.rs
backend/crates/proposals/tests/metrics.rs
backend/crates/proposals/tests/edits.rs
backend/crates/api/src/routes/ai.rs
backend/crates/api/src/routes/proposals.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/ai_metrics_http.rs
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

R1: Migration `0043_proposal_edits.sql`. Add `human_edits integer NOT NULL DEFAULT 0 CHECK (human_edits >= 0)` to `ai_proposals`. Also add `edits_tracked boolean NOT NULL DEFAULT false`, then set its default to true, so existing rows read false and new rows read true. Existing rows keep `human_edits = 0`, because the history before this job is unknown. The response field `edits_counted_since` is `MIN(created_at) WHERE edits_tracked`, or null.

R2: `UpdateProposal` increments `human_edits` when the actor is Human, and only then. An AI or Agent update does not count. The version behaviour is unchanged.

R3: Metrics (`metrics.rs`), `ai_metrics(db, tenant, from, to)` over proposals with `created_at` in `[from, to)`.
- **Grouping:** origin, the first step's tool, and model (null is shown as `none`).
- **Counts:** created, pending, rejected, failed, and applied, with applied split into:
  - `auto_applied`: `approval = auto_approved`;
  - `approved_unedited`: `human_approved` with `human_edits = 0`;
  - `approved_edited`: `human_approved` with `human_edits > 0`.
- **Rate:** `unedited_rate` = (`approved_unedited` + `auto_applied`) / (applied + rejected), or null when the denominator is 0, rounded to 4 decimals and returned as a string.
- **Totals:** the same counts and rate over all groups.

"Corrections afterwards" are counted in this first version as **follow-up reversals within 30 days** of applying, using the audit log, for these pairs:

| Applied command | Reversal |
|---|---|
| `payments.record` | `payments.void` on the same payment |
| `bank.match_transaction` | `bank.reopen_transaction` on the same transaction |
| `documents.issue` | `documents.credit_invoice` on the same document |
| `inbox.record_fields` | none yet |

The pairs are a fixed list in code. The response reports `corrections` per group and a `corrections_basis` text that names the pairs.

R4: API. `GET /api/v1/ai/metrics?from=YYYY-MM-DD&to=YYYY-MM-DD`, with the permission used to read proposals.
- Dates are Europe/Amsterdam days and the window is `[from 00:00, to 00:00)`. The defaults are `to` = today + 1 and `from` = `to` − 30, with "today" taken from the database. `from == to` is allowed and gives an empty result.
- The permission check reuses `routes::proposals::readable`, which becomes `pub(crate)`; it is not duplicated.
- The range is at most 366 days. A larger range, `from > to`, or a malformed date gives 400 `ai_metrics_range_invalid`.
- The route is in the contract, and the api-client is regenerated.

R5: i18n. NL and EN for `error.ai_metrics_range_invalid` and `ai.metrics.corrections_basis`.

R6: Tests.

| File | Covers |
|---|---|
| `proposals/tests/edits.rs` | a human update increments the counter; AI and agent updates do not; the version still increments |
| `proposals/tests/metrics.rs` | every bucket; the rate maths, including null; grouping by origin, tool and model; the date range edges; tenant isolation; a correction pair counted within 30 days and not after |
| `api/tests/ai_metrics_http.rs` | the defaults; a range error; a read-only role allowed or refused exactly as for proposals |

## Edge cases

E1: A proposal edited by a human and then rejected counts as rejected, not as edited.

E2: An extraction proposal (027c) counts under origin `extraction`, tool `inbox.record_fields`, and the model used.

## Deviations
None.
