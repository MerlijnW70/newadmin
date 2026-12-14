# 060: Mail transport is its own crate; the Peppol client lookup lives in the peppol crate

## Overview
Two dependency problems:

1. **Account mail pulls in the invoicing stack.** The `auth` crate needs only the mail transport (`Mailer`, `OutgoingMail`, `Mailbox`, `MailError`) to send account mail. It depends on the whole `mail` crate, which depends on `invoicing`, `documents`, `pdf`, `einvoice` and `org`. So a change in invoicing rebuilds authentication, and nothing stops account code from reaching into document mail.
2. **The Peppol client lookup lives in an HTTP route.** `api/src/routes/peppol.rs` decides a client's Peppol participant, calls the access point with a hard-coded 5-second timeout and turns the answer into a verdict. That is domain logic: an AI tool or the MCP server cannot reuse it without going through HTTP.

Structural fix:
1. A new crate `mail_transport` holds the transport and the message building. `mail` keeps the document mail (templates, drafts, send command, sender, query) and depends on `mail_transport`. `auth` depends on `mail_transport` only.
2. The lookup, its timeout and its verdict move to the `peppol` crate as one function. The route only extracts, checks the permission and serializes.

Not in this job: new AI tools or MCP tools, changes to the lookup's behaviour or response, receivables pagination (the roadmap keeps that for later), and any other crate moves.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- No re-exports that keep old paths alive: every user imports from the crate that owns the item.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/mail_transport/**
backend/crates/mail/**
backend/crates/auth/**
backend/crates/api/**
backend/crates/server/**
backend/crates/tools/**
backend/crates/reminders/**
backend/crates/peppol/**
backend/crates/config/**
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

R1: `mail_transport` crate (`backend/crates/mail_transport`), a workspace member with `[lints] workspace = true`.
- It takes over from `mail`: `mailer.rs` (the `Mailer` trait, `OutgoingMail`, `Mailbox`, `Attachment`, `Delivered`, `MailError`, `MailFuture`, `SharedMailer`, `DisabledMailer`, the `mailer(...)` constructor and the SMTP result codes), `smtp_mailer.rs`, `file_mailer.rs`, `memory_mailer.rs` and `message.rs`, with their tests.
- Its dependencies are limited to `kernel`, `config`, `lettre`, `tokio`, `uuid` or `sqlx` types already used there, and what those files need today; it must not depend on `db`, `commands`, `documents`, `invoicing`, `pdf`, `einvoice`, `org` or `outbox`.
- `mail` depends on `mail_transport` and no longer declares these items.

R2: Users.
- `auth` replaces its `mail` dependency with `mail_transport`.
- `api`, `server`, `tools` and `reminders` import transport items from `mail_transport` and document-mail items from `mail`; each keeps only the dependencies it uses.

R3: A dependency test (`backend/crates/mail_transport/tests/dependencies.rs` or a test in an existing architecture test, if one exists) reads `crates/auth/Cargo.toml` and `crates/mail_transport/Cargo.toml` and fails if `auth` depends on `mail`, or `mail_transport` on any crate listed in R1.

R4: Peppol client lookup (`peppol` crate, for example `peppol/src/lookup.rs`).
- `LOOKUP_TIMEOUT`, the `PeppolReachability` and `PeppolLookup` types, the verdict and the lookup itself move here: one public async function that takes the client's CoC and VAT numbers and an access point, and returns a `PeppolLookup`. Choosing the participant (`participant_for`) stays where it is today and is called from this function.
- The route `GET /api/v1/clients/{id}/peppol` loads the client, checks `ClientsRead` and calls that function. Its JSON and status codes are unchanged; the OpenAPI document is unchanged apart from schema locations, which must not change names.
- The verdict tests move with the verdict.

R5: `docs/ARCHITECTURE.md` describes the new crate and the rule "account code depends on the transport, never on document mail" in its crate overview.

## Edge cases
E1: `cargo tree -p auth` contains neither `invoicing`, `documents`, `pdf` nor `einvoice` (checked by R3 through the manifests).
E2: Every existing account-mail, document-mail and reminder test passes unchanged apart from import paths.
E3: The Peppol lookup for a client without CoC or VAT number gives `participant: null, reachability: "unknown"`; for a registered participant `reachable` with its document types; on an access point that does not answer within the timeout `unknown` (existing tests, moved where they test the moved code).
E4: `contract/openapi.json` is byte-for-byte unchanged after regeneration.

## Deviations
