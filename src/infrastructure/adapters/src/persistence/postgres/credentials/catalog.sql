, grants AS (
    SELECT p.resourcetype, p.permissionlevel,p.specificpermissions, NULL::uuid AS resourceid FROM actor_scope s
    JOIN actorroles a ON a.actorid=s.actorid JOIN permissions p ON p.roleid=a.roleid
    WHERE p.resourcetype IN (1,2,3,4,5,11,15,18,20) AND p.permissionlevel IN (1,2,4)
    UNION ALL
    SELECT a.resourcetype,a.permissionlevel,a.specificpermissions,a.resourceid FROM actor_scope s
    JOIN resourceaccesses a ON a.actorid=s.actorid
    WHERE a.resourcetype IN (1,2,3,4,5,11,15,18,20) AND a.permissionlevel IN (1,2,4)
), visible AS (
    SELECT id, name, description, usage, method, destination, mountpath, providerproject, providerenvironment, providerconfig, rowversion, materialrevision,
           createdbyactorid, createdat, updatedat
    FROM credentials c WHERE ($3::uuid IS NULL OR c.id=$3)
    AND ($2 OR EXISTS (SELECT FROM grants WHERE resourcetype=5 AND resourceid IS NULL)
        OR c.id IN (SELECT resourceid FROM grants WHERE resourcetype=5 AND resourceid IS NOT NULL))
), uses AS (
    SELECT r.credentialid,r.id,r.name,'GitRepository' AS kind, true AS supports_read_check,
           ($2 OR EXISTS (SELECT FROM grants WHERE resourcetype=4 AND permissionlevel >= 2 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=4 AND permissionlevel >= 2 AND resourceid IS NOT NULL)) AS can_write
    FROM gitrepositories r
    JOIN visible c ON c.id=r.credentialid
    WHERE $2 OR EXISTS (SELECT FROM grants WHERE resourcetype=4 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=4 AND resourceid IS NOT NULL)
    UNION ALL
    SELECT r.credentialid,r.id,r.name,'Registry',
           r.status <> 'Disabled' AND c.method IN ('DockerHub', 'GitHub'),
           ($2 OR EXISTS (SELECT FROM grants WHERE resourcetype=3 AND permissionlevel >= 2 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=3 AND permissionlevel >= 2 AND resourceid IS NOT NULL))
    FROM registries r
    JOIN visible c ON c.id=r.credentialid
    WHERE $2 OR EXISTS (SELECT FROM grants WHERE resourcetype=3 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=3 AND resourceid IS NOT NULL)
    UNION ALL
    SELECT d.credentialid,d.id,d.name,'SecretDefinition',false,false
    FROM secretdefinitions d JOIN visible c ON c.id=d.credentialid
    WHERE $2 OR EXISTS (
        SELECT FROM secretusegrants g JOIN grants p
        ON p.resourcetype=CASE g.scope WHEN 'Global' THEN 11 WHEN 'Stack' THEN 2
             WHEN 'Deployment' THEN 1 WHEN 'SwarmService' THEN 20
             WHEN 'Build' THEN 18 WHEN 'BackupRepository' THEN 15 END
        AND (p.resourceid IS NULL OR p.resourceid=g.resourceid)
        WHERE g.secretid=d.id AND CASE
            WHEN g.scope IN ('Build','BackupRepository') THEN p.permissionlevel>=2
            WHEN g.scope='Global' THEN p.resourceid IS NULL
            ELSE p.specificpermissions & 32=32 END
    )
)
