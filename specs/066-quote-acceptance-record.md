# 066: Record what the client accepted on a quote

## Overview
Accepting a quote today only changes its status from `sent` to `accepted` (`documents.accept_quote`, `crates/invoicing/src/quote.rs`). Nothing records who accepted it, when, or what they chose. A quote can have:
- lines with quantity tiers, where the client picks a quantity (`tiers`, `tier_mode`);
- optional lines, which the client takes or leaves.

Those choices exist only as one-off input to `documents.convert_quote` (`include_optional`, `quantities`). So the acceptance proves nothing, and whoever converts the quote has to repeat the client's choices by hand.

The owner approved a design (`design/body.html`, the accept dialog). Before agreeing, the client sees what they chose: lines, tiers, options and totals. They enter their name and agree, and from then on nothing can change. This job builds the backend half of that:
- an immutable acceptance record per quote, holding the signer, the time, the channel, the chosen tier quantities and optional lines, and the totals that follow from them;
- accepting validates the choices with the same rules as converting;
- converting uses the recorded choices by default;
- the document read model shows the acceptance.

Acceptance still happens through the existing, logged-in route, done by the user on the client's behalf (channel `manual`). The channel field already allows `portal` for a later job.

Not in this job:
- a public link, portal or any unauthenticated route;
- e-mail to the client;
- PDF changes;
- the web UI.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines; split modules where needed. `crates/documents/src/header.rs` and `lines.rs` are near the limit, so put new code in new files.
- No comments in Rust.
- No `unwrap`, `expect` or `panic` outside tests, and no `#[allow]`.
- No product name in code, tests, commits or notes.
- Fictional test data only, with `@example.com` addresses.
- No external APIs.
- Every new user-facing error code gets an `error.<code>` key in both `packages/i18n/src/messages/nl.ts` and `en.ts`. Codes no screen shows go in `tools/error-codes-internal.txt`.

```lightjob-scope
backend/migrations/**
backend/crates/invoicing/**
backend/crates/documents/**
backend/crates/commands/**
backend/crates/tools/**
backend/crates/api/**
backend/crates/pdf/tests/**
backend/crates/mail/tests/**
backend/crates/bank/tests/**
backend/crates/einvoice/tests/support/ubl_documents.rs
backend/crates/evals/cases/quote/quote-en-convert-accepted.json
contract/**
packages/api-client/**
packages/i18n/src/messages/**
tools/error-codes-internal.txt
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

R1: Table. Add migration `0059_quote_acceptances.sql` with table `quote_acceptances`:
- `document_id uuid PRIMARY KEY REFERENCES documents(id)`, so there is at most one acceptance per quote;
- `tenant_id`, with RLS enabled and forced, a `_tenant` policy and a grant to `app_tenant`, following the existing pattern (e.g. `0009_line_extras.sql`);
- `signer_name text NOT NULL`, trimmed, 1–200 characters (CHECK);
- `signer_email text NULL`;
- `channel text NOT NULL CHECK (channel IN ('manual','portal'))`;
- `accepted_at timestamptz NOT NULL DEFAULT now()`;
- `recorded_by uuid NULL`, the user who recorded it (null for a later portal acceptance);
- `included_optional jsonb NOT NULL`, an array of line ids;
- `quantities jsonb NOT NULL`, an array of `{line_id, quantity}`;
- `totals jsonb NOT NULL`, with net, VAT and gross of the accepted selection, in the same shape as the document's frozen totals.

R2: Immutable. The migration adds a trigger so a `quote_acceptances` row can never be updated or deleted; any attempt raises an error. Insert is allowed only when the document is a quote whose status in the same transaction is `accepted`.

R3: Accept input. `AcceptQuote` gets these fields; the route body for `POST /api/v1/documents/{id}/accept` and the AI/MCP tool schema follow, since they share the command:
- `signer_name: String`, required. Trimmed; empty gives `signer_name_required`, more than 200 characters gives `signer_name_too_long`.
- `signer_email: Option<String>`. If present it must be a valid e-mail address, otherwise `signer_email_invalid`.
- `include_optional: Option<Vec<Uuid>>` and `quantities: Option<Vec<QuantityChoice>>`, with exactly the meaning and validation they have in `ConvertQuote` (`crates/invoicing/src/choice.rs`; errors `unknown_line`, `quantity_not_offered`, `package_quantity_not_a_tier`). Reuse that code; do not copy it.
  - `include_optional` omitted means no optional lines.
  - `quantities` omitted means every tiered line at its quoted quantity, or for package mode its quoted tier.
- `allow_expired: Option<bool>`. Accepting a quote whose `valid_until` lies before today's date is refused with `quote_expired` (409) unless `allow_expired` is true.

R4: Accept behaviour. In one transaction:
1. claim the quote as `sent` (as today);
2. validate the choices (R3);
3. compute the totals of the accepted selection with the same calculation the invoice from the conversion would get;
4. set the status to `accepted`;
5. insert the `quote_acceptances` row with channel `manual` and `recorded_by` set to the acting user.

A failure in any step leaves the quote `sent` and writes no row. Declining is unchanged.

R5: Audit and event.
- `AcceptQuote::audit_input` records the signer name, signer e-mail, chosen optional lines and quantities.
- The `quote.accepted` event payload adds `accepted_at`, `channel` and the gross total of the accepted selection, keeping `document_id` and `number`.

R6: Read model. `Document` (as returned by `GET /api/v1/documents/{id}` and the command outputs) gets `acceptance: Option<QuoteAcceptance>`, holding `signer_name`, `signer_email`, `channel`, `accepted_at`, `recorded_by`, `included_optional`, `quantities` and `totals`. It is `None` for every document without an acceptance row, including quotes accepted before this job. The OpenAPI contract and the generated API client are regenerated.

R7: Convert uses the acceptance. In `ConvertQuote`, when the quote has an acceptance row:
- if `include_optional` and `quantities` are both omitted, the recorded choices are used;
- if either is given and differs from the recorded choice, the request is refused with `choices_differ_from_acceptance` (409);
- if they equal the recorded choice, conversion proceeds.

Quotes accepted without a row keep today's behaviour. The resulting invoice's totals equal the acceptance `totals`.

R8: Codes. Add the new codes:
- `signer_name_required`
- `signer_name_too_long`
- `signer_email_invalid`
- `quote_expired`
- `choices_differ_from_acceptance`

Each gets nl and en texts, written plainly with no explanation of internals. For example, nl `quote_expired`: "Deze offerte is verlopen." and nl `choices_differ_from_acceptance`: "Dit wijkt af van wat de klant heeft geaccepteerd."

R9: Existing tests. Existing tests that build an `AcceptQuote` or a `Document` value (for example `crates/invoicing/tests/quote.rs` and tests in `crates/pdf`, `crates/mail` and `crates/bank`) may be changed only to supply the new fields (`signer_name`, `acceptance: None`, and so on). Their assertions stay as they are. Field names such as `tier_mode`, `valid_until` and `document_id` are not renamed.

## Tests
- **Domain** (`crates/invoicing/tests/`): accepting without choices records no options and the quoted quantities. Each of these is recorded and gives the correct totals:
  - an optional line included;
  - a unit-mode tier start chosen;
  - a package tier chosen.

  Each invalid choice gives its error and leaves the quote `sent` with no row. Signer validation, expiry refusal and `allow_expired` work. A second accept gives `invalid_transition`.
- **Immutability:** a direct SQL `UPDATE` or `DELETE` on `quote_acceptances` fails. An insert for a quote that is not accepted fails.
- **Convert:**
  - without choices it uses the recorded ones, and the invoice totals equal the acceptance totals;
  - differing choices give `choices_differ_from_acceptance`;
  - equal choices succeed;
  - a quote accepted without a row converts as before.
- **HTTP** (`crates/api/tests/issuing_http.rs` or a new `quote_acceptance_http.rs`):
  - the accept route with a body returns the document with `acceptance` filled;
  - `GET` shows it;
  - the audit entry for the document holds the signer;
  - the tenant isolation test shows another tenant cannot read the row.
- The tool-name test still passes; update the tool description only if needed.

## Edge cases
- A quote with no tiered or optional lines: the acceptance has empty arrays, and its totals equal the quote totals.
- Duplicate line ids in `include_optional` or `quantities` are refused with the existing errors, or deduplicated if that is what `ConvertQuote` does today. Follow the existing behaviour.
- `valid_until` absent: never expired.
- Signer name with surrounding spaces is stored trimmed.

## Deviations
None yet.
