ALTER TABLE payments
    DROP CONSTRAINT payments_method_check,
    ADD CONSTRAINT payments_method_check
    CHECK (method IN ('bank_transfer', 'cash', 'card', 'direct_debit', 'payment_provider', 'other',
        'opening_balance'));
