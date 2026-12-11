ALTER TABLE sessions
    ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD COLUMN ip inet NULL,
    ADD COLUMN user_agent text NULL CHECK (char_length(user_agent) <= 200),
    ADD COLUMN device_hash bytea NULL,
    ADD CONSTRAINT sessions_id_key UNIQUE (id);

ALTER TABLE trusted_devices
    ADD COLUMN id uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD CONSTRAINT trusted_devices_id_key UNIQUE (id);

ALTER TABLE auth_events
    DROP CONSTRAINT auth_events_kind_check,
    ADD CONSTRAINT auth_events_kind_check CHECK (kind IN ('login_succeeded', 'login_failed',
        'login_throttled', 'logout', 'device_trusted', 'password_rehashed', 'password_changed',
        'password_change_failed', 'session_revoked', 'sessions_revoked', 'device_revoked'));

ALTER TABLE login_attempts
    DROP CONSTRAINT login_attempts_scope_check,
    ADD CONSTRAINT login_attempts_scope_check
    CHECK (scope IN ('legacy', 'email_ip', 'ip', 'email', 'device', 'password_change'));
