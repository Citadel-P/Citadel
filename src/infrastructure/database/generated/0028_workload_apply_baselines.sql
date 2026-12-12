-- Keep the last full Apply independent of health snapshots, which expire on claim.
ALTER TABLE stacks ADD COLUMN lastappliedspec jsonb;
UPDATE stacks s SET lastappliedspec = COALESCE(s.healthappliedspec, r.spec)
FROM stackreleases r WHERE r.id=s.currentstackreleaseid AND r.status <> 'Created';

-- Use retained Apply history when available. Adopted workloads and installations
-- with pruned history start tracking configuration edits from the current spec.
ALTER TABLE deployments ADD COLUMN lastappliedspec jsonb;
UPDATE deployments d SET lastappliedspec = COALESCE((
    SELECT a.info::jsonb #> '{Deployment,Spec}' FROM activityevents a
    WHERE a.resourceid=d.id AND a.eventtype='DeploymentApplied'
      AND a.status IN ('Success','Warning')
    ORDER BY a.createdat DESC, a.id DESC LIMIT 1
), d.spec) WHERE d.status <> 'Created';
