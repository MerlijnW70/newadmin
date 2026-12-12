# 026a: Payment reminders (dunning) as reviewable proposals

## Overview
Overdue invoices get reminders in up to three levels. A scheduler **prepares** them; a human **sends** them. By default every reminder waits for review, matching the roadmap rule "reminders are proposals by default".

Automatic sending happens only when an owner or admin explicitly opts in. It is then attributed to the person who opted in, so every automatic send has an accountable human in the audit trail.

The mail itself goes through 025a (`SendDocumentMail`), with the invoice PDF attached and a reminder text in the client's document language. Level 3 for a natural person uses the Dutch "14-dagenbrief" wording: payment within 14 days after receipt. This job never computes or charges collection costs.

Nothing here scores a client. Timing depends only on the due date and the policy, never on any prediction about a person (AI Act Annex III 5(b)).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- No network in tests.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0039_reminders.sql
backend/crates/reminders/Cargo.toml
backend/crates/reminders/src/lib.rs
backend/crates/reminders/src/policy.rs
backend/crates/reminders/src/schedule.rs
backend/crates/reminders/src/templates.rs
backend/crates/reminders/src/send.rs
backend/crates/reminders/src/query.rs
backend/crates/reminders/tests/policy.rs
backend/crates/reminders/tests/schedule.rs
backend/crates/reminders/tests/templates.rs
backend/crates/reminders/tests/send.rs
backend/crates/reminders/tests/support/mod.rs
backend/crates/commands/src/event.rs
backend/crates/tools/Cargo.toml
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/src/reminder_tools.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/tools/tests/inbox_tools.rs
backend/crates/tools/tests/mail_tools.rs
backend/crates/tools/tests/reminder_tools.rs
backend/crates/agents/tests/resolve.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/mcp/tests/call.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/reminders.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/reminders_http.rs
backend/crates/api/tests/agents_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
backend/crates/server/src/reminders.rs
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

R1: Migration `0039_reminders.sql`. Both tables are tenant-scoped with RLS.

**`reminder_policies`**: one row per tenant, created on first read with the defaults.

| Column | Definition |
|---|---|
| `tenant_id` | PK |
| `enabled` | bool, default true |
| `level1_days` | default 7 |
| `level2_days` | default 21 |
| `level3_days` | default 35 |
| `min_gap_days` | default 7 |
| `auto_send` | bool, default false |
| `auto_send_by` | user id NULL |
| `updated_at` | timestamptz |
| `version` | int |

Checks:
- `1 <= level1_days < level2_days < level3_days <= 365`;
- `1 <= min_gap_days <= 60`;
- `auto_send` implies `auto_send_by` is not NULL.

**`reminders`**

| Column | Definition |
|---|---|
| `id` | uuid |
| `tenant_id` | the tenant |
| `document_id` | FK |
| `level` | 1..3 |
| `status` | `pending`, `sent`, `dismissed` or `cancelled` |
| `outstanding_cents` | the amount at preparation |
| `days_overdue` | at preparation |
| `prepared_at` | timestamptz |
| `decided_at` | NULL |
| `decided_by` | user id NULL |
| `mail_id` | FK `mail_messages` NULL |
| `seq` | bigint identity |

- `UNIQUE (tenant_id, document_id, level)`: a level happens once per invoice.

R2: Policy (`policy.rs`). Command `reminders.update_policy`, with `OrgManage` and optimistic `version`.
- Turning `auto_send` on needs `RecentTenant` (030d step-up) and records `auto_send_by` = the actor's user id.
- Turning it off clears `auto_send_by`.
- A non-human actor (AI or Agent) can never turn `auto_send` on: 403 `reminders_auto_send_human_only`.

R3: Scheduler (`schedule.rs`, `server/src/reminders.rs`).

`prepare_due(db, tenant)`, for each **issued** invoice (not `imported`, because those cannot be mailed through 025a) that the 018 receivables query reports as overdue with an outstanding amount above 0:
- the next level is the highest level already `sent` or `dismissed`, plus one; levels are never skipped;
- prepare it when the policy is enabled, the invoice's `days_overdue >= level_days` for that level, no `pending` reminder exists for the invoice, and the last `sent` reminder was at least `min_gap_days` ago;
- insert it as `pending`, and emit `reminder.prepared`.

It also cancels: `pending` reminders whose invoice is no longer outstanding (paid, or credited to 0) become `cancelled`.

The server loop runs `prepare_due` for every tenant (listed via `system_tx`) once per hour, and at startup.

When the policy has `auto_send`, each newly prepared reminder is sent in the same round through R5. The actor is Human, with user id `auto_send_by`. The `reminders.send` audit input records `"auto_send": true`; a manual send records `false`. The audit subject is the invoice. If that user is no longer an owner or admin of the tenant, nothing is sent automatically, and the reminder stays `pending`.

"Today" comes from the same database function the receivables use.

R4: Templates (`templates.rs`). Subject and body per level, 1 to 3, in `nl` and `en`, filled with:
- the invoice number;
- the issue date and the due date;
- the outstanding amount and the days overdue;
- the organization name, and IBAN when present, from the frozen seller snapshot;
- the invoice number as the payment reference.

Level 3 for a buyer of kind `person` uses the 14-day wording; every other buyer gets the standard final reminder. Formatting uses `pdf::format`.

R5: Send and dismiss (`send.rs`).

**`reminders.send { reminder_id }`** (`InvoicesIssue`)
- The reminder must be `pending`. Otherwise 409 `reminder_not_pending`.
- If the invoice is no longer outstanding, mark the reminder `cancelled` and answer 409 `reminder_obsolete`.
- Otherwise run `SendDocumentMail` in the same batch, with the R4 text, the PDF attached and no UBL. The recipient is the client's current email; without one, 409 `reminder_no_recipient`.
- Then set `sent`, `decided_at`, `decided_by` and `mail_id`.

**`reminders.dismiss { reminder_id }`** (`InvoicesIssue`)
- The reminder must be `pending`. It becomes `dismissed`.
- A dismissed level counts as handled, so the next level can follow later.

Both are audited.

R6: API (`routes/reminders.rs`). All routes are in the contract, and the api-client is regenerated.

| Route | Access | Answer |
|---|---|---|
| `GET /api/v1/reminders/policy` | `DocumentsRead` | the policy |
| `PUT /api/v1/reminders/policy` | CSRF; R2 rules | the updated policy |
| `GET /api/v1/reminders?status=` | `DocumentsRead` | newest first by `seq`, with the invoice number, the client name, the level, the amounts and the status |
| `POST /api/v1/reminders/{id}/send` | CSRF, `Idempotency-Key` | the reminder plus the mail view |
| `POST /api/v1/reminders/{id}/dismiss` | CSRF | the reminder |
| `GET /api/v1/documents/{id}/reminders` | `DocumentsRead` | that invoice's reminders |

R7: AI tools (`reminder_tools.rs`).
- `reminders.list` (Read, `DocumentsRead`), with input `{ status? }`.
- `reminders.send` (Write, `InvoicesIssue`, `auto_allowed: false`).
- `reminders.dismiss` (Write, `InvoicesIssue`, `auto_allowed: false`).
- Existing tests that count or list tools only get their expected values updated: 36 tools, 12 read, 11 for the read-only role, 24 write. Existing slices keep pointing at the same tools; the mail slice is bounded the same way the inbox slice was in 025a.

R8: i18n. Add NL and EN for:
- `error.reminders_auto_send_human_only`, `error.reminder_not_pending`, `error.reminder_obsolete`, `error.reminder_no_recipient`;
- `reminder.status.pending`, `reminder.status.sent`, `reminder.status.dismissed`, `reminder.status.cancelled`;
- `reminder.level.1`, `reminder.level.2`, `reminder.level.3`.

R9: Tests.

| File | Covers |
|---|---|
| `reminders/tests/policy.rs` | defaults; the range checks; step-up for `auto_send`; human only; version conflict |
| `reminders/tests/schedule.rs` | thresholds per level; no skipping; `min_gap_days`; one pending per invoice; cancellation after payment and after a full credit; imported invoices are not prepared; tenant isolation; auto-send only with a valid `auto_send_by` |
| `reminders/tests/templates.rs` | every level in NL and EN; the 14-day wording only for a person at level 3; IBAN and reference |
| `reminders/tests/send.rs` | send queues a mail with the PDF and marks `sent`; obsolete; no recipient; dismiss; the audit |
| `api/tests/reminders_http.rs` | the flow from policy, through the scheduler round and the list, to send, then an outbox tick with the memory mailer delivering it; read-only gets 403 on send |
| tool tests, plus MCP coverage in `reminders_http.rs` | the three new tools; `mcp/tests/call.rs` and `mcp_http.rs` have no room left |

Dates are controlled through the existing test helpers for issue and due dates; no test depends on the real clock beyond "today" from the database.

## Edge cases

E1: Partial payment. The list shows the outstanding amount at preparation. Sending renders the text with the amount outstanding at send time, and re-checks that it is above 0.

E2: Repeated rounds. Running the scheduler twice prepares nothing new; the unique key and the pending rule guarantee it.

E3: Policy change. Raising the thresholds does not remove existing pending reminders; they stay for review.

## Deviations
None.
