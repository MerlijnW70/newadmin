# 063: A client has contact persons, and mail goes to the right one

## Overview
The owner's design (`design/client-detail.html`, tab Contactpersonen; `design/clients.html`) gives a client several contact persons. Each contact has their own email address and one or more roles: main contact, invoices, quotes, reminders.

Today a client has one `email` column. Documents and reminders always go to that address, and a reminder for a client without it is refused.

Structural fix:
- a `client_contacts` table with tenant RLS;
- commands to add, change and remove contacts, available as tools;
- one recipient resolver that the mail draft and the reminders both use;
- client search that also finds a client by a contact's name or email.

The client's own `email` stays, as the general invoice address and the last fallback.

Not in this job:
- branches (vestigingen), the client number, and per-client totals (later specs);
- any UI;
- changing how a sent mail stores its recipients (it already keeps `to` and `cc` per mail, which is the snapshot).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No `unwrap`, `expect` or `panic` outside tests, and no `#[allow]`.
- No product name in code, tests, commits or notes.
- Fictional test data only, @example.com addresses.
- Every new user-facing code gets nl and en texts.

```lightjob-scope
backend/Cargo.lock
backend/migrations/**
backend/crates/clients/**
backend/crates/mail/**
backend/crates/reminders/**
backend/crates/tools/**
backend/crates/api/**
backend/crates/importer/**
backend/crates/rompslomp/tests/mock.rs
backend/crates/auth/tests/security.rs
contract/openapi.json
packages/api-client/**
packages/i18n/src/messages/**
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

R1: Table. A new migration creates `client_contacts` with these columns:
- `id` (uuid);
- `organization_id`;
- `client_id`, referencing clients;
- `name` (1–200);
- `job_title` (≤100, null);
- `email` (citext, null);
- `phone` (≤40, null);
- `is_primary`;
- `receives_invoices`, `receives_quotes`, `receives_reminders` (bool, default false);
- `created_at`, `updated_at`, `version`;
- an insertion `seq`, as in `0050_insertion_sequence.sql`.

Rules for the table:
- At most one primary contact per client, through a partial unique index.
- A check makes any `receives_*` flag require an email.
- RLS is enabled and forced with the same tenant policy as `clients`.
- Grants to `app_tenant` are SELECT, INSERT, UPDATE and DELETE.

R2: Model and validation. The `clients` crate gets `Contact`, `ContactInput` and `ValidContact`, and validates them with the existing contact validators: email, phone and lengths. A role flag on a contact without an email is refused with a new code `contact_role_needs_email`.

R3: Commands, each in the audit log like the client commands:
- `AddContact { client_id, input }`. Refused on an archived client with the existing `already_archived`. The first contact of a client becomes primary automatically.
- `UpdateContact { id, expected_version, input }`.
- `RemoveContact { id, expected_version }`. Removing the primary contact while other contacts exist is refused with a new code `primary_contact_required`. Removing the only contact is allowed.
- `MakePrimaryContact { id, expected_version }`. Moves the flag in one transaction.

All four take the permissions the client write commands take. Each is registered in `tools/src/registry.rs` as a write tool needing approval, with a description in the style of the existing ones.

R4: Reads.
- `list_contacts(client_id)` returns the client's contacts, primary first, then by `seq`.
- `Client` gets a `contacts` field on `get_client`. `list_clients` does not get it, so list pages stay small.
- HTTP routes sit under `/clients/{id}/contacts`, following the client routes. The read tool `ContactsList` is in the registry.
- The OpenAPI contract and the generated api-client are regenerated.

R5: Recipients. One function in the `clients` crate, `recipients(conn, client_id, purpose)`, where `purpose` is an enum `Invoice | Quote | Reminder`. It returns the deduplicated `to` list, in contact order:
- Invoice: the contacts with `receives_invoices`; otherwise the client's `email`.
- Quote: the contacts with `receives_quotes`; otherwise the primary contact's email; otherwise the Invoice result.
- Reminder: the contacts with `receives_reminders`; otherwise the Invoice result.

Both callers use it:
- `mail::query::draft_for` picks the purpose from the document kind: invoice and credit note use Invoice, quote uses Quote.
- `reminders::send::compose` uses Reminder. `NO_RECIPIENT` is refused only when the list is empty.

R6: Search. `list_clients` with `q` also matches a client when one of its contacts' `name` or `email` matches, through an `EXISTS` subquery. Each client appears once, and the paging order is unchanged.

R7: Importer. Imports keep writing the client `email` only and create no contacts. Existing tests stay green.

## Edge cases
E1: Two concurrent `MakePrimaryContact` calls on different contacts of one client leave exactly one primary contact. The unique index and the transaction ensure it, and a test covers it.
E2: A contact in another tenant is invisible: get, update and remove answer NotFound, and the RLS test pattern of the clients tests is reused.
E3: A client with no contacts and no email: the mail draft has an empty `to`, and the reminder is refused with `NO_RECIPIENT`, as today.
E4: The same address on two contacts with the same role appears once in `to`.
E5: Clearing the email of a contact that has a role is refused with `contact_role_needs_email`, not with a database error.

## Deviations
