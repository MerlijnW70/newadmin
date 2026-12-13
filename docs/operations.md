# Operations

## Locked-out user

When a user cannot sign in and the reset mail does not reach them, an operator can issue a reset link on the server:

```sh
server reset-password <email>
```

The command uses the normal settings (`APP_DATABASE_URL` and `APP_PUBLIC_ORIGIN`), does not run migrations and never asks for or prints a password. It prints the reset link and its expiry time in UTC (ISO 8601) on stdout. An unknown or archived address prints `no account for that address` and exits with code 1.

- The link expires after the reset TTL of 30 minutes. Issuing a new link invalidates the previous one.
- Once the user sets a new password through the link, all of the user's sessions and trusted devices are ended.
- The reset does not remove two-factor authentication: the next sign-in still asks for the second factor.
- The issue is recorded in the user's security log as a reset link issued by an administrator.
- Pass the link on to the user through a trusted channel, never through the mailbox that may be compromised.

## Retention

Dutch tax law requires keeping the administration for 7 years. The database enforces this for every role, the owning role included:

- Fiscal records are append-only for 7 years: the audit log, documents, payments, bank statements, transactions and matches, received inbox documents, Peppol transmissions, mail records, import runs and reminders. Their foreign keys to organizations and users restrict deletes instead of cascading, and guards refuse the updates and deletes that would change the record.
- Offboarding an organization means archiving it, never deleting it. The tenant role has no right to delete organizations or users.
- Removing data after the retention period is a deliberate operator task that needs a reviewed migration, never an app feature.

## AI budget

Every organization has a daily budget of AI tokens: the input plus output tokens of all model calls recorded in `ai_usage` since midnight Europe/Amsterdam.

- Set it with `APP_AI_DAILY_TOKEN_BUDGET`, a whole number of at least 1. The default is `2000000`.
- The budget is checked before every model call: each round of a chat, reconcile or quote-drafting turn, and each inbox extraction call.
- At or over the budget the request is refused with HTTP 429 and code `ai_budget_exhausted`, and no model is called. A turn that reaches the budget after a round records that round's usage, stops, and creates no proposal.
- The budget resets at midnight Europe/Amsterdam. The eval CLI (`server eval`) is not subject to the budget.

## Serving the web app

In production the server serves the built web app itself, from the same origin as the API:

1. Build the app: `pnpm install --frozen-lockfile` and `pnpm --filter @app/web run build`. This writes `apps/web/dist`.
2. Point `APP_WEB_DIST_DIR` at that directory, for example `APP_WEB_DIST_DIR=/srv/app/apps/web/dist`, and start the server.

With the setting:

- Files under the directory are served with their content type. Files under `assets/` have content-hashed names and get `Cache-Control: public, max-age=31536000, immutable`; every other file gets `no-cache`.
- Any other `GET` returns `index.html` with `no-cache`, so client-side routes such as `/oauth/consent` work after a reload.
- The API keeps its paths: `/api/`, `/mcp`, the OAuth endpoints (`/oauth/authorize`, `/oauth/token`, `/oauth/register`, `/oauth/revoke`), `/.well-known/`, `/health` and `/ready` never return the web app, and unknown paths there keep the API's JSON 404.
- Paths are resolved inside the directory only: `..`, absolute paths and links that lead outside it fall back to `index.html`.
- Every web-app response carries `Content-Security-Policy: default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff` and a `Permissions-Policy` that denies camera, microphone and geolocation. API responses keep their own stricter headers.

Without the setting the server serves only the API, as before.
