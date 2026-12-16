# Development

## Test databases

Every database test gets its own database, `test_<uuid>`, created as a copy of a template database named `test_template_<id>`. The `<id>` is the first 16 hex characters of a SHA-256 over the versions and checksums of all embedded migrations, so the template is built once and then reused by every test run with the same migrations.

- A new or changed migration gives a new `<id>`, and the next test run builds a new template. The first test process to need it builds it while holding an advisory lock; other processes wait and then reuse it.
- A template that was not fully built is not marked as a template, and the next run drops and rebuilds it.
- Old templates are left in place, because another checkout that shares the same Postgres may still use them. Remove one by hand:

```sql
ALTER DATABASE "test_template_<id>" IS_TEMPLATE false;
DROP DATABASE "test_template_<id>";
```

Each test process keeps one admin connection, named `test_admin_<process id>`, for building the template and for every `CREATE DATABASE` and `DROP DATABASE`, so a test opens few connections and the machine does not run out of local ports.

## Web app

Development keeps the Vite server: run `pnpm dev` in `apps/web` (or `pnpm --filter @app/web dev` from the repository root). It serves the app on http://localhost:5180 and proxies the API paths to the backend (`APP_BACKEND_URL`, default http://127.0.0.1:8080). Leave `APP_WEB_DIST_DIR` empty during development; serving the built app from the server is the production layout described in `operations.md`.

## Screen design

Screens are designed first as HTML mocks in `design/` (open `design/index.html`). Every mock and every React screen follows `design/PATTERNS.md`: layout, tabs, lists, controls, colour and figures. Read it before building or changing a screen.
