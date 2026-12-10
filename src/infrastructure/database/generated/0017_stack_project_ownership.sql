-- A replacement holds its new namespace alongside the deployed one until it finishes.
ALTER TABLE stackswarmnamespacereservations
    DROP CONSTRAINT pk_stackswarmnamespacereservations,
    ADD PRIMARY KEY USING INDEX ix_stackswarmnamespacereservations_platform_namespace,
    ADD COLUMN applyingreleaseid uuid,
    ADD COLUMN importedownerid uuid,
    ADD COLUMN importedcontainers text[] NOT NULL DEFAULT '{}',
    ADD COLUMN verifiednetworks text[] NOT NULL DEFAULT '{}';
CREATE INDEX ix_stack_project_reservations_stack ON stackswarmnamespacereservations (stackid);

-- Older Compose imports only linked container inventory. Preserve an unambiguous
-- project before a failed replacement can remove its last attached container.
INSERT INTO stackswarmnamespacereservations(stackid, platformid, namespace, createdat)
SELECT DISTINCT c.stackid, c.platformid, c.stack, now()
FROM containers c
WHERE c.stackid IS NOT NULL AND c.stack IS NOT NULL AND NOT c.isswarmtask AND NOT c.issystem
  AND NOT EXISTS (SELECT 1 FROM stackswarmnamespacereservations r WHERE r.stackid=c.stackid)
  AND NOT EXISTS (SELECT 1 FROM containers other WHERE other.stackid=c.stackid
      AND other.stack IS NOT NULL AND NOT other.isswarmtask
      AND (other.platformid,other.stack)<>(c.platformid,c.stack))
  AND NOT EXISTS (SELECT 1 FROM containers other WHERE other.platformid=c.platformid
      AND other.stack=c.stack AND NOT other.isswarmtask AND other.stackid IS DISTINCT FROM c.stackid)
ON CONFLICT(platformid,namespace) DO NOTHING;

ALTER TABLE stackwebhookdeployqueue ADD COLUMN comparepaths boolean NOT NULL DEFAULT false;
