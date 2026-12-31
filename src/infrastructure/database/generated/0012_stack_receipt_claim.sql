CREATE UNIQUE INDEX ix_operationreceipts_stack_claim ON operationreceipts (targetid, claimversion)
    WHERE kind IN ('Stack', 'Rollback') AND finishedat IS NULL;
