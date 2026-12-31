CREATE TABLE operationlogs (
    operationid text NOT NULL REFERENCES operationreceipts(id) ON DELETE CASCADE,
    sequence integer NOT NULL CHECK (sequence > 0),
    createdat timestamptz NOT NULL,
    stage text,
    severity text NOT NULL CHECK (severity IN ('info','warning','error','success')),
    message text NOT NULL CHECK (octet_length(message) <= 4096),
    PRIMARY KEY (operationid, sequence)
);
CREATE INDEX ix_operationlogs_retention ON operationlogs (createdat);
