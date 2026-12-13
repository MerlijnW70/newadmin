# 039: Payments and bank transactions stay consistent

## Overview
An integrity audit found three ways money records can drift apart:

1. **A voided payment leaves its bank transaction `matched`.** `payments.void` (HTTP route and AI tool) ignores `bank_matches`. The invoice reopens, but the transaction stays `matched`. It disappears from the unmatched list and from auto-match, so the money received is no longer applied anywhere.
2. **Stale outstanding amounts.** Auto-match computes the outstanding amount in one transaction and records the payment in another, without locking the invoice. Two statements auto-matched in parallel can both pay the same invoice in full. A reminder send can race a payment the same way.
3. **The line lock of imported documents has a hole.** The guard lets lines be added to an `imported` document while `version = 1` and the row was written in the current transaction. Any transaction that touches the row (`UPDATE documents SET updated_at = now()`) re-opens it to line inserts.

Invariant this job makes true, with a database guarantee: **a `matched` transaction always has live linked payments that sum exactly to its amount.**

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only. IBANs only from the existing test support.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/crates/payments/tests/events.rs
backend/crates/payments/tests/receivables.rs
backend/crates/documents/tests/due.rs
backend/crates/reminders/tests/support/mod.rs
backend/crates/importer/tests/import_xlsx.rs
backend/crates/ai/tests/reconcile.rs
backend/migrations/0049_payment_bank_consistency.sql
backend/crates/payments/src/commands.rs
backend/crates/payments/src/validate.rs
backend/crates/payments/src/lib.rs
backend/crates/payments/src/lock.rs
backend/crates/payments/tests/payments_record.rs
backend/crates/payments/tests/void_linked.rs
backend/crates/payments/tests/support/payment_world.rs
backend/crates/bank/src/matching.rs
backend/crates/bank/src/link.rs
backend/crates/bank/src/model.rs
backend/crates/bank/tests/matching.rs
backend/crates/bank/tests/consistency.rs
backend/crates/bank/tests/support/mod.rs
backend/crates/reminders/src/send.rs
backend/crates/reminders/tests/send.rs
backend/crates/importer/src/commit.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/documents/tests/immutability.rs
backend/crates/api/tests/payments_http.rs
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

R1: A linked payment cannot be voided on its own (`payments/src/commands.rs`).
- `VoidPayment` refuses a payment that has a `bank_matches` row whose transaction has status `matched`: `Conflict { code: "payment_linked" }`, message saying to unmatch the bank transaction instead.
- `unmatch_transaction` (`bank/src/matching.rs`) changes order inside its Batch: first `ReopenTransaction`, then one `payments.void` per live linked payment. Its audit trail per subject stays: link, reopen, link (021a E6).
- The AI tool `payments.void` and the HTTP route get the same refusal, because they run the same command.

R2: Database guarantee for matched transactions (migration 0049).
- A **deferred constraint trigger** (`DEFERRABLE INITIALLY DEFERRED`) checks at commit, for every transaction touched: when its status is `matched`, the sum of non-voided payments linked through `bank_matches` equals its amount. It fires after insert or update on `bank_transactions` (status), after insert on `bank_matches`, and after update on `payments` (void) for payments that have a `bank_matches` row.
- A violation raises with a dedicated SQLSTATE and a message naming the transaction. The application rules make it unreachable for normal use; tests reach it with direct SQL.

R3: One lock order for anything that reads and then changes an invoice's outstanding amount (`payments/src/lock.rs`, new).
- Add `payments::lock_invoices(conn, ids)`. It takes `SELECT ... FOR UPDATE` on the given document rows, in ascending id order, so concurrent callers never deadlock.
- `RecordPayment` locks its invoice with it before inserting.
- `match_transaction`'s link batch locks every allocated invoice with it, in one call, before the first `payments.record`.
- In `auto_match`, after the lock, the `exact` target is checked again: when the outstanding amount no longer equals the transaction amount, that transaction is skipped with code `outstanding_changed` in `skipped`, and nothing is written for it.
- The reminder send (`reminders/src/send.rs`) locks the invoice with it before its outstanding recheck.

R4: Imported documents are finalized like issued ones (`importer/src/commit.rs`, migration 0049).
- The importer inserts an imported document as `draft` (number, dates, seller and buyer NULL, as the draft consistency check requires), inserts its lines, and then updates the row to `imported` with number, dates, parties and source totals, in the same transaction. The finalized guard already allows `draft` to any status.
- Migration 0049 replaces `document_lines_locked` so that every non-draft document locks its lines and tiers, without the `imported` / `version` / `xmin` exception.
- Imported results, numbers, totals and counters stay exactly as before.

R4b (v2): Rules that an import now passes through, in migration 0049.
- `documents_chronology_guard` ignores a move to `imported` (`AND NEW.status <> 'imported'`): imported history may be older than issued documents, as today.
- `documents_credit_note_relation_check` becomes a deferrable, initially deferred constraint trigger with the same rule, error, SQLSTATE and constraint name, checked at commit.
- `document_lines_description_guard` becomes a deferrable, initially deferred constraint trigger with the same rule, error, SQLSTATE and constraint name, checked at commit and skipped when the line no longer exists.
- Existing tests of these three rules keep passing unchanged, apart from the moment of the error (commit instead of statement) where a test observes it.

R4c (v3): Test fixtures follow the closed paths.
- Fixtures in `payments/tests/events.rs`, `payments/tests/receivables.rs`, `documents/tests/due.rs` and `reminders/tests/support/mod.rs` insert documents as `draft`, add lines, then finalize with an UPDATE to the wanted status, number, date and parties.
- `importer/tests/import_xlsx.rs` r1: a line insert into a finalized imported document now expects `immutable`.
- `ai/tests/reconcile.rs` e5: the transaction that must not be open is set to `ignored` (with decider, time and reason) instead of `matched` without links.
- Nothing else in these files changes.

R5: Texts (en / nl).
- `payment_linked`: `This payment comes from a bank transaction. Unlink the transaction instead.` / `Deze betaling hoort bij een banktransactie. Ontkoppel de transactie in plaats daarvan.`
- `outstanding_changed`: `The open amount changed in the meantime; match this transaction by hand.` / `Het openstaande bedrag is intussen veranderd; koppel deze transactie handmatig.`

R6: Tests.
- `payments/tests/void_linked.rs` (new): E1.
- `bank/tests/consistency.rs` (new): E2, E3, E4.
- `bank/tests/matching.rs`: the unmatch round trip still passes with the new order; adapt only assertions that depend on the order of audit rows within one batch.
- `reminders/tests/send.rs`: E5.
- `importer/tests/import_documents.rs` and `documents/tests/immutability.rs`: E6.
- `api/tests/payments_http.rs`: one 409 `payment_linked`.

## Edge cases

E1: Void linked. A payment created by matching cannot be voided directly: 409 `payment_linked`, and both payment and transaction are unchanged. A manual payment without a bank match is voided as before. After unmatching, the payment is voided and the transaction is `unmatched`.

E2: Database backstop. With direct SQL in one transaction, voiding a linked payment of a `matched` transaction fails at commit with the dedicated SQLSTATE. Setting a transaction to `matched` without links fails the same way. Matching normally, and unmatching normally, commit fine.

E3: Parallel auto-match. Two statements each hold a credit of 121.00 naming `F-2026-0001`, which has 121.00 outstanding. Running both auto-matches concurrently on two connections gives exactly one match. The other transaction is skipped with `outstanding_changed` and stays `unmatched`. The invoice is `settled`, not `overpaid`.

E4: Manual over-allocation. A manual `match_transaction` may still allocate more than the outstanding amount (the user decides), and the invoice becomes `overpaid`. The lock only serializes it.

E5: Reminder race. A payment recorded on another connection while a reminder send for the same invoice is between lock and recheck waits for the send. If the payment committed first, the send sees the new outstanding amount and cancels as it already does for settled invoices.

E6: Imported line lock.
- An import still produces the same documents, lines, totals and counters.
- Afterwards, `UPDATE documents SET updated_at = now()` on an imported document followed by `INSERT INTO document_lines` for it, in one transaction, is rejected by the guard.

## Deviations
None.
