ALTER TABLE ai_proposals
    ADD COLUMN human_edits integer NOT NULL DEFAULT 0 CHECK (human_edits >= 0),
    ADD COLUMN edits_tracked boolean NOT NULL DEFAULT false;

ALTER TABLE ai_proposals ALTER COLUMN edits_tracked SET DEFAULT true;
