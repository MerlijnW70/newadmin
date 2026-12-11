# 025a: Mail documents (PDF and UBL attached) through the outbox

## Overview
Invoices, credit notes and quotes can be emailed to the client, with the PDF attached and, for invoices and credit notes, optionally the UBL. Sending is reliable and logged per document:
1. A command freezes the exact message: recipients, subject, body and attachment bytes. It stores the message and emits `mail.queued` through the outbox.
2. The `mail.sender` handler delivers it through a `Mailer` abstraction.

| Mode | Purpose |
|---|---|
| `disabled` | the default |
| `file` | writes `.eml` files, for development |
| `smtp` | real delivery; configured by the owner, never exercised in tests |
| in-memory | tests |

Text drafted by the AI is marked as such: the message carries `ai_drafted`, and the body ends with a disclosure line in the document language. This follows the owner's AI Act Art. 50 decision.

There is also a draft endpoint. It proposes the recipients, subject and body from templates in the client's document language, so a human or the AI starts from a sensible default.

Out of scope: account mails such as verification and reset (A4, a later job), mailing reminders (026) and inbound mail (027).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- No network in tests.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0036_mail.sql
backend/crates/mail/Cargo.toml
backend/crates/mail/src/lib.rs
backend/crates/mail/src/mailer.rs
backend/crates/mail/src/file_mailer.rs
backend/crates/mail/src/memory_mailer.rs
backend/crates/mail/src/smtp_mailer.rs
backend/crates/mail/src/message.rs
backend/crates/mail/src/templates.rs
backend/crates/mail/src/send.rs
backend/crates/mail/src/sender.rs
backend/crates/mail/src/query.rs
backend/crates/mail/tests/message.rs
backend/crates/mail/tests/templates.rs
backend/crates/mail/tests/send.rs
backend/crates/mail/tests/sender.rs
backend/crates/mail/tests/file_mailer.rs
backend/crates/invoicing/src/snapshot.rs
backend/crates/commands/src/event.rs
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/mail.rs
backend/crates/config/tests/mail.rs
backend/crates/tools/Cargo.toml
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/src/mail_tools.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/tools/tests/inbox_tools.rs
backend/crates/tools/tests/mail_tools.rs
backend/crates/agents/tests/resolve.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/mcp/tests/call.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/pdf.rs
backend/crates/api/src/routes/mail.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/mail_http.rs
backend/crates/api/tests/agents_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
.env.example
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

R1: Parties loader (`invoicing/src/snapshot.rs`).
- Move the "frozen snapshots, or live profile and client for drafts" logic from `api/src/routes/pdf.rs` (`snapshots` and `load`) into `invoicing::snapshot::parties_for(conn, &Document) -> AppResult<(SellerSnapshot, BuyerSnapshot)>`.
- `routes/pdf.rs` builds `pdf::Parties` from it, with behaviour and tests unchanged. `mail` uses the same function.

R2: Mailer (`mailer.rs`).

```rust
trait Mailer: Send + Sync {
    fn send(&self, message: &OutgoingMail) -> BoxFuture<Result<Delivered, MailError>>;
}
```

| Type | Fields |
|---|---|
| `OutgoingMail` | `id`, `from: Mailbox`, `reply_to: Option<Mailbox>`, `to: Vec<String>`, `cc: Vec<String>`, `subject`, `text_body`, `attachments: Vec<Attachment { file_name, content_type, bytes }>` |
| `Delivered` | `{ message_id: String }` |
| `MailError` | `Retryable(code)` or `Permanent(code)` |

Implementations:

| Implementation | Behaviour |
|---|---|
| `DisabledMailer` | `Permanent("mail_disabled")` |
| `MemoryMailer` | public; records each message; has a scripted failure queue |
| `FileMailer` | writes `<dir>/<id>.eml` atomically, as an RFC 5322 multipart/mixed message with a UTF-8 text part and base64 attachments; message id `<id>@<from domain>`; a missing directory gives `Permanent("mail_dir_missing")`; other I/O failures give `Retryable("mail_io_failed")` |
| `SmtpMailer` | uses `lettre` with tokio and rustls (no native-tls); STARTTLS or implicit TLS is required, never plain text |

`SmtpMailer` maps lettre errors as follows:

| lettre error | Result |
|---|---|
| connection or timeout | `Retryable("mail_smtp_unavailable")` |
| permanent 5xx | `Permanent("mail_smtp_rejected")` |
| transient 4xx | `Retryable("mail_smtp_deferred")` |

Message building (`message.rs`) is shared by the file and SMTP mailers, and tests assert on it.

R3: Config (`config/src/mail.rs`).

| Variable | Meaning |
|---|---|
| `APP_MAIL_MODE` | `disabled` (default), `file` or `smtp` |
| `APP_MAIL_DIR` | required in file mode; must exist |
| `APP_MAIL_FROM` | required unless disabled; one address; the display name is the organization's name per message |
| `APP_SMTP_HOST` | required in smtp mode |
| `APP_SMTP_PORT` | default 587 |
| `APP_SMTP_TLS` | `starttls` (default) or `tls` |
| `APP_SMTP_USERNAME` / `APP_SMTP_PASSWORD` | optional, but both or neither; read like the other secrets, never logged, `Debug` redacted |

`.env.example` documents all of them without real values. `server/src/main.rs` builds the mailer and registers `mail.sender` next to `peppol.sender`.

R4: Migration `0036_mail.sql`, tenant-scoped with RLS.

**`mail_messages`**

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `tenant_id` | the tenant |
| `document_id` | FK |
| `to_addresses` | text[], 1..=5 |
| `cc_addresses` | text[], 0..=5 |
| `reply_to` | text NULL |
| `subject` | text, 1..=200 |
| `body` | text, 1..=20000 |
| `ai_drafted` | bool |
| `status` | `queued`, `sent` or `failed` |
| `message_id` | NULL |
| `error_code` | NULL |
| `attempts` | int |
| `created_by` | user id NULL |
| `created_at` | timestamptz |
| `sent_at` | NULL |

**`mail_attachments`**

| Column | Definition |
|---|---|
| `id` | uuid |
| `mail_id` | FK, cascade |
| `tenant_id` | the tenant |
| `file_name` | text |
| `content_type` | text |
| `bytes` | bytea |
| `sha256` | bytea |

**`mail_events`**: append-only, INSERT and SELECT only, like `peppol_transmission_events`. Columns: `mail_id`, `attempt`, `from_status`, `to_status`, `error_code`, `at`.

R5: Templates (`templates.rs`). Default subject and body per document kind (invoice, credit_note, quote) in `nl` and `en`, filled with:
- the document number;
- the organization name;
- the client name;
- the total incl. VAT, formatted for the locale with `pdf::format::money`;
- the due date, formatted for the locale, for invoices;
- the valid-until date, for quotes.

The AI disclosure line:
- nl: "Deze tekst is opgesteld met hulp van AI en gecontroleerd voordat hij werd verstuurd."
- en: "This text was drafted with the help of AI and reviewed before it was sent."

The disclosure is appended after a blank line when `ai_drafted` is true. It cannot be removed through the API.

R6: Command `SendDocumentMail` (`send.rs`), named `mail.send_document`, with permission `InvoicesIssue`.

Input: `{ document_id, to: [email], cc?: [email], subject, body, attach_pdf: bool, attach_ubl: bool }`.

Validation:
- Addresses go through `kernel::normalize_email`. Invalid ones give a field error `invalid_email` at the index.
- Subject and body must not be empty and must stay within the R4 bounds. A subject containing CR or LF gives `mail_header_invalid`.
- The document must be issued (invoice or credit note) or a quote that is sent or accepted. Otherwise 409 `mail_document_not_sendable`.
- `attach_ubl` on a quote gives 409 `mail_ubl_not_available`.
- At least one attachment flag must be true; otherwise `mail_attachment_required`.

Then:
- **`ai_drafted`** is true when the command runs with an AI or Agent actor, or through an applied proposal; never from input.
- **Attachments** are rendered at send time and frozen: the PDF via `pdf::document_pdf` in the document's language, the UBL via `einvoice`.
- **Reply-To** is the organization's email from its profile, when set.
- **Storage:** a `queued` row, its attachments, and the `mail.queued` event (subject `(Document, id)`).
- **Audit** `mail.send_document`, with the recipients, the attachment file names and `ai_drafted`. The body is not audited.
- It returns the mail view, without the body and the bytes: `{ id, document_id, to, cc, subject, ai_drafted, attachments: [{ file_name, content_type, size }], status, message_id, error_code, attempts, created_at, sent_at }`.

R7: Handler `mail.sender` (`sender.rs`), for topic `mail.queued`. It follows the same pattern as `peppol.sender`:
- a message that is no longer `queued` is a no-op;
- it counts the attempt, then calls the mailer outside any transaction;
- Ok: `sent` with `message_id` and `sent_at`;
- Retryable: the code is stored, the status stays `queued`, and the outbox retries;
- Permanent: `failed`;
- every attempt adds a `mail_events` row;
- the `From` display name is the organization's name;
- logs carry only the mail id and the outcome.

R8: API (`routes/mail.rs`). All routes are in the contract, and the api-client is regenerated.

| Route | Access | Answer |
|---|---|---|
| `GET /api/v1/documents/{id}/mail/draft` | `DocumentsRead` | `{ to: [client email] or [], subject, body, attach_pdf: true, attach_ubl: <true for invoice/credit note when the client has a Peppol participant, else false> }` from the R5 templates in the document language |
| `POST /api/v1/documents/{id}/mail` | `CurrentTenant`, CSRF, `Idempotency-Key` | 201 with the mail view |
| `GET /api/v1/documents/{id}/mail` | `DocumentsRead` | the send log, newest first |

R9: AI tools (`mail_tools.rs`).
- `mail.send_document` (Write, `InvoicesIssue`, `auto_allowed: false`): always a proposal, so `ai_drafted` is set.
- `mail.messages` (Read, `DocumentsRead`), with input `{ document_id }`.
- Existing tests that count or list tools only get their expected values updated: 33 tools, 11 read, 10 for the read-only role, 22 write. Earlier slices such as `names[27..29]` and `names[29..31]` keep pointing at the same tools.

R10: i18n. Add NL and EN for:
- `error.mail_disabled`, `error.mail_dir_missing`, `error.mail_io_failed`;
- `error.mail_smtp_unavailable`, `error.mail_smtp_rejected`, `error.mail_smtp_deferred`;
- `error.mail_header_invalid`, `error.mail_document_not_sendable`, `error.mail_ubl_not_available`, `error.mail_attachment_required`;
- `mail.status.queued`, `mail.status.sent`, `mail.status.failed`;
- `mail.ai_drafted`.

R11: Tests.

| File | Covers |
|---|---|
| `mail/tests/message.rs` | headers; a UTF-8 subject (encoded-word); multipart structure; base64 attachments; no CR or LF injection; `Reply-To` |
| `mail/tests/templates.rs` | every kind in both languages, with amount and date formatting |
| `mail/tests/file_mailer.rs` | the atomic write; the missing directory |
| `mail/tests/send.rs` | every R6 validation; frozen attachments with their hashes; the event in the same transaction; `ai_drafted` for AI and agent actors; the audit without the body |
| `mail/tests/sender.rs` | sent; retryable then sent; permanent; the no-op; an event per attempt; tenant isolation |
| `config/tests/mail.rs` | every mode; the paired credentials; the redacted `Debug` |
| `api/tests/mail_http.rs` | draft, then POST, then an outbox tick with the memory mailer, then GET shows `sent`; idempotent replay; read-only gets 403 on POST; the disclosure appended for a proposal-applied send |
| tool and MCP tests | the two new tools |

There is no test that opens a network connection; `SmtpMailer` is covered by its error mapping only. All addresses are `@example.com`.

## Edge cases

E1: Frozen content. Changing the client's email or the organization's name after queueing does not change a queued or sent message.

E2: Header injection. CR or LF in the subject, or an address with CR or LF, is rejected before anything is stored.

E3: Retry after a crash. The outbox lease picks a stuck queued mail up again; `attempts` counts every try.

E4: Size. The combined attachments are capped at 15 MiB; above that, 409 `mail_too_large`. Add NL and EN for it too.

## Deviations
None.
