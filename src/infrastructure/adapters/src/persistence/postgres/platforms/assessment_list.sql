, workloads AS (
    SELECT d.id,d.name,1 AS kind,a.policyrevision,a.evaluatedat,a.findings,a.complete,a.findingservices
    FROM deployments d LEFT JOIN workloadassessments a ON a.deploymentid=d.id AND a.platformid=d.platformid
    WHERE d.platformid=$2
    UNION ALL
    SELECT s.id,s.name,2 AS kind,a.policyrevision,a.evaluatedat,a.findings,a.complete,a.findingservices
    FROM stackreleases r JOIN stacks s ON s.id=r.stackid AND s.currentstackreleaseid=r.id
    LEFT JOIN workloadassessments a ON a.stackid=s.id AND a.platformid=r.platformid
    WHERE r.platformid=$2
    UNION ALL
    SELECT s.id,s.name,20 AS kind,a.policyrevision,a.evaluatedat,a.findings,a.complete,a.findingservices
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
), runtime_findings AS (
    SELECT COALESCE(f.deploymentid,f.stackid) AS id, CASE WHEN f.stackid IS NULL THEN 1 ELSE 2 END AS kind,
           min(f.policyrevision) AS oldest, max(f.policyrevision) AS newest, max(f.evaluatedat) AS evaluatedat, array_agg(DISTINCT message ORDER BY message) AS findings
    FROM containerpolicyfindings f
    JOIN containers c ON c.id=f.containerid AND c.platformid=f.platformid AND c.dockercontainerid=f.dockercontainerid
        AND c.deploymentid IS NOT DISTINCT FROM f.deploymentid AND verified_stack_owner(c) IS NOT DISTINCT FROM f.stackid
    CROSS JOIN LATERAL unnest(f.findings) AS reason(value)
    CROSS JOIN LATERAL (SELECT concat_ws(' — ',c.composeservicename,reason.value) AS message) AS detail
    WHERE f.platformid=$2 GROUP BY 1,2
), current_findings AS (
    SELECT v.id,v.name,v.kind,
           LEAST(w.oldest,r.oldest) AS policyrevision,
           LEAST(w.oldest,r.oldest) <> GREATEST(w.newest,r.newest) AS mixed_revisions,
           GREATEST(CASE WHEN cardinality(v.findings)>0 THEN v.evaluatedat END,r.evaluatedat) AS evaluatedat,v.complete,
           ARRAY(SELECT COALESCE(v.findingservices->key->>'message',key) AS reason FROM unnest(v.findings) AS key
                 UNION SELECT unnest(r.findings) ORDER BY reason LIMIT 64) AS findings
    FROM visible v LEFT JOIN runtime_findings r ON r.kind=v.kind AND r.id=v.id
    CROSS JOIN LATERAL (
        SELECT min(revision) AS oldest, max(revision) AS newest
        FROM (SELECT COALESCE((v.findingservices->reason->>'revision')::bigint,v.policyrevision) AS revision
              FROM unnest(v.findings) AS reason) scoped
    ) w
)
SELECT counts.unevaluated, (SELECT count(*) FROM (
    SELECT id,kind FROM current_findings WHERE cardinality(findings)>0
    UNION SELECT c.id,w.kind FROM workloadsecuritychecks c JOIN security_workloads w ON w.id=c.id AND w.platformid=c.platformid
    WHERE c.platformid=$2 AND cardinality(c.findings)>0 AND ($3 OR EXISTS (
        SELECT FROM actor_scope s JOIN actorroles ar ON s.actorid=ar.actorid JOIN permissions p ON p.roleid=ar.roleid WHERE p.resourcetype=w.kind AND p.permissionlevel=ANY($4))
        OR EXISTS(SELECT FROM actor_scope s JOIN resourceaccesses a ON s.actorid=a.actorid WHERE a.resourcetype=w.kind AND a.resourceid=w.id AND a.permissionlevel=ANY($4))))
    affected) AS affected,findings.*
FROM (SELECT count(*) FILTER (WHERE complete IS NOT TRUE OR policyrevision IS DISTINCT FROM (SELECT policyrevision FROM platforms WHERE id=$2)) AS unevaluated FROM visible) counts
LEFT JOIN (
    SELECT * FROM current_findings WHERE cardinality(findings)>0
    ORDER BY evaluatedat DESC,kind,id LIMIT 51
) findings ON true
ORDER BY findings.evaluatedat DESC,findings.kind,findings.id
