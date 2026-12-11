# 023d: OAuth consent screen (minimal web)

## Overview
023c sends the browser to `<origin>/oauth/consent?request=<id>`. This job builds that page in the web app, as plainly as possible. The owner designs the real UI later, so there are no new visual patterns: only the existing primitives (`Button`, `TextField`, `FormError`), the `AuthLayout` and design tokens.

The page lets a signed-in user:
- see which app is asking;
- pick the organization it may work in;
- see the tools it will get;
- approve or deny.

If the session is too old for the decision (`reauth_required`), the page asks for the password inline and retries. The dev server also proxies the OAuth protocol paths to the backend, so the complete flow works on `http://localhost:5180`.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- Every user-facing text has NL and EN keys.
- Fictional data only.
- No new dependencies and no router library.

```lightjob-scope
apps/web/src/App.tsx
apps/web/src/ConsentScreen.tsx
apps/web/vite.config.ts
apps/web/test/app.test.tsx
apps/web/test/consent.test.tsx
apps/web/test/vite-config.test.ts
packages/logic/src/index.ts
packages/logic/src/consent.ts
packages/logic/test/consent.test.tsx
packages/design-web/src/index.ts
packages/design-web/src/consent/ConsentForm.tsx
packages/design-web/src/consent/ConsentForm.module.css
packages/design-web/test/consent.test.tsx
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

R1: Dev proxy (`apps/web/vite.config.ts`).
- `PROXIED_PATHS` becomes `["/api", "/health", "/ready", "/.well-known", "/oauth/authorize", "/oauth/register", "/oauth/token", "/oauth/revoke", "/mcp"]`, in that order.
- `/oauth/consent` is NOT proxied, because the web app serves it.
- `vite-config.test.ts` asserts the exact proxy map.

R2: Routing (`App.tsx`). No router library.
- When `window.location.pathname` is `/oauth/consent`:
  - **Authenticated:** render `ConsentScreen` with the `request` query parameter.
  - **Anonymous:** the existing `AuthScreen`. After signing in, the same URL shows the consent screen without a reload, because the session query updates.
  - **Missing or empty `request`:** show the consent screen's expired state.
- Every other path behaves exactly as before.

R3: Logic (`packages/logic/src/consent.ts`). Export `useOauthConsent(requestId, options: { navigate(url: string): void })`, which returns `ConsentView`:

| Field | Meaning |
|---|---|
| `status` | `"loading" \| "ready" \| "expired" \| "error" \| "done"` |
| `clientName` | the client's name |
| `redirectHost` | the redirect host |
| `scopes` | the requested scopes |
| `organizations` | `{ id, name, role, tools: string[] }[]`, as `ConsentOrganization` in the contract |
| `selectedOrganizationId` | the chosen organization |
| `selectOrganization(id)` | changes the choice |
| `needsPassword` | whether the password field is shown |
| `password` / `setPassword` | the password value |
| `formError` | an error code, or undefined |
| `submitting` | whether a request is running |
| `approve()` / `deny()` | send the decision |

Behaviour:
- It loads `GET /api/v1/oauth/requests/{id}` through the api-client. A 410 sets `expired`; any other failure sets `error`.
- The default organization is the session's active one, if it is in the list, or else the first one.
- `approve()` posts `{ approve: true, organization_id }` and `deny()` posts `{ approve: false }`. On success: status `done`, then `navigate(redirect_to)`.
- On 403 `reauth_required`: set `needsPassword` and remember the pending decision. The next `approve()` or `deny()` first posts `POST /api/v1/account/reauth { password }`, then retries the decision.
  - A reauth failure sets `formError` to its code and keeps `needsPassword`.
- A 410 on the decision sets `expired`.
- The password is cleared after every attempt, and never stored outside the hook's state.

R4: View (`design-web/src/consent/ConsentForm.tsx`). A pure component taking `{ view: ConsentView, locale, appName }`, inside `AuthLayout`. It shows:
- the title, the client name (as text, never as HTML), and the redirect host;
- one line per requested scope, using `consent.scope.tools_read` and `consent.scope.tools_propose`;
- a native `<select>` for the organization, only when there is more than one organization; otherwise the organization's name as text;
- the tool names for the selected organization, as `<code>` text, or `consent.no_tools` when there are none;
- a password `TextField` with `consent.reauth_hint` when `needsPassword` is set;
- `FormError` for `formError`;
- buttons `consent.approve` and `consent.deny`, disabled while submitting.

States:
- **expired:** only `consent.expired` with `consent.expired_hint`, and no buttons.
- **done:** `consent.redirecting`.
- **loading:** the existing `Splash`.

The CSS module uses only tokens, as the `no-raw-values` test enforces.

R5: Glue (`apps/web/src/ConsentScreen.tsx`). It wires `useOauthConsent` to `ConsentForm`, with `navigate = (url) => window.location.assign(url)`.

R6: i18n. Add NL and EN keys:
- `consent.title`, `consent.client`, `consent.redirect_host`;
- `consent.scope.tools_read`, `consent.scope.tools_propose`;
- `consent.organization`, `consent.tools`, `consent.no_tools`;
- `consent.approve`, `consent.deny`;
- `consent.reauth_hint`;
- `consent.expired`, `consent.expired_hint`;
- `consent.redirecting`;
- `consent.no_organization` (E3).

The Dutch is natural, uses "je", and calls the client an "app".

R7: Tests.

| File | Covers |
|---|---|
| `logic/test/consent.test.tsx` | load, 410 → expired, default organization (active, or first), approve navigates to `redirect_to`, deny navigates, the reauth path (403 → password → reauth → retry → navigate), reauth failure keeps the password field, the password is cleared |
| `design-web/test/consent.test.tsx` | each status renders its texts in NL and EN, a single organization shows no select, buttons are disabled while submitting, the client name is rendered as text (`<b>x</b>` shows literally) |
| `apps/web/test/consent.test.tsx` and `app.test.tsx` | the path routing from R2, including anonymous → AuthScreen and the missing `request` parameter |

All tests use fictional names, for example "Example Agent" and `https://client.example.com/cb`.

## Edge cases

E1: Expired between load and decision. A decision that gets 410 shows the expired state and does not navigate.

E2: Double click. While submitting, a second `approve()` or `deny()` is ignored.

E3: No organizations. If the list is empty, approve is disabled and `consent.no_organization` is shown. Add that key (NL and EN) too.

## Deviations
None.
