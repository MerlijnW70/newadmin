# 055: Documents screen that hosts the lines editor

## Overview
The lines editor of 054 exists only as components and a hook. Signed-in users cannot reach it yet: after signing in they see a placeholder. This job adds the smallest working path from signing in to editing lines:

1. a documents list;
2. a "new quote" and a "new invoice" action that asks for a client;
3. the document screen that loads one document and hosts the `LinesEditor`.

The owner has designed only the body of the document screen (the lines editor). Everything else on these screens is deliberately plain and unstyled beyond what the existing tokens and primitives give: a heading, a table, a select and buttons. No new visual design is invented here; the owner will design the list, the header and the navigation later, and these screens will be restyled then.

The app has no router. A dependency for routing is not added; the app reads `window.location.pathname` as it already does for the consent and account-link screens, and navigates with the History API.

Not in this job: editing the document header (notes, discount, locale, buyer reference), creating clients, issuing, sending, converting, payments, search and filters, any styling beyond tokens and existing primitives.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only, emails at example.com.
- No raw colours, lengths or inline styles in design-web; tokens only.
- Every user-facing text is an i18n key in en and nl.
- Accessible as in 048: real links and buttons, labels for every control, focus moves to the new screen's heading on navigation, errors in the live region.

```lightjob-scope
apps/web/src/App.tsx
apps/web/src/DocumentsScreen.tsx
apps/web/src/DocumentScreen.tsx
apps/web/src/navigation.ts
apps/web/test/documents.test.tsx
apps/web/test/app.test.tsx
apps/web/test/consent.test.tsx
apps/web/test/locale.test.tsx
packages/i18n/test/i18n.test.ts
backend/crates/documents/src/model.rs
backend/crates/documents/src/query.rs
backend/crates/documents/tests/documents_list.rs
backend/crates/api/src/routes/meta.rs
backend/crates/api/tests/http.rs
backend/crates/api/tests/documents_http.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/logic/src/meta.ts
packages/logic/test/meta.test.tsx
apps/web/test/account-links.test.tsx
packages/logic/src/documents.ts
packages/logic/src/index.ts
packages/logic/test/documents.test.tsx
packages/design-web/src/shell/SignedIn.tsx
packages/design-web/src/shell/SignedIn.module.css
packages/design-web/src/documents/DocumentList.tsx
packages/design-web/src/documents/DocumentList.module.css
packages/design-web/src/documents/NewDocument.tsx
packages/design-web/src/documents/NewDocument.module.css
packages/design-web/src/documents/DocumentPage.tsx
packages/design-web/src/documents/DocumentPage.module.css
packages/design-web/src/index.ts
packages/design-web/test/documents.test.tsx
packages/design-web/test/shell.test.tsx
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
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

R1: Navigation (`apps/web/src/navigation.ts`).
- Paths: `/` and `/documents` show the list; `/documents/{id}` shows one document. Any other signed-in path shows the list. The consent and account-link paths keep working as now.
- `usePath()` gives the current path and re-renders on `popstate`; `navigate(path)` pushes a history entry and notifies. Links are real `<a href>` elements; a plain left click without modifier keys navigates in place, other clicks keep the browser's behaviour.
- After navigation, focus moves to the new screen's `h1`, which has `tabIndex={-1}`.

R2: Data (`logic/src/documents.ts`), on the existing api-client and react-query.
- `useDocumentList({ kind })`: `GET /api/v1/documents` with `limit`, following `next_cursor` with a "load more" action; `kind` is optional (all, quote, invoice).
- `useClientOptions()`: `GET /api/v1/clients` (not archived), all pages, sorted by name, for the client select.
- `useCreateDocument()`: `POST /api/v1/documents` with `kind` and `header: { client_id }`; on success it gives the new id.
- `useDocument(id)`: `GET /api/v1/documents/{id}`; a 404 gives a "not found" state, not an error screen.
- Errors use the existing error contract (`errorMessage`, field errors).

R3: List (`design-web/src/documents/DocumentList.tsx`).
- A plain table with the columns: number (or "Draft" when there is none), kind, client, status, issue date, amount (payable, in the document's currency). Each row's number links to `/documents/{id}`.
- A kind filter with three options (all, quotes, invoices), "load more" when there are more pages, and an empty state that points to the new-document actions.
- Amounts and dates use the `@app/i18n` formatting.

R4: New document (`design-web/src/documents/NewDocument.tsx`).
- Two actions on the list screen, "New quote" and "New invoice". Each opens an inline form with a client select (labelled, required) and a create button. On success the app navigates to the new document.
- With no clients, the form says so and creates nothing; creating clients is not in this job.

R5: Document screen (`design-web/src/documents/DocumentPage.tsx`, `apps/web/src/DocumentScreen.tsx`).
- Loads the document and shows: a back link to the list, an `h1` with the kind and number (or "Draft"), the client name and the status, then the `LinesEditor` with `useDocumentLines` on the loaded document and today's business date.
- The editor is mounted with the document id as `key`, so another document gets fresh editor state.
- Loading shows the existing `Splash`; not found shows a message and the back link.

R6: Shell. `SignedIn` takes the screen as `children` instead of the placeholder text; its header stays as it is. The `shell.signed_in` placeholder key is removed from en and nl.

R7: Texts (en / nl), under `documents.`, for every visible text and label: for example `documents.title` "Documents" / "Documenten", `documents.new_quote` "New quote" / "Nieuwe offerte", `documents.new_invoice` "New invoice" / "Nieuwe factuur", `documents.draft` "Draft" / "Concept", `documents.not_found` "This document does not exist." / "Dit document bestaat niet.". Kinds and statuses each get a key per value the backend sends.

R8: Tests.
- `logic/test/documents.test.tsx`: the hooks' requests, paging and the 404 state.
- `design-web/test/documents.test.tsx`: E1 to E4 at component level.
- `design-web/test/shell.test.tsx`: the shell renders its children instead of the placeholder.
- `apps/web/test/documents.test.tsx`: E5 to E7 through `App` with a mocked fetch.
- `apps/web/test/app.test.tsx`, `consent.test.tsx`, `locale.test.tsx` and `packages/i18n/test/i18n.test.ts`: every assertion on the removed `shell.signed_in` text now asserts the documents list heading (`documents.title`) instead, in the same locale.

R9: Server facts the screens need (v2). The client never hard-codes a currency or a time zone.
- `DocumentSummary` gets `currency` (the document's currency, as on `Document`); the list formats `payable` with it. The list query selects it; the documents list tests assert it.
- `GET /api/v1/meta` gets `business_time_zone`, the value of `kernel::date::BUSINESS_TZ`. `useAppMeta` exposes it. The document screen computes today's business date (YYYY-MM-DD) from the current time in that zone with `Intl.DateTimeFormat`; there is no time-zone literal in the TypeScript code.
- The contract and `schema.d.ts` are regenerated with the existing scripts.
- The client name on the document screen is `buyer.name` when the document has a buyer snapshot (issued), otherwise the name from `GET /api/v1/clients/{client_id}`, loaded by `useDocument`.
- Statuses and kinds have one key each for exactly the values the backend has: `documents.status.{draft,issued,sent,accepted,declined,imported}` and `documents.kind.{quote,invoice,credit_note}`.
- Existing app tests whose fake servers reject unknown routes serve an empty documents page and include `GET /api/v1/documents` in their expected requests; a query for "the" button is scoped to the banner.
- The shell keeps its own `h1`; the screen's `h1` gets focus after an in-app navigation, not on the first load.

## Edge cases

E1: List. Three documents (a draft quote, an issued invoice with number F-2026-0001, an imported invoice with number F-2025-0099) show three rows; the draft shows "Draft" and links to its id; amounts show in full in the document's currency.

E2: Filter and paging. Choosing "Invoices" requests `kind=invoice`; a response with `next_cursor` shows "load more", which requests the next page and appends it.

E3: New document. "New quote" with client "Voorbeeld BV" sends one create with kind quote and that client id, then navigates to the new id.

E4: No clients. The new-document form shows the no-clients message and its create button is disabled.

E5: Deep link. Opening `/documents/{id}` directly after sign-in loads that document and shows the editor; the browser's back button after navigating from the list returns to the list with focus on its `h1`.

E6: Not found. `/documents/{unknown id}` shows the not-found message and the back link; no error is thrown.

E7: Issued document. An issued invoice opens with the editor in the scan view and no write view, as in 054 E4.

## Deviations
None.
