CREATE TABLE ai_proposals (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    created_by uuid NOT NULL REFERENCES users(id),
    summary text NOT NULL CHECK (char_length(summary) BETWEEN 1 AND 500),
    status text NOT NULL CHECK (status IN ('pending', 'rejected', 'applied', 'failed')),
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    failed_step integer NULL,
    error_code text NULL,
    error_message text NULL,
    decided_by uuid NULL REFERENCES users(id),
    decided_at timestamptz NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE ai_proposal_steps (
    proposal_id uuid NOT NULL REFERENCES ai_proposals(id) ON DELETE CASCADE,
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    position integer NOT NULL CHECK (position >= 0),
    tool text NOT NULL CHECK (char_length(tool) BETWEEN 1 AND 100),
    input jsonb NOT NULL,
    output jsonb NULL,
    PRIMARY KEY (proposal_id, position)
);

CREATE INDEX ai_proposals_organization_created_idx
    ON ai_proposals (organization_id, created_at DESC, id DESC);

GRANT SELECT, INSERT, UPDATE, DELETE ON ai_proposals TO app_tenant;
GRANT SELECT, INSERT, UPDATE, DELETE ON ai_proposal_steps TO app_tenant;

ALTER TABLE ai_proposals ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_proposals FORCE ROW LEVEL SECURITY;
ALTER TABLE ai_proposal_steps ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_proposal_steps FORCE ROW LEVEL SECURITY;

CREATE POLICY ai_proposals_tenant_select ON ai_proposals FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposals_tenant_insert ON ai_proposals FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposals_tenant_update ON ai_proposals FOR UPDATE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposals_tenant_delete ON ai_proposals FOR DELETE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposal_steps_tenant_select ON ai_proposal_steps FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposal_steps_tenant_insert ON ai_proposal_steps FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposal_steps_tenant_update ON ai_proposal_steps FOR UPDATE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_proposal_steps_tenant_delete ON ai_proposal_steps FOR DELETE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
