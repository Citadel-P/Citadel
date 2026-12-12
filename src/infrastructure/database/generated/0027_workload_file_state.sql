-- A partial Apply can leave several sets live until the next full Apply.
ALTER TABLE stacks ADD COLUMN mixedfiles boolean NOT NULL DEFAULT false;

-- Retain the acknowledged Service metadata to rehash a Scale without
-- acknowledging unrelated edits. Unknown baselines stay unknown until Apply.
ALTER TABLE swarmservices ADD COLUMN lastappliedspec jsonb;
UPDATE swarmservices SET lastappliedspec=spec
WHERE lastapplieddesiredspechash=desiredspechash AND controlstate='Idle';

-- Older revisions have no claim history. Only new, never-claimed drafts
-- may be collected when superseded.
ALTER TABLE workloadconfigfiles ADD COLUMN claimed boolean NOT NULL DEFAULT true;
ALTER TABLE workloadconfigfiles ALTER COLUMN claimed SET DEFAULT false;
ALTER TABLE stackfilesets ADD COLUMN claimed boolean NOT NULL DEFAULT true;
ALTER TABLE stackfilesets ALTER COLUMN claimed SET DEFAULT false;
