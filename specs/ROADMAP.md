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
- **019 Autonomy policy.**
  - Each tool gets a trust level: propose only, auto-apply with notice, or autonomous.
  - Per-organization rules decide on auto-approval by amount, confidence, known counterparty and action type.
  - Finalize, send, pay and credit are never automatic by default.
  - Each proposal records how it was approved: auto_approved, pending_review or human_approved.
  - The AI never approves its own proposal.
  - Proposals have a deadline and escalation, because of the 10-day invoice rule in the NL e-invoicing bill.
- **020 Fiscal audit trail.**
  - Each proposal and command record carries the model and version, a source reference, the rationale and confidence, the approver, and the before and after values.
  - The trail is kept for 7 years and can be exported.
  - Prompts are not stored with personal data; only the decision and its basis are kept.
  - Immutability invariants are enforced and tested: issued is final, corrections go through a credit note, and numbers are assigned only at finalization, without gaps.
- **021 Bank statements.**
  - Import CAMT.053 idempotently.
  - Matching is deterministic first, on amount, payment reference and IBAN.
  - The AI proposes the remaining matches, with a rationale.
  - Exact matches are the first candidates for auto-apply under 019.
- **022 Outbox, domain events and idempotency keys.**
  - Events are written in the same transaction as the change, and delivered with retry and backoff.
  - Each logical intent has one client-supplied idempotency key, stored with its effect.
- **023 MCP server with scoped OAuth tokens.** This replaces the former separate API-keys job.
  - Read tools come first. Write tools always land as proposals under 019.
  - Tools can be switched on or off per scope.
  - The agent is its own principal, with limits and an audit identity.
- **024 Peppol send and receive.**
  - Behind a network abstraction, because the NL network is not yet chosen.
  - Belgium has required Peppol since 2026, and NL B2B e-invoicing is mandatory from 2030-07-01.
  - New invoice fields: buyer VAT id and payment identifier.
- **025 Mail.**
  - Send invoices and quotes, with the PDF and UBL attached, over SMTP via the outbox.
  - A send log per document.
  - Text drafted by the AI is marked as such (AI Act Art. 50).
- **026 Reminders.**
  - Dunning levels, with nl and en texts.
  - Reminders are proposals by default. Automatic sending happens only after an explicit opt-in.
  - The expected payment date may set the timing of a reminder, but is never a credit score for natural persons (AI Act Annex III 5(b)).
- **027 Document inbox.**
  - Purchase invoices and receipts arrive by email-in or upload.
  - Multimodal extraction tries a small model first and escalates when validation fails.
  - Deterministic checks: totals, VAT and IBAN mod-97.
  - The output is always a proposal.
- **028 AI eval set in CI.**
  - Golden invoices, bank lines and NL/EN commands, each with its expected proposal.
  - A published automation metric: the share of proposals approved without edits, and the corrections made afterwards.
- **029 Quote drafting as an AI command** (quote → invoice).
- **Auth 2027** (owner decision 2026-12-11: before real users; structural, no quick fixes):
  - **A1a (030a) Login throttling and client identity.** Per-device lockout using OWASP device cookies, so an attacker cannot lock out the real user. Limits per email+IP, per IP, and globally per email. A trusted-proxy setting for the real client IP. Automatic Argon2 rehash on login. A security event log for auth events.
  - **A1b (030b) Account security.** Change password, which ends the other sessions. A session and device overview with revoke and log out everywhere. Your own security events.
  - **A2 Two-factor authentication.** TOTP with recovery codes, plus step-up re-authentication for sensitive actions: IBAN or profile, autonomy policy, members, and tokens.
  - **A3 Passkeys (WebAuthn)** as the primary login, with the password as fallback.
  - **A4 Mail-based flows (after 025).** Email verification, password reset, an enumeration-safe sign-up, and new-login alerts.
  - **A5 Breached-password check** against an offline blocklist (NIST 800-63B). Passwords never leave the server.
  - **A6 OAuth 2.1 with PKCE** for MCP and integrations; this becomes part of 023.
- **Before the AI goes live (owner and compliance):**
  - a DPA with Anthropic, with EU processing and retention terms verified;
  - a DPIA;
  - data minimization in prompts;
  - Art. 50 disclosure in the chat;
  - a single source for today's date (Europe/Amsterdam) in the agent context.
- **Later:**
  - cash-flow forecast (after 018, 021 and 026);
  - Mollie payments;
  - hours;
  - accounting connectors;
  - mobile (Expo);
  - OIDC.
  - A stored payable amount on issued documents: issued documents are immutable, so their payable amount can be persisted once receivables need to scale past thousands of invoices.

> Research basis (2026-12-11): market and regulation study "Agents doen het werk, mensen tekenen af". It is kept outside the repo.
