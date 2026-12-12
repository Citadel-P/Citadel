, active AS (SELECT * FROM workloadsecurityoverrides WHERE platformid=$2
), workloads AS (
    SELECT d.id,d.name,1 AS kind,a.settings FROM active a
    JOIN deployments d ON d.id=a.deploymentid AND d.platformid=$2
    UNION ALL
    SELECT s.id,s.name,2,a.settings FROM active a
    JOIN stacks s ON s.id=a.stackid
    JOIN stackreleases r ON r.id=s.currentstackreleaseid AND r.stackid=s.id AND r.platformid=$2
    UNION ALL
    SELECT s.id,s.name,20,a.settings FROM active a
    JOIN swarmservices s ON s.id=a.swarmserviceid AND s.platformid=$2
)
, visible AS (SELECT * FROM workloads w
WHERE $3 OR EXISTS (
    SELECT 1 FROM actor_scope s JOIN actorroles ar ON s.actorid=ar.actorid
    JOIN permissions p ON p.roleid=ar.roleid WHERE p.resourcetype=w.kind AND p.permissionlevel=ANY($4)
) OR EXISTS (
    SELECT 1 FROM actor_scope s JOIN resourceaccesses a ON s.actorid=a.actorid
    WHERE a.resourcetype=w.kind AND a.resourceid=w.id AND a.permissionlevel=ANY($4)
)
) SELECT p.policyrevision,w.* FROM platforms p LEFT JOIN visible w ON true WHERE p.id=$2
ORDER BY lower(w.name), w.kind, w.id
