CREATE TABLE passkeys (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    credential_id bytea NOT NULL UNIQUE,
    passkey jsonb NOT NULL,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    created_at timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz NULL
);

CREATE INDEX passkeys_user_id_idx ON passkeys (user_id);

CREATE TABLE webauthn_ceremonies (
    token_hash bytea PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id uuid NULL REFERENCES users(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('register', 'authenticate', 'reauth')),
    state jsonb NOT NULL,
    expires_at timestamptz NOT NULL
);

CREATE INDEX webauthn_ceremonies_expires_at_idx ON webauthn_ceremonies (expires_at);

ALTER TABLE auth_events
    DROP CONSTRAINT auth_events_kind_check,
    ADD CONSTRAINT auth_events_kind_check CHECK (kind IN ('login_succeeded', 'login_failed',
        'login_throttled', 'logout', 'device_trusted', 'password_rehashed', 'password_changed',
        'password_change_failed', 'session_revoked', 'sessions_revoked', 'device_revoked',
        'mfa_challenge_issued', 'mfa_succeeded', 'mfa_failed', 'mfa_enabled', 'mfa_disabled',
        'recovery_code_used', 'recovery_codes_regenerated', 'reauthenticated', 'reauth_failed',
        'passkey_registered', 'passkey_renamed', 'passkey_removed', 'passkey_login_succeeded',
        'passkey_login_failed'));

ALTER TABLE login_attempts
    DROP CONSTRAINT login_attempts_scope_check,
    ADD CONSTRAINT login_attempts_scope_check
    CHECK (scope IN ('legacy', 'email_ip', 'ip', 'email', 'device', 'password_change', 'mfa',
        'reauth', 'passkey'));

ALTER TABLE passkeys ENABLE ROW LEVEL SECURITY;
ALTER TABLE passkeys FORCE ROW LEVEL SECURITY;
ALTER TABLE webauthn_ceremonies ENABLE ROW LEVEL SECURITY;
ALTER TABLE webauthn_ceremonies FORCE ROW LEVEL SECURITY;
