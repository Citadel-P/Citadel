-- A rejected retry reuses the successful release row. Restore the baseline
-- displaced by 0029 only when the latest successful operation proves it.
UPDATE stacks s SET lastappliedspec = r.spec
FROM stackreleases r
JOIN platforms p ON p.id = r.platformid
CROSS JOIN LATERAL (
    SELECT a.platformid, a.eventtype, a.createdbyactorid,
           CASE WHEN pg_input_is_valid(a.info, 'jsonb') THEN
               a.info::jsonb -> (CASE WHEN a.eventtype = 'StackRollback' THEN 'NewStack' ELSE 'Stack' END)
                             -> 'StackRelease'
           END AS snapshot
    FROM activityevents a
    WHERE a.resourceid = r.stackid AND a.resourcetype = 'Stack'
      AND a.eventtype IN ('StackApplied', 'StackRollback')
      AND a.status IN ('Success', 'Warning')
    ORDER BY a.createdat DESC, a.id DESC
    LIMIT 1
) history
WHERE r.id = s.currentstackreleaseid AND r.stackid = s.id
  AND r.status IN ('Applying', 'Failed', 'TimedOut')
  AND s.healthappliedspec IS NULL AND s.lastappliedspec IS DISTINCT FROM r.spec
  AND history.platformid = r.platformid
  AND history.snapshot->>'PlatformId' = r.platformid::text
  AND history.snapshot->>'Version' = r.version
  AND history.snapshot->'Spec' = r.spec
  AND r.spec->>'FileSetId' IS NOT DISTINCT FROM s.lastappliedfilesetid::text
  AND (s.lastappliedgitcommitsha IS NULL OR
       r.source->>'ResolvedCommitSha' = s.lastappliedgitcommitsha)
  -- Service-only Applies share the StackApplied event. Only the Standalone
  -- image and build workers request them, both as the system actor.
  AND (history.eventtype = 'StackRollback'
       OR p.platformdescriptor->>'$type' = 'DockerSwarm'
       OR history.createdbyactorid <> '00000000-0000-0000-0000-000000000001'
       OR (r.spec->>'UpdateBehavior' IN ('Disabled', 'Notify', 'StackAutoDeploy')
           AND r.spec->'BuildImageBindings' = '[]'::jsonb));
