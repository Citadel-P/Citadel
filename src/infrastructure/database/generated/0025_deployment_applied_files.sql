-- Only an acknowledged Deployment Apply advances this metadata snapshot.
ALTER TABLE deployments ADD COLUMN lastappliedconfigfiles jsonb NOT NULL DEFAULT '[]'::jsonb;
