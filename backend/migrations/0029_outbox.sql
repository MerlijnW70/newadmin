CREATE TABLE outbox_events (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    topic text NOT NULL CHECK (topic ~ '^[a-z][a-z_]*(\.[a-z][a-z_]*)+$'),
    subject_type text NULL,
    subject_id uuid NULL,
    payload jsonb NOT NULL,
    audit_id bigint NULL REFERENCES audit_log(id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    routed_at timestamptz NULL,
    CONSTRAINT outbox_events_subject_check CHECK ((subject_type IS NULL) = (subject_id IS NULL))
);

CREATE INDEX outbox_events_unrouted_idx ON outbox_events (created_at, id) WHERE routed_at IS NULL;
CREATE INDEX outbox_events_tenant_created_idx ON outbox_events (tenant_id, created_at DESC);

CREATE TABLE outbox_deliveries (
    event_id uuid NOT NULL REFERENCES outbox_events(id) ON DELETE CASCADE,
    handler text NOT NULL CHECK (char_length(handler) BETWEEN 1 AND 100),
    status text NOT NULL CHECK (status IN ('pending', 'delivered', 'dead')),
    attempts int NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    available_at timestamptz NOT NULL,
    last_error text NULL CHECK (char_length(last_error) <= 500),
    delivered_at timestamptz NULL,
    PRIMARY KEY (event_id, handler)
);

CREATE INDEX outbox_deliveries_due_idx ON outbox_deliveries (available_at) WHERE status = 'pending';
CREATE INDEX outbox_deliveries_status_idx ON outbox_deliveries (status, event_id);

GRANT SELECT, INSERT ON outbox_events TO app_tenant;
GRANT SELECT ON outbox_deliveries TO app_tenant;
GRANT UPDATE (status, attempts, available_at, last_error) ON outbox_deliveries TO app_tenant;

ALTER TABLE outbox_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE outbox_events FORCE ROW LEVEL SECURITY;
ALTER TABLE outbox_deliveries ENABLE ROW LEVEL SECURITY;
ALTER TABLE outbox_deliveries FORCE ROW LEVEL SECURITY;

CREATE POLICY outbox_events_tenant_select ON outbox_events FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY outbox_events_tenant_insert ON outbox_events FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY outbox_deliveries_tenant_select ON outbox_deliveries FOR SELECT
    USING (EXISTS (
        SELECT 1 FROM outbox_events e
        WHERE e.id = outbox_deliveries.event_id
          AND e.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));

CREATE POLICY outbox_deliveries_tenant_retry ON outbox_deliveries FOR UPDATE
    USING (status = 'dead' AND EXISTS (
        SELECT 1 FROM outbox_events e
        WHERE e.id = outbox_deliveries.event_id
          AND e.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ))
    WITH CHECK (status = 'pending' AND attempts = 0 AND last_error IS NULL AND EXISTS (
        SELECT 1 FROM outbox_events e
        WHERE e.id = outbox_deliveries.event_id
          AND e.tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid
    ));
