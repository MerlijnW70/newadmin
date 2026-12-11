CREATE TABLE ai_autonomy (
    organization_id uuid PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    deadline_days integer NOT NULL DEFAULT 3 CHECK (deadline_days BETWEEN 1 AND 10),
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_by uuid NULL REFERENCES users(id),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE ai_tool_autonomy (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    tool text NOT NULL CHECK (char_length(tool) BETWEEN 1 AND 100),
    level text NOT NULL CHECK (level IN ('propose', 'notify', 'autonomous')),
    max_amount numeric(14, 2) NULL CHECK (max_amount > 0),
    PRIMARY KEY (organization_id, tool)
);

ALTER TABLE ai_proposals
    ADD COLUMN approval text NOT NULL DEFAULT 'pending_review'
        CHECK (approval IN ('pending_review', 'human_approved', 'auto_approved')),
    ADD COLUMN policy_version integer NULL,
    ADD COLUMN due_at timestamptz NULL,
    ADD COLUMN acknowledged_at timestamptz NULL,
    ADD COLUMN acknowledged_by uuid NULL REFERENCES users(id);

UPDATE ai_proposals SET due_at = created_at + interval '3 days';

UPDATE ai_proposals
SET approval = 'human_approved', acknowledged_at = decided_at, acknowledged_by = decided_by
WHERE status = 'applied';

ALTER TABLE ai_proposals
    ALTER COLUMN due_at SET NOT NULL,
    ADD CONSTRAINT ai_proposals_auto_approved_check
        CHECK (approval <> 'auto_approved' OR policy_version IS NOT NULL),
    ADD CONSTRAINT ai_proposals_human_approved_check
        CHECK (approval <> 'human_approved' OR decided_by IS NOT NULL);

GRANT SELECT, INSERT, UPDATE ON ai_autonomy TO app_tenant;
GRANT SELECT, INSERT, UPDATE ON ai_tool_autonomy TO app_tenant;

ALTER TABLE ai_autonomy ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_autonomy FORCE ROW LEVEL SECURITY;
ALTER TABLE ai_tool_autonomy ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_tool_autonomy FORCE ROW LEVEL SECURITY;

CREATE POLICY ai_autonomy_tenant_select ON ai_autonomy FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_autonomy_tenant_insert ON ai_autonomy FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_autonomy_tenant_update ON ai_autonomy FOR UPDATE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_tool_autonomy_tenant_select ON ai_tool_autonomy FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_tool_autonomy_tenant_insert ON ai_tool_autonomy FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY ai_tool_autonomy_tenant_update ON ai_tool_autonomy FOR UPDATE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
