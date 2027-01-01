-- Keep the original Stack version for request replay and deployment admission.
-- Until an image check advances this value, use the committed Apply version.
ALTER TABLE workflowruns ADD COLUMN healthstackversion bigint;
