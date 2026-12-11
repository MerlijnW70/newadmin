# 021b: Bank Reconciliation Through AI Proposals

## Overview
This is the second half of ROADMAP 021. 021a matches bank lines with deterministic rules. The lines that stay unclear go to the AI, but the AI can only **propose**:
- record a payment for an allocation;
- link the transaction to those payments;
- or ignore the transaction, with a reason.

A human approves through the existing proposal flow (016b). Under the autonomy policy (019), these bank steps are never automatic.

Three things are needed:
1. `LinkBankTransaction` checks its payments **itself**. Today only `match_transaction` checks the allocations, so the command run alone, as a tool step, would accept any payment ids.
2. The bank tools are added to the registry.
3. One endpoint starts a reconciliation turn for one statement, with a fixed instruction that contains no free user text.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.
- Fictional data only.
- IBANs come only from `BE68539007547034`, `DE89370400440532013000` and `FR1420041010050500013M02606`. Never an NL IBAN.

```lightjob-scope
backend/Cargo.lock
backend/crates/bank/src/matching.rs
backend/crates/bank/src/link.rs
backend/crates/bank/src/lib.rs
backend/crates/bank/tests/link.rs
backend/crates/tools/Cargo.toml
backend/crates/tools/src/registry.rs
backend/crates/tools/src/bank_read.rs
backend/crates/tools/src/lib.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/ai/Cargo.toml
backend/crates/ai/src/lib.rs
backend/crates/ai/src/prompt.rs
backend/crates/ai/src/reconcile.rs
backend/crates/ai/tests/reconcile.rs
backend/crates/api/src/routes/ai.rs
backend/crates/api/src/routes/ai_chat.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/ai_reconcile_http.rs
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

R1: `LinkBankTransaction` validates its payments (`bank/src/link.rs`, moved out of `matching.rs`). In the same transaction, before it updates anything, it locks the transaction row and refuses when any of these holds:

| Condition | Error |
|---|---|
| `payment_ids` is empty or has more than 20 ids | 422 `payment_ids` / `allocation_mismatch` |
| `payment_ids` has duplicate ids | 422 `payment_ids` / `allocation_mismatch` |
| A payment does not exist, or belongs to another tenant (RLS hides it) | 404 |
| A payment is voided | 409 `payment_voided` |
| A payment is already in `bank_matches` | 409 `payment_already_linked` |
| A payment's amount has a different sign from the transaction | 422 `payment_ids` / `allocation_mismatch` |
| The payments' amounts do not sum **exactly** to the transaction amount | 422 `payment_ids` / `allocation_mismatch` |
| The transaction is not `unmatched` | 409 `transaction_not_open`, as today |

`match_transaction` keeps working unchanged, and now runs these checks as well. The existing 021a tests stay green unchanged.

R2: Tools.

`tools` depends on `bank`. The registry gains three tools, in this order, after `receivables.list`:

| Tool | Kind | `auto_allowed` | Description |
|---|---|---|---|
| `bank.list_transactions` | Read, new file `tools/src/bank_read.rs` | — | "List bank transactions, filtered by status or statement, each with deterministic match suggestions for open invoices." Input: `status`, `statement_id`, `limit`, `offset`. Output: the 021a page. |
| `bank.match_transaction` | Write, `LinkBankTransaction` | `false` | "Link an unmatched bank transaction to payments recorded for it; the payments must sum exactly to the transaction amount." |
| `bank.ignore_transaction` | Write, `IgnoreTransaction` | `false` | "Mark an unmatched bank transaction as ignored, with a reason, when it pays no invoice." |

**Test changes allowed**
- `tools/tests/registry.rs` changes only to include the 3 new tools: the name, read, write, not-auto-allowed and bookkeeper lists; the counts (24 → 27); the read-only slice; and the test names that carry the count.
- `proposals/tests/autonomy.rs`, `api/tests/autonomy_http.rs` and `api/tests/ai_tools_http.rs` change only their tool counts (18 → 20 not-auto-allowed, 24 → 27 tools, 6 → 7 owner reads) and the test names that carry them.
- `bank.list_transactions` requires `InvoicesIssue`, as its HTTP route does.
- `api/src/openapi.rs` registers the new route.

R3: Prompt (`ai/src/prompt.rs`).

The system prompt gains one fixed paragraph on reconciling:
- For an unmatched transaction, first read `bank.list_transactions` and `receivables.list`.
- Then propose one `payments.record` step per allocation. Use the booking date, method `bank_transfer`, and the bank reference as the payment reference.
- Follow with one `bank.match_transaction` step whose `payment_ids` are step references (`{"$step":n,"$pointer":"/id"}`).
- Propose `bank.ignore_transaction` only with a concrete reason.
- Never guess when the amounts do not add up. Say so in the reply instead.

The prompt never contains counterparty names or IBANs. These reach the model only through tool results.

R4: Reconcile turn (`ai/src/reconcile.rs`).

`reconcile_statement(db, provider, settings, user, tenant, role, statement_id) -> ChatOutcome`. It takes the same parameters as `run_turn` (`db`, `provider`, `settings`, user, tenant, role) plus the statement id.
- **Statement:** must exist in the tenant (404 otherwise), and must have at least one `unmatched` transaction that is not auto-matchable. Otherwise it is 409 `nothing_to_reconcile`.
- **The turn:** calls `run_turn` with a fixed message built only from ids and counts. NL or EN follows the user's locale. For example: "Reconcile the N unmatched transactions of bank statement {id} that have no exact match."
- **Provenance:** proposals created in this turn carry `origin = chat` and the model and usage id, as in 020.
- **Limits:** the existing AI rate limits and availability checks apply unchanged. In demo mode the demo provider answers as it does for chat.

R5: HTTP.

`POST /api/v1/ai/reconcile` with body `{ statement_id }`.

| Case | Response |
|---|---|
| Success | 200 `ChatOutcome` |
| Not signed in | 401 |
| Role without `InvoicesIssue` | 403 |
| Unknown statement | 404 |
| Nothing left to reconcile | 409 `nothing_to_reconcile` |
| AI disabled or unavailable | the existing 503 |

The contract gains one operation, and the operation list is extended.

R6: Tests.

| File | Covers |
|---|---|
| `bank/tests/link.rs` | Every row of R1, plus E1 and E2 |
| `tools/tests/bank_tools.rs` | The 3 tools through `dispatch` and `dispatch_in`; the `bank.match_transaction` effect and `auto_allowed`; E3 |
| `ai/tests/reconcile.rs` | A scripted provider; E4 and E5 |
| `api/tests/ai_reconcile_http.rs` | 200, 401, 403 (member), 404 and 409 |

## Edge cases

E1: Wrong sum. A transaction of `250.00` linked to payments of `100.00` and `100.00` is refused with `allocation_mismatch`. The transaction stays `unmatched`, and nothing is inserted into `bank_matches`.

E2: Reused payment. A payment already linked to transaction A cannot be linked to transaction B: 409 `payment_already_linked`.

E3: Proposal round trip. A fictional scenario:
1. A proposal with steps `payments.record` (invoice X, `150.00`), then `bank.match_transaction` with `payment_ids: [{"$step":0,"$pointer":"/id"}]`.
2. A human applies it. The transaction is `matched`, invoice X is settled, and the audit rows carry the `proposal_id`.
3. With the policy set to `autonomous` for every tool, the same proposal is **not** auto-applied, because the bank tools are not auto-allowed.

E4: Fixed instruction. The scripted provider receives a user message that holds only the statement id and the count. No counterparty name, IBAN or remittance text appears in any request until a tool result returns it.

E5: Nothing to do. A statement whose transactions are all matched or ignored gives 409 `nothing_to_reconcile`, and the provider is never called.

## Deviations
None.
