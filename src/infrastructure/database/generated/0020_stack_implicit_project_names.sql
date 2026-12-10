-- Older imports could store only the display name in Citadel and the actual
-- Docker project in the reservation. Repair the active and applied specs only when that
-- reservation proves a unique deployed identity on the same platform.
WITH repaired AS (
    UPDATE stackreleases release
    SET spec = jsonb_set(release.spec - 'projectName', '{ProjectName}', to_jsonb(r.namespace))
    FROM stacks s
    JOIN stackswarmnamespacereservations r ON r.stackid = s.id
    WHERE release.id = s.currentstackreleaseid AND release.stackid = s.id
      AND r.platformid = release.platformid AND r.applyingreleaseid IS NULL
      AND jsonb_typeof(release.spec) = 'object'
      AND r.namespace COLLATE "C" ~ '^[a-z0-9][a-z0-9_-]{0,62}$'
      AND COALESCE(release.spec->>'ProjectName', release.spec->>'projectName') IS NULL
      AND r.namespace <> COALESCE(NULLIF(trim(both '-' from regexp_replace(
          lower(s.name COLLATE "C"), '[^a-z0-9_-]', '-', 'g')), ''), 'stack-' || replace(s.id::text, '-', ''))
      AND NOT EXISTS (SELECT 1 FROM stackswarmnamespacereservations other
          WHERE other.stackid = s.id AND (other.platformid, other.namespace) <> (r.platformid, r.namespace))
    RETURNING release.stackid, release.platformid, r.namespace
)
UPDATE stacks s
SET healthappliedspec = jsonb_set(s.healthappliedspec - 'projectName', '{ProjectName}', to_jsonb(repaired.namespace))
FROM repaired
WHERE s.id = repaired.stackid AND s.healthappliedplatformid = repaired.platformid
  AND jsonb_typeof(s.healthappliedspec) = 'object'
  AND COALESCE(s.healthappliedspec->>'ProjectName', s.healthappliedspec->>'projectName') IS NULL;
