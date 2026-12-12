ALTER TABLE ai_proposals DROP CONSTRAINT ai_proposals_origin_check;

ALTER TABLE ai_proposals
    ADD CONSTRAINT ai_proposals_origin_check
        CHECK (origin IN ('chat', 'api', 'mcp', 'extraction'));
