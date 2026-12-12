-- 0028 could copy a rejected release into the baseline after an Apply
-- claim cleared health evidence. Keep independent full-Apply baselines.
-- Without matching successful history, leave the baseline unknown.
UPDATE stacks s SET lastappliedspec = (
    SELECT previous.spec
    FROM stackreleases previous
    WHERE previous.stackid = s.id AND previous.platformid = current_release.platformid
      AND previous.status = 'Healthy'
      AND previous.spec->>'FileSetId' IS NOT DISTINCT FROM s.lastappliedfilesetid::text
      AND (s.lastappliedgitcommitsha IS NULL OR
           previous.source->>'ResolvedCommitSha' = s.lastappliedgitcommitsha)
    ORDER BY previous.createdat DESC, previous.id DESC
    LIMIT 1
)
FROM stackreleases current_release
WHERE current_release.id = s.currentstackreleaseid
  AND current_release.status IN ('Applying', 'Failed', 'TimedOut')
  AND s.healthappliedspec IS NULL
  AND s.lastappliedspec = current_release.spec;
