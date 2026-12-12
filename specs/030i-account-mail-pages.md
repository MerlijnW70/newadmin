# 030i: Account mail pages (minimal web)

## Overview
030h sends links to `/verify-email#token=…` and `/reset-password#token=…`. This job adds those two pages, a "forgot password" request on the login screen, and a "verify your email" notice with a resend button for signed-in users who have not verified yet.

As before, it is minimal: only existing primitives, `AuthLayout` and tokens, because the owner designs the real UI later. There is no router library; routing is by `window.location.pathname`, as for the consent screen.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- NL and EN for every text.
- Fictional data only.
- No new dependencies.

```lightjob-scope
apps/web/src/App.tsx
apps/web/src/AuthScreen.tsx
apps/web/src/AccountLinkScreen.tsx
apps/web/test/app.test.tsx
apps/web/test/account-links.test.tsx
packages/logic/src/index.ts
packages/logic/src/fragment.ts
packages/logic/src/verify_email.ts
packages/logic/src/password_reset.ts
packages/logic/src/session.ts
packages/logic/src/register.ts
packages/logic/test/session.test.tsx
packages/logic/test/login.test.tsx
packages/logic/test/fragment.test.ts
packages/logic/test/verify_email.test.tsx
packages/logic/test/password_reset.test.tsx
packages/design-web/src/index.ts
packages/design-web/src/auth/LoginForm.tsx
packages/design-web/src/auth/Form.module.css
packages/design-web/test/helpers.tsx
packages/design-web/src/auth/ResetRequestForm.tsx
packages/design-web/src/auth/ResetConfirmForm.tsx
packages/design-web/src/auth/VerifyEmailResult.tsx
packages/design-web/src/shell/SignedIn.tsx
packages/design-web/src/shell/VerifyNotice.tsx
packages/design-web/src/shell/VerifyNotice.module.css
packages/design-web/test/login.test.tsx
packages/design-web/test/shell.test.tsx
packages/design-web/test/account-mail.test.tsx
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

R1: Token from the fragment (`logic/src/fragment.ts`).
- `takeFragmentToken(location, history)` reads `token` from `location.hash`.
- It then removes the hash at once with `history.replaceState`, keeping the path and query, so the token stays out of the address bar, history and any later `Referer`.
- It returns the token, or `undefined` when the token is missing or empty.
- It is a pure function of its arguments, so it can be tested without a browser.

R2: Routing (`App.tsx`). These paths work whatever the session state; signed-in users go to them too.

| Path | Screen |
|---|---|
| `/verify-email` | the verify result screen |
| `/reset-password` | the reset confirm screen |

`AccountLinkScreen.tsx` holds both. Every other path behaves as before, and the consent route is unchanged.

R3: Verify email (`logic/src/verify_email.ts`, `VerifyEmailResult.tsx`).
- `useVerifyEmail(token)` posts `/api/v1/auth/verify-email` once, also under StrictMode double effects, through a ref guard.
- Its status is `verifying`, `verified`, `invalid` or `error`:
  - 204 is `verified`;
  - 400 `token_invalid`, or a missing token, is `invalid`;
  - anything else is `error`.
- On `verified` it refreshes the session query, if there is a session.
- The view shows a title and the text for each status.
- A "continue" button navigates to `/`, through the injected `navigate`, as in 023d.

R4: Reset request (login screen).
- `LoginForm` gets a "Forgot password?" link button. It switches `AuthScreen` to `ResetRequestForm`, which has one email field.
- `usePasswordResetRequest` posts `/api/v1/auth/password-reset`.
- Every outcome except a network failure shows the same sent state, `reset.request.sent`, which says that if an account exists, a link was sent. This includes 202 and any 4xx, so the UI never reveals whether the account exists.
- A network failure shows `error.unavailable`.
- A "back to sign in" button returns to the login form.

R5: Reset confirm (`password_reset.ts`, `ResetConfirmForm.tsx`).
- `usePasswordResetConfirm(token)` takes a new password and a repeat field.
- Client-side checks:
  - empty → `required`;
  - mismatch → `reset.password_mismatch`, a new key;
  - length → the existing `password_length` rule.
- It posts `/api/v1/auth/password-reset/confirm`:
  - 204 shows the done state, `reset.confirm.done`, with a "sign in" button that navigates to `/`;
  - 400 `token_invalid` shows the invalid state, with a button to request a new link (the R4 form);
  - 422 field errors map onto the password field with their existing codes (030g);
  - 429 shows `error.rate_limited`;
  - 503 shows `error.unavailable`.
- The password values are cleared after every submit.

R6: Verify notice (`VerifyNotice.tsx`, in `SignedIn`).
- When the session's `email_verified` is false, `SignedIn` shows a notice, `verify.notice`, with a "resend" button.
- `useResendVerification` posts `/api/v1/account/verify-email/resend`:
  - 202 → `verify.notice.sent`, and the button is disabled;
  - 409 `email_already_verified` refreshes the session, and the notice disappears;
  - 429 → `error.rate_limited`;
  - 503 → `error.unavailable`.
- The CSS module uses only tokens.

R6b: Session and shared rules.
- `SessionSource` gains an optional `email_verified`, and the authenticated state gains `emailVerified: boolean | undefined`. The notice shows only when it is exactly `false`.
- After `useWriteSession` writes a session from a login or register response, which has no verified flag, the session query is invalidated. The real value then arrives from `/auth/session` right away.
- `useSwitchOrganization` writes without invalidating. In `logic/test/login.test.tsx`, the fake session route returns a session after login, and the expected requests gain the refetch.
- `register.ts` exports `passwordError`, so the reset form reuses the 12–128 rule.
- The reset request form runs the existing `emailError` check before sending.
- `Form.module.css` gains one `.text` rule using tokens, for result paragraphs. `design-web/test/helpers.tsx` gains the `onForgotPassword` prop.
- The verify `error` state uses `error.unavailable`. The done state's sign-in button uses `auth.login.submit`.

R7: i18n. Add NL and EN for every new text:
- `verify.title`, `verify.verifying`, `verify.verified`, `verify.invalid`, `verify.continue`;
- `verify.notice`, `verify.notice.resend`, `verify.notice.sent`;
- `reset.request.title`, `reset.request.submit`, `reset.request.sent`;
- `auth.login.forgot_password`, `auth.back_to_login`;
- `reset.confirm.title`, `reset.confirm.submit`, `reset.confirm.done`, `reset.confirm.invalid`, `reset.request_new_link`;
- `field.new_password`, `field.repeat_password`;
- `reset.password_mismatch`.

Dutch uses "je".

R8: Tests.

| File | Covers |
|---|---|
| `logic/test/fragment.test.ts` | the token is read and the hash cleared; missing or empty token; the query is preserved |
| `logic/test/verify_email.test.tsx` | each status; one POST under double effect |
| `logic/test/password_reset.test.tsx` | the request shows the same state for 202 and 404/422; client checks; each confirm outcome; the values are cleared |
| `design-web/test/account-mail.test.tsx` and the updated `login.test.tsx` and `shell.test.tsx` | each state in NL and EN; the notice only when unverified; buttons disabled while submitting |
| `apps/web/test/account-links.test.tsx` and `app.test.tsx` | the R2 routes signed in and signed out; the fragment is removed from the URL after load |

## Edge cases

E1: Opening an already used link shows the invalid state, never an error page.

E2: Signed in as someone else. `/verify-email` still verifies the token's own user, as the backend decides. The page refreshes the session, and the notice reflects the signed-in user.

E3: No token in the URL. Both pages show the invalid state without calling the API.

## Deviations
None.
