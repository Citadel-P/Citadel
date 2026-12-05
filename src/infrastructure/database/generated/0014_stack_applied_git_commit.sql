ALTER TABLE stacks ADD COLUMN lastappliedgitcommitsha text;

-- A recorded applied definition identifies the source of a completed full Apply.
UPDATE stacks s
SET lastappliedgitcommitsha = COALESCE(r.source->>'ResolvedCommitSha', r.source->>'resolvedCommitSha')
FROM stackreleases r
WHERE s.currentstackreleaseid = r.id
  AND s.healthappliedplatformid = r.platformid
  AND s.healthappliedspec IS NOT NULL
  AND s.stacksource = 'Git';
