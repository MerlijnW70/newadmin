CREATE TABLE oauth_clients (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    client_id text NOT NULL UNIQUE CHECK (client_id ~ '^[A-Za-z0-9_-]{43}$'),
    client_name text NOT NULL CHECK (char_length(client_name) BETWEEN 1 AND 100),
    redirect_uris text[] NOT NULL CHECK (
        cardinality(redirect_uris) BETWEEN 1 AND 10
        AND array_position(redirect_uris, NULL) IS NULL
    ),
    created_at timestamptz NOT NULL DEFAULT now(),
    created_ip inet NULL
);

CREATE TABLE oauth_requests (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    params jsonb NOT NULL,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '10 minutes'
);

CREATE INDEX oauth_requests_expires_at_idx ON oauth_requests (expires_at);

ALTER TABLE agent_grants
    DROP CONSTRAINT agent_grants_name_check,
    ADD CONSTRAINT agent_grants_name_check
    CHECK (char_length(name) BETWEEN 1 AND CASE kind WHEN 'oauth' THEN 100 ELSE 60 END),
    ADD COLUMN resource text NULL,
    ADD CONSTRAINT agent_grants_oauth_check
    CHECK ((kind = 'oauth') = (client_id IS NOT NULL AND resource IS NOT NULL));

CREATE TABLE oauth_codes (
    code_hash bytea PRIMARY KEY CHECK (octet_length(code_hash) = 32),
    client_id text NOT NULL,
    grant_id uuid NOT NULL REFERENCES agent_grants(id) ON DELETE CASCADE,
    redirect_uri text NOT NULL,
    code_challenge text NOT NULL CHECK (code_challenge ~ '^[A-Za-z0-9._~-]{43,128}$'),
    resource text NOT NULL,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '60 seconds',
    used_at timestamptz NULL
);

CREATE INDEX oauth_codes_grant_id_idx ON oauth_codes (grant_id);

ALTER TABLE agent_tokens
    ADD COLUMN parent_hash bytea NULL CHECK (octet_length(parent_hash) = 32),
    ADD COLUMN code_hash bytea NULL CHECK (octet_length(code_hash) = 32);

CREATE INDEX agent_tokens_parent_hash_idx ON agent_tokens (parent_hash) WHERE parent_hash IS NOT NULL;
CREATE INDEX agent_tokens_code_hash_idx ON agent_tokens (code_hash) WHERE code_hash IS NOT NULL;

GRANT SELECT, INSERT ON oauth_codes TO app_tenant;

ALTER TABLE oauth_clients ENABLE ROW LEVEL SECURITY;
ALTER TABLE oauth_clients FORCE ROW LEVEL SECURITY;
ALTER TABLE oauth_requests ENABLE ROW LEVEL SECURITY;
ALTER TABLE oauth_requests FORCE ROW LEVEL SECURITY;
ALTER TABLE oauth_codes ENABLE ROW LEVEL SECURITY;
ALTER TABLE oauth_codes FORCE ROW LEVEL SECURITY;

CREATE POLICY oauth_codes_tenant_select ON oauth_codes FOR SELECT
    USING (EXISTS (
        SELECT 1 FROM agent_grants g
        WHERE g.id = oauth_codes.grant_id
          AND g.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));

CREATE POLICY oauth_codes_tenant_insert ON oauth_codes FOR INSERT
    WITH CHECK (EXISTS (
        SELECT 1 FROM agent_grants g
        WHERE g.id = oauth_codes.grant_id
          AND g.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));

ALTER TABLE login_attempts
    DROP CONSTRAINT login_attempts_scope_check,
    ADD CONSTRAINT login_attempts_scope_check
    CHECK (scope IN ('legacy', 'email_ip', 'ip', 'email', 'device', 'password_change', 'mfa',
        'reauth', 'passkey', 'oauth_register', 'oauth_token'));
