# 008d: The Web App Shell: Vite + React, Session Gate, Real Login and Register in the Browser

## Overview
Jobs 008a to 008c are merged:
- `@app/tokens` provides the CSS variables.
- `@app/logic` provides session hooks and form contracts.
- `@app/i18n` provides nl and en.
- `@app/design-web` provides the accessible auth screens.

This job adds `apps/web`, the thin application shell described in ARCHITECTURE §7. It wires the layers together: client, provider, locale, the app name from `/api/v1/meta`, and a session gate. A user can then open the browser, register, sign in, see a signed-in placeholder screen and sign out against the real Rust backend.

The shell contains no styling and no business logic of its own. Everything visual comes from `design-web`, and all behaviour comes from `logic`.

It also fixes a gap left by 008c: the auth card has no width, because there is no size token. A `size` token group is added so the card gets a readable width without a raw value.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No comments, except the allowed `@ts-expect-error` assertions in tests and the generated-file header.
- No product name in code; it comes from `/api/v1/meta`.
- Pin every version exactly.

```lightjob-scope
pnpm-lock.yaml
packages/tokens/tokens.json
packages/tokens/scripts/generate.ts
packages/tokens/src/index.ts
packages/tokens/src/generated/tokens.css
packages/tokens/src/generated/tokens.ts
packages/tokens/test/tokens.test.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/i18n/test/i18n.test.ts
packages/design-web/src/index.ts
packages/design-web/src/auth/AuthLayout.module.css
packages/design-web/src/shell/SignedIn.tsx
packages/design-web/src/shell/SignedIn.module.css
packages/design-web/src/shell/Splash.tsx
packages/design-web/src/shell/Splash.module.css
packages/design-web/test/shell.test.tsx
packages/design-web/test/no-raw-values.test.ts
packages/logic/src/index.ts
packages/logic/src/meta.ts
packages/logic/test/meta.test.tsx
apps/web/package.json
apps/web/tsconfig.json
apps/web/vite.config.ts
apps/web/vitest.config.ts
apps/web/index.html
apps/web/src/main.tsx
apps/web/src/App.tsx
apps/web/src/AuthScreen.tsx
apps/web/src/env.ts
apps/web/test/app.test.tsx
README.md
.gitignore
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

R1: Size tokens.
- `tokens.json` gains a shared group `size` with:
  - `content-narrow`: `"26rem"`, for auth cards and dialogs;
  - `content`: `"72rem"`, for the main content.
- **Shared groups come from the source.** Today the generator has a hard-coded `SHARED_GROUPS` list, so a new group silently gets no CSS variables. Fix this at the root: every top-level group in `tokens.json` other than `color` is a shared group, in source order. Derive the `Source` type from that rule too, so a group with no CSS variables can no longer exist.
- **`cssVar` follows the same rule.** Its key map is derived from `tokens` for every shared group, and nested groups such as `font` are flattened as they are today. `size` therefore works with no special case, and so will any future group.
- Regenerate `tokens.css` and `tokens.ts` with `pnpm --filter @app/tokens generate`. Apart from the new `size` variables, the output must be byte-identical to before.
- `tokens.test.ts` E3 coverage extends to the `size` variables, and a test asserts `cssVar("size", "content-narrow")`.
- `AuthLayout.module.css` gives the card `width: 100%` and `max-width: var(--size-content-narrow)`.
- The design-web no-raw-values scanner accepts `var(--size-*)` as a token. That is the only change to the scanner.

R2: Meta (`logic/src/meta.ts`).
- `useAppMeta()` returns `{ name: string | undefined, version: string | undefined }` from `GET /api/v1/meta`, with the types taken from the generated schema.
- While loading or on error, both fields are `undefined`.
- `staleTime` is `Infinity`, because meta does not change while the app runs.
- Export it from `logic/src/index.ts`.

R3: Shell components (`design-web/src/shell`).
- **`Splash`** takes `{ label }`. It is a centred, token-styled loading state with `role="status"` and `aria-live="polite"`.
- **`SignedIn`** takes `{ appName, userName, organizationName, locale, onLogout, loggingOut }`. It renders:
  - a header showing the app name, the organization name and the user name;
  - a sign-out `Button` that is busy while `loggingOut` is true;
  - a main area with a localized "You are signed in" placeholder, at most `var(--size-content)` wide.
- **Styling** uses tokens only. The scanner covers these files.
- **Exports.** Both components are exported from `design-web/src/index.ts`.

R4: i18n keys. Add these keys to `en` and `nl`:
- `shell.loading`
- `shell.signed_in`
- `shell.sign_out`
- `shell.organization`
- `shell.user`
- `shell.app_name_fallback`, a neutral word such as "Admin" or "Administratie", used only until meta has loaded.

The key-parity typing from 008c keeps both locales in step, and `i18n.test.ts` covers the new keys.

R5: Package `@app/web` (`apps/web`).
- **Manifest.** `private`. Depends on `@app/api-client`, `@app/logic`, `@app/i18n`, `@app/design-web` and `@app/tokens` via `workspace:*`, plus `react`, `react-dom` and `@tanstack/react-query`. Dev dependencies are `vite`, `@vitejs/plugin-react` and the shared test stack. Everything is pinned exactly.
- **Scripts.**
  - `dev`: `vite`
  - `build`: `tsc --noEmit -p . && vite build`
  - `preview`: `vite preview`
  - `typecheck`: `tsc --noEmit -p .`
  - `test`: `vitest run --typecheck`
- **`vite.config.ts`.**
  - The dev server listens on `127.0.0.1:5173`.
  - It proxies `/api`, `/health` and `/ready` to the backend at `env.APP_BACKEND_URL`, which defaults to `http://127.0.0.1:8080`.
  - The browser therefore sees one origin. Cookies, `SameSite=Lax` and the CSRF header work exactly as in production, and no CORS is needed.
- **`env.ts`** reads `APP_BACKEND_URL` for the Vite config only. The browser bundle contains no backend URL; the client uses relative URLs.
- **`index.html`** has `lang` set dynamically by the app. It has no inline script and no inline style, so it stays compatible with a strict CSP later.

R6: Composition (`main.tsx`, `App.tsx`, `AuthScreen.tsx`).
- **`main.tsx`.**
  - Imports `@app/tokens/tokens.css`.
  - Creates the client with `createApiClient({ baseUrl: "" })`.
  - Picks the locale with `negotiateLocale(navigator.languages)` and sets `document.documentElement.lang`.
  - Renders `<ApiProvider><App locale/></ApiProvider>` in `StrictMode`.
- **`App`** uses `useSession()` and `useAppMeta()`.
  - `document.title` is set to the meta name once it is known.
  - `loading` renders `Splash`.
  - `anonymous` and `error` render `AuthScreen`. On `error`, `AuthScreen` also shows the localized `unavailable` form error through the login view.
  - `authenticated` renders `SignedIn`, with the organization looked up by `activeOrganizationId` and logout through `useLogout()`.
- **`AuthScreen`** holds a single piece of UI state: `mode`, which is `"login"` or `"register"`. It renders `LoginForm` or `RegisterForm` with the view from `useLoginForm()` or `useRegisterForm()`. Switching mode does not clear what the other form has already been given.
- **No styling in `apps/web`.** There are no `.css` files, and `style=` is not allowed.

R7: README. Add a short "Run locally" section:
1. `docker compose -f infra/docker-compose.yml up -d`
2. Copy `.env.example` to `.env`
3. `cargo run --manifest-path backend/Cargo.toml -p server`
4. `pnpm install`
5. `pnpm --filter @app/web dev`
6. Open `http://127.0.0.1:5173`

Commands only, with no product-specific claims.

R7b: `.gitignore` gains `dist/`, so build output is never committed.

R8: Tests.
- `logic/test/meta.test.tsx` covers E1.
- `design-web/test/shell.test.tsx` covers E2.
- `apps/web/test/app.test.tsx` covers E3 to E6, using a fake `fetch` injected through `createApiClient`. `App` therefore takes the client from the provider, never from a module singleton.

## Edge cases

E1: Meta returning `{name: "X", slug: "x", version: "1"}` gives `{name: "X", version: "1"}`, and a re-render makes no second request. A meta 500 gives `undefined` fields and never throws.
E2: `SignedIn` shows the app, organization and user names. Clicking sign-out calls `onLogout` once. With `loggingOut` set, the button is busy and disabled. `Splash` has `role="status"`.
E3: When the session returns 401, `App` shows the login form, with the meta name as its heading and as `document.title`. Clicking "create account" shows the register form, and switching back shows login.
E4: A full login flow:
1. The session returns 401.
2. The user types an email and a password and submits.
3. Login returns 200 with an account whose `active_organization_id` matches one of its organizations.
4. `SignedIn` shows that organization's name.
5. Sign-out posts to `/api/v1/auth/logout` with the `x-csrf-token` from a test-provided `getCsrfToken`.
6. The login form returns.
E5: When the session returns 503, the login form is shown with the localized `unavailable` message in an `role="alert"` element.
E6: `pnpm --filter @app/web run build` produces `apps/web/dist/index.html`. The built JS contains no `127.0.0.1:8080` and no product name from `app.toml`. A test reads `app.toml` and the dist files. The gate runs the build before the tests. A missing `dist` fails the test with the hint `run pnpm --filter @app/web run build first`; the test never skips silently.

## Deviations
None.
