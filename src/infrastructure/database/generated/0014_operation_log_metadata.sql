ALTER TABLE operationlogs
    ADD COLUMN kind text NOT NULL DEFAULT 'output' CHECK (kind IN ('output','policy','terminal')),
    ADD COLUMN truncated boolean NOT NULL DEFAULT false;
