-- Give visible workloads the same bounded prefix regardless of hidden owners.
-- Include the latter only for a platform-wide removal check.
, admitted AS (
    SELECT * FROM scoped_workloads WHERE visible OR $7
    ORDER BY visible DESC,kind,id LIMIT 2001
),
sizes AS (
    SELECT w.*, r.xmin::text revision, c.bytes IS NOT NULL sized, c.parsed, c.blocker,
        COALESCE(c.bytes, octet_length(COALESCE(r.spec->>'ComposeFile', r.spec->>'composeFile')), 0) bytes
    FROM admitted w LEFT JOIN stackreleases r ON r.id=w.releaseid
    LEFT JOIN unnest($4::uuid[], $5::text[], $6::int[], $8::boolean[], $9::boolean[]) c(id,revision,bytes,parsed,blocker)
        ON c.id=r.id AND c.revision=r.xmin::text
), budget AS (
    SELECT *, sum(CASE WHEN bytes<=4194304 THEN bytes ELSE 0 END) OVER (ORDER BY visible DESC,kind,id) consumed,
        -- Only a current release with a matching revision can keep cleanup
        -- blocked. Never skip references the current viewer may inspect.
        count(*) OVER () > 2000 OR bool_or(coalesce(blocker,false)) OVER () blocked
    FROM sizes
), decisions AS (
    SELECT *, bytes<=4194304 AND consumed<=4194304 AND (visible OR NOT blocked) admitted
    FROM budget
), reuse AS (
    SELECT *, sized AND (parsed OR NOT admitted) cached
    FROM decisions
)
SELECT w.visible,w.kind,w.refs,w.releaseid,w.revision,w.cached,w.bytes,
    -- A processing Stack needs its fallback project identity for the guard.
    CASE WHEN w.visible OR (w.kind=2 AND w.controlstate='Processing') THEN w.id END ownerid,
    CASE WHEN w.visible OR (w.kind=2 AND w.controlstate='Processing') THEN w.name END ownername,
    w.admitted,
    CASE WHEN w.admitted THEN COALESCE(r.spec->>'ComposeFile',r.spec->>'composeFile') END compose,
    COALESCE(r.spec->>'ProjectName',r.spec->>'projectName') projectname,
    CASE WHEN w.visible THEN w.status END ownerstatus,COALESCE(w.controlstate='Processing',false) ownerprocessing
FROM reuse w LEFT JOIN stackreleases r ON NOT w.cached AND r.id=w.releaseid ORDER BY w.visible DESC,w.kind,w.id
