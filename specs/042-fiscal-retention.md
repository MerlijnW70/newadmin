# 042: Fiscal records cannot be deleted

## Overview
Dutch tax law requires keeping the administration for 7 years (AWR art. 52): the audit trail, issued and received invoices, payments and bank statements. An integrity audit found that the database does not guarantee it:
- The tenant role `app_tenant` has `DELETE` on `organizations` and `users`, and the tenant policy on `organizations` is `FOR ALL`.
- Nearly every fiscal table is `ON DELETE CASCADE` from `organizations`: the audit log, bank statements and transactions, inbox (received purchase invoices), Peppol transmissions, mail records and import runs. Only finalized documents and payments happen to block the cascade, through their triggers.
- `audit_log` has no trigger. Its only protection is the tenant grant, while system transactions run as the owning role. `audit_log.actor_user_id` is `ON DELETE SET NULL`, so deleting a user would erase who did what.

No application path deletes an organization or a user today. That makes the fix cheap now and essential later: offboarding must be archiving, never deletion.

Structural fix, all in the database so it holds for every role and every future code path:
1. Revoke `DELETE` on `organizations` and `users` from `app_tenant`.
2. Every foreign key from a fiscal table to `organizations` or `users` becomes `ON DELETE RESTRICT`.
3. Append-only triggers on the fiscal tables that have no guard yet.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only.

```lightjob-scope
backend/crates/documents/tests/list_order.rs
backend/crates/peppol/tests/send.rs
backend/migrations/0052_fiscal_retention.sql
backend/crates/db/tests/retention.rs
backend/crates/db/tests/support/mod.rs
backend/crates/bank/tests/import.rs
backend/crates/commands/tests/commands_tenancy.rs
docs/operations.md
docs/ARCHITECTURE.md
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

R1: No deletes of organizations or users by the tenant role.
- `REVOKE DELETE ON organizations, users FROM app_tenant`. `memberships` keeps its `DELETE` (removing a member is allowed; the audit log keeps the history).
- Replace the `organizations` tenant policy that is `FOR ALL` with separate `SELECT`, `INSERT` and `UPDATE` policies with the same expressions, so no delete policy exists.

R2: Fiscal tables restrict instead of cascade. The fiscal tables are:
- `audit_log`
- `documents` (lines, tiers and extras keep cascading from `documents`, whose own guard already blocks deleting finalized documents)
- `payments`
- `bank_statements`, `bank_transactions`, `bank_matches`
- `inbox_documents`
- `peppol_transmissions`, `peppol_transmission_events`
- `mail_messages`, `mail_attachments`, `mail_events`
- `import_runs`, `import_refs`
- `reminders`

For each, every foreign key to `organizations(id)` or `users(id)` becomes `ON DELETE RESTRICT`, keeping its column and name. `audit_log.actor_user_id` becomes `RESTRICT` instead of `SET NULL`. Find the constraint names from the catalog in the migration (a `DO` block over `pg_constraint` limited to these tables and these two referenced tables), not by guessing names.

Non-fiscal tables (sessions, tokens, devices, grants, idempotency keys, ceremonies, outbox, AI usage and the like) keep cascading.

R3: Append-only guards. Triggers that raise with SQLSTATE `P0001` and a message starting with `immutable:`, as the existing guards do:
- `audit_log`: any `UPDATE` or `DELETE`.
- `bank_statements`: any `UPDATE` or `DELETE`.
- `bank_matches`: any `UPDATE` or `DELETE`.
- `bank_transactions`: any `DELETE` (its existing guard already limits updates to the status fields).
- `inbox_documents`: any `DELETE`, and any `UPDATE` that changes the received content or its fingerprint (`raw`, `file`, `sha256`, and the source identifiers), whichever of these columns exist.
- `peppol_transmissions`, `peppol_transmission_events`, `mail_messages`, `mail_attachments`, `mail_events`: any `DELETE`.
- `import_runs`, `import_refs`: any `UPDATE` or `DELETE`.

Before adding a trigger, check that no current code path performs the blocked statement on that table (search the crates). If one does, stop and ask, because that path needs its own design.

R4a: Neutral architecture notes.
- `docs/ARCHITECTURE.md` mentions another, earlier product by name in its status line, in principle 2, in section 9 and as the title of section 10. Rewrite those passages without any product name: say "an earlier project" where the comparison is needed, and keep every lesson and rule. After the change, a case-insensitive search of the repository outside `specs/` finds no other product name in `docs/`.

R4: Tests.
- `db/tests/retention.rs` (new): E1 to E4, with direct SQL. Run the blocked statements both as the tenant role and in a system transaction (the owning role), because the guarantee must hold for both.
- `bank/tests/import.rs:292` deletes `bank_statements` in a test. Change that test so it proves the delete is now refused, and keep whatever else it proves.
- `commands/tests/commands_tenancy.rs` keeps passing: the tenant role still cannot update or delete `audit_log`.

R5: Docs.
- `docs/operations.md`: a short "Retention" section. Fiscal records are append-only for 7 years. Offboarding an organization means archiving it, never deleting it. Removing data after the retention period is a deliberate operator task that needs a reviewed migration, never an app feature.
- `docs/ARCHITECTURE.md`: one line under the data rules pointing to that section.

R6 (v2): Tests that rewrote guarded rows.
- `documents/tests/list_order.rs` e2 appends a copy of an audit row with an earlier `created_at` instead of updating one, and asserts the list still follows insertion order.
- `peppol/tests/send.rs` r4_e4 frees the live slot by marking the transmission `failed` instead of deleting it.
- The inbox UPDATE guard refuses changes to the received content and its identity: `raw`, `raw_sha256`, `file`, `content_type`, `file_name`, `source`, `external_id`, `sender_scheme`, `sender_value`.

## Edge cases

E1: Organization delete. As `app_tenant`, `DELETE FROM organizations` is refused (no privilege). In a system transaction, deleting an organization that has an audit row, a bank statement or an inbox document is refused by the foreign key, and nothing is deleted.

E2: Audit log. `UPDATE` and `DELETE` on `audit_log` are refused, also in a system transaction.

E3: User delete. Deleting a user who appears as `actor_user_id` in the audit log is refused, also in a system transaction.

E4: Normal work unchanged. Importing a bank statement, matching, unmatching, ignoring, inbox upload and its manual field edits, sending mail and recording Peppol events all still work; the existing test suites prove this, plus one smoke test here that inserts into each guarded table through the normal path or a minimal insert.

## Deviations
None.
