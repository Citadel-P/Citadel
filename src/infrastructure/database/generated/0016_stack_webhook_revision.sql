-- Revision materialized for this webhook attempt; the incoming SHA is optional.
ALTER TABLE stackwebhookdeployqueue ADD COLUMN resolvedcommitsha text;
