-- Manual runs of the built-in Back up and deploy workflow. Each child
-- association is written inside the native admission transaction.
CREATE TABLE workflowruns (
    id uuid PRIMARY KEY,
    actorid uuid NOT NULL,
    stackid uuid NOT NULL,
    policyid uuid NOT NULL,
    channelid uuid NOT NULL,
    stackversion bigint NOT NULL,
    policyversion bigint NOT NULL,
    channelversion text NOT NULL,
    stage text NOT NULL CHECK (stage IN ('Backup','Deploy','Health','Notify','Delivering')),
    status text NOT NULL DEFAULT 'Running' CHECK (status IN ('Running','Succeeded','Failed','Cancelled','Unconfirmed')),
    cancelrequested boolean NOT NULL DEFAULT false,
    backuprunid uuid UNIQUE,
    operationid text UNIQUE,
    releaseid uuid,
    snapshots text[] NOT NULL DEFAULT '{}',
    deployedcontainers text[] NOT NULL DEFAULT '{}',
    failedstep text,
    reason text,
    delivery text,
    healthafter timestamptz,
    healthyat timestamptz,
    startedat timestamptz NOT NULL DEFAULT clock_timestamp(),
    finishedat timestamptz,
    nextcheck timestamptz NOT NULL DEFAULT clock_timestamp(),
    rowversion bigint NOT NULL DEFAULT 0,
    CHECK ((status = 'Running') = (finishedat IS NULL)),
    CHECK (operationid IS NULL OR (backuprunid IS NOT NULL AND cardinality(snapshots)>0))
);
CREATE UNIQUE INDEX ix_workflowruns_active ON workflowruns(stackid) WHERE finishedat IS NULL;
CREATE INDEX ix_workflowruns_due ON workflowruns(nextcheck,id) WHERE finishedat IS NULL;
CREATE INDEX ix_workflowruns_actor ON workflowruns(actorid,startedat DESC);
