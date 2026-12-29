-- Optional display metadata belongs to the last guarded workload image check.
ALTER TABLE deployments ADD COLUMN autoupdatestate_imagedetails jsonb;
ALTER TABLE swarmservices ADD COLUMN autoupdatestate_imagedetails jsonb;
