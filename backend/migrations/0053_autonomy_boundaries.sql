ALTER TABLE ai_proposals
    ADD COLUMN untrusted boolean NOT NULL DEFAULT false;

ALTER TABLE ai_tool_autonomy
    ADD COLUMN max_amount_per_day numeric(14, 2) NULL CHECK (max_amount_per_day > 0);
