CREATE TABLE bank_statements (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    account_iban text NOT NULL CHECK (char_length(account_iban) BETWEEN 15 AND 34),
    statement_ref text NOT NULL CHECK (char_length(statement_ref) BETWEEN 1 AND 35),
    from_date date NULL,
    to_date date NULL,
    opening_balance numeric(14, 2) NULL,
    closing_balance numeric(14, 2) NULL,
    file_sha256 text NOT NULL CHECK (file_sha256 ~ '^[0-9a-f]{64}$'),
    imported_by uuid NOT NULL REFERENCES users(id),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT bank_statements_ref_unique UNIQUE (organization_id, account_iban, statement_ref)
);

CREATE INDEX bank_statements_file_idx ON bank_statements (organization_id, file_sha256);
CREATE INDEX bank_statements_created_idx ON bank_statements (organization_id, created_at DESC, id DESC);

CREATE TABLE bank_transactions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    statement_id uuid NOT NULL REFERENCES bank_statements(id) ON DELETE RESTRICT,
    position integer NOT NULL CHECK (position >= 1),
    booking_date date NOT NULL,
    value_date date NULL,
    amount numeric(14, 2) NOT NULL CHECK (amount <> 0),
    counterparty_name text NULL CHECK (char_length(counterparty_name) BETWEEN 1 AND 140),
    counterparty_iban text NULL CHECK (char_length(counterparty_iban) BETWEEN 1 AND 34),
    remittance text NULL CHECK (char_length(remittance) BETWEEN 1 AND 500),
    structured_ref text NULL CHECK (char_length(structured_ref) BETWEEN 1 AND 35),
    end_to_end_id text NULL CHECK (char_length(end_to_end_id) BETWEEN 1 AND 35),
    bank_ref text NULL CHECK (char_length(bank_ref) BETWEEN 1 AND 35),
    status text NOT NULL DEFAULT 'unmatched' CHECK (status IN ('unmatched', 'matched', 'ignored')),
    ignore_reason text NULL CHECK (char_length(ignore_reason) BETWEEN 1 AND 200),
    decided_by uuid NULL,
    decided_at timestamptz NULL,
    CONSTRAINT bank_transactions_position_unique UNIQUE (statement_id, position),
    CONSTRAINT bank_transactions_ignore_check
        CHECK ((status = 'ignored') = (ignore_reason IS NOT NULL)),
    CONSTRAINT bank_transactions_decision_check
        CHECK ((status = 'unmatched') = (decided_by IS NULL)
            AND (status = 'unmatched') = (decided_at IS NULL))
);

CREATE INDEX bank_transactions_booking_idx
    ON bank_transactions (organization_id, booking_date, position);
CREATE INDEX bank_transactions_status_idx ON bank_transactions (organization_id, status);

CREATE TABLE bank_matches (
    transaction_id uuid NOT NULL REFERENCES bank_transactions(id),
    payment_id uuid NOT NULL UNIQUE REFERENCES payments(id),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    PRIMARY KEY (transaction_id, payment_id)
);

GRANT SELECT, INSERT ON bank_statements TO app_tenant;
GRANT SELECT, INSERT, UPDATE ON bank_transactions TO app_tenant;
GRANT SELECT, INSERT ON bank_matches TO app_tenant;

ALTER TABLE bank_statements ENABLE ROW LEVEL SECURITY;
ALTER TABLE bank_statements FORCE ROW LEVEL SECURITY;
ALTER TABLE bank_transactions ENABLE ROW LEVEL SECURITY;
ALTER TABLE bank_transactions FORCE ROW LEVEL SECURITY;
ALTER TABLE bank_matches ENABLE ROW LEVEL SECURITY;
ALTER TABLE bank_matches FORCE ROW LEVEL SECURITY;

CREATE POLICY bank_statements_tenant_select ON bank_statements FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY bank_statements_tenant_insert ON bank_statements FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY bank_transactions_tenant_select ON bank_transactions FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY bank_transactions_tenant_insert ON bank_transactions FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY bank_transactions_tenant_update ON bank_transactions FOR UPDATE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY bank_matches_tenant_select ON bank_matches FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY bank_matches_tenant_insert ON bank_matches FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE FUNCTION bank_transactions_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (to_jsonb(OLD) - 'status' - 'ignore_reason' - 'decided_by' - 'decided_at')
        <> (to_jsonb(NEW) - 'status' - 'ignore_reason' - 'decided_by' - 'decided_at') THEN
        RAISE EXCEPTION 'immutable: bank transaction % is imported', OLD.id
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER bank_transactions_guard
    BEFORE UPDATE ON bank_transactions
    FOR EACH ROW EXECUTE FUNCTION bank_transactions_guard();

ALTER TABLE audit_log DROP CONSTRAINT audit_log_subject_type_check;

ALTER TABLE audit_log ADD CONSTRAINT audit_log_subject_type_check
    CHECK (subject_type IN ('client', 'document', 'payment', 'proposal', 'bank_statement',
        'bank_transaction'));
