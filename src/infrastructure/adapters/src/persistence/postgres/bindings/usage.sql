, grants AS (
    SELECT p.resourcetype, p.permissionlevel, p.specificpermissions, NULL::uuid AS resourceid
    FROM actor_scope s JOIN actorroles a ON a.actorid=s.actorid JOIN permissions p ON p.roleid=a.roleid
    WHERE p.permissionlevel IN (1,2,4)
    UNION ALL
    SELECT a.resourcetype, a.permissionlevel, a.specificpermissions, a.resourceid
    FROM actor_scope s JOIN resourceaccesses a ON a.actorid=s.actorid
    WHERE a.permissionlevel IN (1,2,4)
), targets AS (
    SELECT 1 AS resource_type, 'Deployment' AS kind, id, name, lastappliedbindings FROM deployments
    UNION ALL SELECT 2, 'Stack', id, name, lastappliedbindings FROM stacks
    UNION ALL SELECT 20, 'SwarmService', id, name, lastappliedbindings FROM swarmservices
), workloads AS (
    SELECT t.* FROM targets t WHERE ($2::uuid IS NULL OR t.id=$2) AND EXISTS (
        SELECT FROM grants p WHERE p.resourcetype=t.resource_type AND p.specificpermissions & 32=32
          AND (p.resourceid IS NULL OR p.resourceid=t.id)
    )
), consumers AS (
    SELECT b.id AS bindingid, g.secretid, w.kind, w.id, w.name
    FROM workloads w CROSS JOIN LATERAL jsonb_each(
        CASE WHEN jsonb_typeof(w.lastappliedbindings)='object' THEN w.lastappliedbindings END
    ) applied
    LEFT JOIN secretusegrants g ON g.scope='Global' AND g.secretid::text=(applied.value #>> '{source,secret}')
    LEFT JOIN resourcebindings b ON b.scope='Global' AND b.id::text=(applied.value #>> '{source,id}')
        AND b.secretid::text IS NOT DISTINCT FROM (applied.value #>> '{source,secret}')
    WHERE b.id IS NOT NULL OR g.secretid IS NOT NULL
    UNION
    SELECT NULL, b.secretid, w.kind, w.id, w.name
    FROM workloads w JOIN resourcebindings b ON b.scope=w.kind AND b.resourceid=w.id
    WHERE b.secretid IS NOT NULL
    UNION
    SELECT NULL, (item->>'secretId')::uuid, 'Build', b.id, b.name
    FROM buildprojects b CROSS JOIN LATERAL jsonb_array_elements(b.buildsecrets) item
    WHERE b.archivedat IS NULL AND ($2 IS NULL OR b.id=$2)
      AND EXISTS (SELECT FROM grants p WHERE p.resourcetype=18 AND p.permissionlevel>=2
        AND (p.resourceid IS NULL OR p.resourceid=b.id))
    UNION
    SELECT NULL, secretid, 'BackupRepository', r.id, r.name
    FROM backuprepositories r CROSS JOIN LATERAL unnest(ARRAY[r.passwordsecretid,
        (r.spec->>'accessKeySecretId')::uuid, (r.spec->>'secretKeySecretId')::uuid,
        (r.spec->>'sessionTokenSecretId')::uuid]) secretid
    WHERE r.archivedat IS NULL AND ($2 IS NULL OR r.id=$2)
      AND EXISTS (SELECT FROM grants p WHERE p.resourcetype=15 AND p.permissionlevel>=2
        AND (p.resourceid IS NULL OR p.resourceid=r.id))
)
SELECT bindingid, secretid, kind, id, name FROM consumers c
WHERE EXISTS (SELECT FROM grants WHERE resourcetype=11 AND resourceid IS NULL)
  AND (bindingid IS NOT NULL OR EXISTS (
      SELECT FROM secretusegrants g WHERE g.secretid=c.secretid AND g.scope='Global'
  ))
ORDER BY name, kind, id, bindingid, secretid
