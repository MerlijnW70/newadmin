CREATE TABLE agent_rate (
    grant_id uuid NOT NULL REFERENCES agent_grants(id) ON DELETE CASCADE,
    window_start timestamptz NOT NULL,
    count int NOT NULL CHECK (count >= 1),
    PRIMARY KEY (grant_id, window_start)
);

CREATE INDEX agent_rate_window_start_idx ON agent_rate (window_start);

ALTER TABLE agent_rate ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_rate FORCE ROW LEVEL SECURITY;
