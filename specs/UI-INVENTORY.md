# UI inventory

This is the checklist of everything the UI must cover. It is derived from the API contract (133 operations), the AI and MCP tool registry and the i18n keys, as of 2026-12-12 (after 027b).

It is input for wireframes and for the owner's own visual design. It contains no visual choices.

## 1. Layers

| Layer | Contents | Changes when |
|---|---|---|
| Tokens | colours (light and dark), typography scale, spacing, radius, shadow, motion, z-index, breakpoints | the brand or style changes, including the app's name |
| Primitives | Button, IconButton, Link, TextField, TextArea, Select, Combobox, Checkbox, Radio, Switch, DateField, FileDrop, Table, Pagination, Tabs, Modal, Drawer, Toast, Tooltip, Badge, Banner, Skeleton, EmptyState, Menu, Breadcrumbs, Stepper, CodeInput (OTP) | almost never |
| Domain components | see §2 | a domain rule changes |
| Screens | compose only; no styling of their own | a feature is added |

## 2. Domain components

| Component | Used by | Rules |
|---|---|---|
| MoneyInput / MoneyText | documents, payments, inbox, reminders, bank | cents internally, nl/en formatting, never truncated; long values wrap |
| QuantityInput | document lines, inbox lines | decimal, locale-aware |
| DateInput / DateText | everywhere | ISO in the API; display in Europe/Amsterdam |
| IbanInput / IbanText | organization profile, inbox | grouped per 4 characters; mod-97 check shown live |
| VatNumber / CocNumber | clients, organization | format hint per country |
| StatusBadge | documents, inbox, reminders, proposals, bank, outbox | one map from status to tone; the text comes from i18n |
| CheckFailureList | inbox (UBL, manual, AI) | one row per `inbox_check_*` code, with its i18n text; highlights the related field |
| **ProposalCard** | chat, reminders, extraction, bank auto-match, MCP and agent proposals | what (summary and steps), why (rationale), who or what (origin and model), checks, differences from the current state, and actions approve / edit / reject / acknowledge |
| ProposalStepDiff | ProposalCard | before and after per field |
| DocumentLinesEditor | quotes and invoices | add, edit, delete and move lines; totals always visible |
| DocumentPreview | documents (PDF), inbox (file) | sandboxed; download as an attachment |
| SplitReview | inbox fields (manual and AI) | the file on the left, the fields on the right; a failed check highlights both sides |
| ClientPicker | documents, bank match | search, plus create inline |
| AuditTimeline | document, client, payment, proposal | from `/audit/subjects/...` |
| DeliveryLog | mail, Peppol, outbox | attempts and errors, with a retry action |
| StepUpDialog | every action that answers `reauth_required` | password, TOTP or passkey; then the original action is retried |
| ConflictBanner | every editor (409 `stale_version`) | "changed by someone else", with reload or compare |
| FieldErrorBinder | every form | maps 422 `fields[]` to the right fields, including `lines[3].quantity` |
| RetryButton | every mutation | sends an `Idempotency-Key` that is reused when retrying |
| LocaleSwitch | account, organization default | nl/en |

## 3. Screen map

### Public (no session)

| Screen | Endpoints | Status |
|---|---|---|
| Sign in (password, passkey, MFA step) | auth/login, login/mfa, passkey/start, passkey/finish | minimal UI exists |
| Register | auth/register | minimal UI exists |
| Forgot password, and a new password | auth/password-reset (+confirm) | minimal UI exists |
| Verify email | auth/verify-email | minimal UI exists |
| Accept an invitation | invitations/accept | to do |
| OAuth consent | oauth/requests/{id} (+decision) | minimal UI exists |

### Home

| Screen | Contents | Endpoints |
|---|---|---|
| **Work list** ("what needs my attention") | open proposals, inbox items pending extraction, pending reminders, unmatched bank transactions, failed deliveries, unverified email | ai/proposals, inbox?status, reminders?status, bank/transactions, outbox/deliveries |
| Receivables summary | open and overdue totals, top overdue items | receivables |

### Sales

| Screen | Endpoints |
|---|---|
| Clients: list and detail (edit, archive, restore, Peppol lookup) | clients/* |
| Quotes and invoices: list (filter by kind and status) | documents |
| Document editor (header, lines, totals) | documents/{id}, lines/* |
| Document actions: issue, send quote, accept or decline, convert, credit | documents/{id}/issue, send, accept, decline, convert, credit |
| Sending: mail (draft, send, log) and Peppol (send, status) | documents/{id}/mail*, documents/{id}/peppol |
| PDF and UBL download | documents/{id}/pdf, ubl |
| Payments on a document (record, void) | documents/{id}/payments, payments/{id}/void |
| Reminders per invoice | documents/{id}/reminders |

### Money

| Screen | Endpoints |
|---|---|
| Receivables (filter by status and client) | receivables |
| Bank: import a statement (CAMT), statements, transactions, match, ignore, unmatch, auto-match | bank/* |
| Reminders: list (pending, sent, dismissed, cancelled), send, dismiss | reminders/* |
| Reminder settings (levels, gap, auto-send with step-up) | reminders/policy |

### Purchases (document inbox)

| Screen | Endpoints |
|---|---|
| Inbox list (filter by status and source; badges for Peppol, upload, UBL, manual, AI) | inbox |
| Upload (drag and drop; camera on mobile) | inbox/upload |
| SplitReview: enter fields by hand | inbox/{id}, file, raw, fields |
| AI extraction, then a ProposalCard (027c, in progress) | inbox/{id}/extract, ai/proposals/* |

### AI

| Screen | Endpoints |
|---|---|
| Chat (with the Art. 50 disclosure; proposals inline) | ai/chat, ai/status |
| Proposals: list and detail | ai/proposals/* |
| Autonomy settings (which tools may run automatically; step-up) | ai/autonomy, ai/tools |
| Agents and integrations: grants, OAuth clients | agents/grants, agent/tools |
| Reconciliation assistant | ai/reconcile |

### Settings

| Screen | Endpoints |
|---|---|
| Organization profile (name, address, KvK, VAT, IBAN; step-up) | organization/* |
| Number series (4 schemes; preview; next number) | numbering/* |
| Members and invitations (roles) | members/* |
| Imports (Rompslomp API, Rompslomp XLSX, CSV; dry-run, then commit) | imports/* |
| Audit log (filter; export) | audit/* |
| Deliveries (outbox; retry) | outbox/* |

### Account

| Screen | Endpoints |
|---|---|
| Profile and language | account/locale |
| Password | account/password |
| Two-factor (TOTP, recovery codes) | account/mfa/* |
| Passkeys | account/passkeys/* |
| Sessions and devices (revoke, log out everywhere) | account/sessions/*, devices/* |
| Security events | account/security-events |
| Switch organization | auth/switch-organization |

## 4. States per screen (checklist)

Every screen covers: **loading** (skeleton), **empty** (with the first action), **error** (the i18n text from `error.<code>`, plus retry), **no permission** (403, explained by role), **step-up required** (StepUpDialog, then automatic retry), **conflict** (409 `stale_version`, via ConflictBanner), **validation** (422, per field), **offline or timeout** (retry using the same idempotency key) and **long content** (large amounts and long names never overlap).

## 5. Cross-cutting rules

- **Text:** every text comes from i18n (nl and en). There are 169 keys today, 92 of them error codes. New backend codes need keys; the existing gate checks this.
- **Every button is a command:** each action matches an existing command or AI tool (37 today), so the AI, MCP and the UI do exactly the same thing.
- **AI next to a manual path:** every AI output appears as a ProposalCard, with the manual path beside it.
- **Roles:** the UI hides or disables actions per role, and the backend still decides.
- **Accessibility:** WCAG 2.2 AA; keyboard-first, with visible focus and contrast via tokens.
- **Mobile priority:** work list, approving proposals, uploading a receipt by camera, receivables.
- **Branding:** the app name and logo are tokens and assets only, so the product stays renameable.

## 6. Open design decisions for the owner

1. The visual style: reference apps or examples.
2. Navigation: a sidebar, or a top bar with a command palette.
3. Density: compact tables or spacious cards.
4. Dark mode from the start: yes or no.
5. The chat's place: a side panel always available, or its own page.
