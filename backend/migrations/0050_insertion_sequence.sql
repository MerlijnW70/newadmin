ALTER TABLE documents DISABLE TRIGGER USER;
ALTER TABLE payments DISABLE TRIGGER USER;

ALTER TABLE organizations ADD COLUMN seq bigint;

UPDATE organizations t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM organizations) o
WHERE t.id = o.id;

ALTER TABLE organizations ALTER COLUMN seq SET NOT NULL;
ALTER TABLE organizations ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('organizations', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM organizations;

CREATE UNIQUE INDEX organizations_seq_idx ON organizations (seq);

ALTER TABLE memberships ADD COLUMN seq bigint;

UPDATE memberships t
SET seq = o.n
FROM (SELECT organization_id, user_id, row_number() OVER (ORDER BY created_at, organization_id, user_id) AS n FROM memberships) o
WHERE t.organization_id = o.organization_id AND t.user_id = o.user_id;

ALTER TABLE memberships ALTER COLUMN seq SET NOT NULL;
ALTER TABLE memberships ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('memberships', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM memberships;

CREATE UNIQUE INDEX memberships_user_seq_idx ON memberships (user_id, seq);

ALTER TABLE sessions ADD COLUMN seq bigint;

UPDATE sessions t
SET seq = o.n
FROM (SELECT token_hash, row_number() OVER (ORDER BY created_at, token_hash) AS n FROM sessions) o
WHERE t.token_hash = o.token_hash;

ALTER TABLE sessions ALTER COLUMN seq SET NOT NULL;
ALTER TABLE sessions ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('sessions', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM sessions;

CREATE UNIQUE INDEX sessions_user_seq_idx ON sessions (user_id, seq);

ALTER TABLE invitations ADD COLUMN seq bigint;

UPDATE invitations t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM invitations) o
WHERE t.id = o.id;

ALTER TABLE invitations ALTER COLUMN seq SET NOT NULL;
ALTER TABLE invitations ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('invitations', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM invitations;

CREATE UNIQUE INDEX invitations_organization_seq_idx ON invitations (organization_id, seq DESC);

ALTER TABLE passkeys ADD COLUMN seq bigint;

UPDATE passkeys t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM passkeys) o
WHERE t.id = o.id;

ALTER TABLE passkeys ALTER COLUMN seq SET NOT NULL;
ALTER TABLE passkeys ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('passkeys', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM passkeys;

CREATE UNIQUE INDEX passkeys_user_seq_idx ON passkeys (user_id, seq);

ALTER TABLE account_mails ADD COLUMN seq bigint;

UPDATE account_mails t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM account_mails) o
WHERE t.id = o.id;

ALTER TABLE account_mails ALTER COLUMN seq SET NOT NULL;
ALTER TABLE account_mails ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('account_mails', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM account_mails;

CREATE UNIQUE INDEX account_mails_user_seq_idx ON account_mails (user_id, seq);

DROP INDEX audit_log_organization_created_idx;
CREATE INDEX audit_log_organization_id_idx ON audit_log (organization_id, id DESC);

ALTER TABLE clients ADD COLUMN seq bigint;

UPDATE clients t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM clients) o
WHERE t.id = o.id;

ALTER TABLE clients ALTER COLUMN seq SET NOT NULL;
ALTER TABLE clients ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('clients', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM clients;

CREATE UNIQUE INDEX clients_organization_seq_idx ON clients (organization_id, seq);

ALTER TABLE documents ADD COLUMN seq bigint;

UPDATE documents t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM documents) o
WHERE t.id = o.id;

ALTER TABLE documents ALTER COLUMN seq SET NOT NULL;
ALTER TABLE documents ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('documents', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM documents;

DROP INDEX documents_created_idx;
CREATE UNIQUE INDEX documents_organization_seq_idx ON documents (organization_id, seq DESC);

ALTER TABLE payments ADD COLUMN seq bigint;

UPDATE payments t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM payments) o
WHERE t.id = o.id;

ALTER TABLE payments ALTER COLUMN seq SET NOT NULL;
ALTER TABLE payments ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('payments', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM payments;

CREATE UNIQUE INDEX payments_document_seq_idx ON payments (document_id, seq);

ALTER TABLE bank_statements ADD COLUMN seq bigint;

UPDATE bank_statements t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM bank_statements) o
WHERE t.id = o.id;

ALTER TABLE bank_statements ALTER COLUMN seq SET NOT NULL;
ALTER TABLE bank_statements ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('bank_statements', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM bank_statements;

DROP INDEX bank_statements_created_idx;
CREATE UNIQUE INDEX bank_statements_organization_seq_idx ON bank_statements (organization_id, seq DESC);

ALTER TABLE import_runs ADD COLUMN seq bigint;

UPDATE import_runs t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM import_runs) o
WHERE t.id = o.id;

ALTER TABLE import_runs ALTER COLUMN seq SET NOT NULL;
ALTER TABLE import_runs ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('import_runs', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM import_runs;

CREATE UNIQUE INDEX import_runs_organization_seq_idx ON import_runs (organization_id, seq DESC);

ALTER TABLE ai_proposals ADD COLUMN seq bigint;

UPDATE ai_proposals t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM ai_proposals) o
WHERE t.id = o.id;

ALTER TABLE ai_proposals ALTER COLUMN seq SET NOT NULL;
ALTER TABLE ai_proposals ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('ai_proposals', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM ai_proposals;

DROP INDEX ai_proposals_organization_created_idx;
CREATE UNIQUE INDEX ai_proposals_organization_seq_idx ON ai_proposals (organization_id, seq DESC);

ALTER TABLE agent_grants ADD COLUMN seq bigint;

UPDATE agent_grants t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM agent_grants) o
WHERE t.id = o.id;

ALTER TABLE agent_grants ALTER COLUMN seq SET NOT NULL;
ALTER TABLE agent_grants ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('agent_grants', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM agent_grants;

DROP INDEX agent_grants_tenant_user_idx;
CREATE UNIQUE INDEX agent_grants_tenant_user_seq_idx ON agent_grants (tenant_id, user_id, seq DESC);

ALTER TABLE outbox_events ADD COLUMN seq bigint;

UPDATE outbox_events t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM outbox_events) o
WHERE t.id = o.id;

ALTER TABLE outbox_events ALTER COLUMN seq SET NOT NULL;
ALTER TABLE outbox_events ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('outbox_events', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM outbox_events;

DROP INDEX outbox_events_unrouted_idx;
DROP INDEX outbox_events_tenant_created_idx;
CREATE UNIQUE INDEX outbox_events_unrouted_seq_idx ON outbox_events (seq) WHERE routed_at IS NULL;
CREATE UNIQUE INDEX outbox_events_tenant_seq_idx ON outbox_events (tenant_id, seq DESC);

ALTER TABLE ai_usage ADD COLUMN seq bigint;

UPDATE ai_usage t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM ai_usage) o
WHERE t.id = o.id;

ALTER TABLE ai_usage ALTER COLUMN seq SET NOT NULL;
ALTER TABLE ai_usage ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('ai_usage', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM ai_usage;

CREATE UNIQUE INDEX ai_usage_organization_seq_idx ON ai_usage (organization_id, seq);

ALTER TABLE documents ENABLE TRIGGER USER;
ALTER TABLE payments ENABLE TRIGGER USER;
