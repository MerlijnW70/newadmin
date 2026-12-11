CREATE TABLE ai_usage (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id),
    mode text NOT NULL CHECK (mode IN ('live', 'demo')),
    model text NOT NULL CHECK (char_length(model) BETWEEN 1 AND 100),
    rounds integer NOT NULL CHECK (rounds >= 0),
    input_tokens bigint NOT NULL DEFAULT 0 CHECK (input_tokens >= 0),
    output_tokens bigint NOT NULL DEFAULT 0 CHECK (output_tokens >= 0),
    cache_read_input_tokens bigint NOT NULL DEFAULT 0 CHECK (cache_read_input_tokens >= 0),
    cache_creation_input_tokens bigint NOT NULL DEFAULT 0 CHECK (cache_creation_input_tokens >= 0),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX ai_usage_organization_created_idx ON ai_usage (organization_id, created_at DESC);

GRANT SELECT, INSERT ON ai_usage TO app_tenant;

ALTER TABLE ai_usage ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_usage FORCE ROW LEVEL SECURITY;

CREATE POLICY ai_usage_tenant_select ON ai_usage FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_usage_tenant_insert ON ai_usage FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
