, workloads AS (
    SELECT d.id,d.name,1 AS kind,a.policyrevision,a.evaluatedat,a.findings,a.complete
    FROM deployments d LEFT JOIN workloadassessments a ON a.deploymentid=d.id AND a.platformid=d.platformid
    WHERE d.platformid=$2
    UNION ALL
    SELECT s.id,s.name,2 AS kind,a.policyrevision,a.evaluatedat,a.findings,a.complete
    FROM stackreleases r JOIN stacks s ON s.id=r.stackid AND s.currentstackreleaseid=r.id
    LEFT JOIN workloadassessments a ON a.stackid=s.id AND a.platformid=r.platformid
    WHERE r.platformid=$2
    UNION ALL
    SELECT s.id,s.name,20 AS kind,a.policyrevision,a.evaluatedat,a.findings,a.complete
    FROM swarmservices s LEFT JOIN workloadassessments a ON a.swarmserviceid=s.id AND a.platformid=s.platformid
    WHERE s.platformid=$2
), visible AS (
    SELECT w.* FROM workloads w WHERE ($3 OR EXISTS (
    SELECT 1 FROM actor_scope s JOIN actorroles ar ON s.actorid=ar.actorid
    JOIN permissions p ON p.roleid=ar.roleid
    WHERE p.resourcetype=w.kind AND p.permissionlevel=ANY($4)
) OR EXISTS (
    SELECT 1 FROM actor_scope s JOIN resourceaccesses a ON s.actorid=a.actorid
    WHERE a.resourcetype=w.kind AND a.resourceid=w.id AND a.permissionlevel=ANY($4)
))
)
SELECT counts.unevaluated, findings.*
FROM (SELECT count(*) FILTER (WHERE complete IS NOT TRUE OR policyrevision IS DISTINCT FROM (SELECT policyrevision FROM platforms WHERE id=$2)) AS unevaluated FROM visible) counts
LEFT JOIN (
    SELECT * FROM visible WHERE cardinality(findings)>0
    ORDER BY evaluatedat DESC,kind,id LIMIT 51
) findings ON true
ORDER BY findings.evaluatedat DESC,findings.kind,findings.id
