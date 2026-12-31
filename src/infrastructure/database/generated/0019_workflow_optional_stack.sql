-- A saved Script or Deployment path has no Stack reservation.
ALTER TABLE workflowruns
    ALTER COLUMN stackid DROP NOT NULL,
    ALTER COLUMN policyid DROP NOT NULL,
    ADD CONSTRAINT workflowruns_targets_check CHECK (
        (stackid IS NOT NULL AND policyid IS NOT NULL)
        OR (stackid IS NULL AND policyid IS NULL AND plan IS NOT NULL
            AND stackversion=0 AND policyversion=0
            AND stage IN ('Script','Deployment','Delay'))
    );
CREATE UNIQUE INDEX ix_workflowruns_active_definition
    ON workflowruns ((plan->'definition'->>'id'))
    WHERE finishedat IS NULL AND stackid IS NULL;
