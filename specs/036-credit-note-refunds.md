# 036: Credit-note refunds match bank debits

## Overview
A client pays an invoice, and the invoice is then fully or partly credited. The invoice is now `overpaid`: its outstanding amount is negative. The refund to the client is a bank **debit**, and its remittance usually carries the **credit note's** number, not the invoice's.

A refund is already recordable: `payments.record` accepts a negative amount on an invoice (018 R3, "a negative amount is a refund to the client"). Recording it on the **credited invoice** brings that invoice back to `settled`, so the receivables stay consistent. A separate refund ledger on the credit note would count the credit twice, because the invoice's amount due already includes its credit notes (018 R2).

The gap is bank matching. 021a R4 only matches invoice numbers, so a refund debit naming `C-2026-0001` gets no suggestion (021a E3). This job closes that gap:
- An open item also carries the numbers of the issued credit notes that credit it.
- A credit-note number in the remittance counts as a mention of the credited invoice, with the existing rules and sign checks.
- A suggestion found through a credit note says which credit-note number it matched on.

Matching itself does not change. A matched refund records a negative `payments.record` on the invoice, as any other allocation does.

**Not in this job:**
- No new table, command, tool or route.
- No payments against credit-note documents: `payments.record` still refuses them with `not_payable_document`.
- No UI.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only. IBANs only from the existing test support.

```lightjob-scope
backend/crates/bank/src/model.rs
backend/crates/bank/src/matcher.rs
backend/crates/bank/src/query.rs
backend/crates/bank/tests/matcher.rs
backend/crates/bank/tests/refund.rs
backend/crates/bank/tests/support/mod.rs
backend/crates/api/tests/bank_http.rs
backend/crates/api/src/openapi.rs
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

R1: Open items know their credit notes (`model.rs`, `query.rs`).
- `OpenItem` gets `credit_numbers: Vec<String>`. It holds the numbers of the **issued** credit notes whose `related_document_id` is the invoice and whose `relation` is `credits`, sorted ascending. Draft credit notes have no number and are never included.
- `open_items` loads them with **one** extra query for all invoice ids together, never one query per invoice.
- An invoice with outstanding 0 is still not an open item, whatever its credit notes are.

R2: Matching on a credit-note number (`matcher.rs`).
- An item is **mentioned** when its own number is mentioned, or else when any of its `credit_numbers` is mentioned, using the existing `mentions` (whole tokens, ignoring case, spaces, `-`, `/` and `.`).
- The own number wins: when both are mentioned, the suggestion is a plain invoice-number match.
- The rules are unchanged and apply to the item's outstanding amount:
  - `exact` when the amount equals the outstanding amount, sign included;
  - `reference` when the sign is the same and `abs(amount) <= abs(outstanding)`.
- So a refund debit only gets a number-based suggestion when the invoice is overpaid. A debit naming the credit note of an **unpaid** invoice gets no `exact` or `reference` suggestion.
- `amount_and_name` and `amount_only` are unchanged.
- Sorting, the limit of 5 and `auto_matchable` are unchanged.

R3: The suggestion says how it matched (`model.rs`).
- `Suggestion` gets `credit_note_number: Option<String>`. It is the credit-note number that was mentioned when the match came through R2, and `null` otherwise, including for `amount_and_name` and `amount_only`.
- When several credit notes of one invoice are mentioned, it is the first in `credit_numbers` order.
- `number` stays the **invoice** number, and `document_id` the invoice id, because the payment is recorded on the invoice.
- The OpenAPI schema and the generated client types are regenerated. Only the `Suggestion` schema changes.

R4: Tests.
- `bank/tests/matcher.rs`:
  - Replace E3 with the new E1, E2 and E3 below, as pure tests.
  - Every existing `item(...)` gets an empty `credit_numbers`. Add a helper that builds an item with credit numbers.
  - Every existing expected `Suggestion` gets `credit_note_number: None`.
- `bank/tests/refund.rs`, new, against the database: E4, E5 and E6.
- `api/tests/bank_http.rs`: one HTTP test where a refund debit lists a suggestion with `rule` `exact` and `credit_note_number` set, and a normal credit's suggestion has `credit_note_number` `null`.
- `bank/tests/support/mod.rs` may get a helper to record a payment, if one is needed. Keep the file at 500 lines or fewer.

## Edge cases

E1: Full refund. An invoice `F-2026-0001` with outstanding `-121.00` and credit number `C-2026-0001`. A debit of `-121.00` with remittance `Refund credit note C-2026-0001` gets exactly one suggestion: rule `exact`, number `F-2026-0001`, `credit_note_number` `C-2026-0001`. It is auto-matchable. The remittance `c 2026 0001` matches the same way, but `C-2026-00011` does not.

E2: Partial refund and wrong sign. For the same item, a debit of `-50.00` naming `C-2026-0001` is a `reference` suggestion. A **credit** of `121.00` naming `C-2026-0001` gets no number-based suggestion. An item with outstanding `+60.50` (a partial credit on an unpaid invoice) and credit number `C-2026-0002` gets no number-based suggestion for a debit of `-60.50` naming `C-2026-0002`.

E3: Own number wins, several credit notes. An item with credit numbers `C-2026-0001` and `C-2026-0002`:
- a remittance naming `F-2026-0001` and `C-2026-0002` gives `credit_note_number` `null`;
- a remittance naming both credit notes gives `C-2026-0001`.

E4: Round trip in the database.
- Issue an invoice of `121.00` and record a payment of `121.00`.
- Credit it in full and issue the credit note.
- Import a statement with a debit of `-121.00` that names the credit note.

The transaction lists an `exact` suggestion for the invoice, with the credit-note number. `auto_match` matches it. The invoice now has a payment of `-121.00` with method `bank_transfer`. Its summary is `settled`, and receivables with status `overpaid` no longer list it.

E5: Unpaid credited invoice. An unpaid invoice that is fully credited has outstanding 0 and is no open item. A debit naming its credit note gets no suggestion and stays unmatched after `auto_match`.

E6: Batch loading. With 3 invoices that each have credit notes, `open_items` returns each invoice's own credit numbers, sorted. A draft credit note has no number and does not appear.

## Deviations
None.
