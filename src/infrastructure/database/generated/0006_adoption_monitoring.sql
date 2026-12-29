-- A reviewed workload is observable before Core has applied it. Keep this
-- evidence separate from deployment history and discard it after full Apply.
ALTER TABLE stacks ADD COLUMN importreference jsonb;
ALTER TABLE deployments ADD COLUMN adoptedcontainerid text, ADD COLUMN adoptedname text;
ALTER TABLE swarmservices ADD COLUMN adopteddesiredspechash text;

-- Do not duplicate Compose text, credentials or private attachments. Selecting
-- a registry for monitoring alone does not change the imported containers.
CREATE FUNCTION stack_import_definition(spec jsonb) RETURNS text
    LANGUAGE sql STABLE STRICT AS $$
    SELECT encode(sha256(convert_to((spec - '{UpdateBehavior,Webhook,WatchPaths,RegistryId}'::text[])::text,'UTF8')), 'hex')
$$;

-- A repository, branch, Compose path or pin change invalidates the comparison.
CREATE FUNCTION stack_import_git_matches(ref jsonb, spec jsonb) RETURNS boolean
    LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT COALESCE(ref->'git'->>'gitRepositoryId'=spec->>'GitRepoId'
        AND ref->'git'->>'branch'=spec->>'Branch'
        AND ref->'git'->'composePaths'=spec->'ComposePaths'
        AND ref->'git'->>'requestedCommitSha' IS NOT DISTINCT FROM spec->>'CommitSha'
        AND ref->'git'->>'resolvedCommitSha'<>'',false)
$$;

-- Older imports retained the reviewed IDs but not the reviewed Git SHA.
-- Never infer an installed revision from the current branch head.
UPDATE stacks s SET importreference=jsonb_build_object(
    'project',n.namespace,'swarm',cardinality(n.importedservices)>0,
    'definition',stack_import_definition(r.spec),
    'services',CASE WHEN cardinality(n.importedservices)>0 THEN ARRAY(
        SELECT substring(p.name from length(n.namespace)+2) FROM swarmserviceprojections p
        WHERE p.platformid=n.platformid AND p.stackid=n.stackid AND p.dockerstacknamespace=n.namespace
          AND p.dockerserviceid=ANY(n.importedservices) AND starts_with(p.name,n.namespace || '_')
        ORDER BY 1)
    ELSE ARRAY(SELECT DISTINCT c.composeservicename FROM containers c
        WHERE c.platformid=n.platformid AND c.stackid=n.stackid AND c.stack=n.namespace
          AND c.dockercontainerid=ANY(n.importedcontainers) AND c.composeservicename<>''
        ORDER BY 1) END)
FROM stackreleases r JOIN stackswarmnamespacereservations n
  ON n.stackid=r.stackid AND n.platformid=r.platformid AND n.namespace=r.spec->>'ProjectName'
WHERE r.id=s.currentstackreleaseid AND s.lastappliedspec IS NULL
  AND (cardinality(n.importedcontainers)>0 OR cardinality(n.importedservices)>0);

WITH adopted AS (
    SELECT DISTINCT ON (resourceid) resourceid, info::jsonb AS data, resourcename
    FROM activityevents WHERE eventtype='DeploymentAdopted' AND info IS JSON OBJECT
    ORDER BY resourceid,createdat DESC,id DESC
)
UPDATE deployments d SET adoptedcontainerid=a.data->>'ContainerId', adoptedname=a.resourcename
FROM adopted a WHERE d.id=a.resourceid AND a.data->>'ContainerId'<>''
  AND NOT EXISTS (SELECT FROM activityevents e WHERE e.resourceid=d.id
      AND e.eventtype='DeploymentApplied' AND e.status IN ('Success','Warning'));

-- Activity retention may have removed the event. Only recover a single
-- unlabelled, still linked container with no evidence of a subsequent Apply.
WITH linked AS (
    SELECT deploymentid, min(dockercontainerid) AS dockerid FROM containers
    WHERE deploymentid IS NOT NULL GROUP BY deploymentid
    HAVING count(*)=1 AND NOT bool_or(hascitadelownershiplabels)
)
UPDATE deployments d SET adoptedcontainerid=c.dockerid, adoptedname=d.name
FROM linked c WHERE c.deploymentid=d.id AND d.adoptedcontainerid IS NULL
  AND d.lastappliedspec IS NOT NULL AND d.lastappliedbindings IS NULL
  AND NOT EXISTS (SELECT FROM activityevents e WHERE e.resourceid=d.id
      AND e.eventtype='DeploymentApplied' AND e.status IN ('Success','Warning'));

UPDATE swarmservices SET adopteddesiredspechash=desiredspechash
WHERE lastappliedspec IS NULL AND dockerserviceid IS NOT NULL AND lastappliedruntimehash IS NOT NULL
  AND rowversion=0 AND lastapplieddesiredspechash IS NULL;

CREATE FUNCTION adopted_container_linked(d deployments) RETURNS boolean
    LANGUAGE sql STABLE AS $$
    -- Use the same current container as the Deployment read model.
    SELECT COALESCE((SELECT c.dockercontainerid=d.adoptedcontainerid
        AND c.dockerimageid<>'' AND c.projectionstalesince IS NULL
        FROM containers c WHERE c.deploymentid=d.id AND c.platformid=d.platformid
        ORDER BY c.updated DESC,c.id DESC LIMIT 1),false)
$$;

CREATE FUNCTION service_monitor_digest(s swarmservices) RETURNS text
    LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN s.lastappliedspec IS NOT NULL OR s.dockerserviceid IS NULL OR s.lastappliedruntimehash IS NULL THEN s.appliedimagedigest
        -- Reject digest-only pins, unknown registries and changed tags before
        -- scheduling. The check also validates the fully qualified repository.
        ELSE (SELECT substring(p.image from '@(sha256:[0-9a-f]{64})$')
              FROM swarmserviceprojections p JOIN registries r
              ON r.id=CASE WHEN pg_input_is_valid(s.spec#>>'{Image,RegistryId}', 'uuid')
                    THEN (s.spec#>>'{Image,RegistryId}')::uuid END AND r.status<>'Disabled'
              WHERE p.platformid=s.platformid
                AND p.dockerserviceid=s.dockerserviceid AND p.swarmserviceid=s.id
                AND p.ownership='CitadelService' AND NOT p.isstale
                AND s.spec#>>'{Image,ImageTag}' NOT LIKE '%@%'
                AND substring(p.image from '([^/:@]+:[^/:@]+)@sha256:') =
                    split_part(s.spec#>>'{Image,ImageTag}','/',-1) ||
                    CASE WHEN s.spec#>>'{Image,ImageTag}' ~ ':[^/]+$' THEN '' ELSE ':latest' END
                AND p.liveruntimehash=s.lastappliedruntimehash AND s.lastappliedruntimehash<>'') END
$$;
