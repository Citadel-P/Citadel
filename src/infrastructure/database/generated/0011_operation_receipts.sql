-- Only streaming operations without a native run history need receipts.
CREATE TABLE operationreceipts (
    id text PRIMARY KEY,
    actorid uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('Deployment', 'Stack', 'Rollback', 'Pull')),
    targetid uuid NOT NULL,
    platformid uuid NOT NULL,
    name text NOT NULL,
    claimversion bigint,
    releaseid uuid,
    activityid uuid,
    status text NOT NULL DEFAULT 'Running' CHECK (status IN ('Running', 'Succeeded', 'Failed', 'Warning', 'Unconfirmed')),
    startedat timestamptz NOT NULL DEFAULT clock_timestamp(),
    finishedat timestamptz
);
CREATE INDEX ix_operationreceipts_started ON operationreceipts (startedat);
