ALTER TABLE auth_events
    DROP CONSTRAINT auth_events_kind_check,
    ADD CONSTRAINT auth_events_kind_check CHECK (kind IN ('login_succeeded', 'login_failed',
        'login_throttled', 'logout', 'device_trusted', 'password_rehashed', 'password_changed',
        'password_change_failed', 'session_revoked', 'sessions_revoked', 'device_revoked',
        'mfa_challenge_issued', 'mfa_succeeded', 'mfa_failed', 'mfa_enabled', 'mfa_disabled',
        'recovery_code_used', 'recovery_codes_regenerated', 'reauthenticated', 'reauth_failed',
        'passkey_registered', 'passkey_renamed', 'passkey_removed', 'passkey_login_succeeded',
        'passkey_login_failed', 'password_breach_detected', 'email_verified', 'password_reset',
        'password_reset_requested', 'signup_requested', 'password_reset_issued_by_admin',
        'signin_unverified', 'account_reclaimed'));
