ALTER TABLE login_attempts
    DROP CONSTRAINT login_attempts_scope_check,
    ADD CONSTRAINT login_attempts_scope_check
    CHECK (scope IN ('legacy', 'email_ip', 'ip', 'email', 'device', 'password_change', 'mfa',
        'reauth', 'passkey', 'oauth_register', 'oauth_token', 'verify_resend', 'reset_email',
        'reset_ip', 'signup_existing', 'signup'));
