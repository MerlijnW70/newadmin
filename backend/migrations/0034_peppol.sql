CREATE TABLE peppol_transmissions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    document_id uuid NOT NULL REFERENCES documents(id),
    receiver_scheme text NOT NULL CHECK (receiver_scheme ~ '^[0-9]{4}$'),
    receiver_value text NOT NULL CHECK (char_length(receiver_value) BETWEEN 1 AND 50),
    document_type text NOT NULL CHECK (char_length(document_type) BETWEEN 1 AND 500),
    ubl_sha256 bytea NOT NULL CHECK (octet_length(ubl_sha256) = 32),
    ubl text NOT NULL,
    status text NOT NULL CHECK (status IN ('queued', 'sent', 'failed', 'not_registered')),
    message_id text NULL,
    error_code text NULL CHECK (char_length(error_code) BETWEEN 1 AND 100),
    attempts int NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz NULL,
    CONSTRAINT peppol_transmissions_sent_check
        CHECK ((status = 'sent') = (sent_at IS NOT NULL AND message_id IS NOT NULL))
);

CREATE UNIQUE INDEX peppol_transmissions_live_idx ON peppol_transmissions (tenant_id, document_id)
    WHERE status IN ('queued', 'sent');
CREATE INDEX peppol_transmissions_document_idx
    ON peppol_transmissions (tenant_id, document_id, created_at DESC);

CREATE TABLE peppol_transmission_events (
    id bigserial PRIMARY KEY,
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    transmission_id uuid NOT NULL REFERENCES peppol_transmissions(id) ON DELETE CASCADE,
    attempt int NOT NULL CHECK (attempt >= 1),
    from_status text NOT NULL CHECK (from_status IN ('queued', 'sent', 'failed', 'not_registered')),
    to_status text NOT NULL CHECK (to_status IN ('queued', 'sent', 'failed', 'not_registered')),
    error_code text NULL CHECK (char_length(error_code) BETWEEN 1 AND 100),
    at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX peppol_transmission_events_transmission_idx
    ON peppol_transmission_events (transmission_id, id);

GRANT SELECT, INSERT, UPDATE ON peppol_transmissions TO app_tenant;
GRANT SELECT, INSERT ON peppol_transmission_events TO app_tenant;
GRANT USAGE ON SEQUENCE peppol_transmission_events_id_seq TO app_tenant;

ALTER TABLE peppol_transmissions ENABLE ROW LEVEL SECURITY;
ALTER TABLE peppol_transmissions FORCE ROW LEVEL SECURITY;
ALTER TABLE peppol_transmission_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE peppol_transmission_events FORCE ROW LEVEL SECURITY;

CREATE POLICY peppol_transmissions_tenant_select ON peppol_transmissions FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY peppol_transmissions_tenant_insert ON peppol_transmissions FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY peppol_transmissions_tenant_update ON peppol_transmissions FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY peppol_transmission_events_tenant_select ON peppol_transmission_events FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY peppol_transmission_events_tenant_insert ON peppol_transmission_events FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
