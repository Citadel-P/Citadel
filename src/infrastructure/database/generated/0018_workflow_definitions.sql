CREATE TABLE workflowdefinitions (
    id uuid PRIMARY KEY,
    actorid uuid NOT NULL REFERENCES actors(id) ON DELETE CASCADE,
    rowversion bigint NOT NULL CHECK (rowversion > 0),
    definition jsonb NOT NULL,
    CHECK ((definition->>'id')::uuid=id AND (definition->>'version')::bigint=rowversion)
);
CREATE INDEX ix_workflowdefinitions_actor ON workflowdefinitions(actorid);

-- Runs retain their own execution plan even after edits or deletion.
ALTER TABLE workflowruns DROP CONSTRAINT workflowruns_stage_check,
    ADD CONSTRAINT workflowruns_stage_check CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering','Delay','Script','Deployment')),
    ADD COLUMN plan jsonb,
    ADD COLUMN nodeindex integer NOT NULL DEFAULT 0 CHECK (nodeindex BETWEEN 0 AND 31),
    ADD COLUMN children jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN resumeat timestamptz;
