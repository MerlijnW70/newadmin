# 014c: Issue Invoices and Send Quotes: Numbers, Dates, Frozen Seller and Buyer Snapshots, Quote Decisions

## Overview
This job turns a draft into a real document:

- **Issuing an invoice** checks that the invoice is legally complete, allocates the next invoice number (014b), sets the issue date and the due date, and **freezes** the seller and buyer details as snapshots. Changing the organization profile or the client later never changes an issued invoice. After issuing, the invoice is immutable; the 012a claim already refuses any change to a non-draft document with `not_editable`.
- **Sending a quote** works the same way. It uses the quote series, a validity period, and requires no IBAN.
- **Quote decisions.** A sent quote can be marked as accepted or declined.

Only these steps allocate numbers, in the same transaction as the status change. A failed issue therefore never consumes a number.

Credit notes and quote-to-invoice conversion come in 014d.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0012_issuing.sql
backend/crates/commands/src/command.rs
backend/crates/commands/src/execute.rs
backend/crates/commands/tests/commands.rs
backend/crates/documents/src/lib.rs
backend/crates/documents/src/header.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/query.rs
backend/crates/org/src/lib.rs
backend/crates/org/src/profile.rs
backend/crates/invoicing/Cargo.toml
backend/crates/invoicing/src/lib.rs
backend/crates/invoicing/src/rules.rs
backend/crates/invoicing/src/snapshot.rs
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/src/quote.rs
backend/crates/invoicing/tests/issue.rs
backend/crates/invoicing/tests/quote.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/issuing.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/issuing_http.rs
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

R1: Migration `0012_issuing.sql`.

**New columns on `documents`**

| Column | Type |
|---|---|
| `number` | `text NULL` |
| `issue_date` | `date NULL` |
| `due_date` | `date NULL` |
| `valid_until` | `date NULL` |
| `issued_at` | `timestamptz NULL` |
| `seller` | `jsonb NULL` |
| `buyer` | `jsonb NULL` |

**Status constraint**
- Replace the status check with `status IN ('draft','issued','sent','accepted','declined')`.
- Add the check `(kind = 'invoice' AND status IN ('draft','issued')) OR (kind = 'quote' AND status IN ('draft','sent','accepted','declined'))`.

**Draft/non-draft consistency check**
- A draft has a null `number`, `issue_date`, `seller` and `buyer`.
- A non-draft has all four set.

**Unique index**
- A unique index on `(organization_id, kind, number)` where `number IS NOT NULL`.

R2: Profile rules (`org/src/profile.rs`).
- Add `pub fn missing_for_quotes(profile) -> Vec<String>`. It is `missing_for_invoicing` without `iban`.
- Add a crate-public loader inside a caller's transaction, `load_profile(conn) -> AppResult<ValidProfile-like view>`, so `invoicing` can read the profile in its own transaction.
- Existing behaviour is unchanged.

R3: Documents crate.
- Make `header::claim` and `view::load_document` public through `lib.rs`, so that `invoicing` reuses them.
- Add a public `claim_status(conn, id, expected_version, required_status)` that refuses with:
  - `NotFound`, when there is no such document;
  - `stale_version`, when the version does not match;
  - `Conflict { code: "invalid_transition" }`, when the status does not match.
- **`Document` view.** It gains these fields, all `null` while the document is a draft:
  - `number`;
  - `issue_date`, `due_date` and `valid_until`, as ISO date strings;
  - `issued_at`, as an RFC 3339 string;
  - `seller`, a `SellerSnapshot`;
  - `buyer`, a `BuyerSnapshot`.
- **`DocumentSummary`.** It gains `number` and `issue_date`.
- **Snapshot schemas.** Both are named schemas, defined in `documents::model`:
  - `SellerSnapshot { legal_name, address { street, postal_code, city, country_code }, vat_number, coc_number, iban (display form, grouped by 4), bic, email, phone, website }`.
  - `BuyerSnapshot { name, kind, address {…}, vat_number, coc_number, email }`.

R4: Issue an invoice (`invoicing/src/issue.rs`, `rules.rs`, `snapshot.rs`).

The command `documents.issue` requires the permission **`InvoicesIssue`**: owners, admins and bookkeepers have it, members do not. Its input is `IssueInvoice { id, expected_version, issue_date: Option<String> }`.

All of the following happen in one transaction:
1. Claim the document as a **draft** with `expected_version` (012a `claim`).
2. The document must be an invoice. Otherwise return `Conflict { code: "invalid_transition" }`.
3. Resolve `issue_date`:
   - When it is omitted, use today in `Europe/Amsterdam`.
   - Parse it strictly with 014b `parse_date`.
   - A date later than today gives `issue_date` / `invalid_date`.
   - A date earlier than the latest `issue_date` of this organization's issued invoices gives `Conflict { code: "date_before_last_issued" }`. This keeps numbers and dates chronological.
4. Collect every blocking problem into **one** `AppError::Validation`:
   - `lines` / `empty_document` when there are no lines;
   - `client_id` / `client_archived`;
   - one field per missing profile item, named `profile.<field>` with code `required`;
   - `totals.payable` / `negative_total` when `payable` is below zero, because a negative invoice is a credit note (014d).
5. Allocate the number with `numbering::allocate(conn, tenant, "invoice", issue_date)`.
6. Set:
   - `status = 'issued'`;
   - `number`;
   - `issue_date`;
   - `due_date = issue_date + client.payment_term_days`, computed in SQL;
   - `issued_at = now()`;
   - the seller snapshot from the profile;
   - the buyer snapshot from the client.

It returns the full `Document` view. The audit records the input and the allocated number.

R5: Quotes (`invoicing/src/quote.rs`).

| Command | Permission | Input | Effect |
|---|---|---|---|
| `documents.send_quote` | `DocumentsWrite` | `SendQuote { id, expected_version, issue_date: Option<String>, valid_days: Option<u16> }` | As R4, with the differences listed below |
| `documents.accept_quote` | `DocumentsWrite` | `{ id, expected_version }` | from `sent` to `accepted` |
| `documents.decline_quote` | `DocumentsWrite` | `{ id, expected_version }` | from `sent` to `declined` |

`documents.send_quote` differs from R4 in these ways:
- It requires a **quote**.
- Profile checks use `missing_for_quotes`.
- The chronology check compares against the latest sent-or-later quote.
- The number comes from the `"quote"` series.
- `valid_days` must be between 1 and 365 and defaults to 30. An out-of-range value gives `valid_days` / `invalid_range`.
- It sets `status = 'sent'` and `valid_until = issue_date + valid_days`, and leaves `due_date` empty.
- `negative_total` does not apply to quotes.

`documents.accept_quote` and `documents.decline_quote`:
- They use `claim_status(…, "sent")`.
- Any other current status gives `invalid_transition`.

R6: Crate `invoicing`.
- Dependencies, all from the workspace: `kernel`, `db`, `commands`, `documents`, `numbering`, `org`, `sqlx`, `serde`, `serde_json` and `utoipa`.
- Add it as a workspace member and as a dependency of `api`.

R7: HTTP (`routes/issuing.rs`).

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| POST | `/api/v1/documents/{id}/issue` | `documents.issue` | `{ version, issue_date? }` | 200 `Document` |
| POST | `/api/v1/documents/{id}/send` | `documents.send_quote` | `{ version, issue_date?, valid_days? }` | 200 `Document` |
| POST | `/api/v1/documents/{id}/accept` | `documents.accept_quote` | `{ version }` | 200 `Document` |
| POST | `/api/v1/documents/{id}/decline` | `documents.decline_quote` | `{ version }` | 200 `Document` |

- All four are protected by CSRF and declare `session_cookie` and `csrf_header`.
- A malformed id gives `invalid_id`.
- Regenerate the contract and `schema.d.ts`. `contract.rs` lists 42 operations.

R9: Test data.
- Profiles in tests use an IBAN **built at runtime** with check digits, using the same approach as 014a's iban tests (add a small helper in the test file).
- No full IBAN literal may appear in any file.
- Tests use **explicit past issue dates**, such as `2026-03-02`. They never depend on today's date, except E3's "future date" case, which uses `2999-01-01`.

R8: Recording outcomes in the audit log (`commands`, v3).
- The `Command` trait gains a default method default **associated function** `fn audit_output(output: &Self::Output) -> Option<serde_json::Value> { None }`, called as `C::audit_output(&output)`. It takes no `self`, because `run(self)` consumes the command.
- `execute` calls it after a successful `run`. When it returns `Some(out)`, the recorded audit value is `{ "input": <audit_input>, "output": <out> }`. When it returns `None`, the recorded value stays exactly `audit_input`, so every existing command and test is unchanged.
- `documents.issue` and `documents.send_quote` implement it, returning `{ "number", "issue_date" }`.
- `commands/tests/commands.rs` gets tests showing that an output gives `{input, output}` and that `None` keeps the old shape. One combined test is fine.

## Edge cases

E1: Issuing.
- The setup is a complete profile, a client with `payment_term_days` 14, and a draft invoice with one line of 100.00 at 21%.
- Issuing it with `issue_date` `2026-03-02` gives:
  - `number` `F-2026-0001`;
  - `status` `issued`;
  - `due_date` `2026-03-16`;
  - payable `"121.00"`;
  - `seller.legal_name` and `buyer.name` filled in.
- A second invoice issued on `2026-03-02` gets `F-2026-0002`.

E2: An incomplete profile.
- The setup is a profile without an IBAN and without a KvK number, and a client that is archived.
- Issuing returns one 422 that lists `profile.iban`, `profile.coc_number` and `client_id` / `client_archived`.
- No number is consumed: after fixing the problems, the issue yields `F-2026-0001`.

E3: Refusals.
- An invoice without lines gives `empty_document`.
- `issue_date` `2999-01-01` gives `invalid_date`.
- After issuing on `2026-03-10`, issuing another invoice with `2026-03-09` gives `date_before_last_issued`.
- An invoice whose only line is a discount line of `-10.00` gives `negative_total`.

E4: Immutability.
- After issuing, `add_line`, `update_line`, `remove_line`, `move_line` and `update_header` all give `not_editable`.
- Issuing again gives `not_editable`.

E5: Frozen snapshots. After issuing:
- Renaming the client and changing the organization profile leaves `seller` and `buyer` unchanged.
- The issued view shows the IBAN grouped in blocks of 4.

E6: Permissions.
- A `member` gets `permission_denied` on `documents.issue`, but may send a quote.
- A `bookkeeper` may issue.
- A `readonly` user may do neither.

E7: Quotes.
- Sending a quote (profile without IBAN) with `valid_days` 14 on `2026-03-02` gives `O-2026-0001`, `valid_until` `2026-03-16` and `status` `sent`.
- Accepting it gives `accepted`.
- Declining an accepted quote gives `invalid_transition`.
- Sending an invoice through `send_quote` gives `invalid_transition`.
- `valid_days` 0 gives `invalid_range`.

E8: Concurrency.
- Ten draft invoices issued concurrently on the same date get exactly `F-2026-0001` through `F-2026-0010`, each once.
- A version race on the same document lets exactly one issue succeed. The other gets `stale_version`, and only one number is consumed.

E9: HTTP.
- Owner flow: create, add a line, then `POST …/issue` returns 200 with a number.
- `POST …/issue` without `x-csrf-token` returns 403 `csrf_failed`.
- A member's issue returns 403 `permission_denied`.
- `POST …/send` returns 200 for a quote.

## Deviations
None.
