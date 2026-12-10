CREATE TABLE audit_log (
    id bigserial PRIMARY KEY,
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    actor_user_id uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    actor_kind text NOT NULL CHECK (actor_kind IN ('human', 'ai')),
    command text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN ('ok', 'denied', 'error')),
    error_code text NULL,
    input jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX audit_log_organization_created_idx ON audit_log (organization_id, created_at DESC);

GRANT SELECT, INSERT ON audit_log TO app_tenant;
GRANT USAGE ON SEQUENCE audit_log_id_seq TO app_tenant;

ALTER TABLE audit_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE audit_log FORCE ROW LEVEL SECURITY;

CREATE POLICY audit_log_tenant_select ON audit_log FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY audit_log_tenant_insert ON audit_log FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
