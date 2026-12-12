CREATE TABLE reminder_policies (
    tenant_id uuid PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    enabled boolean NOT NULL DEFAULT true,
    level1_days integer NOT NULL DEFAULT 7,
    level2_days integer NOT NULL DEFAULT 21,
    level3_days integer NOT NULL DEFAULT 35,
    min_gap_days integer NOT NULL DEFAULT 7,
    auto_send boolean NOT NULL DEFAULT false,
    auto_send_by uuid NULL REFERENCES users(id),
    updated_at timestamptz NOT NULL DEFAULT now(),
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    CONSTRAINT reminder_policies_levels_check
        CHECK (1 <= level1_days AND level1_days < level2_days AND level2_days < level3_days
            AND level3_days <= 365),
    CONSTRAINT reminder_policies_gap_check CHECK (min_gap_days BETWEEN 1 AND 60),
    CONSTRAINT reminder_policies_auto_send_check CHECK (NOT auto_send OR auto_send_by IS NOT NULL)
);

CREATE TABLE reminders (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    document_id uuid NOT NULL REFERENCES documents(id),
    level integer NOT NULL CHECK (level BETWEEN 1 AND 3),
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'sent', 'dismissed', 'cancelled')),
    outstanding_cents bigint NOT NULL CHECK (outstanding_cents > 0),
    days_overdue integer NOT NULL CHECK (days_overdue >= 1),
    prepared_at timestamptz NOT NULL DEFAULT now(),
    decided_at timestamptz NULL,
    decided_by uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    mail_id uuid NULL REFERENCES mail_messages(id),
    seq bigint GENERATED ALWAYS AS IDENTITY,
    CONSTRAINT reminders_level_once UNIQUE (tenant_id, document_id, level),
    CONSTRAINT reminders_sent_check CHECK ((status = 'sent') = (mail_id IS NOT NULL)),
    CONSTRAINT reminders_decided_check CHECK ((status = 'pending') = (decided_at IS NULL))
);

CREATE UNIQUE INDEX reminders_pending_idx ON reminders (tenant_id, document_id)
    WHERE status = 'pending';
CREATE UNIQUE INDEX reminders_seq_idx ON reminders (tenant_id, seq DESC);

GRANT SELECT, INSERT, UPDATE ON reminder_policies TO app_tenant;
GRANT SELECT, INSERT, UPDATE ON reminders TO app_tenant;

ALTER TABLE reminder_policies ENABLE ROW LEVEL SECURITY;
ALTER TABLE reminder_policies FORCE ROW LEVEL SECURITY;
ALTER TABLE reminders ENABLE ROW LEVEL SECURITY;
ALTER TABLE reminders FORCE ROW LEVEL SECURITY;

CREATE POLICY reminder_policies_tenant_select ON reminder_policies FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY reminder_policies_tenant_insert ON reminder_policies FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY reminder_policies_tenant_update ON reminder_policies FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY reminders_tenant_select ON reminders FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY reminders_tenant_insert ON reminders FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY reminders_tenant_update ON reminders FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
