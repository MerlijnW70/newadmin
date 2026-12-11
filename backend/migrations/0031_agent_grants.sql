CREATE TABLE agent_grants (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('personal', 'oauth')),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    client_id text NULL,
    scopes text[] NOT NULL CHECK (
        cardinality(scopes) >= 1
        AND array_position(scopes, NULL) IS NULL
        AND scopes <@ ARRAY['tools:read', 'tools:propose']::text[]
    ),
    tool_allowlist text[] NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz NULL,
    last_used_at timestamptz NULL
);

CREATE INDEX agent_grants_tenant_user_idx ON agent_grants (tenant_id, user_id, created_at DESC);

CREATE TABLE agent_tokens (
    token_hash bytea PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    grant_id uuid NOT NULL REFERENCES agent_grants(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('access', 'refresh')),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz NULL
);

CREATE INDEX agent_tokens_grant_id_idx ON agent_tokens (grant_id);

GRANT SELECT, INSERT, UPDATE ON agent_grants, agent_tokens TO app_tenant;

ALTER TABLE agent_grants ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_grants FORCE ROW LEVEL SECURITY;
ALTER TABLE agent_tokens ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_tokens FORCE ROW LEVEL SECURITY;

CREATE POLICY agent_grants_tenant_select ON agent_grants FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY agent_grants_tenant_insert ON agent_grants FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY agent_grants_tenant_update ON agent_grants FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY agent_tokens_tenant_select ON agent_tokens FOR SELECT
    USING (EXISTS (
        SELECT 1 FROM agent_grants g
        WHERE g.id = agent_tokens.grant_id
          AND g.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));

CREATE POLICY agent_tokens_tenant_insert ON agent_tokens FOR INSERT
    WITH CHECK (EXISTS (
        SELECT 1 FROM agent_grants g
        WHERE g.id = agent_tokens.grant_id
          AND g.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));

CREATE POLICY agent_tokens_tenant_update ON agent_tokens FOR UPDATE
    USING (EXISTS (
        SELECT 1 FROM agent_grants g
        WHERE g.id = agent_tokens.grant_id
          AND g.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ))
    WITH CHECK (EXISTS (
        SELECT 1 FROM agent_grants g
        WHERE g.id = agent_tokens.grant_id
          AND g.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));

ALTER TABLE audit_log DROP CONSTRAINT audit_log_actor_kind_check;

ALTER TABLE audit_log
    ADD CONSTRAINT audit_log_actor_kind_check CHECK (actor_kind IN ('human', 'ai', 'agent')),
    ADD COLUMN agent_grant_id uuid NULL;
