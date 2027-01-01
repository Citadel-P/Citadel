-- A queued Script retains its input/output declarations across definition edits.
ALTER TABLE scripts ADD COLUMN contract jsonb NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE scriptruns
    ADD COLUMN contract jsonb NOT NULL DEFAULT '{}'::jsonb,
    ADD COLUMN outputs jsonb NOT NULL DEFAULT '{}'::jsonb;
