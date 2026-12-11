# 021a: Bank Statements (CAMT.053) and Deterministic Matching

## Overview
This is the first half of ROADMAP 021. A user uploads a CAMT.053 bank statement, the ISO 20022 XML file that every Dutch bank exports. The system stores the statement and its transactions, then suggests which open invoice each transaction pays, using **deterministic rules only**. The user confirms a suggestion, or applies all exact matches in one action. A confirmed match records ordinary `payments`, one per allocation, through the existing `payments.record` command, so the payment status, the receivables and the audit trail all follow automatically. 021b adds the AI tools for transactions that stay unclear.

New crate: `bank`. It depends on kernel, db, commands, documents, numbering, payments, quick-xml, sha2, base64, rust_decimal, sqlx, serde, serde_json and utoipa.

**Privacy and data rules**
- In tests and fixtures, IBANs are only these fictional, checksum-valid examples: `BE68539007547034`, `DE89370400440532013000` and `FR1420041010050500013M02606`. No other IBAN appears in any file. **Never write an IBAN with country code NL.**
- Counterparty names in tests are fictional, for example "Voorbeeld BV" or "Jansen Testbedrijf".
- The audit row of an import stores the file's sha256 and byte size, never the XML.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0022_bank.sql
backend/crates/bank/Cargo.toml
backend/crates/bank/src/lib.rs
backend/crates/bank/src/camt.rs
backend/crates/bank/src/camt_fields.rs
backend/crates/bank/src/model.rs
backend/crates/bank/src/matcher.rs
backend/crates/bank/src/commands.rs
backend/crates/bank/src/matching.rs
backend/crates/bank/src/query.rs
backend/crates/bank/tests/support/mod.rs
backend/crates/bank/tests/camt.rs
backend/crates/bank/tests/import.rs
backend/crates/bank/tests/matcher.rs
backend/crates/bank/tests/matching.rs
backend/crates/commands/src/audit.rs
backend/crates/commands/tests/trail.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/bank.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/bank_http.rs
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

R1: Migration `0022_bank.sql`.

**`bank_statements`**

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `organization_id` | FK |
| `account_iban` | text NOT NULL |
| `statement_ref` | text NOT NULL, 1..35, the `Stmt/Id` |
| `from_date` | date NULL |
| `to_date` | date NULL |
| `opening_balance` | numeric(14,2) NULL |
| `closing_balance` | numeric(14,2) NULL |
| `file_sha256` | text NOT NULL, 64 hex characters |
| `imported_by` | FK users |
| `created_at` | timestamptz |

`(organization_id, account_iban, statement_ref)` is unique. `(organization_id, file_sha256)` is a plain index, not unique, because one file can hold several statements; the import checks it in code and refuses a known hash with 409.

**`bank_transactions`**

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `organization_id` | FK |
| `statement_id` | FK, ON DELETE RESTRICT |
| `position` | int NOT NULL, unique per statement |
| `booking_date` | date NOT NULL |
| `value_date` | date NULL |
| `amount` | numeric(14,2) NOT NULL, `<> 0`; signed, credit positive and debit negative |
| `counterparty_name` | text NULL, ≤ 140 |
| `counterparty_iban` | text NULL, ≤ 34 |
| `remittance` | text NULL, ≤ 500 |
| `structured_ref` | text NULL, ≤ 35 |
| `end_to_end_id` | text NULL, ≤ 35 |
| `bank_ref` | text NULL, ≤ 35 |
| `status` | text NOT NULL, default `unmatched`, CHECK in `unmatched`, `matched`, `ignored` |
| `ignore_reason` | text NULL, 1..200, set exactly when status is `ignored` |
| `decided_by` | uuid NULL |
| `decided_at` | timestamptz NULL |

**`bank_matches`**

| Column | Definition |
|---|---|
| `transaction_id` | FK |
| `payment_id` | FK payments, unique |
| `organization_id` | FK |

Its PK is `(transaction_id, payment_id)`.

**Grants and RLS**
- Tenant RLS on all three tables, in the 0019 pattern.
- `app_tenant` grants:
  - `bank_statements`: SELECT and INSERT;
  - `bank_transactions`: SELECT, INSERT and UPDATE;
  - `bank_matches`: SELECT and INSERT.

**Trigger `bank_transactions_guard`** (BEFORE UPDATE) raises P0001 `immutable:` when anything other than `status`, `ignore_reason`, `decided_by` and `decided_at` changes.

**Audit subjects.** Extend `audit_log.subject_type`: drop the 0021 CHECK and re-add it with `bank_statement` and `bank_transaction` added.

R2: Parser (`camt.rs`, `camt_fields.rs`).

`parse_camt053(bytes) -> Result<Vec<ParsedStatement>, CamtError>`, using quick-xml in streaming mode.

**Accepted input**
- Namespaces `urn:iso:std:iso:20022:tech:xsd:camt.053.001.02` up to `.001.13`. A document in any other namespace is `invalid_camt`.
- At most 10 MiB and 20,000 entries; anything larger is `file_too_large`.
- One or more `Stmt` per file.

**Per `Stmt`**
- `Id`.
- `Acct/Id/IBAN`, normalized with `kernel::iban::normalize_iban`.
- `FrToDt`.
- `Bal` with the codes `OPBD` (or `PRCD`) and `CLBD`. The sign comes from `CdtDbtInd`.

**Per `Ntry`**
- `Amt` with `@Ccy`, signed by `CdtDbtInd`.
- `BookgDt/Dt`, or `BookgDt/DtTm` cut to its date.
- `ValDt/Dt`.
- `AcctSvcrRef`.

**Transactions from an entry**
- Each `NtryDtls/TxDtls` becomes one transaction when an entry has more than one; their amounts come from `TxDtls/AmtDtls/TxAmt/Amt` or `TxDtls/Amt`.
- Otherwise the entry itself is the transaction.

**Per transaction**
- `Refs/EndToEndId`, dropping the literal `NOTPROVIDED`.
- `RmtInf/Ustrd` parts joined by single spaces and cut to 500 characters.
- `RmtInf/Strd/CdtrRefInf/Ref`.
- The counterparty is `RltdPties/Dbtr` plus `DbtrAcct` for a credit, and `Cdtr` plus `CdtrAcct` for a debit. The name comes from `Nm` (or `Pty/Nm` in .08 and later), the IBAN from `Id/IBAN`.

**Errors (`CamtError`)**
- `invalid_camt`, with a message that names the element.
- `unsupported_currency`: any amount or balance in a currency other than EUR.
- `balance_mismatch`: both balances are present, and opening plus the sum of the entries does not equal closing. When `TxDtls` are split, use the entry amounts.
- `inconsistent_entry`: the `TxDtls` amounts do not add up to the entry amount.

All are 400 errors. Never panic on malformed XML.

R3: Import (`commands.rs`), `ImportStatement`.

| Field | Value |
|---|---|
| NAME | `bank.import_statement` |
| PERMISSION | `InvoicesIssue` |
| Input | `{ xml_base64 }`. The HTTP route builds it from the raw body. |
| Output | `ImportedStatements { statements: Vec<StatementSummary> }` |
| `audit_input` | `{ sha256, bytes }` |
| `audit_subject` | `BankStatement`, the first statement |

`StatementSummary` holds id, account_iban, statement_ref, the dates, the balances, `transactions`, and `exact_matches` (the number of transactions with exactly one `exact` suggestion).

**Rules**
- Every statement in the file is inserted in one transaction.
- The same file again, or the same `(iban, statement_ref)`, is 409 `statement_already_imported`.

R4: Suggestions (`matcher.rs`, pure, plus `query.rs`).

`suggest(tx, open: &[OpenItem]) -> Vec<Suggestion>`. Each `Suggestion` holds `document_id`, `number`, `client_name`, `outstanding` and `rule`. Open items are the issued or imported **invoices** with outstanding ≠ 0. Credit notes are not open items, because `payments.record` only accepts invoices; credit-note refunds come in a later job, taken from `payments::receivables` logic or `documents::amounts_due`.

Rules, strongest first, and **deterministic**:

| Rule | When it applies |
|---|---|
| `exact` | The invoice number appears in the remittance or structured ref, **and** the amount equals the outstanding amount, sign included. |
| `reference` | The number appears, but the amount differs, with the same sign and `abs(amount) <= abs(outstanding)`. |
| `amount_and_name` | No number match. The amount equals the outstanding amount, and the normalized counterparty name equals the client name or contains it. |
| `amount_only` | The amount equals the outstanding amount of **exactly one** open item. |

**Normalizing**
- Number matching is case-insensitive and ignores spaces, `-`, `/` and `.`. A number only matches as a whole token, so `F-2026-0001` does not match `F-2026-00012`.
- Names are lower-cased, with legal forms removed (`bv`, `b.v.`, `vof`, `v.o.f.`, `nv`, `n.v.`, `holding`) and whitespace collapsed.

**Ordering and limits**
- Suggestions are sorted by rule, then by document number. At most 5 per transaction.
- A transaction is **auto-matchable** when it has exactly one `exact` suggestion and no other `exact` suggestion.
- Only unmatched transactions get suggestions.

R5: Matching (`matching.rs`).

**`match_transaction(db, actor, tenant, role, { transaction_id, allocations: [{ document_id, amount }] })`**
- Runs as one `commands::Batch`:
  - one `payments.record` per allocation, with `paid_on` as the booking date, `method = bank_transfer`, and `reference` as bank_ref, else end_to_end_id, else null;
  - then the command `LinkBankTransaction`: NAME `bank.match_transaction`, PERMISSION `InvoicesIssue`, subject `BankTransaction`. It inserts the `bank_matches` rows and sets the status to `matched`, plus `decided_by` and `decided_at`.
- **Allocations:** 1..20, each with the same sign as the transaction, summing exactly to the transaction amount. Otherwise 422 with field error `allocations` / `allocation_mismatch`.
- A transaction that is not `unmatched` is 409 `transaction_not_open`.

**`IgnoreTransaction`** (`bank.ignore_transaction`, `{ transaction_id, reason }`) is allowed only from unmatched.

**`unmatch_transaction`** (`{ transaction_id, reason }`)
- A Batch that voids every non-voided linked payment with `payments.void` and that reason.
- Then `ReopenTransaction` (`bank.reopen_transaction`) sets the status back to `unmatched` and clears the decision fields. The `bank_matches` rows stay, as history.
- From `ignored`, it only reopens. From `unmatched` it is 409.

**`auto_match(db, actor, tenant, role, statement_id)`**
- For each auto-matchable transaction of that statement, in position order, calls `match_transaction` with a single allocation for the full amount.
- Each transaction is its own Batch, so one failure does not undo the others.
- Returns `{ matched: [transaction_id], skipped: [{ transaction_id, code }] }`.
- This is a human action. It writes ordinary audit rows with actor human.

R6: Queries (`query.rs`).

**`list_statements`** returns the statements, newest first, each with transaction counts per status.

**`list_transactions`**
- Filters: `status`, `statement_id`, and `limit` / `offset` with the payments clamps.
- Sorted by booking date, then by position.
- Each item has every column, its `payment_ids`, its suggestions (R4) and `auto_matchable`.

R7: HTTP (`routes/bank.rs`).

All routes require `InvoicesIssue`.

| Method and path | Success |
|---|---|
| `POST /api/v1/bank/statements` | Raw body (`application/xml`, limit 10 MiB) → 201 `ImportedStatements` |
| `GET /api/v1/bank/statements` | 200 |
| `GET /api/v1/bank/transactions` | 200 page |
| `POST /api/v1/bank/transactions/{id}/match` | 200 transaction |
| `POST /api/v1/bank/transactions/{id}/ignore` | 200 |
| `POST /api/v1/bank/transactions/{id}/unmatch` | 200 |
| `POST /api/v1/bank/statements/{id}/auto-match` | 200 |

The routes use the existing CSRF and session pattern. The bank router gets its own body-limit group in `api/src/lib.rs`, as `rompslomp_xlsx` does, because the general router has a 1 MiB limit. The contract is regenerated with 7 more operations.

R8: Tests.

**Fixtures.** `bank/tests/support` builds CAMT.053 XML in code from fictional data, for both .001.02 and .001.08.

**`camt.rs`** covers:
- both versions;
- a batch entry with 3 `TxDtls`;
- debit counterparty selection;
- `NOTPROVIDED`;
- every error;
- E1.

**Other test files**
- `matcher.rs`: every rule, plus E2 and E3.
- `import.rs`: the import, its duplicates, and E4.
- `matching.rs`: matching, ignoring, unmatching and auto-matching, plus E5 and E6.
- `commands/tests/trail.rs`: the two new subject types.
- `api/tests/audit_trail_http.rs`: only the `SubjectType` contract assertion changes, to the 6 values.

**HTTP:** each route gives 200 or 201, 401, 403 for `member`, and 400, 404 or 409 where relevant.

## Edge cases

E1: Malformed XML. Truncated input, a wrong namespace, a missing `Amt`, an amount like `12,50`, or a file of 0 bytes is a clean `invalid_camt`, never a panic or a 500.

E2: Number boundaries. `F-2026-0001` matches the remittance `factuur f 2026 0001 dank` but not `F-2026-00012`. Two open invoices whose numbers both appear yield two `reference` or `exact` suggestions, and neither is auto-matchable.

E3: Credit-note refund (changed in v2). A debit of `-121.00` carrying a credit note's number gets **no** suggestion, is not auto-matchable, and stays unmatched. Credit-note refunds are a later job.

E4: Atomic import. A file with 2 statements where the second is `balance_mismatch` stores nothing.

E5: Split payment. One credit of `300.00` allocated as `100.00` plus `200.00` to two invoices creates two payments. Both invoices reach the correct paid status, and `bank_matches` holds 2 rows. An allocation sum of `299.99` is refused, and nothing is written.

E6: Unmatch round trip.
- Match, then unmatch: the payments are voided, the invoice is open again, and the transaction is `unmatched` with its 2 historic match rows.
- Matching again succeeds.
- `subject_trail(BankTransaction, id)` shows link, then reopen, then link.

## Deviations
None.
