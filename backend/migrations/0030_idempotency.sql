CREATE TABLE idempotency_keys (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    key text NOT NULL CHECK (char_length(key) BETWEEN 1 AND 255),
    fingerprint bytea NOT NULL CHECK (octet_length(fingerprint) = 32),
    status text NOT NULL CHECK (status IN ('in_progress', 'completed')),
    locked_until timestamptz NOT NULL,
    effect_committed_at timestamptz NULL,
    audit_id bigint NULL REFERENCES audit_log(id) ON DELETE SET NULL,
    response_status int NULL,
    response_headers jsonb NULL,
    response_body bytea NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL DEFAULT now() + interval '24 hours',
    CONSTRAINT idempotency_keys_expiry_check CHECK (expires_at = created_at + interval '24 hours'),
    CONSTRAINT idempotency_keys_headers_check CHECK (
        response_headers IS NULL
        OR (jsonb_typeof(response_headers) = 'object'
            AND response_headers - 'content-type' - 'location' = '{}'::jsonb)
    )
);

CREATE UNIQUE INDEX idempotency_keys_scope_idx ON idempotency_keys (tenant_id, user_id, key);
CREATE INDEX idempotency_keys_expires_idx ON idempotency_keys (expires_at);

GRANT SELECT, INSERT, UPDATE, DELETE ON idempotency_keys TO app_tenant;

ALTER TABLE idempotency_keys ENABLE ROW LEVEL SECURITY;
ALTER TABLE idempotency_keys FORCE ROW LEVEL SECURITY;

CREATE POLICY idempotency_keys_tenant_select ON idempotency_keys FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY idempotency_keys_tenant_insert ON idempotency_keys FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY idempotency_keys_tenant_update ON idempotency_keys FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY idempotency_keys_tenant_delete ON idempotency_keys FOR DELETE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
