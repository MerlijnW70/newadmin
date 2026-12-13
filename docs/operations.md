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
