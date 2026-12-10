# 014a: Organization Business Profile (Seller Details for Invoices), Shared Contact Validators, IBAN Check

## Overview
Under Dutch law (and EN 16931) an invoice must name the **seller**: legal name, address, VAT number, Chamber of Commerce (KvK) number and payment details. Today an organization only has a display name. This job adds an **organization business profile**. Issuing invoices (014b) will require it to be complete.

The profile needs the same validators that clients use (VAT number, KvK number, postal code, phone, email, country). Those validators live as private functions in `clients/src/validate.rs`, which is at 497 lines. Copying them would duplicate rules that must never diverge. This job therefore **moves them to `kernel::contact`** as public, pure functions. Clients and the profile then share one implementation, and the client tests must keep passing unchanged.

The job also adds an **IBAN validator**:
- format per country (length table);
- ISO 13616 mod-97 check;
- normalization to compact uppercase.

Test data rule: test files must not contain a full IBAN literal. Tests **build** IBANs at runtime from a made-up bank code plus computed check digits. Real account numbers never enter the repository, and the push-time secret scan stays meaningful.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.lock
backend/migrations/0010_organization_profile.sql
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/contact.rs
backend/crates/kernel/src/iban.rs
backend/crates/kernel/tests/contact.rs
backend/crates/clients/src/validate.rs
backend/crates/org/Cargo.toml
backend/crates/org/src/lib.rs
backend/crates/org/src/profile.rs
backend/crates/org/tests/profile.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/profile_http.rs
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

R1: `kernel::contact`. This is a move, not new behaviour. Public pure functions with exactly the current client behaviour:

| Function | Behaviour |
|---|---|
| `normalize_vat_number(&str) -> Option<String>` | uppercase; strip spaces, dots and hyphens; general shape check plus the stricter Dutch format |
| `normalize_coc_number(&str, dutch: bool) -> Option<String>` | |
| `normalize_postal_code(&str, dutch: bool) -> Option<String>` | the Dutch form is `1234 AB` |
| `normalize_phone(&str) -> Option<String>` | |
| `normalize_country(Option<&str>) -> Option<String>` | the default `NL` is a `pub const DEFAULT_COUNTRY` |

- Each function takes trimmed, non-empty input. Mapping empty input to `None` stays the caller's job.
- `clients/src/validate.rs` calls these functions and deletes its private copies. The client error codes, field names and every existing clients test stay unchanged.
- `kernel/tests/contact.rs` holds unit tests for every function, mirroring the client rules.

R2: `kernel::iban`.
- **Signature:** `normalize_iban(&str) -> Option<String>`.
- **Accepted input:** spaces are stripped and letters uppercased. The result must then be:
  - two letters for the country;
  - two check digits;
  - an alphanumeric BBAN.
- **Length:** the total length must match a per-country table. At minimum the table covers NL 18, BE 16, DE 22, FR 27, GB 22, IE 22, LU 20, ES 24, IT 27 and AT 20. Any other country is accepted at a length between 15 and 34.
- **Check:** the mod-97 check per ISO 13616 must equal 1. Compute it digit by digit, so it never overflows.
- **Display form:** `format_iban_display(&str) -> String` groups the compact form in blocks of 4, for display on documents.
- **Tests:**
  - A helper builds IBANs at runtime from a country, a made-up BBAN and computed check digits.
  - Positive and negative cases: a wrong check digit, wrong length, illegal characters, lowercase and spaced input.
  - No full IBAN literal may appear in any file.

R3: Migration `0010_organization_profile.sql`. It adds these columns to `organizations`, all nullable unless stated otherwise:

| Column | Definition |
|---|---|
| `legal_name` | `text CHECK (char_length(legal_name) BETWEEN 1 AND 200)` |
| `street` | `text CHECK (≤ 200)` |
| `postal_code` | `text CHECK (≤ 20)` |
| `city` | `text CHECK (≤ 100)` |
| `country_code` | `text NOT NULL DEFAULT 'NL' CHECK (country_code ~ '^[A-Z]{2}$')` |
| `vat_number` | `text` |
| `coc_number` | `text` |
| `iban` | `text` |
| `bic` | `text CHECK (bic ~ '^[A-Z0-9]{8}([A-Z0-9]{3})?$')` |
| `email` | `citext` |
| `phone` | `text CHECK (≤ 40)` |
| `website` | `text CHECK (≤ 200)` |
| `profile_version` | `integer NOT NULL DEFAULT 1` |

The existing grants and RLS cover these columns.

R4: Profile (`org/src/profile.rs`).

**Data shapes**
- `OrganizationProfile` holds:
  - `legal_name`;
  - `address { street, postal_code, city, country_code }`;
  - `vat_number`, `coc_number`, `iban`, `bic`, `email`, `phone`, `website`;
  - `version`;
  - `missing_for_invoicing: Vec<String>`.
- `ProfileInput` has the same nested shape with optional strings.

**Validation**
- All field errors are collected into one validation error.
- The same codes as for clients apply, plus `invalid_iban` and `invalid_bic`.
- `website` is trimmed. Empty means `None`. It must start with `https://` or `http://` and be at most 200 characters; otherwise the code is `invalid_url`.
- `bic` is uppercased with spaces stripped.

**`missing_for_invoicing`**
- It lists the field names, in a fixed order, that are required before an invoice can be issued. The required fields are:
  - `legal_name`
  - `address.street`
  - `address.postal_code`
  - `address.city`
  - `vat_number`
  - `coc_number`
  - `iban`
- An empty list means the profile is complete. 014b uses exactly this function.

**Command and query**
- The command `org.update_profile` (permission `OrgManage`) takes `UpdateProfile { expected_version, profile }` and does a full replace.
  - It claims `profile_version`, giving `stale_version` or `NotFound` as in 010.
  - The audit records the normalized input, including the IBAN, which only appears to people with `AuditRead`. Owners and admins already see it.
- `get_profile(db, tenant)` is a read.

R5: HTTP.

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| GET | `/api/v1/organization/profile` | `DocumentsRead` (every role, since the profile appears on documents) | none | 200 `OrganizationProfile` |
| PUT | `/api/v1/organization/profile` | `org.update_profile` | `{ version, profile }` | 200 `OrganizationProfile` |

- The PUT is protected by CSRF and declares `session_cookie` and `csrf_header`.
- The contract is regenerated, `contract.rs` lists 35 operations, and `schema.d.ts` is regenerated.

## Edge cases

E1: The moved validators behave exactly as before.
- Every existing clients test passes unchanged.
- `normalize_vat_number(" nl 1234.56.789.b01 ")` returns `NL123456789B01`.
- `normalize_postal_code("1234ab", true)` returns `1234 AB`.

E2: IBAN.
- A runtime-built valid Dutch IBAN in lowercase with spaces normalizes to compact uppercase and is accepted.
- Changing one check digit is rejected.
- A Dutch IBAN of 17 characters is rejected.
- A `$` in the BBAN is rejected.
- `format_iban_display` groups the result in blocks of 4.

E3: A new organization's profile has `legal_name` `null`, `country_code` `NL`, version 1, and `missing_for_invoicing` listing all 7 fields in order.

E4: A complete valid profile is accepted.
- `missing_for_invoicing` is empty and the version is 2.
- Sending it again with the old version returns `stale_version`.

E5: One PUT with `vat_number` `NL123`, an IBAN with a bad check digit, `bic` `ABC`, `website` `ftp://x` and KvK `123` (country NL) returns one 422 listing all five fields.

E6: Permissions.
- A `member` gets `permission_denied` on the PUT, but can GET the profile.
- `readonly` can GET.
- Tenant B never sees tenant A's profile.

E7: Over HTTP:
- GET returns 200 for an owner.
- PUT without `x-csrf-token` returns 403 `csrf_failed`.
- A valid PUT returns 200 with the normalized values. For example, a postal code typed as `1234ab` comes back as `1234 AB`.

## Deviations
None.
