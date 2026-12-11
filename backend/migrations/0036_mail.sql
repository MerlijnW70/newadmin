CREATE TABLE mail_messages (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    document_id uuid NOT NULL REFERENCES documents(id),
    to_addresses text[] NOT NULL
        CHECK (cardinality(to_addresses) BETWEEN 1 AND 5),
    cc_addresses text[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(cc_addresses) BETWEEN 0 AND 5),
    reply_to text NULL,
    subject text NOT NULL CHECK (char_length(subject) BETWEEN 1 AND 200),
    body text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 20000),
    ai_drafted boolean NOT NULL,
    status text NOT NULL CHECK (status IN ('queued', 'sent', 'failed')),
    message_id text NULL,
    error_code text NULL CHECK (char_length(error_code) BETWEEN 1 AND 100),
    attempts int NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    created_by uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz NULL,
    CONSTRAINT mail_messages_sent_check
        CHECK ((status = 'sent') = (sent_at IS NOT NULL AND message_id IS NOT NULL))
);

CREATE INDEX mail_messages_document_idx
    ON mail_messages (tenant_id, document_id, created_at DESC, id DESC);

CREATE TABLE mail_attachments (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    mail_id uuid NOT NULL REFERENCES mail_messages(id) ON DELETE CASCADE,
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    file_name text NOT NULL CHECK (char_length(file_name) BETWEEN 1 AND 200),
    content_type text NOT NULL CHECK (char_length(content_type) BETWEEN 1 AND 100),
    bytes bytea NOT NULL,
    sha256 bytea NOT NULL CHECK (octet_length(sha256) = 32)
);

CREATE INDEX mail_attachments_mail_idx ON mail_attachments (mail_id);

CREATE TABLE mail_events (
    id bigserial PRIMARY KEY,
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    mail_id uuid NOT NULL REFERENCES mail_messages(id) ON DELETE CASCADE,
    attempt int NOT NULL CHECK (attempt >= 1),
    from_status text NOT NULL CHECK (from_status IN ('queued', 'sent', 'failed')),
    to_status text NOT NULL CHECK (to_status IN ('queued', 'sent', 'failed')),
    error_code text NULL CHECK (char_length(error_code) BETWEEN 1 AND 100),
    at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX mail_events_mail_idx ON mail_events (mail_id, id);

GRANT SELECT, INSERT, UPDATE ON mail_messages TO app_tenant;
GRANT SELECT, INSERT ON mail_attachments TO app_tenant;
GRANT SELECT, INSERT ON mail_events TO app_tenant;
GRANT USAGE ON SEQUENCE mail_events_id_seq TO app_tenant;

ALTER TABLE mail_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE mail_messages FORCE ROW LEVEL SECURITY;
ALTER TABLE mail_attachments ENABLE ROW LEVEL SECURITY;
ALTER TABLE mail_attachments FORCE ROW LEVEL SECURITY;
ALTER TABLE mail_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE mail_events FORCE ROW LEVEL SECURITY;

CREATE POLICY mail_messages_tenant_select ON mail_messages FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY mail_messages_tenant_insert ON mail_messages FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY mail_messages_tenant_update ON mail_messages FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY mail_attachments_tenant_select ON mail_attachments FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY mail_attachments_tenant_insert ON mail_attachments FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY mail_events_tenant_select ON mail_events FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY mail_events_tenant_insert ON mail_events FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
