, visible AS (
    SELECT w.*,p.status AS platformstatus,p.workloadpolicy->>'mode' AS mode,p.policyrevision,
        w.kind=20 OR (w.kind=2 AND p.platformdescriptor->>'$type'='DockerSwarm') AS template,
        c.generation,c.acknowledged,c.revision,c.completedat,c.observedat,c.lastattemptat,CASE WHEN c.outcome='Unverified' THEN c.attemptissue END AS attemptissue,c.outcome,c.validuntil,
        c.raisedlimits,c.findings,c.truncated,c.manual,c.attempt,c.dueat
    FROM security_workloads w JOIN platforms p ON p.id=w.platformid
    LEFT JOIN workloadsecuritychecks c ON c.platformid=w.platformid AND c.id=w.id
    WHERE w.platformid=$2 AND ($3 OR EXISTS (
        SELECT FROM actor_scope s JOIN actorroles ar ON s.actorid=ar.actorid JOIN permissions p ON p.roleid=ar.roleid
        WHERE p.resourcetype=w.kind AND p.permissionlevel=ANY($4)
    ) OR EXISTS (
        SELECT FROM actor_scope s JOIN resourceaccesses a ON s.actorid=a.actorid
        WHERE a.resourcetype=w.kind AND a.resourceid=w.id AND a.permissionlevel=ANY($4)
    ))
), results AS (
    SELECT *,CASE WHEN draft THEN 'Not deployed' WHEN mode='Disabled' THEN 'Disabled' WHEN platformstatus<>'Online' THEN 'Offline'
        WHEN NOT coalesce(busy,false) AND outcome='Complete' AND revision=policyrevision AND generation=acknowledged AND validuntil>now() THEN 'Current'
        WHEN outcome='Unverified' THEN 'Unverified' WHEN completedat IS NOT NULL THEN 'Stale' ELSE 'Pending' END AS state
    FROM visible
)
SELECT summary.*,details.*,
    (SELECT CASE WHEN p.status='Online' AND EXISTS (SELECT FROM containers c WHERE c.platformid=p.id AND projectionobservedat IS NOT NULL)
          AND NOT EXISTS (SELECT FROM containers c WHERE c.platformid=p.id AND projectionstalesince IS NOT NULL)
        THEN (SELECT count(*) FROM containers c WHERE c.platformid=p.id AND c.stackid IS NULL AND c.deploymentid IS NULL AND NOT c.isswarmtask AND NOT c.issystem)
     END FROM platforms p WHERE p.id=$2) AS unmanaged
FROM (
    SELECT count(*) AS total,count(*) FILTER(WHERE draft) AS drafts,count(*) FILTER(WHERE state='Current') AS complete,
        count(*) FILTER(WHERE state='Current' AND cardinality(findings)>0) AS deviations,
        min(validuntil) FILTER(WHERE state='Current') AS coveragevaliduntil,
        min(dueat) FILTER(WHERE NOT coalesce(draft,false) AND NOT coalesce(busy,false) AND mode<>'Disabled' AND platformstatus='Online') AS deadline,
        bool_or((manual OR outcome='Continuing') AND NOT draft) IS TRUE AS queued,
        bool_or(attempt IS NOT NULL AND dueat>now() AND mode<>'Disabled') IS TRUE AS running,
        max(completedat) AS latest FROM results
) summary LEFT JOIN (
    SELECT id,kind,name,state,template,revision,observedat,lastattemptat,attemptissue,completedat,validuntil,
        findings,truncated,raisedlimits FROM results WHERE state<>'Not deployed'
    ORDER BY cardinality(findings)>0 DESC NULLS LAST,state='Unverified' DESC,state='Current',name,id LIMIT 51
) details ON true ORDER BY cardinality(details.findings)>0 DESC NULLS LAST,details.state='Unverified' DESC,details.state='Current',details.name,details.id
