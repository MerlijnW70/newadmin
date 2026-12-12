# 048: The web app is accessible, uses the saved language, and is served with strict headers

## Overview
A frontend audit found accessibility, language and serving gaps:

- **M2:** the input border colour `border-strong` on `surface-raised` has 2.56:1 contrast in light mode; WCAG 1.4.11 asks 3:1 for the boundaries of controls. The contrast test only checks text pairs.
- **M3:** a busy `Button` sets `disabled`, so the focused submit button drops keyboard focus to `<body>` on every submit.
- **M4:** client-side validation errors are neither announced nor focused.
- **M5:** the language is fixed once from `navigator.languages`; the user's saved locale and the organization's default are never used.
- **M9:** the OAuth consent page and the rest of the app are served without `frame-ancestors`, CSP or referrer policy in production, because there is no defined way to serve the built app. A consent screen that can be framed invites clickjacking.
- **L6:** the page title is an `h2` under an app-name `h1`, `document.title` never changes, `index.html` has no `lang`, email fields autocapitalize, the consent buttons Approve and Deny look the same, and focus is not moved to a password field that appears for re-authentication.
- **L9:** `formatMoney` assumes two decimals for every currency.
- **L10:** 33 i18n keys for backend enums (statuses, levels, origins) are unused and not tied to their enums, so they can drift.

Structural fix:
- Contrast pairs for **non-text** UI are part of the token test, so any future token set, including the owner's own design, must meet them.
- One focus rule for busy controls and failed submits.
- The locale comes from the session, with a clear order of preference.
- **The server serves the built web app itself**, from one origin with the API, with strict security headers on every app response. This is the production layout; development keeps the Vite server.
- Every i18n key family for a backend enum is tested against that enum in the contract.

The owner's own design comes later as tokens. This job does **not** restructure tokens or primitives beyond the fixes listed.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Every user-facing text in en and nl. Components use only design tokens.

```lightjob-scope
packages/tokens/tokens.json
packages/tokens/src/generated/tokens.css
packages/tokens/src/generated/tokens.ts
packages/tokens/test/contrast.test.ts
packages/design-web/src/primitives/Button.tsx
packages/design-web/src/primitives/Button.module.css
packages/design-web/src/primitives/TextField.tsx
packages/design-web/src/auth/AuthLayout.tsx
packages/design-web/src/auth/AuthLayout.module.css
packages/design-web/src/auth/LoginForm.tsx
packages/design-web/src/auth/RegisterForm.tsx
packages/design-web/src/auth/ResetConfirmForm.tsx
packages/design-web/src/auth/ResetRequestForm.tsx
packages/design-web/src/consent/ConsentForm.tsx
packages/design-web/src/consent/ConsentForm.module.css
packages/design-web/src/shell/VerifyNotice.tsx
packages/design-web/src/focus.ts
packages/design-web/src/index.ts
packages/design-web/test/primitives.test.tsx
packages/design-web/test/focus.test.tsx
packages/design-web/test/consent.test.tsx
packages/design-web/test/login.test.tsx
packages/design-web/test/register.test.tsx
packages/logic/src/form.ts
packages/logic/src/locale.ts
packages/logic/src/session.ts
packages/logic/src/index.ts
packages/logic/test/locale.test.tsx
packages/logic/test/session.test.tsx
packages/i18n/src/format.ts
packages/i18n/src/index.ts
packages/i18n/test/format.test.ts
packages/i18n/test/enum-keys.test.ts
apps/web/index.html
apps/web/src/main.tsx
apps/web/src/App.tsx
apps/web/src/AuthScreen.tsx
apps/web/src/ConsentScreen.tsx
apps/web/test/app.test.tsx
backend/Cargo.toml
backend/Cargo.lock
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/web_app.rs
backend/crates/api/tests/web_app_http.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/settings_tests.rs
backend/crates/config/src/web.rs
backend/crates/config/src/lib.rs
backend/crates/config/tests/web.rs
docs/operations.md
docs/development.md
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

R1: Non-text contrast (`tokens`).
- `contrast.test.ts` gets a list of non-text pairs that must reach 3:1 in both themes: the input border on the raised and the base surface, the focus ring on both surfaces, and every border role used as a control boundary.
- It also checks the text pairs that components actually use and that are not yet listed: danger text on the sunken and the raised surface, accent on the raised surface.
- Change token values only as much as needed to pass, keeping hue. Regenerate `tokens.css` and `tokens.ts` with the existing script.

R2: Focus keeps its place (`Button.tsx`, `focus.ts`).
- A busy `Button` stays focusable: it gets `aria-disabled="true"` and `aria-busy="true"`, ignores activation while busy, and keeps native `disabled` only for its `disabled` prop.
- `VerifyNotice` uses the same rule after its mail is sent.
- After a failed submit with field errors, focus moves to the first invalid field in DOM order. One helper in `focus.ts`, used by every form in `design-web`.
- Field error text is linked with `aria-describedby` (keep what exists) and the form error area is a polite live region.

R3: Saved language (`logic/src/locale.ts`, `main.tsx`, `App.tsx`).
- The locale is derived in logic: the signed-in user's locale, else the active organization's default locale, else the browser's negotiated locale, else the default.
- It is reactive: a change of session or organization updates the rendered texts and `document.documentElement.lang` without a reload.
- `index.html` has `lang` set to the default locale, so it is valid before scripts run.

R4: Headings, titles and fields (L6).
- `AuthLayout` renders the screen title as the only `h1`; the app name is not a heading.
- Each screen sets `document.title` to `<screen title> · <app name>`, with the app name from the existing identity source.
- Email fields have `autoCapitalize="none"`, `autoCorrect="off"` and `spellCheck={false}`.
- `Button` gets `variant: "primary" | "secondary"`; consent Deny uses `secondary`.
- When the consent form asks for re-authentication, focus moves to its password field.

R5: Money formatting (L9).
- `formatMoney` takes the minor-unit count from `Intl.NumberFormat(locale, { style: "currency", currency }).resolvedOptions().maximumFractionDigits` instead of assuming 2. Its tests cover EUR and a zero-decimal currency.

R6: Enum key families (L10).
- `i18n/test/enum-keys.test.ts` checks, for every key family that names backend enum values (security events, Peppol statuses, inbox statuses and field sources, mail statuses, reminder statuses and levels, proposal origins, price-check states, AI metrics bases), that its keys equal the enum's values in `contract/openapi.json`, in both languages. Where the contract has no enum for a family, ask before adding one; do not delete keys.

R7: The server serves the web app (`api/src/web_app.rs`, `config/src/web.rs`).
- Setting `web.dist_dir` (optional path; environment variable in the existing naming style). When set, the API router also serves that directory:
  - existing files under it with their content type, `Cache-Control: public, max-age=31536000, immutable` for files under `assets/`, and `no-cache` for the rest;
  - any other `GET` that is not under `/api/`, `/mcp`, `/oauth/` server endpoints or `/.well-known/` returns `index.html` with `no-cache`, so client-side routes work;
  - paths are resolved safely: no `..`, no absolute paths, no symlink escape.
- Every web-app response carries: `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`, and `Permissions-Policy` denying camera, microphone and geolocation. The built app must work under that CSP (no inline scripts or styles in `index.html`); check the Vite build output.
- When `web.dist_dir` is not set, nothing changes.
- `config/src/settings.rs` is at its limit: move its inline tests to `settings_tests.rs` first, and add the web settings in `config/src/web.rs`.
- `docs/operations.md`: how production serves the app (build `apps/web`, point `web.dist_dir` at `apps/web/dist`). `docs/development.md` (create it if needed): development keeps `pnpm dev`.

R8: Tests.
- Token, primitive, focus, locale, format and enum-key tests as above.
- `api/tests/web_app_http.rs` (new): E3 to E5 against a temporary directory with a small fake build.
- `config/tests/web.rs` (new): the setting parses, and an unset value means no serving.

## Edge cases

E1: Busy focus. Submitting the login form keeps focus on the submit button while busy; a second activation while busy does nothing.

E2: Language. A user whose saved locale is `nl` sees Dutch even with an English browser; signing out falls back to the browser language; switching to an organization whose default is `en` while the user has no saved locale switches to English.

E3: App shell. `GET /` and `GET /oauth/consent` return `index.html` with every security header; `GET /assets/app-abc123.js` returns the file with the immutable cache header.

E4: API untouched. `GET /api/v1/unknown` still returns the API's JSON 404, never `index.html`.

E5: Traversal. `GET /assets/../../secret.txt` and an encoded variant never return a file outside `web.dist_dir`.

## Deviations
None.
