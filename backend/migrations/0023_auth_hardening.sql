CREATE TABLE trusted_devices (
    token_hash bytea PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL
);

CREATE INDEX trusted_devices_user_id_idx ON trusted_devices (user_id);

ALTER TABLE login_attempts
    ADD COLUMN scope text NOT NULL DEFAULT 'legacy'
    CHECK (scope IN ('legacy', 'email_ip', 'ip', 'email', 'device'));

DROP INDEX login_attempts_key_hash_attempted_at_idx;

CREATE INDEX login_attempts_scope_key_hash_attempted_at_idx
    ON login_attempts (scope, key_hash, attempted_at);

CREATE TABLE auth_events (
    id bigserial PRIMARY KEY,
    user_id uuid NULL REFERENCES users(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('login_succeeded', 'login_failed', 'login_throttled',
        'logout', 'device_trusted', 'password_rehashed')),
    ip inet NULL,
    user_agent text NULL CHECK (char_length(user_agent) <= 200),
    device boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX auth_events_user_id_created_at_idx ON auth_events (user_id, created_at DESC);

ALTER TABLE trusted_devices ENABLE ROW LEVEL SECURITY;
ALTER TABLE trusted_devices FORCE ROW LEVEL SECURITY;
ALTER TABLE auth_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE auth_events FORCE ROW LEVEL SECURITY;
