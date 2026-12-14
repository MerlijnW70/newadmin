# NewAdmin: architecture plan

Status: draft v1 (2026-12-10). Based on the requirements below and on lessons from an earlier project.

## 1. Goals

| # | Requirement | What it means for the design |
|---|---|---|
| D1 | **Logic in a Rust backend** | All business rules (amounts, VAT, statuses, permissions) live in Rust. Clients compute nothing that matters. |
| D2 | **Design kept separate** | A new look never requires changing logic. Visual design lives in tokens and design components only. |
| D3 | **Web now, native mobile later** | Web and mobile share the API contract, the logic hooks and the tokens. Only the rendering differs per platform. |
| D4 | **AI-first, with the human in control** | Every action is available to the AI as a tool. The AI proposes, the human approves, and everything has a manual path. |
| D5 | **Modular** | Features (offers, invoices, bank, hours, ...) are modules that can be switched on and off per organization. |
| D6 | **External APIs** | One connector layer with OAuth, webhooks in and out, and retries. |
| D7 | **Scalable, multi-user** | Multiple organizations (tenants), multiple users per organization, roles, and stateless horizontal scaling. |

## 2. Improvements on the original plan

1. **A modular monolith, not microservices.** We ship one Rust binary with clear internal modules (crates) instead of separate services. Microservices bring network, deployment and consistency problems we don't need yet. Because the module boundaries are hard (crates with their own API), a module can later be split into its own service when there is a real reason.
2. **One "command" layer for UI, AI and integrations.** This is the core of AI-first. Every action is a typed command, such as `invoice.add_line` or `invoice.send`, with a schema. The web UI, the mobile app, the AI agent, external webhooks and an MCP server all call the same commands, so there is one place for validation, permissions and audit. In an earlier project, the AI had its own parallel path (`tweak-nl` and regexes), and that is exactly what we want to avoid.
3. **Contract-first API.** The OpenAPI spec is generated from the Rust types (`utoipa`). The TypeScript client for web and mobile is generated from that spec, so there are no hand-written API types that drift.
4. **Design = tokens + a component contract.** Logic lives in headless hooks, and look lives in "design" packages that implement the same contract. Switching designs means swapping a package or theme.
5. **Prepare for e-invoicing now.** The Netherlands will require B2B e-invoicing from 1 July 2030, in line with the EU ViDA directive. Peppol is widely expected but not yet confirmed as mandatory. Put UBL/Peppol in the invoice module from day one.

## 3. Overview

```
┌──────────── clients ─────────────┐     ┌────────── external ─────────┐
│ apps/web (React)  apps/mobile    │     │ Claude API · Mollie · bank  │
│        │   (Expo / RN, later)    │     │ Peppol access point · mail  │
│        └──── packages/logic ─────┤     └──────────────▲──────────────┘
│              packages/api-client │                    │ connectors
│   packages/design-* ◄─ tokens    │                    │
└──────────────┬───────────────────┘                    │
               │ HTTPS (OpenAPI/JSON) + SSE/WebSocket   │
┌──────────────▼────────────────────────────────────────┴───────────────┐
│ backend/ (Rust, Cargo workspace)                                       │
│  api (axum) ─► commands ─► modules: clients · documents · invoicing   │
│                  ▲          · banking · time · ...                     │
│   ai-agent ──────┘ (same commands as tools)      mcp-server ──┘        │
│  kernel: tenancy · auth/RBAC · audit · events(outbox) · money/VAT      │
│  worker (same binary, other role): jobs, webhooks, sync, AI tasks      │
└──────────────┬────────────────────────────────────────────────────────┘
          PostgreSQL (RLS per tenant) · object storage (PDF/UBL) · optional Redis
```

## 4. Backend (Rust)

**Stack**
- **Axum** (on tokio) for HTTP. It is the mainstream choice for new Rust APIs.
- **SQLx** for PostgreSQL. Queries are checked against the schema at compile time, and migrations live in the repo.
- **tower-http** for CORS, tracing and compression.
- **tracing + OpenTelemetry** for logs and metrics.
- **utoipa** to generate OpenAPI from the Rust types.
- **Jobs** run in a Postgres-based queue (`SELECT … FOR UPDATE SKIP LOCKED`, or a crate such as apalis), so no extra infrastructure is needed to start.

**Cargo workspace**

```
backend/
  crates/
    kernel/        # TenantId, UserId, Money, VatRate, errors, Command trait, audit, outbox
    auth/          # sessions/OIDC, roles, permissions per command
    db/            # pool, migrations, RLS helpers, test containers
    mod-clients/   # each module: domain + commands + queries + events + migrations
    mod-documents/ # quotes/invoices/credit notes, lines, tiers, discounts, totals
    mod-invoicing/ # numbering, sending, UBL/Peppol, PDF, reminders
    mod-banking/   # bank sync, matching
    mod-time/      # hours, unbilled → invoice
    ai/            # LLM gateway, agent loop, tool registry derived from commands, evals
    connectors/    # connector trait + per-provider implementations (Mollie, mail, ...)
    mail_transport/ # mail transport only: Mailer trait, OutgoingMail, SMTP, file and memory mailers
    mail/          # document mail: drafts, templates, send command, outbox sender; uses mail_transport
    api/           # axum router: mounts module routes, OpenAPI, SSE
    mcp/           # MCP server: exposes commands to external agents
  bin/newadmin.rs  # one binary: `serve`, `worker`, `migrate`
```

**Module contract.** Each module implements one `Module` trait. It registers:
- its commands, queries, event handlers, migrations and permissions;
- a feature flag, so the module can be switched on per organization.

New functionality is a new crate, not changes spread across the whole codebase.

**Account code depends on the transport, never on document mail.** `auth` sends its account mail through `mail_transport` and never depends on `mail`, so it does not pull in `documents`, `invoicing`, `pdf` or `einvoice`. `mail_transport` depends on no document crate (`db`, `commands`, `documents`, `invoicing`, `pdf`, `einvoice`, `org`, `outbox`); `backend/crates/mail_transport/tests/dependencies.rs` checks both rules.

**Commands**

```rust
#[derive(Deserialize, JsonSchema)]
struct AddLine { document_id: DocumentId, desc: String, qty: Decimal, unit: Unit, rate: Money, vat: VatRate }

impl Command for AddLine {
    const NAME: &'static str = "documents.add_line";
    const PERMISSION: Permission = Permission::DocumentsEdit;
    type Output = DocumentView;
    async fn run(self, ctx: &Ctx) -> Result<Self::Output> { /* validate, change, write event */ }
}
```

From this single definition:
- the HTTP endpoint is generated;
- the JSON schema doubles as the AI tool definition;
- the audit record is written automatically, with who, what, before/after, and whether the change was made by a human or the AI.

**Money and calculations.** Amounts are always stored in cents (`i64`), or as `rust_decimal` for quantities. VAT and rounding rules live in `kernel` and are tested with property tests. The client only displays the results.

## 5. Multi-tenant and multi-user

- **Data model.** `organizations` → `memberships (user, org, role)` → `users`. One user can belong to several organizations, for example a bookkeeper working for several clients.
- **Isolation.** All data shares tables, and every row has a `tenant_id`. PostgreSQL Row-Level Security enforces it: on every transaction the API runs `SET LOCAL app.tenant_id = …`, and the RLS policies filter on that value. A forgotten `WHERE` therefore cannot leak data. This scales to thousands of tenants. A very large customer can later be moved to their own database.
- **Roles and permissions.** Owner, admin, member, bookkeeper and read-only. Permissions are attached to each command (see §4), so the UI, the AI and the API check the same rule.
- **Collaborating live.** An SSE/WebSocket channel per document carries "document changed" events, so two users, or a user and the AI, see each other's changes.
- **Auth.** OIDC is the standard. Two options:
  - **(A)** A self-hosted IdP such as Zitadel or Keycloak. Organizations, SSO, MFA and passkeys come out of the box.
  - **(B)** Our own Rust auth: argon2 password hashes plus passkeys (`webauthn-rs`), with sessions in Postgres.

  **Recommendation: start with (B) for simplicity, behind an `auth` crate with a trait, so switching to OIDC (A) later is a small change.**
- **Scaling.** The API is stateless, so N instances can run behind a load balancer. Workers scale separately. Postgres gets read replicas when needed. Files go to S3-compatible storage (EU region).

## 6. AI-first

1. **Tool registry.** Every command with an `ai_exposed` flag is automatically a tool for the agent. Its JSON schema comes from the Rust type, so new functionality is immediately usable by the AI.
2. **Proposal → approval.** The agent does not apply mutations directly. It produces a **proposal**: a list of commands with a readable diff. The human approves it, edits it or rejects it, and only then are the commands executed. This matches the principle "AI-first with human control at every step". Read-only tools, such as searching or calculating, may run without approval.
3. **LLM gateway** (crate `ai`):
   - **Provider.** The Claude Messages API over HTTP (`reqwest`). There is no official Anthropic Rust SDK; only community crates exist, so we write a thin, owned client for messages, streaming and tool use.
   - **Default model.** `claude-opus-5-5` with adaptive thinking. Costs and tokens are logged per tenant.
   - **API key.** Read from an environment variable or a secret store, never from the client.
   - **Multiple providers.** The provider sits behind a trait, so a second provider can be added.
4. **Context.** The agent is given the open document, the client, the organization's preferences and memories, and a search over its own data. Postgres full-text search is the start; `pgvector` comes later for semantic search.
5. **Evals.** For each AI capability there is a set of example prompts plus the expected commands, run in CI against a recorded or mocked LLM. Without this, AI-first quietly gets worse.
6. **MCP server.** The same commands are offered over MCP, so external agents (Claude, a customer's own agent) can work in NewAdmin with the same permissions and approval flow.

## 7. Frontend: design separated from logic

```
packages/
  api-client/      # GENERATED from OpenAPI (openapi-typescript + a small fetch wrapper)
  logic/           # headless: TanStack Query hooks + state machines per screen
                   #   useDocumentEditor, useLineRow, useTierEditor, useProposal, ...
                   #   no JSX styling, no platform code → works in web AND React Native
  tokens/          # design tokens (JSON) → build → CSS variables (web) + TS object (native)
  design-web/      # web components (React + CSS Modules over the token CSS variables) that implement the contract
  design-native/   # later: React Native components, same contract
  i18n/            # translations (nl/en), shared
apps/
  web/             # thin shell: routing + picks the design package
  mobile/          # later: Expo app, uses logic + design-native
```

- **Contract.** Each screen part has a TypeScript props interface in `logic`, for example `LineRowView = { qty, unit, desc, rate, vat, amount, onChange…, errors }`. A design implements the component, and the hook supplies the props. A new design is a new package that implements the same interfaces.
- **Tokens.**
  - Every colour, font, spacing and radius is a token with a semantic name (`surface`, `text-muted`, `accent`, `danger`).
  - On the web they become CSS variables, so a theme switch is just different variable values. For React Native they become a TS object, because React Native does not support CSS variables.
  - Components never contain raw colours.
- **Web stack.** React + Vite + TanStack Router/Query, styled with CSS Modules over the token CSS variables. This needs no build plugin, uses the variables directly, and a test enforces the token-only rule. Expo would make a "universal" web app possible, but an admin web app on a large screen with many tables and editors is better and faster as real web. Logic and tokens are shared fully.
- **Mobile (later).** Expo/React Native in the same pnpm monorepo, using `logic`, `tokens`, `api-client` and `i18n`, with only `design-native` built new. Offline support comes later via a local cache in TanStack Query plus queued commands.

## 8. Integrations (external APIs)

- **The `Connector` trait.** Each connector provides:
  - `auth` (API key or OAuth2, with tokens stored encrypted per tenant);
  - `sync`, which pulls data into a job;
  - `actions`, which are commands;
  - `webhooks_in`, with signature checking.
- **Outbox pattern.** Every domain event is written in the same transaction as the change. The worker delivers it to outgoing webhooks and connectors, with retry and backoff, and the result is visible in an integration log.
- **Planned connectors.** Mollie (payments), bank data via PSD2, mail (SMTP/Postmark), Peppol access point, and accounting packages (Exact, Moneybird, e-Boekhouden) via export or API.
- **Public API.** The same OpenAPI with per-tenant API keys and scopes, so customers can connect things themselves.

## 9. Repository and tooling

```
newadmin/
  backend/            # Cargo workspace (§4)
  packages/ apps/     # pnpm workspace (§7)
  specs/              # requirements per feature (as in an earlier project, for Lightjob)
  docs/               # this document, ADRs (architecture decisions)
  infra/              # docker-compose (postgres, minio, mailpit), later deploy
```

- **Local.** `docker compose up` starts Postgres, MinIO and Mailpit, `cargo run -- serve` starts the backend, and `pnpm dev` starts the web app.
- **Quality.**
  - Rust: `cargo clippy -D warnings`, `cargo test`, and `sqlx prepare` for offline query checks.
  - TS: typecheck and vitest.
  - Contract check: CI fails if the OpenAPI changes without the client being regenerated.
- **Workflow.** Spec first, then a Lightjob job, then the gate, judge and merge, as in an earlier project.

## 10. What we take from an earlier project

Not the code, but:
- **Domain rules**: totals, VAT breakdown, tiers, discount lines, credit notes, payment terms, UBL.
- **The specs (23a–23y)** as a list of requirements.
- **UX lessons**: the document is always central, AI with approval, a ghost line, one-click tiers, no overlapping number fields, design consistency.

## 11. Phasing

| Phase | Contents | Result |
|---|---|---|
| 0 | Repo skeleton, docker-compose, CI, `kernel` + `db` + `auth`, generated api-client, tokens + an empty web shell | Log in, create an organization, invite users |
| 1 | `mod-clients` + `mod-documents` (quotes and invoices, lines, tiers, discount, totals) + web design v1 | Create and edit a document manually |
| 2 | `ai` crate: tool registry, proposal/approval, chat panel next to the document | AI fills in a document, human approves |
| 3 | `mod-invoicing`: numbering, PDF, sending, UBL, reminders | Real invoices out the door |
| 4 | Connectors: Mollie, bank, mail; outbox and webhooks | Payments and matching |
| 5 | Expo mobile app on the same logic and tokens | Native app |
| 6 | MCP server, public API, Peppol | External agents and integrations |

## 12. Decisions (owner, 2026-12-10)

1. **Location.** The project stays at `D:\newadmin`.
2. **Auth.** Our own auth, built in Rust (option B), behind the `auth` crate.
3. **Hosting.** EU. The provider is not yet chosen.
4. **Module order.** Clients, quotes and invoices come first. Bank and the other modules follow.
5. **Repository.** Local only for now, with no GitHub.

## 13. Build rules

- **Lightjob only.** All code is built through Lightjob jobs. Each job is small and scoped to one piece. A worker adds nothing beyond its spec: no extra features, no extra dependencies, no "while I was here" edits.
- **Security and error handling from job 1.** This includes:
  - one typed error type, mapped to JSON error responses with no internal details leaked;
  - security headers;
  - body size limits;
  - timeouts;
  - request IDs;
  - no `unwrap()` or `expect()` in non-test code;
  - secrets only from the environment.
- **Small files.** No Rust source file may exceed 500 lines. A file must be split before it reaches that, and a gate script enforces the limit.
- **Renaming is trivial.** The product name and slug live in **one place**: `app.toml` at the repo root. Crate names are neutral (`kernel`, `api`, `server`, ...). Environment variables use the neutral prefix `APP_`. No code, path or identifier contains the product name.

## Sources

- Axum as the default for new Rust APIs; Loco is Axum with batteries included: [encore.dev](https://encore.dev/articles/best-rust-web-frameworks), [loco.rs](https://loco.rs/docs/getting-started/axum-users/), [JetBrains](https://blog.jetbrains.com/rust/2026/07/23/axum-support-in-rustrover/)
- No official Anthropic Rust SDK, only community crates: [docs.rs anthropic-ai-sdk](https://docs.rs/crate/anthropic-ai-sdk), [docs.rs anthropic_rust](https://docs.rs/anthropic_rust)
- Dutch B2B e-invoicing from 1 July 2030 (ViDA), Peppol not yet confirmed as mandatory: [KPMG](https://kpmg.com/us/en/taxnewsflash/news/2026/09/netherlands-mandatory-e-invoicing-digital-reporting-proposed-b2b-transactions.html), [Sovos](https://sovos.com/regulatory-updates/global-vat/netherlands-confirms-plans-for-mandatory-e-invoicing-from-july-2030/), [Edicom](https://edicomgroup.com/blog/netherlands-electronic-invoicing-digital-reporting)
- Tokens and logic shared, rendering per platform; React Native has no CSS variables: [DEV: cross-platform tokens](https://dev.to/sophie_fa_6ed935b0601d76/cross-platform-design-tokens-getting-web-mobile-to-feel-like-one-product-2ibh), [zenn.dev theme package](https://zenn.dev/azuma317/articles/theme-package-cross-platform?locale=en), [Callstack pnpm monorepo](https://callstack.com/blog/react-native-monorepo-with-pnpm-workspaces)

## 14. Database access rules

- **Tenant data** is only read or written through `Db::tenant_tx(tenant)`. That transaction runs as the `app_tenant` role, with `app.tenant_id` set as a transaction-local setting, so Row-Level Security applies.
- **`Db::system_tx()`** bypasses Row-Level Security. Only cross-tenant system operations may use it: sign-up, creating an organization, and background jobs. A request handler that takes user input must never reach it unless that handler is explicitly authorized for it.
- **Retention.** Fiscal records are append-only and the app never deletes them; see the Retention section in `docs/operations.md`.
