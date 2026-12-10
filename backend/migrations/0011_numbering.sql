CREATE TABLE number_series (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('invoice', 'quote')),
    template text NOT NULL CHECK (char_length(template) BETWEEN 1 AND 60),
    reset text NOT NULL CHECK (reset IN ('yearly', 'monthly', 'never')),
    version integer NOT NULL DEFAULT 1,
    PRIMARY KEY (organization_id, kind)
);

CREATE TABLE number_counters (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    kind text NOT NULL,
    period text NOT NULL,
    last_value integer NOT NULL CHECK (last_value >= 0),
    PRIMARY KEY (organization_id, kind, period)
);

GRANT SELECT, INSERT, UPDATE ON number_series TO app_tenant;
GRANT SELECT, INSERT, UPDATE ON number_counters TO app_tenant;

ALTER TABLE number_series ENABLE ROW LEVEL SECURITY;
ALTER TABLE number_series FORCE ROW LEVEL SECURITY;
ALTER TABLE number_counters ENABLE ROW LEVEL SECURITY;
ALTER TABLE number_counters FORCE ROW LEVEL SECURITY;

CREATE POLICY number_series_tenant ON number_series FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY number_counters_tenant ON number_counters FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
