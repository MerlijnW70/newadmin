# Job roadmap

Each line is one small Lightjob job. Specs are written just in time, one or two ahead, so each one can learn from the previous merge. The order is fixed: a job may only rely on jobs above it.

## Phase 0: foundation (backend)
- **001 Backend skeleton.** Cargo workspace; the `kernel` error type; `config` with the app identity from `app.toml`; `api` with health and meta endpoints, security headers, request IDs, a body limit, a timeout, and JSON errors; the `server` binary; the file-size gate.
- **002 Database.** docker-compose Postgres; the `db` crate (pool, migrations, test harness); the readiness endpoint checks the database.
- **003 Tenancy.** Tables for organizations, users and memberships; Row-Level Security policies; a tenant-scoped transaction helper.
- **004 Auth core.** Argon2id passwords, server-side sessions (hashed tokens), CSRF tokens, login throttling in Postgres, sign-up and login functions. No HTTP yet.
- **004b Auth HTTP.** Register, login, logout, session and switch-organization endpoints; secure cookies; CSRF check; current-session extractors.
- **005 Commands, roles and audit.** The `Command` trait; per-command permissions; roles (owner, admin, member, bookkeeper, read-only); an audit log with actor (human or AI).
- **006 Members.** Invite a user to an organization, change roles, remove members.
- **007 Contract.** OpenAPI generated from the Rust types (utoipa); a generated TypeScript `api-client`; a CI check that the two stay in sync.

## Phase 0: foundation (web)
- **008 Web shell.** pnpm workspace with `tokens` (CSS variables), `logic` (headless hooks), `design-web` and `apps/web`; the name read from `/api/v1/meta`; a login screen.

## Phase 1: clients, quotes and invoices

> **Owner requirement (2026-12-10): Dutch and English everywhere.** The backend returns stable codes only. Every code a user can see (errors, field errors, statuses, units, VAT categories) gets an `nl` and an `en` entry in `@app/i18n`, in the same job that adds the client-side handling. The existing key-parity test enforces that both languages are complete.

> **Owner decision (2026-12-10): backend first.** The owner has their own design preference for the UI. Backend modules, the contract and the headless logic come first. UI jobs (011, 013, 017) are deferred until the owner gives a design direction. Until then, UI is built only where a flow must be verified, and kept minimal.

- **009 Money and VAT.** In `kernel`: cents, quantities, VAT rates, rounding, line and document totals, with property tests.
- **010 Clients module.** Backend: CRUD, contacts, VAT and KvK fields, tenant-scoped.
- **010b Language preferences (backend).** A per-user UI language, a per-organization default language, and a per-client **document language**, so a quote or invoice to an English-speaking client is in English while the user works in Dutch. The owner has English-speaking clients, so this comes **before 012**. Values are validated against the supported locale list, which is shared with `@app/i18n`.
- **011 Clients UI.** *Deferred (owner design).* Logic hooks first; the screens follow the owner's design.
- **012 Documents module.** Backend: quotes and invoices, lines, units, tiers, optional lines, discount lines, and totals via 009.
- **013 Document editor UI.** *Deferred (owner design).* Document-centred editor: ghost line, tiers, details.
- **014 Invoicing.** Numbering per organization, issuing, credit notes, quote-to-invoice conversion.
- **014e Import (owner request, 2026-12-10).** Bring over **clients, existing invoices and existing quotes** from another bookkeeping package.
  - **Flow:** upload, then **dry run with a preview and per-row errors**, then commit. Never a blind write.
  - **Clients:** column mapping, normalization through the shared validators, and duplicate detection on VAT number, KvK number and email.
  - **Historic documents:** kept with their **original numbers, dates, lines and totals**, as read-only status `imported`. They never pass through the numbering series. The counter is moved beyond the highest imported number of the current period, so a new number can never collide.
  - **Repeatable:** each record carries an external id, so re-running an import never duplicates.
  - **Sources:** the owner currently uses **Rompslomp (rompslomp.nl)**, so a ready-made Rompslomp mapping (export format or API) comes first. CSV/Excel follow as the generic path. The AI proposes the column mapping, and a human confirms it (AI-first with a manual path).
- **015 Output.** PDF and UBL 2.1 generation.
- **016 AI layer.** Tool registry generated from commands; proposal and approval flow; Claude gateway.
- **017 AI in the editor.** *Deferred (owner design).* Proposal panel next to the document.

## Phase 2: bank and more

> **Owner instruction (2026-12-11): keep building the backend along this plan.** UI stays deferred.

- **018 Payments.**
  - Record and void payments on issued or imported invoices.
  - A payment status per invoice: open, partial, settled or overpaid, plus overdue.
  - A receivables overview.
  - New AI tools for these.
- **019 Bank statements.**
  - Import CAMT.053 (the standard Dutch bank export) idempotently.
  - Rules match transactions to open invoices on reference, number and amount.
  - The AI proposes matches as 016b proposals, and a human approves them.
- **020 Outbox and domain events.** Events are written in the same transaction as the change, and a worker delivers them with retry and backoff.
- **021 Mail.** Send invoices and quotes, with the PDF and UBL attached, over SMTP via the outbox. A send log per document.
- **022 Reminders.** Dunning levels per organization, reminder texts in nl and en, and AI-drafted reminders as proposals.
- **023 MCP server.** The same tools and approval flow, offered over MCP.
- **024 Public API keys.** Per-tenant keys and scopes on the same OpenAPI.
- **Later:**
  - Mollie payments;
  - hours;
  - a Peppol access point;
  - accounting connectors;
  - mobile (Expo);
  - OIDC.
  - A stored payable amount on issued documents: issued documents are immutable, so their payable amount can be persisted once receivables need to scale past thousands of invoices.
