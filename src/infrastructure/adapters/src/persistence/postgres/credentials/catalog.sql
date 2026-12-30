, visible AS (
    SELECT id, name, description, usage, method, destination, mountpath, providerproject, providerenvironment, providerconfig, rowversion, materialrevision,
           createdbyactorid, createdat, updatedat
    FROM credentials c WHERE ($3::uuid IS NULL OR c.id=$3)
    AND ($2 OR EXISTS (SELECT FROM grants WHERE resourcetype=5 AND resourceid IS NULL)
        OR c.id IN (SELECT resourceid FROM grants WHERE resourcetype=5 AND resourceid IS NOT NULL))
), provider_secrets AS (
    SELECT d.id, d.name, d.credentialid FROM secretdefinitions d JOIN visible v ON v.id=d.credentialid
), linked_secrets AS (
    -- Only real consumers qualify. A grant by itself can outlive a binding.
    SELECT d.credentialid, c.id, c.name, c.kind, d.name AS secret_name
    FROM provider_secrets d JOIN consumers c ON c.secretid=d.id
    WHERE EXISTS (SELECT FROM provider_secrets)
      AND EXISTS (
          SELECT FROM secretusegrants g WHERE g.secretid=d.id
          AND ((g.scope=c.kind AND g.resourceid=c.id)
            OR (g.scope='Global' AND ($2 OR EXISTS (
                SELECT FROM grants WHERE resourcetype=11 AND resourceid IS NULL
            ))))
      )
    UNION ALL
    -- Global definitions are managed together, including those awaiting their first use.
    SELECT d.credentialid, g.resourceid, 'Global bindings', 'Global', d.name
    FROM provider_secrets d JOIN secretusegrants g ON g.secretid=d.id AND g.scope='Global'
    WHERE $2 OR EXISTS (SELECT FROM grants WHERE resourcetype=11 AND resourceid IS NULL)
), uses AS (
    SELECT r.credentialid,r.id,r.name,'GitRepository' AS kind, true AS supports_read_check,
           ($2 OR EXISTS (SELECT FROM grants WHERE resourcetype=4 AND permissionlevel >= 2 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=4 AND permissionlevel >= 2 AND resourceid IS NOT NULL)) AS can_write,
           ARRAY[]::text[] AS secret_names
    FROM gitrepositories r
    JOIN visible c ON c.id=r.credentialid
    WHERE $2 OR EXISTS (SELECT FROM grants WHERE resourcetype=4 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=4 AND resourceid IS NOT NULL)
    UNION ALL
    SELECT r.credentialid,r.id,r.name,'Registry',
           r.status <> 'Disabled' AND c.method IN ('DockerHub', 'GitHub'),
           ($2 OR EXISTS (SELECT FROM grants WHERE resourcetype=3 AND permissionlevel >= 2 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=3 AND permissionlevel >= 2 AND resourceid IS NOT NULL)),
           ARRAY[]::text[]
    FROM registries r
    JOIN visible c ON c.id=r.credentialid
    WHERE $2 OR EXISTS (SELECT FROM grants WHERE resourcetype=3 AND resourceid IS NULL)
        OR r.id IN (SELECT resourceid FROM grants WHERE resourcetype=3 AND resourceid IS NOT NULL)
    UNION ALL
    SELECT c.id, w.id, w.name, w.kind, false, false, ARRAY[]::text[]
    FROM workloads w
    JOIN stacks s ON w.kind='Stack' AND s.id=w.id
    JOIN stackreleases r ON r.id=s.currentstackreleaseid
    JOIN visible c ON c.usage='Sops' AND c.id::text=r.spec #>> '{Sops,CredentialId}'
    UNION ALL
    SELECT c.id, w.id, w.name, w.kind, false, false, ARRAY[]::text[]
    FROM workloads w
    JOIN deployments d ON w.kind='Deployment' AND d.id=w.id
    JOIN visible c ON c.usage='Sops' AND c.id::text=d.spec #>> '{Sops,CredentialId}'
    UNION ALL
    SELECT c.id, w.id, w.name, w.kind, false, false, ARRAY[]::text[]
    FROM workloads w
    JOIN swarmservices s ON w.kind='SwarmService' AND s.id=w.id
    JOIN visible c ON c.usage='Sops' AND c.id::text=s.spec #>> '{Sops,CredentialId}'
    UNION ALL
    SELECT credentialid, id, name, kind, false, false,
           array_agg(DISTINCT secret_name ORDER BY secret_name)
    FROM linked_secrets GROUP BY credentialid, kind, id, name
)
